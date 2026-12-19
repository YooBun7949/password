import { useEffect, useRef, useState, type FormEvent } from "react";
import { open, save } from "@tauri-apps/plugin-dialog";
import EntryManager from "./EntryManager";
import { LockIcon, PlusIcon } from "./icons";
import { estimateStrength, poolSizeForText, type Strength } from "../lib/password";
import {
  LOCK_REASON_TEXT,
  changeMasterPassword,
  closeVault,
  createVault,
  exportBackup,
  forgetVault,
  importBackup,
  lockVault,
  onLocked,
  onTick,
  recentVaults,
  touchActivity,
  unlockVault,
  vaultStatus,
  type RecentVault,
  type VaultStatus,
} from "../lib/vault";

const AUTO_LOCK_OPTIONS = [
  { value: 60, label: "1 分钟" },
  { value: 300, label: "5 分钟（默认）" },
  { value: 600, label: "10 分钟" },
  { value: 1800, label: "30 分钟" },
  { value: 0, label: "永不自动锁定" },
];

const VAULT_FILTER = [{ name: "密码库文件", extensions: ["vault"] }];

function formatRemaining(secs: number | null): string {
  if (secs === null) return "不会自动锁定";
  const m = Math.floor(secs / 60);
  const s = secs % 60;
  return `${m}:${String(s).padStart(2, "0")}`;
}

function StrengthBar({ strength }: { strength: Strength | null }) {
  const level = strength?.level ?? 0;
  return (
    <div className="strength strength--form">
      <div className="strength__bar" role="img" aria-label={`密码强度：${strength?.label ?? "无"}`}>
        {[1, 2, 3, 4].map((segment) => (
          <span
            key={segment}
            className={
              segment <= level
                ? `strength__seg strength__seg--level-${level}`
                : "strength__seg strength__seg--empty"
            }
          />
        ))}
      </div>
      <span className="strength__text">
        强度：{strength?.label ?? "无"}
        {strength && strength.entropy > 0 && `（约 ${Math.round(strength.entropy)} bit）`}
      </span>
    </div>
  );
}

