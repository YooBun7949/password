import { useState, type KeyboardEvent } from "react";
import PasswordGenerator from "./components/PasswordGenerator";
import VaultPanel from "./components/VaultPanel";
import { KeyIcon, ShieldIcon } from "./components/icons";
import "./App.css";

type TabKey = "vault" | "generator";

const TABS: Array<{ key: TabKey; label: string }> = [
  { key: "vault", label: "密码库" },
  { key: "generator", label: "随机密码" },
];

function App() {
  const [tab, setTab] = useState<TabKey>("vault");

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
                {item.key === "vault" ? <ShieldIcon size={15} /> : <KeyIcon size={15} />}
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
      </div>
    </main>
  );
}

export default App;
