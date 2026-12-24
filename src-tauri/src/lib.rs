// Tauri 入口：注册全部命令（M1 线程+消息+Provider+密钥；M2 Git 层；M3 文件系统层）。
// M1: providers/thread_create/thread_list/thread_rename/thread_delete/history/key_set/key_get/chat
// M2: git_status/git_diff/git_diff_file/git_checkpoint/git_has_changes/git_init_worktree/approval_get/approval_set
// M3: fs_tree/fs_read_file/fs_write_file/fs_create_file/fs_delete
// M4: agent_cli_presets/agent_cli_list/agent_cli_run/agent_cli_run_stream
mod agent;
mod db;
mod fs;
mod git;
mod providers;

use db::{Db, Thread};
use fs::{FileContent, FsNode};
use git::{Checkpoint, FileDiff, GitStatus};
use providers::{presets, Provider};
use std::sync::Mutex;
use tauri::{Emitter, State};

pub struct AppState {
    pub db: Db,
}

#[tauri::command]
fn providers() -> Vec<Provider> {
    presets()
}

#[tauri::command]
fn thread_create(state: State<'_, Mutex<AppState>>, title: String) -> Result<Thread, String> {
    let state = state.lock().unwrap();
    state.db.thread_create(&title)
}

#[tauri::command]
fn thread_list(state: State<'_, Mutex<AppState>>) -> Result<Vec<Thread>, String> {
    let state = state.lock().unwrap();
    state.db.thread_list()
}

#[tauri::command]
fn thread_rename(state: State<'_, Mutex<AppState>>, id: String, title: String) -> Result<(), String> {
    let state = state.lock().unwrap();
    state.db.thread_rename(&id, &title)
}

#[tauri::command]
fn thread_delete(state: State<'_, Mutex<AppState>>, id: String) -> Result<(), String> {
    let state = state.lock().unwrap();
    state.db.thread_delete(&id)
}

#[derive(serde::Serialize)]
pub struct HistoryItem {
    pub role: String,
    pub content: String,
}

#[tauri::command]
fn history(state: State<'_, Mutex<AppState>>, thread_id: String) -> Result<Vec<HistoryItem>, String> {
    let state = state.lock().unwrap();
    state
        .db
        .history_for_chat(&thread_id)
        .map(|msgs| msgs.into_iter().map(|(r, c)| HistoryItem { role: r, content: c }).collect())
}

#[tauri::command]
fn key_set(state: State<'_, Mutex<AppState>>, provider: String, key: String) -> Result<(), String> {
    let state = state.lock().unwrap();
    state.db.key_set(&provider, &key)
}

#[tauri::command]
fn key_get(state: State<'_, Mutex<AppState>>, provider: String) -> Result<Option<String>, String> {
    let state = state.lock().unwrap();
    state.db.key_get(&provider)
}

/// 对话命令：按 provider 取 key（keys 表 → 环境变量回退），调对应协议，
/// 落库为 assistant 消息并记录事件。
#[tauri::command]
async fn chat(
    app_handle: tauri::AppHandle,
    state: State<'_, Mutex<AppState>>,
    provider_id: String,
    thread_id: Option<String>,
    model: Option<String>,
    user_text: String,
) -> Result<String, String> {
    let provider = providers::by_id(&provider_id).ok_or("unknown provider")?;
    let model = model.unwrap_or_else(|| provider.default_models.first().cloned().unwrap_or_default());

    // 取 key：SQLite keys 表 → 环境变量回退（独立短锁，不跨网络请求持有）
    let env_var = match provider_id.as_str() {
        "deepseek" => "DEEPSEEK_API_KEY",
        "glm" => "ZHIPU_API_KEY",
        "kimi" => "MOONSHOT_API_KEY",
        "qwen" => "DASHSCOPE_API_KEY",
        "minimax" => "MINIMAX_API_KEY",
        "openai" => "OPENAI_API_KEY",
        "gemini" => "GEMINI_API_KEY",
        "anthropic" => "ANTHROPIC_API_KEY",
        "mistral" => "MISTRAL_API_KEY",
        _ => "MLWB_API_KEY",
    };
    let key = {
        let guard = state.lock().unwrap();
        guard.db.key_get(&provider_id)?.unwrap_or_else(|| std::env::var(env_var).unwrap_or_default())
    };

    // 定位目标线程：显式 thread_id 优先（T3 Code 按线程路由），否则用最近线程，都没有则建默认线程
    let thread = {
        let guard = state.lock().unwrap();
        match thread_id {
            Some(tid) => guard.db.thread_list()?.into_iter().find(|t| t.id == tid)
                .ok_or(format!("thread not found: {tid}"))?,
            None => guard.db.thread_list()?.into_iter().next()
                .unwrap_or_else(|| guard.db.thread_create("默认线程").expect("create default thread")),
        }
    };

    // 记录 user 消息 + 事件（短锁）
    {
        let guard = state.lock().unwrap();
        let user_msg = guard.db.message_append(&thread.id, "user", &user_text, None, Some(&model))?;
        let _ = guard.db.event(&thread.id, "turn.user", &user_msg.content);
    }

    // 历史上下文（短锁）
    let history = {
        let guard = state.lock().unwrap();
        guard.db.history_for_chat(&thread.id)?
    };
    let msgs: Vec<providers::ChatMsg> = history
        .into_iter()
        .take(20) // M1 截断 20 轮，防上下文膨胀
        .map(|(r, c)| providers::ChatMsg { role: r, content: c })
        .collect();

    // 调 LLM（不持锁；Anthropic/Gemini 的 system 字段由 provider 层处理）
    let client = reqwest::Client::new();
    let result = match providers::chat(&client, &provider, &model, &key, &msgs).await {
        Ok(r) => r,
        Err(e) => {
            let guard = state.lock().unwrap();
            let _ = guard.db.event(&thread.id, "turn.error", &e);
            return Err(e);
        }
    };

    // 落库 assistant 消息 + 事件（短锁）
    {
        let guard = state.lock().unwrap();
        let _ = guard.db.message_append(&thread.id, "assistant", &result.content, Some(&provider_id), Some(&result.model));
        let _ = guard.db.event(&thread.id, "turn.assistant", &result.content);
    }
    let _ = app_handle.emit("chat-result", &serde_json::json!({
        "threadId": thread.id, "provider": provider_id, "model": result.model,
    }));
    Ok(result.content)
}

