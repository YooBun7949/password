mod commands;
mod vault;

use std::time::{Duration, Instant, SystemTime};

use tauri::{Emitter, Manager, RunEvent, WindowEvent};

use vault::session::{self, Tick, TickPayload, VaultState, EVENT_TICK};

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

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let builder = tauri::Builder::default()
        // 单实例插件需最先注册：避免两个进程同时写同一个 .vault
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.unminimize();
                let _ = window.set_focus();
            }
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .manage(VaultState::new())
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
        ])
        .setup(|app| {
            session::load_last(app.handle());
            spawn_idle_watcher(app.handle().clone());
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { .. } = event {
                session::lock(&window.app_handle().clone(), "exit");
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
