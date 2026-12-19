//! 启动清理：删除上次异常中断留下的 `.vault.tmp` / `.vault.bak.tmp` 残留。
//!
//! 只处理这两个后缀，且只在自己写过文件的位置（应用数据目录 + 最近库所在目录）。
//! 正常的 `.vault`、`.vault.bak` 一律不动；每次清理结果追加写入日志文件。

use std::path::{Path, PathBuf};

use serde::Serialize;
use tauri::{AppHandle, Manager};

#[derive(Serialize, Clone, Default)]
pub struct CleanupReport {
    pub removed: Vec<String>,
    pub failed: Vec<String>,
    pub scanned_dirs: Vec<String>,
}

fn is_temp_artifact(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".vault.tmp") || lower.ends_with(".vault.bak.tmp")
}

fn log_file(app: &AppHandle) -> Option<PathBuf> {
    app.path()
        .app_log_dir()
        .ok()
        .map(|dir| dir.join("startup-cleanup.log"))
}

fn append_log(app: &AppHandle, lines: &[String]) {
    if lines.is_empty() {
        return;
    }
    let Some(file) = log_file(app) else {
        return;
    };
    if let Some(parent) = file.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let mut text = String::new();
    for line in lines {
        text.push_str(line);
        text.push('\n');
    }
    use std::io::Write;
    if let Ok(mut handle) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&file)
    {
        let _ = handle.write_all(text.as_bytes());
    }
}

/// 清理一个目录下的残留（不递归：原子写入的临时文件总是与库文件同目录）
fn sweep_dir(dir: &Path, report: &mut CleanupReport, lines: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    report.scanned_dirs.push(dir.to_string_lossy().into_owned());
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !is_temp_artifact(&name) {
            continue;
        }
        let path = entry.path();
        match std::fs::remove_file(&path) {
            Ok(()) => {
                let line = format!(
                    "[{}] removed {}",
                    crate::vault::format::now_ms(),
                    path.to_string_lossy()
                );
                eprintln!("[cleanup] {line}");
                lines.push(line);
                report.removed.push(path.to_string_lossy().into_owned());
            }
            Err(err) => {
                let line = format!(
                    "[{}] failed {} : {err}",
                    crate::vault::format::now_ms(),
                    path.to_string_lossy()
                );
                eprintln!("[cleanup] {line}");
                lines.push(line);
                report.failed.push(path.to_string_lossy().into_owned());
            }
        }
    }
}

/// 扫描自身数据目录与最近库目录，清理临时残留并写日志
pub fn sweep(app: &AppHandle) -> CleanupReport {
    let mut report = CleanupReport::default();
    let mut dirs: Vec<PathBuf> = Vec::new();

    // ① 应用自身数据目录
    for dir in [
        app.path().app_config_dir().ok(),
        app.path().app_data_dir().ok(),
        app.path().app_local_data_dir().ok(),
        app.path().app_log_dir().ok(),
    ]
    .into_iter()
    .flatten()
    {
        if !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }

    // ② 最近库所在目录（上次会话可能就中断在那里）
    let (_, recent) = crate::vault::session::recent_snapshot(app);
    for item in recent {
        if let Some(parent) = Path::new(&item.path).parent() {
            let parent = parent.to_path_buf();
            if !dirs.contains(&parent) {
                dirs.push(parent);
            }
        }
    }

    let mut lines = vec![format!(
        "[{}] startup cleanup begin, dirs={}",
        crate::vault::format::now_ms(),
        dirs.len()
    )];
    for dir in &dirs {
        sweep_dir(dir, &mut report, &mut lines);
    }
    lines.push(format!(
        "[{}] startup cleanup done, removed={} failed={}",
        crate::vault::format::now_ms(),
        report.removed.len(),
        report.failed.len()
    ));
    append_log(app, &lines);
    report
}
