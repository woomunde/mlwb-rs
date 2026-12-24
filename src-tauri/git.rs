// M2 Git 层：status / diff / checkpoint / 分支。
// 基于 shell out 调 git CLI（git 在 windows-latest 已预装，零 C 依赖，CI 稳）。
// 对标 T3 Code：看 diff、一键 checkpoint、分支隔离。
use serde::Serialize;
use std::process::Command;

#[derive(Clone, Serialize)]
pub struct GitStatus {
    pub branch: String,
    pub changed_files: i32,
    pub untracked: bool,
}

#[derive(Clone, Serialize)]
pub struct FileDiff {
    pub path: String,
    pub status: String,
}

#[derive(Clone, Serialize)]
pub struct Checkpoint {
    pub sha: String,
    pub message: String,
    pub ts: String,
}

/// 跑 git，返回 stdout（trim）；非 0 退出返回 Err(stderr)
fn git(base: &str, args: &[&str]) -> Result<String, String> {
    let out = Command::new("git")
        .args(args)
        .current_dir(base)
        .output()
        .map_err(|e| format!("spawn git: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "git {} 失败: {}",
            args[0],
            String::from_utf8_lossy(&out.stderr).trim().to_string()
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

pub fn status(base: &str) -> Result<GitStatus, String> {
    let branch = git(base, &["rev-parse", "--abbrev-ref", "HEAD"])
        .unwrap_or_else(|_| "HEAD".into());
    let out = git(base, &["status", "--porcelain"])?;
    let changed_files = if out.is_empty() {
        0
    } else {
        out.lines().count() as i32
    };
    let untracked = out.lines().any(|l| l.starts_with("??"));
    Ok(GitStatus {
        branch,
        changed_files,
        untracked,
    })
}

/// 改动文件列表（路径 + 状态码），过滤 Cargo.lock
pub fn diff(base: &str) -> Result<Vec<FileDiff>, String> {
    let out = git(base, &["status", "--porcelain"])?;
    let mut files: Vec<FileDiff> = Vec::new();
    for line in out.lines() {
        if line.is_empty() {
            continue;
        }
        let xy: Vec<char> = line.chars().take(2).collect();
        let x = xy.get(0).copied().unwrap_or(' ');
        let y = xy.get(1).copied().unwrap_or(' ');
        let path = line.get(3..).unwrap_or("").trim();
        if path.is_empty() || path.starts_with("Cargo.lock") {
            continue;
        }
        // porcelain v1 重命名：R  old -> new，取 new
        let path = if x == 'R' || y == 'R' {
            match path.split_once(" -> ") {
                Some((_, new)) => new.trim().trim_matches('"').to_string(),
                _ => path.trim_matches('"').to_string(),
            }
        } else {
            path.trim_matches('"').to_string()
        };
        let status = if x == '?' && y == '?' {
            "untracked"
        } else if x == 'A' || y == 'A' {
            "added"
        } else if x == 'D' || y == 'D' {
            "deleted"
        } else if x == 'M' || y == 'M' {
            "modified"
        } else {
            "modified"
        };
        files.push(FileDiff {
            path,
            status: status.to_string(),
        });
    }
    Ok(files)
}

/// 单文件 unified diff（含 untracked）
pub fn diff_file(base: &str, file: &str) -> Result<String, String> {
    let st = git(base, &["status", "--porcelain"])?;
    let is_untracked = st
        .lines()
        .any(|l| l.starts_with("??") && l.contains(&format!(" {file}")));
    if is_untracked {
        // 读工作区内容，整文件当 added
        let content = std::fs::read_to_string(std::path::Path::new(base).join(file))
            .map_err(|e| format!("读 {file}: {e}"))?;
        let mut out = String::from("diff --git a/ b/\n");
        out.push_str(&format!("new file {file}\n"));
        for l in content.lines() {
            out.push_str(&format!("+{l}\n"));
        }
        return Ok(out);
    }
    // 与 HEAD 比较的 unified diff
    let out = git(
        base,
        &["diff", "--no-color", "-U3", "HEAD", "--", file],
    )
    .unwrap_or_default();
    Ok(out)
}

/// checkpoint：add -A + commit 一个快照
pub fn checkpoint(base: &str, message: &str) -> Result<Checkpoint, String> {
    git(base, &["add", "-A"])?;
    let sha = git(base, &["commit", "-m", message, "--no-verify"])?;
    let sha = sha.split_whitespace().last().unwrap_or_default().to_string();
    // 拿完整 sha
    let full = git(base, &["rev-parse", "HEAD"]).unwrap_or(sha.clone());
    Ok(Checkpoint {
        sha: full,
        message: message.to_string(),
        ts: chrono::Utc::now().to_rfc3339(),
    })
}

pub fn has_changes(base: &str) -> Result<bool, String> {
    let out = git(base, &["status", "--porcelain"])?;
    Ok(!out.is_empty())
}