// ============ M2 Git 层命令 ============
// worktree 根目录：每线程一个 worktree，存于 %LOCALAPPDATA%\switcher\worktrees\<thread_id>

fn thread_workdir(thread_id: &str) -> String {
    let data = dirs::data_dir().unwrap_or_default();
    data.join("switcher").join("worktrees").join(thread_id).to_string_lossy().to_string()
}

/// 取某线程的 git 基目录（worktree 存在就用它，否则用传入 base）
fn resolve_repo_base(base: &Option<String>, thread_id: &Option<String>) -> Result<String, String> {
    if let Some(b) = base {
        if !b.is_empty() {
            return Ok(b.clone());
        }
    }
    if let Some(tid) = thread_id {
        let wd = thread_workdir(tid);
        if std::path::Path::new(&wd).exists() {
            return Ok(wd);
        }
    }
    Err("未指定 Git 仓库路径，且该线程没有 worktree".into())
}

#[tauri::command]
fn git_status(state: State<'_, Mutex<AppState>>, base: Option<String>, thread_id: Option<String>) -> Result<GitStatus, String> {
    let dir = resolve_repo_base(&base, &thread_id)?;
    git::status(&dir)
}

#[tauri::command]
fn git_diff(state: State<'_, Mutex<AppState>>, base: Option<String>, thread_id: Option<String>) -> Result<Vec<FileDiff>, String> {
    let dir = resolve_repo_base(&base, &thread_id)?;
    git::diff(&dir)
}

#[tauri::command]
fn git_diff_file(state: State<'_, Mutex<AppState>>, base: Option<String>, thread_id: Option<String>, file: String) -> Result<String, String> {
    let dir = resolve_repo_base(&base, &thread_id)?;
    git::diff_file(&dir, &file)
}

#[tauri::command]
fn git_checkpoint(state: State<'_, Mutex<AppState>>, base: Option<String>, thread_id: Option<String>, message: String) -> Result<Checkpoint, String> {
    let dir = resolve_repo_base(&base, &thread_id)?;
    git::checkpoint(&dir, &message)
}

#[tauri::command]
fn git_has_changes(state: State<'_, Mutex<AppState>>, base: Option<String>, thread_id: Option<String>) -> Result<bool, String> {
    let dir = resolve_repo_base(&base, &thread_id)?;
    git::has_changes(&dir)
}

// ============ M2 四档权限审批 ============
// 档位：supervise(监督，逐条确认) / auto_edit(自动接受编辑，命令仍确认)
//      / auto_policy(白名单自动) / full(高权限，全部自动)

#[tauri::command]
fn approval_get(state: State<'_, Mutex<AppState>>) -> Result<String, String> {
    let state = state.lock().unwrap();
    Ok(state.db.setting_get("approval_level")?.unwrap_or_else(|| "supervise".into()))
}

