// M3 文件系统层：目录树 / 读文件 / 写文件。
// 安全：所有路径必须落在指定 worktree 根内（canonicalize 防 `..` 逃逸）。
use serde::Serialize;
use std::path::{Path, PathBuf};

#[derive(Clone, Serialize)]
pub struct FsNode {
    pub name: String,
    pub path: String,      // 相对 worktree 根的路径
    pub is_dir: bool,
}

#[derive(Clone, Serialize)]
pub struct FileContent {
    pub path: String,
    pub content: String,
    pub size: u64,
    pub truncated: bool,  // 超过 MAX_FILE 时只取前段
}

const MAX_FILE: u64 = 1_000_000; // 1MB 以上截断（Monaco 大文件保护）

/// 取某线程 worktree 根目录
pub fn workdir_root(thread_id: &str) -> Result<PathBuf, String> {
    let data = dirs::data_dir().ok_or("no data dir")?;
    let dir = data.join("switcher").join("worktrees").join(thread_id);
    if !dir.exists() {
        return Err(format!("该线程没有 worktree（先点\"初始化\"）: {}", dir.display()));
    }
    Ok(dir.canonicalize().map_err(|e| e.to_string())?)
}

/// 把相对路径解析到 worktree 内，防逃逸
fn resolve_in(root: &Path, rel: &str) -> Result<PathBuf, String> {
    if rel.is_empty() {
        return Ok(root.to_path_buf());
    }
    let p = root.join(rel);
    let canon = std::fs::canonicalize(&p).map_err(|_| format!("路径不存在或越界: {rel}"))?;
    if !canon.starts_with(root) {
        return Err(format!("路径越出 worktree 根: {rel}"));
    }
    Ok(canon)
}

/// 目录树：一次取 3 层（足够侧栏文件树用），过滤 .git/node_modules/target
pub fn tree(root: &Path) -> Result<Vec<FsNode>, String> {
    let mut nodes: Vec<FsNode> = Vec::new();
    let mut stack: Vec<(String, u8)> = vec![(String::new(), 1)];
    while let Some((rel, depth)) = stack.pop() {
        let full = if rel.is_empty() { root.to_path_buf() } else { root.join(&rel) };
        let entries = match std::fs::read_dir(&full) {
            Ok(e) => e,
            Err(_) => continue,
        };
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            let is_dir = e.path().is_dir();
            let child_rel = if rel.is_empty() { name.clone() } else { format!("{rel}/{name}") };
            // 过滤
            if name == ".git" || name == "node_modules" || name == "target" || name.starts_with(".") {
                continue;
            }
            nodes.push(FsNode { name, path: child_rel.clone(), is_dir });
            if is_dir && depth < 3 {
                stack.push((child_rel, depth + 1));
            }
        }
    }
    nodes.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(nodes)
}

/// 读文件（相对 worktree 根）
pub fn read_file(root: &Path, rel: &str) -> Result<FileContent, String> {
    let p = resolve_in(root, rel)?;
    let meta = std::fs::metadata(&p).map_err(|e| e.to_string())?;
    let size = meta.len();
    let raw = std::fs::read(&p).map_err(|e| e.to_string())?;
    let truncated = (size as u64) > MAX_FILE;
    let content = if truncated {
        String::from_utf8_lossy(&raw[..MAX_FILE as usize]).to_string()
    } else {
        String::from_utf8_lossy(&raw).to_string()
    };
    Ok(FileContent {
        path: rel.to_string(),
        content,
        size,
        truncated,
    })
}

/// 写文件（相对 worktree 根；父目录自动建）
pub fn write_file(root: &Path, rel: &str, content: &str) -> Result<u64, String> {
    let p = resolve_in(root, rel)?;
    if let Some(parent) = p.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    std::fs::write(&p, content).map_err(|e| e.to_string())?;
    Ok(content.len() as u64)
}

/// 创建新文件（父目录自动建；已存在报错）
pub fn create_file(root: &Path, rel: &str) -> Result<(), String> {
    let p = resolve_in(root, rel)?;
    if p.exists() {
        return Err(format!("已存在: {rel}"));
    }
    if let Some(parent) = p.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    std::fs::write(&p, "").map_err(|e| e.to_string())?;
    Ok(())
}

/// 删除文件或空目录
pub fn delete(root: &Path, rel: &str) -> Result<(), String> {
    let p = resolve_in(root, rel)?;
    if p.is_dir() {
        std::fs::remove_dir(&p).map_err(|e| e.to_string())?;
    } else {
        std::fs::remove_file(&p).map_err(|e| e.to_string())?;
    }
    Ok(())
}
