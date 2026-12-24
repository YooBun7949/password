import { useEffect, useState } from "react";
import {
  cancelVaultScan,
  copySecret,
  onScanDone,
  onScanProgress,
  revealInExplorer,
  scanPresetRoots,
  startVaultScan,
  type ScanDone,
  type ScanProgress,
} from "../lib/vault";
import { FolderIcon, SearchIcon } from "./icons";

function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / 1024 / 1024).toFixed(2)} MB`;
}

function formatTime(ms: number): string {
  if (!ms) return "—";
  const date = new Date(ms);
  const pad = (value: number) => String(value).padStart(2, "0");
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())} ${pad(date.getHours())}:${pad(date.getMinutes())}`;
}

/** 本机密码库扫描：只读文件头，按 MVLT 魔数识别；没有删除入口 */
function VaultScanner() {
  const [roots, setRoots] = useState<string[]>([]);
  const [selected, setSelected] = useState<Record<string, boolean>>({});
  const [extra, setExtra] = useState("");
  const [extras, setExtras] = useState<string[]>([]);
  const [running, setRunning] = useState(false);
  const [progress, setProgress] = useState<ScanProgress | null>(null);
  const [done, setDone] = useState<ScanDone | null>(null);
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");
  /** 点击「打开所在文件夹」后发现文件已消失的路径 */
  const [missing, setMissing] = useState<Record<string, boolean>>({});
  const [copied, setCopied] = useState("");

  useEffect(() => {
    void (async () => {
      try {
        const list = await scanPresetRoots();
        setRoots(list);
        setSelected(Object.fromEntries(list.map((item) => [item, true])));
      } catch (err) {
        setError(String(err));
      }
    })();

    const unProgress = onScanProgress((payload) => setProgress(payload));
    const unDone = onScanDone((payload) => {
      setDone(payload);
      setProgress(null);
      setRunning(false);
    });
    return () => {
      void unProgress.then((fn) => fn());
      void unDone.then((fn) => fn());
    };
  }, []);

  const activeRoots = [...roots.filter((item) => selected[item]), ...extras];

  const handleStart = async () => {
    setError("");
    setNotice("");
    setDone(null);
    setMissing({});
    setCopied("");
    if (activeRoots.length === 0) {
      setError("请至少选择一个要扫描的目录");
      return;
    }
    setRunning(true);
    try {
      await startVaultScan(activeRoots);
    } catch (err) {
      setError(String(err));
      setRunning(false);
    }
  };

  const handleCancel = async () => {
    try {
      await cancelVaultScan();
    } catch (err) {
      setError(String(err));
    }
  };

  const handleAddExtra = () => {
    const value = extra.trim();
    if (!value) return;
    if (extras.includes(value)) {
      setNotice("该目录已经在自定义列表里");
      return;
    }
    setExtras((prev) => [...prev, value]);
    setExtra("");
    setNotice("");
  };

  const handleReveal = async (path: string) => {
    try {
      await revealInExplorer(path);
      setError("");
    } catch (err) {
      const message = String(err);
      if (message.includes("文件已不存在")) {
        setMissing((prev) => ({ ...prev, [path]: true }));
      }
      setError(message);
    }
  };

  /** 复制完整路径（不截断，方便直接粘到资源管理器） */
  const handleCopyPath = async (path: string) => {
    try {
      if (navigator.clipboard?.writeText) {
        await navigator.clipboard.writeText(path);
      } else {
        await copySecret(path);
      }
    } catch {
      try {
        await copySecret(path);
      } catch {
        setError("复制失败，请手动选中路径复制");
        return;
      }
    }
    setCopied(path);
    window.setTimeout(() => setCopied((current) => (current === path ? "" : current)), 1600);
  };

  return (
    <section className="card scanner" aria-labelledby="scanner-title">
      <div className="entries__head">
        <h2 id="scanner-title">
          本机密码库扫描
          {done && <span className="count">{done.hits.length} 个</span>}
        </h2>
        <div className="scanner__actions">
          {running ? (
            <button type="button" className="btn btn--quiet" onClick={handleCancel}>
              取消扫描
            </button>
          ) : (
            <button type="button" className="btn btn--primary" onClick={handleStart}>
              <SearchIcon size={14} />
              开始扫描
            </button>
          )}
        </div>
      </div>

      <p className="muted">
        只读取文件头判断是否为 `.vault`（按 MVLT 魔数，不看扩展名），不解密、不读取主密码、不联网；
        扫描结果没有删除入口，只能打开所在文件夹。
      </p>

      <div className="scanner__roots">
        <h3>预设目录</h3>
        <ul>
          {roots.map((root) => (
            <li key={root}>
              <label className="check check--inline">
                <input
                  type="checkbox"
                  checked={selected[root] !== false}
                  onChange={(event) => {
                    const checked = event.currentTarget.checked;
                    setSelected((prev) => ({ ...prev, [root]: checked }));
                  }}
                  disabled={running}
                />
                <code>{root}</code>
              </label>
            </li>
          ))}
          {roots.length === 0 && <li className="muted">没有找到可用的预设目录</li>}
        </ul>

        <h3>自定义目录</h3>
        <div className="field__row">
          <input
            value={extra}
            onChange={(event) => setExtra(event.currentTarget.value)}
            placeholder="例如 D:\备份"
            spellCheck={false}
            disabled={running}
          />
          <button type="button" className="btn btn--ghost" onClick={handleAddExtra} disabled={running}>
            添加
          </button>
        </div>
        {extras.length > 0 && (
          <ul className="scanner__extra">
            {extras.map((item) => (
              <li key={item}>
                <code>{item}</code>
                <button
                  type="button"
                  className="recent__remove"
                  aria-label={`移除自定义目录 ${item}`}
                  onClick={() => setExtras((prev) => prev.filter((value) => value !== item))}
                  disabled={running}
                >
                  ×
                </button>
              </li>
            ))}
          </ul>
        )}
      </div>

      {running && (
        <div className="scanner__progress" role="status">
          <div className="scanner__bar">
            <span className="scanner__bar-fill" />
          </div>
          <p className="muted">
            已检查 {progress?.scanned ?? 0} 个文件 · 命中 {progress?.hits ?? 0} 个
            {progress?.current && <> · 正在扫描 <code>{progress.current}</code></>}
          </p>
        </div>
      )}

      {notice && <p className="notice">{notice}</p>}
      {error && (
        <p className="alert" role="alert">
          {error}
        </p>
      )}

      {done && (
        <>
          <p className={done.cancelled ? "notice" : "banner-ok"}>
            {done.cancelled ? "扫描已取消" : "扫描完成"}：检查 {done.scanned} 个文件，命中{" "}
            {done.hits.length} 个密码库，耗时 {(done.elapsed_ms / 1000).toFixed(2)} 秒
            {done.skipped_total > 0 && `，跳过 ${done.skipped_total} 个目录`}
          </p>

          {(done.skipped_total > 0 || done.roots.some((root) => root.state !== "已扫描")) && (
            <details className="scan-cover">
              <summary>扫描覆盖情况（跳过的目录、无法读取的位置）</summary>
              <ul>
                {done.roots.map((root) => (
                  <li key={`root-${root.path}`}>
                    <code>{root.path}</code>
                    <span className="scan-cover__state">{root.state}</span>
                  </li>
                ))}
                {done.skipped.map((skip) => (
                  <li key={`skip-${skip.path}`}>
                    <code>{skip.path}</code>
                    <span className="scan-cover__state">{skip.reason}</span>
                  </li>
                ))}
                {done.skipped_total > done.skipped.length && (
                  <li className="muted">
                    其余 {done.skipped_total - done.skipped.length} 个目录已跳过，详见应用日志
                  </li>
                )}
              </ul>
            </details>
          )}

          {done.hits.length === 0 ? (
            <div className="entry-empty">这些目录里没有发现 `.vault` 文件</div>
          ) : (
            <ul className="scan-list">
              {done.hits.map((hit) => {
                const gone = missing[hit.path] || !hit.exists;
                return (
                  <li key={hit.path} className="scan-item">
                    <div className="scan-item__main">
                      <code className="scan-item__path" title={hit.path}>
                        {hit.path}
                      </code>
                      <div className="scan-item__meta">
                        <span>{formatBytes(hit.size)}</span>
                        <span>创建 {formatTime(hit.created_ms)}</span>
                        <span>修改 {formatTime(hit.modified_ms)}</span>
                        <span>serial {hit.serial}</span>
                        <span>
                          Argon2id {Math.round(hit.m_cost_kib / 1024)} MiB · t={hit.t_cost} · p=
                          {hit.p_cost}
                        </span>
                        <span>格式 v{hit.format_version}</span>
                      </div>
                      <div className="scan-item__chips">
                        {gone && <span className="pill pill--warn">文件已不存在</span>}
                        {!gone && hit.transient && (
                          <span className="pill pill--warn">临时目录，可能被清理</span>
                        )}
                        {hit.suspected_empty && (
                          <span className="pill pill--warn">疑似空库/测试库</span>
                        )}
                        {hit.note && <span className="pill pill--warn">{hit.note}</span>}
                      </div>
                    </div>
                    <div className="scan-item__actions">
                      <button
                        type="button"
                        className="btn btn--tiny btn--ghost"
                        onClick={() => void handleCopyPath(hit.path)}
                        title="复制完整路径"
                      >
                        {copied === hit.path ? "已复制" : "复制路径"}
                      </button>
                      <button
                        type="button"
                        className="btn btn--tiny btn--ghost"
                        onClick={() => void handleReveal(hit.path)}
                      >
                        <FolderIcon size={13} />
                        打开所在文件夹
                      </button>
                    </div>
                  </li>
                );
              })}
            </ul>
          )}
        </>
      )}
    </section>
  );
}

export default VaultScanner;