#[tauri::command]
fn approval_set(state: State<'_, Mutex<AppState>>, level: String) -> Result<String, String> {
    let allowed = ["supervise", "auto_edit", "auto_policy", "full"];
    if !allowed.contains(&level.as_str()) {
        return Err(format!("非法档位: {level}（可选 {allowed:?}）"));
    }
    let state = state.lock().unwrap();
    state.db.setting_set("approval_level", &level)?;
    Ok(level)
}

/// 取档位后由前端本地做审批门（kind: edit|command|delete|checkpoint）。
/// 档位逻辑：supervise 一律弹窗；auto_edit 编辑/checkpoint 放行、命令/删除弹窗；
///          auto_policy 白名单（checkpoint/edit）放行、命令弹窗；full 全放行。
// 该函数仅作文档用途，实际判断在 app.js 的 needConfirm() 完成。
#[allow(dead_code)]
fn approval_gate(_kind: &str) -> bool {
    true
}

/// 给某线程初始化一个 worktree（git init + 可选 clone 源仓库）
#[tauri::command]
fn git_init_worktree(state: State<'_, Mutex<AppState>>, thread_id: String, source: Option<String>) -> Result<String, String> {
    let wd = thread_workdir(&thread_id);
    std::fs::create_dir_all(&wd).map_err(|e| e.to_string())?;
    if source.is_some() {
        // 有源仓库：clone --shared 到 workdir（轻量）
        let src = source.unwrap();
        let out = std::process::Command::new("git")
            .args(["clone", "--shared", &src, &wd])
            .output()
            .map_err(|e| e.to_string())?;
        if !out.status.success() {
            return Err(format!("clone 失败: {}", String::from_utf8_lossy(&out.stderr).trim()));
        }
    } else {
        // 无源：原地 git init
        let out = std::process::Command::new("git")
            .args(["init"])
            .current_dir(&wd)
            .output()
            .map_err(|e| e.to_string())?;
        if !out.status.success() {
            return Err(format!("git init 失败: {}", String::from_utf8_lossy(&out.stderr).trim()));
        }
    }
    Ok(wd)
}

// ============ M4 Agent CLI 通用驱动层 ============

/// 列出 CLI Agent 预设（含可用性探测）
#[tauri::command]
fn agent_cli_presets() -> Result<Vec<agent::CliPreset>, String> {
    Ok(agent::cli_presets())
}

/// 非流式执行 CLI Agent（prompt 走 stdin，stdout 全文返回）。
/// 审批门：CLI 命令执行前前端走 needConfirm("command")。
#[tauri::command]
async fn agent_cli_run(
    state: State<'_, Mutex<AppState>>,
    thread_id: String,
    preset_id: String,
    command: Option<String>,
    args: Option<Vec<String>>,
    prompt: String,
) -> Result<agent::CliResult, String> {
    use agent::AgentDriver;
    // 组装驱动
    let presets = agent::cli_presets();
    let preset = presets
        .into_iter()
        .find(|p| p.id == preset_id)
        .ok_or(format!("未知 CLI 预设: {preset_id}"))?;
    let cmd = command.unwrap_or(preset.command.clone());
    if cmd.is_empty() {
        return Err("CLI 命令不能为空".into());
    }
    let driver = AgentDriver::Cli {
        command: cmd.clone(),
        args: args.unwrap_or(preset.args.clone()),
        workdir: thread_workdir_opt(&thread_id, &state),
        timeout_secs: Some(300),
    };
    let wd = thread_workdir_opt(&thread_id, &state);
    let result = agent::run_cli_agent(&driver, &prompt, wd.as_deref())
        .map_err(|e| format!("CLI 执行失败: {e}"))?;

    // 落库 assistant 消息 + 事件（短锁）
    {
        let guard = state.lock().unwrap();
        let _ = guard.db.message_append(
            &thread_id,
            "assistant",
            &result.stdout,
            Some(&preset_id),
            None,
        );
        let _ = guard.db.event(&thread_id, "agent.cli", &result.stdout);
    }
    Ok(result)
}

