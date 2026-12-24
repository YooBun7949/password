//! 开机自启：直接读写 `HKCU\...\CurrentVersion\Run`，目标只能是「已安装的主程序」绝对路径。
//!
//! 不用 tauri-plugin-autostart 的原因（也是上一版的实际缺陷）：
//! 1. 插件在 setup 时把 `current_exe()` 直接当成自启目标。只要这次运行的是安装包解出来的
//!    临时副本或构建产物目录里的 exe，注册表里就永久留下了那个路径；
//! 2. 插件的 `is_enabled()` 只判断「值存在」，不校验目标是不是本机安装目录里的主程序，
//!    于是设置开关显示「已开启」，开机却拉起别的东西。
//!
//! 这里改为：安装程序记录的安装目录 → 当前进程 exe（拒绝安装/卸载程序）→ 默认安装目录；
//! 写完后回读校验；应用启动时校正历史遗留的错误值，绝不把 setup/installer 写进自启项。

use std::path::{Path, PathBuf};

use tauri::{AppHandle, Manager};

/// 自启项的值名（沿用产品名，与卸载清理保持一致）
pub const VALUE_NAME: &str = "密码库";
/// 历史版本（crate 名）写过的值名，启用/停用时一并迁移清理
const LEGACY_VALUE_NAMES: &[&str] = &["password-vault"];
/// 安装程序 POSTINSTALL 写入的安装目录标记
const INSTALL_DIR_MARKER: &str = "install-dir";
/// 安装程序勾选「开机自启」后写入的标记，首次启动读取
const FIRST_RUN_MARKER: &str = "autostart-on-first-run";

fn config_dir(app: &AppHandle) -> Option<PathBuf> {
    app.path().app_config_dir().ok()
}

/// 文件名里带这些片段的一律视为安装/卸载程序，绝不写进自启项
fn looks_like_installer(path: &Path) -> bool {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    ["setup", "install", "uninstall", "卸载", "安装"]
        .iter()
        .any(|token| name.contains(token))
}

fn is_exe(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| ext.eq_ignore_ascii_case("exe"))
        .unwrap_or(false)
}

/// 在安装目录里找主程序：排除安装/卸载程序，优先命中产品名
fn find_app_exe(dir: &Path) -> Option<PathBuf> {
    let entries = std::fs::read_dir(dir).ok()?;
    let mut fallback = None;
    for entry in entries.flatten() {
        let path = entry.path();
        if !is_exe(&path) || !path.is_file() || looks_like_installer(&path) {
            continue;
        }
        let stem = path
            .file_stem()
            .map(|stem| stem.to_string_lossy().to_string())
            .unwrap_or_default();
        if stem.eq_ignore_ascii_case(VALUE_NAME) || stem.eq_ignore_ascii_case("password-vault") {
            return Some(path);
        }
        fallback.get_or_insert(path);
    }
    fallback
}

/// 自启应当指向的主程序：安装目录标记 → 当前进程 → 当前用户默认安装目录
pub fn resolve_exe(app: &AppHandle) -> Result<PathBuf, String> {
    if let Some(marker) = config_dir(app).map(|dir| dir.join(INSTALL_DIR_MARKER)) {
        if let Ok(raw) = std::fs::read_to_string(&marker) {
            let recorded = raw.trim().trim_matches('"');
            if !recorded.is_empty() {
                let recorded = PathBuf::from(recorded);
                if is_exe(&recorded) && recorded.is_file() && !looks_like_installer(&recorded) {
                    return Ok(recorded);
                }
                let dir = if recorded.is_dir() {
                    recorded
                } else {
                    recorded.parent().map(Path::to_path_buf).unwrap_or_default()
                };
                if let Some(exe) = find_app_exe(&dir) {
                    return Ok(exe);
                }
            }
        }
    }

    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        if let Some(exe) = find_app_exe(&PathBuf::from(local).join(VALUE_NAME)) {
            return Ok(exe);
        }
    }

    match std::env::current_exe() {
        Ok(current) if current.is_file() && !looks_like_installer(&current) => Ok(current),
        Ok(current) => Err(format!(
            "当前进程是安装/卸载程序（{}），无法确定已安装的主程序路径",
            current.display()
        )),
        Err(err) => Err(format!("无法获取当前程序路径：{err}")),
    }
}

/// 从注册表命令里取出可执行文件路径（兼容带引号与不带引号两种写法）
fn parse_command(command: &str) -> Option<PathBuf> {
    let text = command.trim();
    if text.is_empty() {
        return None;
    }
    if let Some(rest) = text.strip_prefix('"') {
        let end = rest.find('"')?;
        return Some(PathBuf::from(&rest[..end]));
    }
    if is_exe(Path::new(text)) {
        return Some(PathBuf::from(text));
    }
    text.split_whitespace().next().map(PathBuf::from)
}

fn same_path(left: &Path, right: &Path) -> bool {
    let normalize = |path: &Path| {
        path.canonicalize()
            .unwrap_or_else(|_| path.to_path_buf())
            .to_string_lossy()
            .replace('/', "\\")
            .trim_end_matches('\\')
            .to_ascii_lowercase()
    };
    normalize(left) == normalize(right)
}

