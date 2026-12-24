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
/// 跳过的目录最多在结果里列出多少个（其余只计入总数并写日志）
const SKIP_REPORT_LIMIT: usize = 60;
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

/// 跳过原因：回收站/系统目录要和构建缓存分开说明，便于用户判断
fn skip_reason(name: &str) -> &'static str {
    match name {
        "$recycle.bin" => "回收站，默认跳过",
        "system volume information" => "系统卷信息，默认跳过",
        "windows" => "系统目录，默认跳过",
        _ => "构建/缓存目录，默认跳过",
    }
}

/// 目录名（已转小写）命中跳过列表时返回原因；大小写不敏感，
/// 因为 `$Recycle.Bin`、`System Volume Information` 在磁盘上都是大小写混排的。
fn skip_token(dir_name_lower: &str) -> Option<&'static str> {
    SKIP_DIRS
        .iter()
        .find(|dir| dir.eq_ignore_ascii_case(dir_name_lower))
        .map(|dir| skip_reason(&dir.to_ascii_lowercase()))
}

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
    /// 完整绝对路径，不做任何截断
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
    /// 位于临时目录（%TEMP% 等），随时可能被系统清理
    pub transient: bool,
    /// 扫描结束时回查文件是否还在，已失效的标注「文件已不存在」
    pub exists: bool,
}

#[derive(Serialize, Clone)]
pub struct ScanSkip {
    pub path: String,
    pub reason: String,
}

#[derive(Serialize, Clone)]
pub struct ScanRootReport {
    pub path: String,
    /// 已扫描 / 目录不存在 / 无法读取
    pub state: String,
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
    /// 每个扫描根目录的实际处理结果
    pub roots: Vec<ScanRootReport>,
    /// 被跳过的目录（最多 SKIP_REPORT_LIMIT 条）与总数
    pub skipped: Vec<ScanSkip>,
    pub skipped_total: u64,
}

/// 临时目录里的库随时会被清理，需要在结果里醒目标注
fn is_transient(path: &Path) -> bool {
    let text = path.to_string_lossy().to_ascii_lowercase();
    if text.contains(r"\appdata\local\temp\") || text.contains(r"\windows\temp\") {
        return true;
    }
    if text.contains("$recycle.bin") {
        return true;
    }
    std::env::var("TEMP")
        .ok()
        .map(|temp| text.starts_with(&temp.to_ascii_lowercase()))
        .unwrap_or(false)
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
        transient: is_transient(path),
        exists: true,
    })
}

struct WalkCtx<'a> {
    cancel: &'a AtomicBool,
    seen: HashSet<PathBuf>,
    scanned: u64,
    hits: Vec<ScanHit>,
    skipped: Vec<ScanSkip>,
    skipped_total: u64,
    last_emit: Instant,
    on_progress: &'a mut dyn FnMut(&ScanProgress),
}

impl WalkCtx<'_> {
    /// 跳过的目录如实记进结果（最多 SKIP_REPORT_LIMIT 条）并写日志
    fn note_skip(&mut self, path: &Path, reason: &str) {
        self.skipped_total += 1;
        eprintln!("[scan] 跳过 {}：{reason}", path.display());
        if self.skipped.len() < SKIP_REPORT_LIMIT {
            self.skipped.push(ScanSkip {
                path: path.to_string_lossy().into_owned(),
                reason: reason.to_string(),
            });
        }
    }
}