/// 流式执行 CLI Agent：逐行 stdout 通过 Tauri 事件 "agent-stream" 推前端。
#[tauri::command]
async fn agent_cli_run_stream(
    app_handle: tauri::AppHandle,
    state: State<'_, Mutex<AppState>>,
    thread_id: String,
    preset_id: String,
    command: Option<String>,
    args: Option<Vec<String>>,
    prompt: String,
) -> Result<agent::CliResult, String> {
    use agent::AgentDriver;
    let presets = agent::cli_presets();
    let preset = presets
        .into_iter()
        .find(|p| p.id == preset_id)
        .ok_or(format!("未知 CLI 预设: {preset_id}"))?;
    let cmd = command.unwrap_or(preset.command.clone());
    if cmd.is_empty() {
        return Err("CLI 命令不能为空".into());
    }
    let wd = thread_workdir_opt(&thread_id, &state);
    let driver = AgentDriver::Cli {
        command: cmd.clone(),
        args: args.unwrap_or(preset.args.clone()),
        workdir: wd.clone(),
        timeout_secs: Some(300),
    };

    // 记录 user 消息（短锁）
    {
        let guard = state.lock().unwrap();
        let _ = guard.db.message_append(&thread_id, "user", &prompt, None, None);
        let _ = guard.db.event(&thread_id, "turn.user", &prompt);
    }

    // 流式执行（每行 emit 事件）
    // on_line 必须 + Send，因为 Tauri async 命令在多线程 runtime 里跑
    let mut on_line: Box<dyn FnMut(&str) + Send> = Box::new({
        let tid = thread_id.clone();
        let h = app_handle.clone();
        move |line: &str| {
            let _ = h.emit(
                "agent-stream",
                &serde_json::json!({ "threadId": tid, "line": line }),
            );
        }
    });
    let result = agent::run_cli_agent_stream(&driver, &prompt, wd.as_deref(), &mut on_line)
        .await
        .map_err(|e| format!("CLI 流式执行失败: {e}"))?;

    // 落库 assistant 消息 + 事件（短锁）
    {
        let guard = state.lock().unwrap();
        let _ = guard.db.message_append(
            &thread_id,
            "assistant",
            &result.stdout,
            Some(&preset_id),
            None,
        );
        let _ = guard.db.event(&thread_id, "agent.cli.stream", &result.stdout);
    }
    let _ = app_handle.emit(
        "agent-stream-done",
        &serde_json::json!({
            "threadId": thread_id.clone(),
            "exitCode": result.exit_code,
        }),
    );
    Ok(result)
}

/// 取某线程的 worktree 目录（存在则用，否则 None）
fn thread_workdir_opt(thread_id: &str, _state: &Mutex<AppState>) -> Option<String> {
    let wd = thread_workdir(thread_id);
    if std::path::Path::new(&wd).exists() {
        Some(wd)
    } else {
        None
    }
}

// ============ M3 文件系统层命令 ============

#[tauri::command]
fn fs_tree(thread_id: String) -> Result<Vec<FsNode>, String> {
    let root = fs::workdir_root(&thread_id)?;
    fs::tree(&root)
}

#[tauri::command]
fn fs_read_file(thread_id: String, path: String) -> Result<FileContent, String> {
    let root = fs::workdir_root(&thread_id)?;
    fs::read_file(&root, &path)
}

#[tauri::command]
fn fs_write_file(thread_id: String, path: String, content: String) -> Result<u64, String> {
    let root = fs::workdir_root(&thread_id)?;
    fs::write_file(&root, &path, &content)
}

#[tauri::command]
fn fs_create_file(thread_id: String, path: String) -> Result<(), String> {
    let root = fs::workdir_root(&thread_id)?;
    fs::create_file(&root, &path)
}

#[tauri::command]
fn fs_delete(thread_id: String, path: String) -> Result<(), String> {
    let root = fs::workdir_root(&thread_id)?;
    fs::delete(&root, &path)
}

pub fn run() {
    tauri::Builder::default()
        .manage(Mutex::new(AppState { db: init_app_db() }))
        .invoke_handler(tauri::generate_handler![
            providers,
            thread_create,
            thread_list,
            thread_rename,
            thread_delete,
            history,
            key_set,
            key_get,
            chat,
            git_status,
            git_diff,
            git_diff_file,
            git_checkpoint,
            git_has_changes,
            git_init_worktree,
            approval_get,
            approval_set,
            fs_tree,
            fs_read_file,
            fs_write_file,
            fs_create_file,
            fs_delete,
            agent_cli_presets,
            agent_cli_run,
            agent_cli_run_stream
        ])
        .run(tauri::generate_context!())
        .expect("run tauri app");
}

fn init_app_db() -> Db {
    let data = dirs::data_dir().unwrap_or_default();
    let app_dir = data.join("switcher");
    // 一次性迁移：旧 mlwb 数据目录 → switcher（保留线程与密钥）
    let old_db = data.join("mlwb").join("mlwb.db");
    let new_db = app_dir.join("mlwb.db");
    if !new_db.exists() && old_db.exists() {
        let _ = std::fs::create_dir_all(&app_dir);
        let _ = std::fs::copy(&old_db, &new_db);
    }
    db::init_db(&app_dir).expect("init db")
}
