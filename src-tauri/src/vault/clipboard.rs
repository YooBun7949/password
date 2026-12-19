//! 剪贴板：只写不读回（除比对），30 秒后仅清空我们写入的内容。

use std::time::Instant;

use sha2::{Digest, Sha256};
use tauri::AppHandle;
use tauri_plugin_clipboard_manager::ClipboardExt;

use crate::vault::session::VaultState;
use tauri::Manager;

pub struct ClipboardMark {
    pub digest: [u8; 32],
    pub at: Instant,
}

pub fn digest(text: &str) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(text.as_bytes());
    hasher.finalize().into()
}

/// 当前剪贴板内容是否仍等于我们上次写入的内容
fn still_ours(app: &AppHandle, expected: &[u8; 32]) -> bool {
    match app.clipboard().read_text() {
        Ok(text) => digest(&text) == *expected,
        Err(_) => false,
    }
}

/// 清空剪贴板（仅在内容仍是我们写入的时候）
pub fn clear_if_ours(app: &AppHandle) -> bool {
    let state = app.state::<VaultState>();
    let mark = {
        let mut guard = state.clipboard.lock().expect("clipboard mutex poisoned");
        guard.take()
    };
    let Some(mark) = mark else {
        return false;
    };
    if !still_ours(app, &mark.digest) {
        return false;
    }
    let _ = app.clipboard().clear();
    true
}

/// 写入剪贴板并登记 30 秒（或库设置）后自动清空
pub fn copy_secret(app: &AppHandle, text: &str, clear_secs: u64) -> Result<(), String> {
    app.clipboard()
        .write_text(text.to_string())
        .map_err(|err| format!("写入剪贴板失败：{err}"))?;

    let state = app.state::<VaultState>();
    let mark = ClipboardMark {
        digest: digest(text),
        at: Instant::now(),
    };
    let mut guard = state.clipboard.lock().expect("clipboard mutex poisoned");
    *guard = Some(mark);

    if clear_secs == 0 {
        // 0 表示不自动清空
        *guard = None;
    }
    Ok(())
}

/// 由闲置看门狗每秒调用一次
pub fn tick(app: &AppHandle) {
    let state = app.state::<VaultState>();
    let clear_secs = {
        let guard = state.session.lock().expect("session mutex poisoned");
        guard
            .as_ref()
            .map(|s| s.doc.settings.clipboard_clear_secs)
            .unwrap_or(30)
    };
    if clear_secs == 0 {
        return;
    }

    let due = {
        let guard = state.clipboard.lock().expect("clipboard mutex poisoned");
        match guard.as_ref() {
            Some(mark) => mark.at.elapsed().as_secs() >= clear_secs,
            None => false,
        }
    };
    if due {
        clear_if_ours(app);
    }
}
