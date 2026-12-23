mod commands;
mod tray;
mod vault;

use std::time::{Duration, Instant, SystemTime};

use tauri::{Emitter, Manager, RunEvent, WindowEvent};

use vault::session::{self, Tick, TickPayload, VaultState, EVENT_TICK};
use vault::{appconfig, cleanup, scan};

/// 每 1s 检查一次：休眠唤醒检测 + 闲置超时判定（判定权在 Rust 侧）
fn spawn_idle_watcher(app: tauri::AppHandle) {
    std::thread::spawn(move || {
        let mut last_instant = Instant::now();
        let mut last_wall = SystemTime::now();
        loop {
            std::thread::sleep(Duration::from_secs(1));

            let now_instant = Instant::now();
            let now_wall = SystemTime::now();
            let monotonic = now_instant.saturating_duration_since(last_instant);
            let wall = now_wall.duration_since(last_wall).unwrap_or_default();
            last_instant = now_instant;
            last_wall = now_wall;

            // 系统休眠/挂起后唤醒：墙上时钟的推进明显大于单调时钟
            if wall > monotonic + Duration::from_secs(3) {
                session::lock(&app, "sleep");
                continue;
            }

            let state = app.state::<VaultState>();
            match session::tick(&state) {
                Tick::Locked => {}
                Tick::Never => {
                    let _ = app.emit(
                        EVENT_TICK,
                        TickPayload {
                            remaining_secs: None,
                        },
                    );
                }
                Tick::Remaining(secs) => {
                    let _ = app.emit(
                        EVENT_TICK,
                        TickPayload {
                            remaining_secs: Some(secs),
                        },
                    );
                }
                Tick::Expired => {
                    session::lock(&app, "idle");
                }
            }
            drop(state);

            // 剪贴板 30 秒自动清空（仅清空我们自己写入的内容）
            vault::clipboard::tick(&app);
        }
    });
}

/// 安装时勾选了「开机自启」的话，NSIS 会写一个标记文件；首次启动读取后写入自启项并删除标记。
fn apply_install_autostart(app: &tauri::AppHandle) {
    use tauri_plugin_autostart::ManagerExt;
    let Ok(dir) = app.path().app_config_dir() else {
        return;
    };
    let marker = dir.join("autostart-on-first-run");
    if !marker.is_file() {
        return;
    }
    match app.autolaunch().enable() {
        Ok(()) => eprintln!("[autostart] 已按安装选项开启开机自启"),
        Err(err) => eprintln!("[autostart] 按安装选项开启失败：{err}"),
    }
    let _ = std::fs::remove_file(&marker);
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let builder = tauri::Builder::default()
        // 单实例插件需最先注册：避免两个进程同时写同一个 .vault
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            tray::show_main(app);
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            None,
        ))
        .manage(VaultState::new())
        .manage(appconfig::SettingsState::default())
        .manage(scan::ScanControl::new())
        .invoke_handler(tauri::generate_handler![
            commands::create_vault,
            commands::unlock_vault,
            commands::lock_vault,
            commands::vault_status,
            commands::touch_activity,
            commands::search_entries,
            commands::all_tags,
            commands::get_entry,
            commands::reveal_entry_password,
            commands::save_entry,
            commands::delete_entry,
            commands::set_favorite,
            commands::copy_secret,
            commands::copy_entry_password,
            commands::export_backup,
            commands::import_backup,
            commands::change_master_password,
            commands::totp_code,
            commands::entry_password_history,
            commands::duplicate_passwords,
            commands::list_attachments,
            commands::add_attachment,
            commands::export_attachment,
            commands::delete_attachment,
            commands::recent_vaults,
            commands::forget_vault,
            commands::close_vault,
            commands::app_settings,
            commands::set_minimize_to_tray,
            commands::set_lock_on_hide,
            commands::autostart_enabled,
            commands::set_autostart,
            commands::scan_preset_roots,
            commands::start_vault_scan,
            commands::cancel_vault_scan,
            commands::reveal_in_explorer,
        ])
        .setup(|app| {
            let handle = app.handle().clone();
            // 顺序很重要：先读设置与最近库，再做残留清理（清理要知道上次库目录）
            appconfig::load(&handle);
            session::load_recent(&handle);
            let report = cleanup::sweep(&handle);
            if !report.removed.is_empty() || !report.failed.is_empty() {
                eprintln!(
                    "[cleanup] 启动清理：删除 {} 个残留，失败 {} 个",
                    report.removed.len(),
                    report.failed.len()
                );
            }
            tray::init(&handle)?;
            apply_install_autostart(&handle);
            spawn_idle_watcher(handle);
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                let app = window.app_handle().clone();
                if appconfig::minimize_to_tray(&app) {
                    // 托盘常驻：隐藏窗口；默认同时锁定（可在设置里关闭「隐藏即锁」）
                    api.prevent_close();
                    let _ = window.hide();
                    if appconfig::lock_on_hide(&app) {
                        session::lock(&app, "tray_hide");
                        eprintln!("[tray] 窗口已隐藏到托盘，并已锁定");
                    } else {
                        eprintln!("[tray] 窗口已隐藏到托盘（未锁定，自动锁定仍然生效）");
                    }
                } else {
                    session::lock(&app, "exit");
                }
            }
        });

    let app = builder
        .build(tauri::generate_context!())
        .expect("error while building tauri application");

    app.run(|app_handle, event| {
        if let RunEvent::Exit = event {
            session::lock(app_handle, "exit");
        }
    });
}
