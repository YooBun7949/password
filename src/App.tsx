import { useEffect, useState, type KeyboardEvent } from "react";
import PasswordGenerator from "./components/PasswordGenerator";
import VaultPanel from "./components/VaultPanel";
import VaultScanner from "./components/VaultScanner";
import {
  GearIcon,
  KeyIcon,
  MonitorIcon,
  MoonIcon,
  SearchIcon,
  ShieldIcon,
  SunIcon,
} from "./components/icons";
import { appSettings, setMinimizeToTray, type AppSettings } from "./lib/vault";
import { applyTheme, loadThemeMode, saveThemeMode, watchSystemTheme, type ThemeMode } from "./lib/theme";
import "./App.css";

type TabKey = "vault" | "generator" | "scan";

const TABS: Array<{ key: TabKey; label: string }> = [
  { key: "vault", label: "密码库" },
  { key: "generator", label: "随机密码" },
  { key: "scan", label: "本机扫描" },
];

const THEME_OPTIONS: Array<{ key: ThemeMode; label: string }> = [
  { key: "system", label: "跟随系统" },
  { key: "light", label: "浅色" },
  { key: "dark", label: "深色" },
];

function ThemeSwitch({ value, onChange }: { value: ThemeMode; onChange: (next: ThemeMode) => void }) {
  return (
    <div className="theme-switch" role="group" aria-label="主题">
      {THEME_OPTIONS.map((option) => (
        <button
          key={option.key}
          type="button"
          className="theme-switch__item"
          aria-label={option.label}
          title={option.label}
          aria-pressed={value === option.key}
          onClick={() => onChange(option.key)}
        >
          {option.key === "system" && <MonitorIcon size={15} />}
          {option.key === "light" && <SunIcon size={15} />}
          {option.key === "dark" && <MoonIcon size={15} />}
        </button>
      ))}
    </div>
  );
}

function App() {
  const [tab, setTab] = useState<TabKey>("vault");
  const [theme, setTheme] = useState<ThemeMode>(() => loadThemeMode());
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [settings, setSettings] = useState<AppSettings>({ minimize_to_tray: true });
  const [settingsError, setSettingsError] = useState("");

  useEffect(() => {
    applyTheme(theme);
    saveThemeMode(theme);
  }, [theme]);

  // 应用级设置（托盘行为）在启动时读一次
  useEffect(() => {
    void (async () => {
      try {
        setSettings(await appSettings());
      } catch (err) {
        setSettingsError(String(err));
      }
    })();
  }, []);

  const toggleTray = async (value: boolean) => {
    try {
      setSettings(await setMinimizeToTray(value));
      setSettingsError("");
    } catch (err) {
      setSettingsError(String(err));
    }
  };

  // 「跟随系统」时实时响应系统深浅色变化
  useEffect(() => {
    if (theme !== "system") return;
    return watchSystemTheme(() => applyTheme("system"));
  }, [theme]);

  // 页签键盘切换：左右方向键在两项之间移动
  const handleTabKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    if (event.key !== "ArrowRight" && event.key !== "ArrowLeft") return;
    event.preventDefault();
    const current = TABS.findIndex((item) => item.key === tab);
    const offset = event.key === "ArrowRight" ? 1 : TABS.length - 1;
    const next = TABS[(current + offset) % TABS.length];
    setTab(next.key);
    document.getElementById(`tab-${next.key}`)?.focus();
  };

  return (
    <main className="app">
      <div className="shell">
        <header className="app-header">
          <span className="brand-mark" aria-hidden="true">
            <ShieldIcon size={20} />
          </span>
          <div className="brand-text">
            <h1>密码库</h1>
            <p>纯本地密码管理器 · 数据只保存在这台电脑上</p>
          </div>
          <span className="brand-tag">不联网 · 不上传</span>
          <button
            type="button"
            className="btn btn--ghost btn--tiny"
            aria-label="设置"
            title="设置"
            onClick={() => setSettingsOpen(true)}
          >
            <GearIcon size={15} />
          </button>
          <ThemeSwitch value={theme} onChange={setTheme} />
        </header>

        <div className="tabbar" role="tablist" aria-label="功能页签" onKeyDown={handleTabKeyDown}>
          {TABS.map((item) => {
            const selected = tab === item.key;
            return (
              <button
                key={item.key}
                id={`tab-${item.key}`}
                type="button"
                role="tab"
                className="tab"
                aria-selected={selected}
                aria-controls={`panel-${item.key}`}
                tabIndex={selected ? 0 : -1}
                onClick={() => setTab(item.key)}
              >
                {item.key === "vault" && <ShieldIcon size={15} />}
                {item.key === "generator" && <KeyIcon size={15} />}
                {item.key === "scan" && <SearchIcon size={15} />}
                {item.label}
              </button>
            );
          })}
        </div>

        <section
          id="panel-vault"
          role="tabpanel"
          aria-labelledby="tab-vault"
          className="panel"
          hidden={tab !== "vault"}
        >
          <VaultPanel />
        </section>

        <section
          id="panel-generator"
          role="tabpanel"
          aria-labelledby="tab-generator"
          className="panel panel--narrow"
          hidden={tab !== "generator"}
        >
          <PasswordGenerator />
        </section>

        <section
          id="panel-scan"
          role="tabpanel"
          aria-labelledby="tab-scan"
          className="panel"
          hidden={tab !== "scan"}
        >
          <VaultScanner />
        </section>

        {settingsOpen && (
          <div className="modal" role="dialog" aria-modal="true" aria-labelledby="settings-title">
            <div className="card modal__card">
              <div className="modal__head">
                <h2 id="settings-title">设置</h2>
              </div>

              <label className="check check--inline">
                <input
                  type="checkbox"
                  checked={settings.minimize_to_tray}
                  onChange={(event) => void toggleTray(event.currentTarget.checked)}
                />
                关闭窗口时最小化到托盘（托盘菜单可显示窗口 / 立即锁定 / 退出）
              </label>
              <p className="muted">
                关闭该选项后，关闭窗口会先锁定并清零密钥再退出应用。修改后立即生效并写入本机配置。
              </p>

              {settingsError && (
                <p className="alert" role="alert">
                  {settingsError}
                </p>
              )}

              <div className="form-actions">
                <button type="button" className="btn btn--primary" onClick={() => setSettingsOpen(false)}>
                  完成
                </button>
              </div>
            </div>
          </div>
        )}
      </div>
    </main>
  );
}

export default App;