fn walk(root: &Path, ctx: &mut WalkCtx<'_>) {
    let mut stack: Vec<(PathBuf, usize)> = vec![(root.to_path_buf(), 0)];
    while let Some((dir, depth)) = stack.pop() {
        if ctx.cancel.load(Ordering::Relaxed) {
            return;
        }
        let entries = match std::fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(err) => {
                ctx.note_skip(&dir, &format!("无法读取（{err}）"));
                continue;
            }
        };
        for entry in entries.flatten() {
            if ctx.cancel.load(Ordering::Relaxed) {
                return;
            }
            let path = entry.path();
            let Ok(file_type) = entry.file_type() else {
                ctx.note_skip(&path, "无法读取文件属性");
                continue;
            };
            if file_type.is_symlink() {
                continue;
            }
            if file_type.is_dir() {
                let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
                if depth + 1 > MAX_DEPTH {
                    ctx.note_skip(&path, "超过最大扫描深度");
                    continue;
                }
                // $Recycle.Bin / System Volume Information 在磁盘上是大小写混排的，
                // 目录名已经转小写，这里必须忽略大小写比较，否则回收站会被当成普通目录扫描。
                if let Some(reason) = skip_token(&name) {
                    ctx.note_skip(&path, reason);
                    continue;
                }
                stack.push((path, depth + 1));
                continue;
            }
            if !file_type.is_file() {
                continue;
            }
            let Ok(metadata) = entry.metadata() else {
                ctx.note_skip(&path, "无法读取文件属性");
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
        skipped: Vec::new(),
        skipped_total: 0,
        last_emit: Instant::now(),
        on_progress: &mut on_progress,
    };

    let mut visited: HashSet<PathBuf> = HashSet::new();
    let mut reports: Vec<ScanRootReport> = Vec::new();
    for root in roots {
        let path = PathBuf::from(&root);
        // 相对路径（用户手输）先补成绝对路径，保证结果里是可复制的完整路径
        let path = if path.is_absolute() {
            path
        } else {
            std::env::current_dir()
                .map(|cwd| cwd.join(&path))
                .unwrap_or(path)
        };
        if !path.is_dir() {
            reports.push(ScanRootReport {
                path: path.to_string_lossy().into_owned(),
                state: "目录不存在".to_string(),
            });
            eprintln!("[scan] 目录不存在：{}", path.display());
            continue;
        }
        let canonical = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
        if !visited.insert(canonical) {
            continue;
        }
        if std::fs::read_dir(&path).is_err() {
            reports.push(ScanRootReport {
                path: path.to_string_lossy().into_owned(),
                state: "无法读取（权限不足）".to_string(),
            });
            eprintln!("[scan] 无法读取目录（权限不足）：{}", path.display());
            continue;
        }
        reports.push(ScanRootReport {
            path: path.to_string_lossy().into_owned(),
            state: "已扫描".to_string(),
        });
        walk(&path, &mut ctx);
        if cancel.load(Ordering::Relaxed) {
            break;
        }
    }

    // 回查每个命中文件是否还在：扫描期间/临时目录里被清理的要如实标注
    for hit in &mut ctx.hits {
        hit.exists = Path::new(&hit.path).is_file();
    }

    ctx.hits.sort_by(|a, b| b.modified_ms.cmp(&a.modified_ms));
    eprintln!(
        "[scan] 完成：检查 {} 个文件，命中 {} 个，跳过目录 {} 个，耗时 {} ms",
        ctx.scanned,
        ctx.hits.len(),
        ctx.skipped_total,
        started.elapsed().as_millis()
    );
    ScanDone {
        scanned: ctx.scanned,
        elapsed_ms: started.elapsed().as_millis() as u64,
        cancelled: cancel.load(Ordering::Relaxed),
        hits: ctx.hits,
        roots: reports,
        skipped: ctx.skipped,
        skipped_total: ctx.skipped_total,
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

/// explorer 的选中参数：必须是 `/select,"<完整路径>"`（带引号的原始形式）
fn select_arg(path: &Path) -> String {
    format!("/select,\"{}\"", path.display())
}

/// 在资源管理器中选中该文件（只打开文件夹，不提供任何删除入口）
pub fn reveal_in_explorer(path: &str) -> Result<(), String> {
    let target = PathBuf::from(path.trim().trim_matches('"'));
    if !target.is_file() {
        return Err("文件已不存在".to_string());
    }
    // 用 arg() 传会因为路径含空格被再包一层引号，explorer 只会打开默认目录，
    // 所以这里按原始命令行拼 `/select,"<路径>"`。
    let mut command = std::process::Command::new("explorer");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.raw_arg(select_arg(&target));
    }
    #[cfg(not(windows))]
    {
        command.arg(select_arg(&target));
    }
    command
        .spawn()
        .map(|_| ())
        .map_err(|err| format!("无法打开资源管理器：{err}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn select_arg_quotes_full_path() {
        let arg = select_arg(Path::new(r"H:\账号 备份\密码 库.vault"));
        assert_eq!(arg, r#"/select,"H:\账号 备份\密码 库.vault""#);
        assert!(arg.starts_with("/select,\""));
        assert!(arg.ends_with('"'));
    }

    #[test]
    fn skip_reason_distinguishes_recycle_bin() {
        assert!(skip_reason("$recycle.bin").contains("回收站"));
        assert!(skip_reason("node_modules").contains("缓存"));
    }

    #[test]
    fn recycle_bin_is_skipped_case_insensitively() {
        assert!(skip_token("$recycle.bin").unwrap().contains("回收站"));
        assert!(skip_token("system volume information")
            .unwrap()
            .contains("系统卷"));
        assert!(skip_token("node_modules").unwrap().contains("缓存"));
        assert!(skip_token("我的文档").is_none());
    }
}
