//! 本机密码库扫描：按 `MVLT` 魔数识别（不看扩展名），只读文件头，不解密、不联网。
//!
//! 扫描永远在后台线程执行，通过事件回报进度，并支持随时取消。
//! 该模块没有任何删除能力——只展示结果并提供「在资源管理器中打开所在文件夹」。

use std::collections::HashSet;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::vault::format::{self, HEADER_LEN, MAGIC};

/// 判定「疑似空库/测试库」的体积阈值
const SUSPECTED_EMPTY_BYTES: u64 = 2048;
const MAX_DEPTH: usize = 12;
const MAX_FILES: u64 = 600_000;
/// 会拖慢扫描且不可能放密码库的目录
const SKIP_DIRS: &[&str] = &[
    "node_modules",
    "target",
    ".git",
    ".svn",
    ".hg",
    "__pycache__",
    "dist",
    ".next",
    ".cache",
    "Windows",
    "$Recycle.Bin",
    "System Volume Information",
];

#[derive(Default)]
pub struct ScanControl {
    pub running: AtomicBool,
    pub cancel: AtomicBool,
}

impl ScanControl {
    pub fn new() -> Self {
        Self::default()
    }
}

#[derive(Serialize, Clone)]
pub struct ScanHit {
    pub path: String,
    pub size: u64,
    pub created_ms: i64,
    pub modified_ms: i64,
    pub format_version: u16,
    pub serial: u64,
    pub m_cost_kib: u32,
    pub t_cost: u32,
    pub p_cost: u8,
    pub suspected_empty: bool,
    pub note: Option<String>,
}

#[derive(Serialize, Clone)]
pub struct ScanProgress {
    pub scanned: u64,
    pub hits: u64,
    pub current: String,
}

#[derive(Serialize, Clone)]
pub struct ScanDone {
    pub scanned: u64,
    pub elapsed_ms: u64,
    pub cancelled: bool,
    pub hits: Vec<ScanHit>,
}

fn system_ms(time: std::io::Result<std::time::SystemTime>) -> i64 {
    time.ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// 宽松解析文件头：即使是更高版本也把能读到的字段展示出来，便于用户判断
fn inspect(path: &Path, size: u64) -> Option<ScanHit> {
    let mut file = File::open(path).ok()?;
    let mut header = [0u8; HEADER_LEN];
    file.read_exact(&mut header).ok()?;
    if header[0..4] != MAGIC {
        return None;
    }

    let metadata = file.metadata().ok()?;
    let format_version = u16::from_be_bytes([header[4], header[5]]);
    let serial = u64::from_be_bytes(header[100..108].try_into().ok()?);
    let m_cost_kib = u32::from_be_bytes(header[8..12].try_into().ok()?);
    let t_cost = u32::from_be_bytes(header[12..16].try_into().ok()?);
    let p_cost = header[16];

    let note = if format_version > format::FORMAT_VERSION {
        Some(format!("格式版本 v{format_version} 高于本应用支持的 v{}", format::FORMAT_VERSION))
    } else if serial == 0 {
        Some("文件头 serial 为 0，可能已损坏".to_string())
    } else {
        None
    };

    Some(ScanHit {
        path: path.to_string_lossy().into_owned(),
        size,
        created_ms: system_ms(metadata.created()),
        modified_ms: system_ms(metadata.modified()),
        format_version,
        serial,
        m_cost_kib,
        t_cost,
        p_cost,
        suspected_empty: serial == 1 && size < SUSPECTED_EMPTY_BYTES,
        note,
    })
}

struct WalkCtx<'a> {
    cancel: &'a AtomicBool,
    seen: HashSet<PathBuf>,
    scanned: u64,
    hits: Vec<ScanHit>,
    last_emit: Instant,
    on_progress: &'a mut dyn FnMut(&ScanProgress),
}

