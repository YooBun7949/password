//! 应用级设置（与具体库无关）：关闭窗口时是否最小化到托盘、隐藏是否立即锁定。

use std::path::PathBuf;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};

fn default_true() -> bool {
    true
}

#[derive(Clone, Serialize, Deserialize)]
pub struct AppSettings {
    /// 关闭窗口时最小化到托盘（而不是退出应用）
    #[serde(default = "default_true")]
    pub minimize_to_tray: bool,
    /// 隐藏到托盘时立即锁定（关掉后沿用自动锁定）
    #[serde(default = "default_true")]
    pub lock_on_hide: bool,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            minimize_to_tray: true,
            lock_on_hide: true,
        }
    }
}

#[derive(Default)]
pub struct SettingsState(pub Mutex<AppSettings>);

fn config_file(app: &AppHandle) -> Option<PathBuf> {
    app.path()
        .app_config_dir()
        .ok()
        .map(|dir| dir.join("app-settings.json"))
}

pub fn load(app: &AppHandle) {
    let Some(file) = config_file(app) else {
        return;
    };
    let Ok(raw) = std::fs::read_to_string(&file) else {
        return;
    };
    let Ok(settings) = serde_json::from_str::<AppSettings>(&raw) else {
        return;
    };
    let state = app.state::<SettingsState>();
    if let Ok(mut guard) = state.0.lock() {
        *guard = settings;
    }
}

fn persist(app: &AppHandle, settings: &AppSettings) {
    let Some(file) = config_file(app) else {
        return;
    };
    if let Some(parent) = file.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string_pretty(settings) {
        let tmp = file.with_extension("json.tmp");
        if std::fs::write(&tmp, json).is_ok() {
            let _ = std::fs::rename(&tmp, &file);
        }
    }
}

pub fn snapshot(app: &AppHandle) -> AppSettings {
    let state = app.state::<SettingsState>();
    state
        .0
        .lock()
        .map(|guard| guard.clone())
        .unwrap_or_default()
}

pub fn minimize_to_tray(app: &AppHandle) -> bool {
    snapshot(app).minimize_to_tray
}

pub fn set_minimize_to_tray(app: &AppHandle, value: bool) -> AppSettings {
    let state = app.state::<SettingsState>();
    let next = {
        let Ok(mut guard) = state.0.lock() else {
            return AppSettings::default();
        };
        guard.minimize_to_tray = value;
        guard.clone()
    };
    persist(app, &next);
    next
}

pub fn lock_on_hide(app: &AppHandle) -> bool {
    snapshot(app).lock_on_hide
}

pub fn set_lock_on_hide(app: &AppHandle, value: bool) -> AppSettings {
    let state = app.state::<SettingsState>();
    let next = {
        let Ok(mut guard) = state.0.lock() else {
            return AppSettings::default();
        };
        guard.lock_on_hide = value;
        guard.clone()
    };
    persist(app, &next);
    next
}