/// 按安装程序勾选项开启自启；没有标记时校正历史遗留的错误自启项
pub fn apply_install_option(app: &AppHandle) {
    let Some(marker) = config_dir(app).map(|dir| dir.join(FIRST_RUN_MARKER)) else {
        return;
    };
    if marker.is_file() {
        match enable(app) {
            Ok(()) => eprintln!("[autostart] 已按安装选项开启开机自启"),
            Err(err) => eprintln!("[autostart] 按安装选项开启失败：{err}"),
        }
        let _ = std::fs::remove_file(&marker);
        return;
    }
    reconcile(app);
}

/// 开启自启：写入已安装主程序的绝对路径，并回读校验
pub fn enable(app: &AppHandle) -> Result<(), String> {
    #[cfg(windows)]
    {
        win::enable(app)
    }
    #[cfg(not(windows))]
    {
        let _ = app;
        Err("当前平台不支持开机自启".to_string())
    }
}

/// 关闭自启：删除当前用户与（历史残留的）系统级自启项
pub fn disable(app: &AppHandle) -> Result<(), String> {
    #[cfg(windows)]
    {
        win::disable(app)
    }
    #[cfg(not(windows))]
    {
        let _ = app;
        Ok(())
    }
}

/// 真实状态：注册表值的指向必须是本机已安装的主程序，且未被任务管理器禁用
pub fn is_enabled(app: &AppHandle) -> bool {
    #[cfg(windows)]
    {
        win::is_enabled(app)
    }
    #[cfg(not(windows))]
    {
        let _ = app;
        false
    }
}

/// 启动时校正：值存在但指向安装程序/不存在的文件/其它副本时，重写或清除
pub fn reconcile(app: &AppHandle) {
    #[cfg(windows)]
    {
        win::reconcile(app);
    }
    #[cfg(not(windows))]
    {
        let _ = app;
    }
}

#[cfg(windows)]
mod win {
    use super::*;
    use windows_registry::{CURRENT_USER, LOCAL_MACHINE, Type};

    const RUN_KEY: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run";
    const APPROVED_KEY: &str =
        r"SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
    /// 任务管理器「启动」页的启用标记
    const APPROVED_ON: [u8; 12] = [0x02, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];

    /// 读取当前用户自启值（先新值名，再历史值名）
    fn read_command() -> Option<(String, String)> {
        let key = CURRENT_USER.open(RUN_KEY).ok()?;
        for name in std::iter::once(VALUE_NAME).chain(LEGACY_VALUE_NAMES.iter().copied()) {
            if let Ok(command) = key.get_string(name) {
                return Some((name.to_string(), command));
            }
        }
        None
    }

    fn approved_enabled() -> bool {
        let Ok(key) = CURRENT_USER.open(APPROVED_KEY) else {
            return true;
        };
        match key.get_value(VALUE_NAME) {
            Ok(value) => {
                let bytes: &[u8] = &value;
                bytes.len() < 8 || bytes[bytes.len() - 8..].iter().all(|byte| *byte == 0)
            }
            Err(_) => true,
        }
    }

    pub(super) fn enable(app: &AppHandle) -> Result<(), String> {
        let exe = super::resolve_exe(app)?;
        if super::looks_like_installer(&exe) {
            return Err(format!(
                "拒绝把安装/卸载程序写入开机自启：{}",
                exe.display()
            ));
        }
        let command = format!("\"{}\"", exe.display());
        let key = CURRENT_USER
            .create(RUN_KEY)
            .map_err(|err| format!("打开自启注册表失败：{err}"))?;
        key.set_string(VALUE_NAME, &command)
            .map_err(|err| format!("写入自启注册表失败：{err}"))?;
        for legacy in LEGACY_VALUE_NAMES {
            let _ = key.remove_value(legacy);
        }

        if let Ok(approved) = CURRENT_USER.options().write().open(APPROVED_KEY) {
            let _ = approved.set_bytes(VALUE_NAME, Type::Bytes, &APPROVED_ON);
            for legacy in LEGACY_VALUE_NAMES {
                let _ = approved.remove_value(legacy);
            }
        }

        // 回读校验：设置开关、注册表、开机拉起的目标必须是同一个
        match key.get_string(VALUE_NAME) {
            Ok(written) if written == command => {
                eprintln!("[autostart] HKCU\\{RUN_KEY} \"{VALUE_NAME}\" = {written}");
                Ok(())
            }
            Ok(other) => Err(format!("开机自启校验失败：注册表实际为 {other}")),
            Err(err) => Err(format!("开机自启写入后无法读回：{err}")),
        }
    }

