//! 托盘图标与菜单：显示主窗口 / 立即锁定 / 退出。
//!
//! 关窗默认最小化到托盘（可在设置里关闭）。退出前一定先锁定会话，
//! 由 `session::lock` 丢弃 `VaultDoc`（ZeroizeOnDrop）与会话密钥（Zeroizing）。

use tauri::menu::{Menu, MenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Manager};

use crate::vault::session;

pub const TRAY_ID: &str = "main-tray";

pub fn init(app: &AppHandle) -> tauri::Result<()> {
    let show = MenuItem::with_id(app, "tray-show", "显示主窗口", true, None::<&str>)?;
    let lock = MenuItem::with_id(app, "tray-lock", "立即锁定", true, None::<&str>)?;
    let quit_item = MenuItem::with_id(app, "tray-quit", "退出", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&show, &lock, &quit_item])?;

    let mut builder = TrayIconBuilder::with_id(TRAY_ID)
        .tooltip("密码库")
        .menu(&menu)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "tray-show" => show_main(app),
            "tray-lock" => {
                let locked = session::lock(app, "manual");
                eprintln!("[tray] 立即锁定：{}", if locked { "已锁定" } else { "当前没有解锁的库" });
                show_main(app);
            }
            "tray-quit" => quit(app),
            _ => {}
        });

    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    builder.build(app)?;
    Ok(())
}

/// 把主窗口显示出来（从托盘、单实例二次启动都走这里）
pub fn show_main(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

/// 退出：先锁定并清零会话密钥，再结束进程
pub fn quit(app: &AppHandle) {
    session::lock(app, "exit");
    eprintln!("[tray] 已锁定并清零密钥，准备退出");
    app.exit(0);
}
