// M4 Agent 通用驱动层：内建 LLM + 外部 CLI Agent（Claude Code / Codex / 自定义命令）。
// 对标 T3 Code：统一 AgentDriver 契约，CLI 驱动逐行流式 stdout → Tauri 事件推送前端。
use serde::{Deserialize, Serialize};
use std::process::{Command, Stdio};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command as TCommand;

/// Agent 驱动类型
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentDriver {
    /// 内建 LLM（走 providers.rs 的 OpenAI/Anthropic/Gemini 协议）
    Llm,
    /// 外部 CLI Agent：驱动一个本地命令（claude / codex / 任意脚本）
    Cli {
        /// 可执行文件/命令名
        command: String,
        /// 额外参数（不含用户 prompt）
        args: Vec<String>,
        /// 工作目录（通常为线程 worktree 根）
        workdir: Option<String>,
        /// 超时秒数（默认 300）
        timeout_secs: Option<u32>,
    },
}

impl Default for AgentDriver {
    fn default() -> Self {
        Self::Llm
    }
}

impl AgentDriver {
    pub fn is_cli(&self) -> bool {
        matches!(self, Self::Cli { .. })
    }

    /// 生成 CLI 驱动的完整命令串（用于日志/审批门展示）
    pub fn cli_command_str(&self) -> Option<String> {
        match self {
            Self::Cli { command, args, .. } => {
                let mut s = command.clone();
                for a in args {
                    s.push(' ');
                    s.push_str(a);
                }
                Some(s)
            }
            _ => None,
        }
    }
}

/// CLI Agent 预设（对标 T3 Code 内置 Agent 列表）
#[derive(Clone, Serialize, Deserialize)]
pub struct CliPreset {
    pub id: String,
    pub name: String,
    pub command: String,
    pub args: Vec<String>,
    pub note: Option<String>,
    pub available: bool,
}

pub fn cli_presets() -> Vec<CliPreset> {
    let check = |cmd: &str| -> bool {
        Command::new("where").args([cmd, "/Q"]).output().map(|o| o.status.success()).unwrap_or(false)
    };
    vec![
        CliPreset {
            id: "claude".into(),
            name: "Claude Code".into(),
            command: "claude".into(),
            args: vec!["--print".into(), "--output-format".into(), "stream-json".into()],
            note: Some("Anthropic CLI，需 claude 已安装且认证".into()),
            available: check("claude"),
        },
        CliPreset {
            id: "codex".into(),
            name: "OpenAI Codex CLI".into(),
            command: "codex".into(),
            args: vec!["exec".into(), "--json".into()],
            note: Some("OpenAI 官方 CLI，需 codex 已安装".into()),
            available: check("codex"),
        },
        CliPreset {
            id: "gemini_cli".into(),
            name: "Gemini CLI".into(),
            command: "gemini".into(),
            args: vec!["--output".into(), "json".into()],
            note: Some("Google Gemini CLI，需 gemini 已安装".into()),
            available: check("gemini"),
        },
        CliPreset {
            id: "custom_cli".into(),
            name: "自定义 CLI".into(),
            command: "".into(),
            args: vec![],
            note: Some("任意命令，prompt 走 stdin".into()),
            available: true,
        },
    ]
}

/// 执行 CLI Agent（非流式，阻塞等待完成）。
/// prompt 通过 stdin 传入；stdout 全文 + stderr 合并返回。
pub fn run_cli_agent(
    driver: &AgentDriver,
    prompt: &str,
    workdir_opt: Option<&str>,
) -> Result<CliResult, String> {
    let (cmd, args, wd) = match driver {
        AgentDriver::Cli {
            command,
            args,
            workdir,
            ..
        } => (
            command.clone(),
            args.clone(),
            workdir.clone().or_else(|| workdir_opt.map(|s| s.to_string())),
        ),
        _ => return Err("非 CLI 驱动".into()),
    };

    let child = Command::new(&cmd)
        .args(&args)
        .current_dir(wd.as_deref().unwrap_or("."))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("无法启动 {cmd}: {e}"))?;

    use std::io::Write;
    let mut child = child;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(prompt.as_bytes());
    }
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(format!("{cmd} 退出码 {}: {}", out.status.code().unwrap_or(-1), err.trim()));
    }
    Ok(CliResult {
        stdout: String::from_utf8_lossy(&out.stdout).to_string(),
        stderr: String::from_utf8_lossy(&out.stderr).to_string(),
        exit_code: out.status.code().unwrap_or(-1),
    })
}

/// 流式执行 CLI Agent（异步逐行读 stdout，通过回调推增量）。
/// prompt 走 stdin；on_line 回调每收到一行调用一次（可闭包捕获 Tauri emitter）。
/// 注意：on_line 必须是 `Send`，因为 Tauri async 命令在多线程 runtime 里跑。
pub async fn run_cli_agent_stream(
    driver: &AgentDriver,
    prompt: &str,
    workdir_opt: Option<&str>,
    on_line: &mut (dyn FnMut(&str) + Send),
) -> Result<CliResult, String> {
    let (cmd, args, wd) = match driver {
        AgentDriver::Cli {
            command,
            args,
            workdir,
            ..
        } => (
            command.clone(),
            args.clone(),
            workdir.clone().or_else(|| workdir_opt.map(|s| s.to_string())),
        ),
        _ => return Err("非 CLI 驱动".into()),
    };

    let mut child = TCommand::new(&cmd)
        .args(&args)
        .current_dir(wd.as_deref().unwrap_or("."))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("无法启动 {cmd}: {e}"))?;

    // prompt 写入 stdin 并关闭
    if let Some(mut stdin) = child.stdin.take() {
        use tokio::io::AsyncWriteExt;
        stdin
            .write_all(prompt.as_bytes())
            .await
            .map_err(|e| e.to_string())?;
        let _ = stdin.shutdown().await;
    }

    let mut stdout_lines: Vec<String> = Vec::new();
    if let Some(stdout) = child.stdout.take() {
        let mut reader = BufReader::new(stdout).lines();
        while let Some(line) = reader.next_line().await.map_err(|e| e.to_string())? {
            on_line(&line);
            stdout_lines.push(line);
        }
    }

    let out = child.wait().await.map_err(|e| e.to_string())?;
    let stdout_text = stdout_lines.join("\n");
    if !out.success() {
        return Err(format!("{cmd} 退出码 {}", out.code().unwrap_or(-1)));
    }
    Ok(CliResult {
        stdout: stdout_text,
        stderr: String::new(),
        exit_code: out.code().unwrap_or(-1),
    })
}

#[derive(Clone, Serialize)]
pub struct CliResult {
    pub stdout: String,
    pub stderr: String,
    pub exit_code: i32,
}