    pub(super) fn disable(app: &AppHandle) -> Result<(), String> {
        let mut removed = false;
        if let Ok(key) = CURRENT_USER.options().write().open(RUN_KEY) {
            for name in std::iter::once(VALUE_NAME).chain(LEGACY_VALUE_NAMES.iter().copied()) {
                if key.remove_value(name).is_ok() {
                    removed = true;
                }
            }
        }
        if let Ok(key) = CURRENT_USER.options().write().open(APPROVED_KEY) {
            for name in std::iter::once(VALUE_NAME).chain(LEGACY_VALUE_NAMES.iter().copied()) {
                let _ = key.remove_value(name);
            }
        }
        // 历史版本可能写进 HKLM；没权限就跳过，不影响当前用户
        purge_machine_level();
        let _ = app;
        eprintln!(
            "[autostart] 已删除自启项（{}）",
            if removed { "存在并已清除" } else { "本来就不存在" }
        );
        Ok(())
    }

    /// 历史版本（Dynamic 模式、提权运行）可能把值写进 HKLM；尽力清理并记录
    fn purge_machine_level() {
        let Ok(key) = LOCAL_MACHINE.options().write().open(RUN_KEY) else {
            return;
        };
        for name in std::iter::once(VALUE_NAME).chain(LEGACY_VALUE_NAMES.iter().copied()) {
            if key.remove_value(name).is_ok() {
                eprintln!("[autostart] 已删除系统级自启项 HKLM\\{RUN_KEY}\\{name}");
            }
        }
    }

    pub(super) fn is_enabled(app: &AppHandle) -> bool {
        let Some((name, command)) = read_command() else {
            return false;
        };
        let Some(registered) = super::parse_command(&command) else {
            return false;
        };
        if super::looks_like_installer(&registered) {
            eprintln!("[autostart] 自启项指向安装程序：{command}");
            return false;
        }
        if !registered.is_file() {
            eprintln!("[autostart] 自启项指向的文件已不存在：{command}");
            return false;
        }
        let expected = match super::resolve_exe(app) {
            Ok(exe) => exe,
            Err(err) => {
                eprintln!("[autostart] 无法确定主程序路径：{err}");
                return false;
            }
        };
        if !super::same_path(&registered, &expected) {
            eprintln!(
                "[autostart] 自启项指向 {}，与主程序 {} 不一致",
                registered.display(),
                expected.display()
            );
            return false;
        }
        if name != VALUE_NAME {
            eprintln!("[autostart] 自启项仍是历史值名 {name}，下次开启会迁移");
        }
        approved_enabled()
    }

    pub(super) fn reconcile(app: &AppHandle) {
        // 先清历史遗留的系统级自启项（无管理员权限时会被忽略）
        purge_machine_level();
        let Some((name, command)) = read_command() else {
            return;
        };
        let resolved = super::resolve_exe(app);
        let valid = match (super::parse_command(&command), &resolved) {
            (Some(path), Ok(expected)) => {
                path.is_file()
                    && !super::looks_like_installer(&path)
                    && super::same_path(&path, expected)
            }
            _ => false,
        };
        if valid {
            // 值名是历史名称时迁移到当前值名
            if name != VALUE_NAME {
                match enable(app) {
                    Ok(()) => eprintln!("[autostart] 已把自启项值名迁移为 {VALUE_NAME}"),
                    Err(err) => eprintln!("[autostart] 迁移自启项失败：{err}"),
                }
            }
            return;
        }

        eprintln!("[autostart] 发现无效自启项：{command}");
        match resolved {
            Ok(_) => match enable(app) {
                Ok(()) => eprintln!("[autostart] 已校正为安装目录里的主程序"),
                Err(err) => {
                    eprintln!("[autostart] 校正失败，改为清除：{err}");
                    let _ = disable(app);
                }
            },
            Err(err) => {
                eprintln!("[autostart] 无法确定安装路径，清除无效自启项：{err}");
                let _ = disable(app);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn installer_names_are_rejected() {
        assert!(looks_like_installer(Path::new(
            r"H:\tmp\密码库_0.1.0_x64-setup.exe"
        )));
        assert!(looks_like_installer(Path::new(r"C:\app\uninstall.exe")));
        assert!(!looks_like_installer(Path::new(r"C:\app\密码库.exe")));
        assert!(!looks_like_installer(Path::new(r"C:\app\password-vault.exe")));
    }

    #[test]
    fn parse_quoted_and_bare_command() {
        assert_eq!(
            parse_command(r#""C:\Users\me\AppData\Local\密码库\密码库.exe""#),
            Some(PathBuf::from(r"C:\Users\me\AppData\Local\密码库\密码库.exe"))
        );
        assert_eq!(
            parse_command(r#""C:\a b\app.exe" --minimized"#),
            Some(PathBuf::from(r"C:\a b\app.exe"))
        );
        assert_eq!(
            parse_command(r"C:\a\tool.exe"),
            Some(PathBuf::from(r"C:\a\tool.exe"))
        );
        assert_eq!(parse_command("   "), None);
    }

    #[test]
    fn same_path_ignores_case_and_separators() {
        assert!(same_path(
            Path::new(r"C:\App\Password.exe"),
            Path::new("c:/app/password.exe")
        ));
        assert!(!same_path(
            Path::new(r"C:\App\Password.exe"),
            Path::new(r"C:\App\Other.exe")
        ));
    }
}
