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
/// 单个库在配置里的记录（仅路径与库名，不含任何秘密）
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct VaultRef {
    pub path: String,
    pub name: String,
}

/// `last-vault.json` 的内容：最近库列表 + 上次使用的库
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct RecentState {
    #[serde(default)]
    pub last: Option<VaultRef>,
    #[serde(default)]
    pub vaults: Vec<VaultRef>,
}

pub struct VaultState {
    pub session: Mutex<Option<VaultSession>>,
    /// 每次锁定时递增，用于作废在途 IPC 响应
    pub epoch: AtomicU64,
    pub recent: Mutex<RecentState>,
    /// 最近一次由我们写入剪贴板的内容摘要，用于 30 秒后定向清空
    pub clipboard: Mutex<Option<ClipboardMark>>,
}

impl VaultState {
    pub fn new() -> Self {
        Self {
            session: Mutex::new(None),
            epoch: AtomicU64::new(0),
            recent: Mutex::new(RecentState::default()),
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
    pub format_version: Option<u16>,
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
            format_version: Some(session.header.format_version),
            params_upgrade_pending: session.pending.is_some() || session.header.needs_format_upgrade(),
            epoch,
        },
        None => {
            let recent = state.recent.lock().expect("recent mutex poisoned");
            let last = recent.last.clone();
            drop(recent);
            StatusPayload {
                state: "locked".into(),
                path: last.as_ref().map(|l| l.path.clone()),
                name: last.as_ref().map(|l| l.name.clone()),
                entry_count: None,
                auto_lock_secs: None,
                remaining_secs: None,
                kdf: None,
                serial: None,
                format_version: None,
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

    if let Ok(mut recent) = state.recent.lock() {
        let record = VaultRef {
            path: session.path.to_string_lossy().into_owned(),
            name: session.name.clone(),
        };
        recent.last = Some(record.clone());
        remember_in_list(&mut recent.vaults, record);
        let snapshot = recent.clone();
        drop(recent);
        save_recent_file(app, &snapshot);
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

/// 最近库列表最多保留的条数
const RECENT_LIMIT: usize = 8;

fn remember_in_list(list: &mut Vec<VaultRef>, record: VaultRef) {
    list.retain(|item| !item.path.eq_ignore_ascii_case(&record.path));
    list.insert(0, record);
    list.truncate(RECENT_LIMIT);
}

fn save_recent_file(app: &AppHandle, snapshot: &RecentState) {
    let Some(file) = config_file(app) else {
        return;
    };
    if let Some(parent) = file.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string_pretty(snapshot) {
        // 配置文件不含秘密，但仍然走 tmp + rename，避免半截 JSON
        let tmp = file.with_extension("json.tmp");
        if std::fs::write(&tmp, json).is_ok() {
            let _ = std::fs::rename(&tmp, &file);
        }
    }
}

/// 读取最近库列表；兼容第一版单库格式 `{"path":..., "name":...}`
pub fn load_recent(app: &AppHandle) {
    let Some(file) = config_file(app) else {
        return;
    };
    let Ok(raw) = std::fs::read_to_string(&file) else {
        return;
    };

    let parsed = match serde_json::from_str::<serde_json::Value>(&raw) {
        Ok(value) => value,
        Err(_) => return,
    };

    let mut state = RecentState::default();
    if parsed.get("vaults").is_some() {
        if let Ok(list) = serde_json::from_value::<RecentState>(parsed.clone()) {
            state = list;
        }
    } else if let Ok(legacy) = serde_json::from_value::<LastVault>(parsed) {
        if !legacy.path.is_empty() {
            let record = VaultRef {
                path: legacy.path,
                name: legacy.name,
            };
            remember_in_list(&mut state.vaults, record.clone());
            state.last = Some(record);
        }
    }

    state.vaults.retain(|item| !item.path.is_empty());
    state.vaults.truncate(RECENT_LIMIT);
    let vault_state = app.state::<VaultState>();
    if let Ok(mut guard) = vault_state.recent.lock() {
        *guard = state;
    }
}

/// 解锁/新建成功后把库记到最近列表首位
pub fn remember_last(app: &AppHandle, path: &str, name: &str) {
    if path.is_empty() {
        return;
    }
    let record = VaultRef {
        path: path.to_string(),
        name: name.to_string(),
    };
    let state = app.state::<VaultState>();
    let snapshot = {
        let Ok(mut guard) = state.recent.lock() else {
            return;
        };
        guard.last = Some(record.clone());
        remember_in_list(&mut guard.vaults, record);
        guard.clone()
    };
    save_recent_file(app, &snapshot);
}

/// 从最近列表移除某个库（只动配置，不动库文件）
pub fn forget(app: &AppHandle, path: &str) {
    let state = app.state::<VaultState>();
    let snapshot = {
        let Ok(mut guard) = state.recent.lock() else {
            return;
        };
        guard.vaults.retain(|item| !item.path.eq_ignore_ascii_case(path));
        if guard
            .last
            .as_ref()
            .is_some_and(|last| last.path.eq_ignore_ascii_case(path))
        {
            guard.last = None;
        }
        guard.clone()
    };
    save_recent_file(app, &snapshot);
}

/// 关闭当前库：清掉「上次使用」，保留最近列表
pub fn clear_last(app: &AppHandle) {
    let state = app.state::<VaultState>();
    let snapshot = {
        let Ok(mut guard) = state.recent.lock() else {
            return;
        };
        guard.last = None;
        guard.clone()
    };
    save_recent_file(app, &snapshot);
}

pub fn recent_snapshot(app: &AppHandle) -> (Option<VaultRef>, Vec<VaultRef>) {
    let state = app.state::<VaultState>();
    let guard = state.recent.lock().expect("recent mutex poisoned");
    (guard.last.clone(), guard.vaults.clone())
}