fn walk(root: &Path, ctx: &mut WalkCtx<'_>) {
    let mut stack: Vec<(PathBuf, usize)> = vec![(root.to_path_buf(), 0)];
    while let Some((dir, depth)) = stack.pop() {
        if ctx.cancel.load(Ordering::Relaxed) {
            return;
        }
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            if ctx.cancel.load(Ordering::Relaxed) {
                return;
            }
            let path = entry.path();
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            if file_type.is_symlink() {
                continue;
            }
            if file_type.is_dir() {
                let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
                if depth + 1 > MAX_DEPTH || SKIP_DIRS.contains(&name.as_str()) {
                    continue;
                }
                stack.push((path, depth + 1));
                continue;
            }
            if !file_type.is_file() {
                continue;
            }
            let Ok(metadata) = entry.metadata() else {
                continue;
            };
            let size = metadata.len();
            // 只看「装得下一个完整文件头」的候选文件，仍然与扩展名无关
            if size < (HEADER_LEN + format::TAG_LEN) as u64 {
                continue;
            }
            ctx.scanned += 1;
            if ctx.scanned > MAX_FILES {
                return;
            }
            if ctx.seen.insert(path.clone()) {
                if let Some(hit) = inspect(&path, size) {
                    ctx.hits.push(hit);
                }
            }
            let now = Instant::now();
            if now.duration_since(ctx.last_emit) >= Duration::from_millis(200) {
                ctx.last_emit = now;
                let progress = ScanProgress {
                    scanned: ctx.scanned,
                    hits: ctx.hits.len() as u64,
                    current: path.to_string_lossy().into_owned(),
                };
                (ctx.on_progress)(&progress);
            }
        }
    }
}

/// 执行一次扫描（阻塞，调用方放在后台线程里）
pub fn run(
    roots: Vec<String>,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(&ScanProgress),
) -> ScanDone {
    let started = Instant::now();
    let mut ctx = WalkCtx {
        cancel,
        seen: HashSet::new(),
        scanned: 0,
        hits: Vec::new(),
        last_emit: Instant::now(),
        on_progress: &mut on_progress,
    };

    let mut visited: HashSet<PathBuf> = HashSet::new();
    for root in roots {
        let path = PathBuf::from(&root);
        if !path.is_dir() {
            continue;
        }
        let canonical = std::fs::canonicalize(&path).unwrap_or(path.clone());
        if !visited.insert(canonical) {
            continue;
        }
        walk(&path, &mut ctx);
        if cancel.load(Ordering::Relaxed) {
            break;
        }
    }

    ctx.hits.sort_by(|a, b| b.modified_ms.cmp(&a.modified_ms));
    ScanDone {
        scanned: ctx.scanned,
        elapsed_ms: started.elapsed().as_millis() as u64,
        cancelled: cancel.load(Ordering::Relaxed),
        hits: ctx.hits,
    }
}

/// 预设扫描根目录：%TEMP%、当前工作目录、桌面/下载/文档、H:\development
pub fn preset_roots() -> Vec<String> {
    let mut roots: Vec<String> = Vec::new();
    let mut push = |path: PathBuf| {
        let text = path.to_string_lossy().into_owned();
        if !text.is_empty() && !roots.contains(&text) {
            roots.push(text);
        }
    };

    if let Ok(temp) = std::env::var("TEMP") {
        push(PathBuf::from(temp));
    }
    if let Ok(cwd) = std::env::current_dir() {
        push(cwd);
    }
    if let Ok(profile) = std::env::var("USERPROFILE") {
        let home = PathBuf::from(&profile);
        push(home.join("Desktop"));
        push(home.join("Downloads"));
        push(home.join("Documents"));
    }
    push(PathBuf::from(r"H:\development"));

    roots.retain(|path| Path::new(path).is_dir());
    roots
}

/// 在资源管理器中选中该文件（只打开文件夹，不提供任何删除入口）
pub fn reveal_in_explorer(path: &str) -> Result<(), String> {
    let target = PathBuf::from(path);
    if !target.exists() {
        return Err("文件已不存在".to_string());
    }
    let arg = format!("/select,{}", target.to_string_lossy());
    std::process::Command::new("explorer")
        .arg(arg)
        .spawn()
        .map(|_| ())
        .map_err(|err| format!("无法打开资源管理器：{err}"))
}