function VaultPanel() {
  const [status, setStatus] = useState<VaultStatus | null>(null);
  const [remaining, setRemaining] = useState<number | null>(null);
  const [notice, setNotice] = useState("");
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);

  const [creating, setCreating] = useState(false);
  const [newPath, setNewPath] = useState("");
  const [autoLockSecs, setAutoLockSecs] = useState(300);
  const [masterStrength, setMasterStrength] = useState<Strength | null>(null);

  const [unlockPath, setUnlockPath] = useState("");

  const [message, setMessage] = useState("");
  const [changingPassword, setChangingPassword] = useState(false);
  const [newStrength, setNewStrength] = useState<Strength | null>(null);
  const [importOpen, setImportOpen] = useState(false);
  const [importSource, setImportSource] = useState("");
  const [importDest, setImportDest] = useState("");
  const [recent, setRecent] = useState<RecentVault[]>([]);

  const createPasswordRef = useRef<HTMLInputElement>(null);
  const createConfirmRef = useRef<HTMLInputElement>(null);
  const unlockPasswordRef = useRef<HTMLInputElement>(null);
  const currentPasswordRef = useRef<HTMLInputElement>(null);
  const newPasswordRef = useRef<HTMLInputElement>(null);
  const newConfirmRef = useRef<HTMLInputElement>(null);
  const importPasswordRef = useRef<HTMLInputElement>(null);

  const refresh = async () => {
    try {
      const [next, list] = await Promise.all([vaultStatus(), recentVaults()]);
      setStatus(next);
      setRemaining(next.remaining_secs);
      setRecent(list);
      if (next.path) setUnlockPath(next.path);
    } catch (err) {
      setError(String(err));
    }
  };

  useEffect(() => {
    void refresh();

    const unlistenLocked = onLocked((payload) => {
      setNotice(LOCK_REASON_TEXT[payload.reason] ?? "库已锁定");
      setError("");
      void refresh();
    });
    const unlistenTick = onTick((payload) => setRemaining(payload.remaining_secs));

    return () => {
      void unlistenLocked.then((fn) => fn());
      void unlistenTick.then((fn) => fn());
    };
  }, []);

  // 用户活动上报（节流 1s），闲置判定在 Rust 侧完成
  useEffect(() => {
    if (status?.state !== "unlocked") return;
    let last = 0;
    const ping = () => {
      const now = Date.now();
      if (now - last < 1000) return;
      last = now;
      void touchActivity();
    };
    const events = ["pointerdown", "keydown", "wheel", "input"] as const;
    events.forEach((name) => window.addEventListener(name, ping, { passive: true }));
    return () => events.forEach((name) => window.removeEventListener(name, ping));
  }, [status?.state]);

  const chooseNewPath = async () => {
    setError("");
    const picked = await save({
      title: "选择密码库保存位置",
      defaultPath: "密码库.vault",
      filters: VAULT_FILTER,
    });
    if (typeof picked === "string") setNewPath(picked);
  };

  const chooseExisting = async () => {
    setError("");
    const picked = await open({
      title: "打开密码库",
      multiple: false,
      directory: false,
      filters: VAULT_FILTER,
    });
    if (typeof picked === "string") {
      setUnlockPath(picked);
      setCreating(false);
    }
  };

  const handleCreate = async (event: FormEvent) => {
    event.preventDefault();
    const password = createPasswordRef.current?.value ?? "";
    const confirm = createConfirmRef.current?.value ?? "";
    setError("");
    setNotice("");

    if (!newPath) return setError("请先选择保存位置");
    if (password.length < 8) return setError("主密码至少 8 位字符");
    if (password !== confirm) return setError("两次输入的主密码不一致");

    setBusy(true);
    try {
      const next = await createVault({ path: newPath, password, autoLockSecs });
      setStatus(next);
      setRemaining(next.remaining_secs);
      setCreating(false);
      setNewPath("");
      setMasterStrength(null);
      setUnlockPath(next.path ?? "");
      if (createPasswordRef.current) createPasswordRef.current.value = "";
      if (createConfirmRef.current) createConfirmRef.current.value = "";
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  };

  const handleUnlock = async (event: FormEvent) => {
    event.preventDefault();
    const password = unlockPasswordRef.current?.value ?? "";
    setError("");
    setNotice("");
    if (!unlockPath) return setError("请先选择要打开的库文件");

    setBusy(true);
    try {
      const next = await unlockVault({ path: unlockPath, password });
      setStatus(next);
      setRemaining(next.remaining_secs);
      setMasterStrength(null);
      if (unlockPasswordRef.current) unlockPasswordRef.current.value = "";
    } catch (err) {
      setError(String(err));
      if (unlockPasswordRef.current) unlockPasswordRef.current.value = "";
    } finally {
      setBusy(false);
    }
  };

  const handleLock = async () => {
    await lockVault("manual");
    await refresh();
  };

  // 关闭当前库：锁定 + 清掉「上次使用」，回到库列表
  const handleCloseVault = async () => {
    setBusy(true);
    try {
      await closeVault();
      setNotice(LOCK_REASON_TEXT.close);
      await refresh();
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  };

  // 解锁状态下新建第二个库：先关闭当前库，再进入新建表单
  const handleStartNewVault = async () => {
    setBusy(true);
    try {
      await closeVault();
      setNewPath("");
      setMasterStrength(null);
      setCreating(true);
      await refresh();
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  };

  const handlePickRecent = (item: RecentVault) => {    if (!item.exists) {
      setError(`文件已不存在：${item.path}`);
      return;
    }
    setError("");
    setCreating(false);
    setUnlockPath(item.path);
    window.setTimeout(() => unlockPasswordRef.current?.focus(), 30);
  };

  const handleForgetRecent = async (path: string) => {
    try {
      const list = await forgetVault(path);
      setRecent(list);
    } catch (err) {
      setError(String(err));
    }
  };

  const flash = (text: string) => {
    setMessage(text);
    window.setTimeout(() => setMessage(""), 3200);
  };

  // 导出加密备份：直接复制已加密的 .vault 字节，不经过明文
  const handleExport = async () => {
    setError("");
    setMessage("");
    const stamp = new Date().toISOString().slice(0, 10);
    const picked = await save({
      title: "导出加密备份",
      defaultPath: `vault-backup-${stamp}.vault`,
      filters: VAULT_FILTER,
    });
    if (typeof picked !== "string") return;
    setBusy(true);
    try {
      const bytes = await exportBackup(picked);
      flash(`加密备份已导出（${(bytes / 1024).toFixed(1)} KB）：${picked}`);
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  };

  const handlePickImport = async () => {
    setError("");
    setMessage("");
    const source = await open({
      title: "选择加密备份",
      multiple: false,
      directory: false,
      filters: VAULT_FILTER,
    });
    if (typeof source !== "string") return;
    const dest = await save({
      title: "导入到新位置",
      defaultPath: "导入的密码库.vault",
      filters: VAULT_FILTER,
    });
    if (typeof dest !== "string") return;
    setImportSource(source);
    setImportDest(dest);
    setImportOpen(true);
  };

  const handleImport = async (event: FormEvent) => {
    event.preventDefault();
    const password = importPasswordRef.current?.value ?? "";
    setError("");
    if (!password) return setError("请输入备份文件的主密码");
    setBusy(true);
    try {
      const next = await importBackup({ source: importSource, dest: importDest, password });
      setStatus(next);
      setRemaining(next.remaining_secs);
      setUnlockPath(next.path ?? "");
      setImportOpen(false);
      if (importPasswordRef.current) importPasswordRef.current.value = "";
      flash(`已导入并解锁：${next.name ?? "密码库"}（${next.entry_count ?? 0} 条）`);
    } catch (err) {
      setError(String(err));
      if (importPasswordRef.current) importPasswordRef.current.value = "";
    } finally {
      setBusy(false);
    }
  };

  const handleChangePassword = async (event: FormEvent) => {
    event.preventDefault();
    const oldPassword = currentPasswordRef.current?.value ?? "";
    const newPassword = newPasswordRef.current?.value ?? "";
    const confirm = newConfirmRef.current?.value ?? "";
    setError("");
    if (!oldPassword) return setError("请输入当前主密码");
    if (newPassword.length < 8) return setError("新主密码至少 8 位字符");
    if (newPassword !== confirm) return setError("两次输入的新主密码不一致");
    if (newPassword === oldPassword) return setError("新主密码不能与当前主密码相同");

    setBusy(true);
    try {
      const next = await changeMasterPassword({ oldPassword, newPassword });
      setStatus(next);
      setRemaining(next.remaining_secs);
      setChangingPassword(false);
      setNewStrength(null);
      if (currentPasswordRef.current) currentPasswordRef.current.value = "";
      if (newPasswordRef.current) newPasswordRef.current.value = "";
      if (newConfirmRef.current) newConfirmRef.current.value = "";
      flash("主密码已更换：已用新密钥整库重加密并原子替换文件");
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  };

  if (!status) {
    return (
      <section className="card vault-auth">
        <p className="muted">正在读取库状态…</p>
      </section>
    );
  }

  if (status.state === "unlocked") {
    return (
      <div className="vault-view">
        <section className="card vault-status" aria-label="密码库状态">
          <div className="vault-status__head">
            <div className="vault-status__title">
              <span className="status-dot" aria-hidden="true" />
              <h2>{status.name ?? "密码库"}</h2>
              <span className="pill pill--ok">已解锁</span>
            </div>
            <div className="vault-status__actions">
              <button type="button" className="btn btn--ghost" onClick={handleLock}>
                <LockIcon size={14} />
                立即锁定
              </button>
              <button
                type="button"
                className="btn btn--quiet"
                onClick={handleCloseVault}
                disabled={busy}
              >
                关闭当前库
              </button>
            </div>
          </div>

          <dl className="vault-status__meta">
            <div>
              <dt>条目</dt>
              <dd>{status.entry_count ?? 0}</dd>
            </div>
            <div>
              <dt>自动锁定</dt>
              <dd className={remaining !== null && remaining <= 30 ? "warn" : undefined}>
                {status.auto_lock_secs === 0 ? "不会自动锁定" : `还有 ${formatRemaining(remaining)}`}
              </dd>
            </div>
            <div>
              <dt>密钥派生</dt>
              <dd>
                {status.kdf
                  ? `Argon2id · ${Math.round(status.kdf.m_cost_kib / 1024)} MiB · t=${status.kdf.t_cost} · p=${status.kdf.p_cost}`
                  : "—"}
                {status.params_upgrade_pending && (
                  <span className="warn"> · 下次保存将升级为 64 MiB</span>
                )}
              </dd>
            </div>
            <div>
              <dt>格式</dt>
              <dd>
                v{status.format_version ?? 1}
                {status.format_version !== null && status.format_version < 2 && (
                  <span className="warn"> · 旧格式，下次保存自动迁移到 v2</span>
                )}
              </dd>
            </div>
            <div className="vault-status__path">
              <dt>文件</dt>
              <dd>
                <code>{status.path}</code>
              </dd>
            </div>
          </dl>

          <div className="vault-tools">
            <button type="button" className="btn btn--ghost" onClick={handleExport} disabled={busy}>
              导出加密备份
            </button>
            <button type="button" className="btn btn--ghost" onClick={handlePickImport} disabled={busy}>
              导入备份
            </button>
            <button
              type="button"
              className="btn btn--ghost"
              onClick={() => {
                setError("");
                setChangingPassword(true);
              }}
              disabled={busy}
            >
              修改主密码
            </button>
            <button type="button" className="btn btn--ghost" onClick={handleStartNewVault} disabled={busy}>
              新建另一个库
            </button>
          </div>

          {message && <p className="banner-ok">{message}</p>}

          {error && (
            <p className="alert" role="alert">
              {error}
            </p>
          )}
        </section>

        <EntryManager key={status.path ?? "vault"} onChanged={refresh} />

        {changingPassword && (
          <div className="modal" role="dialog" aria-modal="true" aria-labelledby="change-password-title">
            <form className="card modal__card" onSubmit={handleChangePassword}>
              <div className="modal__head">
                <h2 id="change-password-title">修改主密码</h2>
              </div>

              {error && (
                <p className="alert" role="alert">
                  {error}
                </p>
              )}

              <label className="field">
                <span>当前主密码</span>
                <input
                  type="password"
                  ref={currentPasswordRef}
                  autoComplete="current-password"
                  placeholder="用于确认是本人操作"
                />
              </label>

              <label className="field">
                <span>新主密码</span>
                <input
                  type="password"
                  ref={newPasswordRef}
                  autoComplete="new-password"
                  placeholder="至少 8 位"
                  onInput={(event) => {
                    const value = event.currentTarget.value;
                    setNewStrength(
                      value ? estimateStrength(value, poolSizeForText(value)) : null,
                    );
                  }}
                />
              </label>
              <StrengthBar strength={newStrength} />

              <label className="field">
                <span>再次输入新主密码</span>
                <input type="password" ref={newConfirmRef} autoComplete="new-password" />
              </label>

              <p className="muted">
                会用新盐派生新密钥并整库重加密，再原子替换文件；任一步失败，原文件与当前会话保持可用。
              </p>

              <div className="form-actions">
                <button type="submit" className="btn btn--primary" disabled={busy}>
                  {busy ? "正在重加密…" : "确认更换"}
                </button>
                <button
                  type="button"
                  className="btn btn--quiet"
                  onClick={() => setChangingPassword(false)}
                  disabled={busy}
                >
                  取消
                </button>
              </div>
            </form>
          </div>
        )}

        {importOpen && (
          <div className="modal" role="dialog" aria-modal="true" aria-labelledby="import-title">
            <form className="card modal__card" onSubmit={handleImport}>
              <div className="modal__head">
                <h2 id="import-title">导入加密备份</h2>
              </div>

              {error && (
                <p className="alert" role="alert">
                  {error}
                </p>
              )}

              <div className="import-info">
                <p>
                  <span>来源</span>
                  <code>{importSource}</code>
                </p>
                <p>
                  <span>保存到</span>
                  <code>{importDest}</code>
                </p>
              </div>

              <label className="field">
                <span>备份主密码</span>
                <input
                  type="password"
                  ref={importPasswordRef}
                  autoComplete="current-password"
                  placeholder="输入该备份的主密码"
                />
              </label>

              <p className="muted">
                导入会先校验文件格式与主密码，成功后再写入目标位置，并直接以这个库解锁。
              </p>

              <div className="form-actions">
                <button type="submit" className="btn btn--primary" disabled={busy}>
                  {busy ? "正在导入…" : "导入并解锁"}
                </button>
                <button
                  type="button"
                  className="btn btn--quiet"
                  onClick={() => setImportOpen(false)}
                  disabled={busy}
                >
                  取消
                </button>
              </div>
            </form>
          </div>
        )}
      </div>
    );
  }

  return (
    <div className="vault-locked">
      {recent.length > 0 && (
        <section className="card recent" aria-labelledby="recent-title">
          <div className="recent__head">
            <h2 id="recent-title">
              最近的密码库
              <span className="count">{recent.length}</span>
            </h2>
            <p className="muted">只记录路径与名称，不含任何密码；点击即可填入下面的解锁表单。</p>
          </div>
          <ul className="recent__list">
            {recent.map((item) => (
              <li
                key={item.path}
                className={item.path === unlockPath ? "recent__item is-active" : "recent__item"}
              >
                <button type="button" className="recent__pick" onClick={() => handlePickRecent(item)}>
                  <span className="recent__name">{item.name}</span>
                  <code className="recent__path">{item.path}</code>
                  {!item.exists && <span className="pill pill--warn">文件不存在</span>}
                </button>
                <button
                  type="button"
                  className="recent__remove"
                  aria-label={`从最近列表移除 ${item.name}`}
                  title="从最近列表移除（不会删除库文件）"
                  onClick={() => handleForgetRecent(item.path)}
                >
                  ×
                </button>
              </li>
            ))}
          </ul>
        </section>
      )}

      <section className="card vault-auth" aria-labelledby="vault-auth-title">
      <header className="vault-auth__head">
        <span className="vault-auth__icon" aria-hidden="true">
          {creating ? <PlusIcon size={19} /> : <LockIcon size={19} />}
        </span>
        <div className="vault-auth__title">
          <h2 id="vault-auth-title">{creating ? "新建密码库" : "解锁密码库"}</h2>
          <p>
            {creating
              ? "选一个位置保存加密文件，主密码只在本机用于派生密钥。"
              : "选择库文件并输入主密码，数据只会在这台电脑上解密。"}
          </p>
        </div>
        {!creating && <span className="pill">已锁定</span>}
      </header>

      {notice && <p className="notice">{notice}</p>}

      {creating ? (
        <form className="form" onSubmit={handleCreate}>
          <label className="field">
            <span>保存位置</span>
            <div className="field__row">
              <input
                type="text"
                value={newPath}
                onChange={(event) => setNewPath(event.currentTarget.value)}
                placeholder="也可以直接粘贴或输入完整路径"
                spellCheck={false}
              />
              <button type="button" className="btn btn--ghost" onClick={chooseNewPath}>
                选择…
              </button>
            </div>
          </label>

          <label className="field">
            <span>主密码</span>
            <input
              type="password"
              ref={createPasswordRef}
              autoComplete="new-password"
              placeholder="至少 8 位"
              onInput={(event) => {
                const value = event.currentTarget.value;
                setMasterStrength(value ? estimateStrength(value, poolSizeForText(value)) : null);
              }}
            />
          </label>
          <StrengthBar strength={masterStrength} />

          <label className="field">
            <span>再次输入主密码</span>
            <input type="password" ref={createConfirmRef} autoComplete="new-password" />
          </label>

          <label className="field">
            <span>自动锁定</span>
            <select
              value={autoLockSecs}
              onChange={(event) => setAutoLockSecs(Number(event.currentTarget.value))}
            >
              {AUTO_LOCK_OPTIONS.map((option) => (
                <option key={option.value} value={option.value}>
                  {option.label}
                </option>
              ))}
            </select>
          </label>

          <p className="muted">
            主密码只用于本地派生密钥，忘记后无法找回；密钥派生固定使用 Argon2id（64 MiB / 3 轮 / 4 线程）。
          </p>

          <div className="form-actions">
            <button type="submit" className="btn btn--primary" disabled={busy}>
              {busy ? "正在创建…" : "创建并解锁"}
            </button>
            <button
              type="button"
              className="btn btn--quiet"
              onClick={() => setCreating(false)}
              disabled={busy}
            >
              取消
            </button>
          </div>
        </form>
      ) : (
        <form className="form" onSubmit={handleUnlock}>
          <label className="field">
            <span>库文件</span>
            <div className="field__row">
              <input
                type="text"
                value={unlockPath}
                onChange={(event) => setUnlockPath(event.currentTarget.value)}
                placeholder="也可以直接粘贴或输入完整路径"
                spellCheck={false}
              />
              <button type="button" className="btn btn--ghost" onClick={chooseExisting}>
                浏览…
              </button>
            </div>
          </label>

          <label className="field">
            <span>主密码</span>
            <input
              type="password"
              ref={unlockPasswordRef}
              autoComplete="current-password"
              placeholder="输入主密码解锁"
              disabled={!unlockPath}
            />
          </label>

          <div className="form-actions">
            <button type="submit" className="btn btn--primary" disabled={busy || !unlockPath}>
              {busy ? "正在解锁…" : "解锁"}
            </button>
            <button
              type="button"
              className="btn btn--quiet"
              onClick={() => setCreating(true)}
              disabled={busy}
            >
              新建库…
            </button>
          </div>
        </form>
      )}

      {error && (
        <p className="alert" role="alert">
          {error}
        </p>
      )}
      </section>
    </div>
  );
}

export default VaultPanel;
