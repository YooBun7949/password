//! 会话状态：密钥保存、闲置判定、锁定流程。

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Instant;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};
use zeroize::Zeroizing;

use crate::vault::clipboard::ClipboardMark;
use crate::vault::format::Header;
use crate::vault::kdf::KdfParams;
use crate::vault::model::VaultDoc;

pub const EVENT_LOCKED: &str = "vault:locked";
pub const EVENT_TICK: &str = "vault:tick";

/// 解锁时发现 header 参数与当前策略不一致，提前用新盐/新参数派生好的密钥，
/// 下一次保存时直接切换（升级写回需要主密码，而主密码只在解锁时存在）。
pub struct PendingUpgrade {
    pub key: Zeroizing<[u8; 32]>,
    pub salt: [u8; 32],
    pub params: KdfParams,
}

pub struct VaultSession {
    pub path: PathBuf,
    pub name: String,
    pub header: Header,
    /// 解锁后常驻内存的会话密钥（保存时重新加密整库用），不返回前端
    pub key: Zeroizing<[u8; 32]>,
    pub doc: VaultDoc,
    pub serial: u64,
    /// 0 表示永不自动锁定
    pub auto_lock_secs: u64,
    pub last_activity: Instant,
    pub pending: Option<PendingUpgrade>,
}

impl VaultSession {
    /// 距离自动锁定还剩多少秒；None 表示不会自动锁定
    pub fn remaining_secs(&self) -> Option<u64> {
        if self.auto_lock_secs == 0 {
            return None;
        }
        let idle = self.last_activity.elapsed().as_secs();
        Some(self.auto_lock_secs.saturating_sub(idle))
    }
}

/// 上次打开过的库（仅记录路径与名称，不含任何秘密），用于重启后直接进入解锁界面
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct LastVault {
    pub path: String,
    pub name: String,
}

pub struct VaultState {
    pub session: Mutex<Option<VaultSession>>,
    /// 每次锁定时递增，用于作废在途 IPC 响应
    pub epoch: AtomicU64,
    pub last: Mutex<Option<LastVault>>,
    /// 最近一次由我们写入剪贴板的内容摘要，用于 30 秒后定向清空
    pub clipboard: Mutex<Option<ClipboardMark>>,
}

impl VaultState {
    pub fn new() -> Self {
        Self {
            session: Mutex::new(None),
            epoch: AtomicU64::new(0),
            last: Mutex::new(None),
            clipboard: Mutex::new(None),
        }
    }
}

impl Default for VaultState {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Serialize, Clone)]
pub struct KdfStatus {
    pub m_cost_kib: u32,
    pub t_cost: u32,
    pub p_cost: u32,
}

#[derive(Serialize, Clone)]
pub struct StatusPayload {
    pub state: String,
    pub path: Option<String>,
    pub name: Option<String>,
    pub entry_count: Option<usize>,
    pub auto_lock_secs: Option<u64>,
    pub remaining_secs: Option<u64>,
    pub kdf: Option<KdfStatus>,
    pub serial: Option<u64>,
    pub params_upgrade_pending: bool,
    pub epoch: u64,
}

#[derive(Serialize, Clone)]
pub struct LockPayload {
    pub reason: String,
    pub path: Option<String>,
    pub name: Option<String>,
}

#[derive(Serialize, Clone)]
pub struct TickPayload {
    pub remaining_secs: Option<u64>,
}

pub fn status(state: &VaultState) -> StatusPayload {
    let epoch = state.epoch.load(Ordering::SeqCst);
    let guard = state.session.lock().expect("session mutex poisoned");
    match guard.as_ref() {
        Some(session) => StatusPayload {
            state: "unlocked".into(),
            path: Some(session.path.to_string_lossy().into_owned()),
            name: Some(session.name.clone()),
            entry_count: Some(session.doc.entries.len()),
            auto_lock_secs: Some(session.auto_lock_secs),
            remaining_secs: session.remaining_secs(),
            kdf: Some(KdfStatus {
                m_cost_kib: session.header.m_cost_kib,
                t_cost: session.header.t_cost,
                p_cost: session.header.p_cost as u32,
            }),
            serial: Some(session.serial),
            params_upgrade_pending: session.pending.is_some(),
            epoch,
        },
        None => {
            let last = state.last.lock().expect("last mutex poisoned").clone();
            StatusPayload {
                state: "locked".into(),
                path: last.as_ref().map(|l| l.path.clone()),
                name: last.as_ref().map(|l| l.name.clone()),
                entry_count: None,
                auto_lock_secs: None,
                remaining_secs: None,
                kdf: None,
                serial: None,
                params_upgrade_pending: false,
                epoch,
            }
        }
    }
}

pub fn touch(state: &VaultState) {
    let mut guard = state.session.lock().expect("session mutex poisoned");
    if let Some(session) = guard.as_mut() {
        session.last_activity = Instant::now();
    }
}

pub enum Tick {
    Locked,
    Expired,
    Remaining(u64),
    Never,
}

pub fn tick(state: &VaultState) -> Tick {
    let guard = state.session.lock().expect("session mutex poisoned");
    match guard.as_ref() {
        None => Tick::Locked,
        Some(session) => match session.remaining_secs() {
            None => Tick::Never,
            Some(0) => Tick::Expired,
            Some(secs) => Tick::Remaining(secs),
        },
    }
}

/// 锁定流程：① epoch 递增（作废在途 IPC）→ ② 广播事件 → ③ 清零并丢弃明文与密钥。
pub fn lock(app: &AppHandle, reason: &str) -> bool {
    let state = app.state::<VaultState>();
    state.epoch.fetch_add(1, Ordering::SeqCst);

    let taken = {
        let mut guard = state.session.lock().expect("session mutex poisoned");
        guard.take()
    };

    let Some(session) = taken else {
        return false;
    };

    if let Ok(mut last) = state.last.lock() {
        *last = Some(LastVault {
            path: session.path.to_string_lossy().into_owned(),
            name: session.name.clone(),
        });
    }

    let payload = LockPayload {
        reason: reason.to_string(),
        path: Some(session.path.to_string_lossy().into_owned()),
        name: Some(session.name.clone()),
    };
    let _ = app.emit(EVENT_LOCKED, payload);

    // 锁定时若剪贴板仍是上次复制的密码，清掉
    crate::vault::clipboard::clear_if_ours(app);

    // session 在此 drop：VaultDoc 走 ZeroizeOnDrop，key 走 Zeroizing
    drop(session);
    true
}

fn config_file(app: &AppHandle) -> Option<PathBuf> {
    app.path()
        .app_config_dir()
        .ok()
        .map(|dir| dir.join("last-vault.json"))
}

pub fn load_last(app: &AppHandle) {
    let Some(file) = config_file(app) else {
        return;
    };
    let Ok(raw) = std::fs::read_to_string(&file) else {
        return;
    };
    let Ok(last) = serde_json::from_str::<LastVault>(&raw) else {
        return;
    };
    if last.path.is_empty() {
        return;
    }
    let state = app.state::<VaultState>();
    if let Ok(mut guard) = state.last.lock() {
        *guard = Some(last);
    }
}

pub fn remember_last(app: &AppHandle, path: &str, name: &str) {
    let record = LastVault {
        path: path.to_string(),
        name: name.to_string(),
    };
    let state = app.state::<VaultState>();
    if let Ok(mut guard) = state.last.lock() {
        *guard = Some(record.clone());
    }
    let Some(file) = config_file(app) else {
        return;
    };
    if let Some(parent) = file.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string_pretty(&record) {
        let _ = std::fs::write(&file, json);
    }
}
