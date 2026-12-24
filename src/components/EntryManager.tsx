import { memo, useCallback, useEffect, useMemo, useRef, useState, type FormEvent, type UIEvent } from "react";
import { open, save } from "@tauri-apps/plugin-dialog";
import TotpBadge from "./TotpBadge";
import {
  CATEGORY_LABELS,
  addAttachment,
  allTags,
  copyEntryPassword,
  copySecret,
  deleteAttachment,
  deleteEntry,
  duplicatePasswords,
  entryPasswordHistory,
  exportAttachment,
  getEntry,
  listAttachments,
  revealEntryPassword,
  saveEntry,
  searchEntries,
  setFavorite,
  type AttachmentKind,
  type AttachmentMeta,
  type Category,
  type CustomField,
  type DuplicateGroup,
  type EntryDetail,
  type EntryInput,
  type EntryView,
  type HistoryItem,
  type TotpConfig,
} from "../lib/vault";
import { checkCharOptions, generatePassword, normalizeSymbols } from "../lib/password";
import { loadGeneratorConfig } from "../lib/generatorSettings";
import {
  ChevronIcon,
  CopyIcon,
  EyeIcon,
  EyeOffIcon,
  PencilIcon,
  PlusIcon,
  RefreshIcon,
  SearchIcon,
  StarIcon,
  TrashIcon,
  UndoIcon,
} from "./icons";

const CATEGORIES: Category[] = ["website", "server", "database", "other"];

/** 显示密码后自动隐藏的时长，与剪贴板清空策略保持一致 */
const REVEAL_HIDE_MS = 30_000;
/** 删除撤销窗口 */
const UNDO_WINDOW_MS = 5_000;

type Draft = {
  id?: string;
  category: Category;
  title: string;
  username: string;
  password: string;
  notes: string;
  tags: string;
  favorite: boolean;
  url: string;
  host: string;
  port: string;
  protocol: string;
  auth_type: string;
  engine: string;
  database: string;
  custom_fields: CustomField[];
  totp: string;
};

function emptyDraft(): Draft {
  return {
    category: "website",
    title: "",
    username: "",
    password: "",
    notes: "",
    tags: "",
    favorite: false,
    url: "",
    host: "",
    port: "",
    protocol: "",
    auth_type: "",
    engine: "",
    database: "",
    custom_fields: [],
    totp: "",
  };
}

/** 把已保存的 TOTP 还原成可编辑文本：默认参数下直接用密钥，否则还原成 otpauth URI */
function totpToInput(totp: TotpConfig | null): string {
  if (!totp) return "";
  const isDefault =
    totp.period === 30 && totp.digits === 6 && totp.algorithm === "sha1" && !totp.issuer && !totp.account;
  if (isDefault) return totp.secret;

  const params = new URLSearchParams({
    secret: totp.secret,
    period: String(totp.period),
    digits: String(totp.digits),
    algorithm: totp.algorithm.toUpperCase(),
  });
  if (totp.issuer) params.set("issuer", totp.issuer);
  const label = [totp.issuer, totp.account].filter(Boolean).join(":") || "totp";
  return `otpauth://totp/${encodeURIComponent(label)}?${params.toString()}`;
}

function toDraft(detail: EntryDetail): Draft {
  return {
    id: detail.id,
    category: detail.category,
    title: detail.title,
    username: detail.username ?? "",
    password: detail.password,
    notes: detail.notes,
    tags: detail.tags.join(", "),
    favorite: detail.favorite,
    url: detail.url ?? "",
    host: detail.host ?? "",
    port: detail.port ? String(detail.port) : "",
    protocol: detail.protocol ?? "",
    auth_type: detail.auth_type ?? "",
    engine: detail.engine ?? "",
    database: detail.database ?? "",
    custom_fields: detail.custom_fields,
    totp: totpToInput(detail.totp),
  };
}

function toInput(draft: Draft): EntryInput {
  const port = draft.port.trim() ? Number(draft.port.trim()) : null;
  return {
    id: draft.id,
    category: draft.category,
    title: draft.title,
    username: draft.username,
    password: draft.password,
    notes: draft.notes,
    tags: draft.tags
      .split(/[,，]/)
      .map((tag) => tag.trim())
      .filter(Boolean),
    favorite: draft.favorite,
    url: draft.url,
    host: draft.host,
    port: port !== null && Number.isFinite(port) ? port : null,
    protocol: draft.protocol,
    auth_type: draft.auth_type,
    engine: draft.engine,
    database: draft.database,
    custom_fields: draft.custom_fields.filter((field) => field.key.trim() !== ""),
    totp: draft.totp.trim() === "" ? null : draft.totp.trim(),
  };
}

type EntryGroup = {
  key: string;
  title: string;
  entries: EntryView[];
};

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

/** 纯渲染层聚合：先由后端完成搜索/分类/标签/收藏过滤，再按标题分组 */
function groupEntries(entries: EntryView[]): EntryGroup[] {
  const groups = new Map<string, EntryGroup>();
  for (const entry of entries) {
    const title = entry.title.trim();
    const key = title.toLocaleLowerCase();
    const existing = groups.get(key);
    if (existing) {
      existing.entries.push(entry);
    } else {
      groups.set(key, { key, title, entries: [entry] });
    }
  }
  return Array.from(groups.values());
}

function unique<T>(items: T[]): T[] {
  return Array.from(new Set(items));
}

/** 虚拟列表阈值：超过后只渲染视口附近的行 */
const VIRTUAL_THRESHOLD = 120;
// 行高按实际布局实测校准：分组头 46px；无 TOTP 的条目 106px；带 TOTP 的条目 126px
const GROUP_ROW_HEIGHT = 46;
const ENTRY_ROW_HEIGHT = 106;
const ENTRY_ROW_HEIGHT_TOTP = 126;
const VIRTUAL_OVERSCAN = 4;

type FlatRow =
  | {
      kind: "group";
      key: string;
      title: string;
      count: number;
      multiple: boolean;
      collapsed: boolean;
      tags: string[];
      categories: Category[];
    }
  | { kind: "entry"; key: string; entry: EntryView };

function buildRows(groups: EntryGroup[], collapsed: Record<string, boolean>): FlatRow[] {
  const rows: FlatRow[] = [];
  for (const group of groups) {
    const multiple = group.entries.length > 1;
    const isCollapsed = multiple && collapsed[group.key] === true;
    rows.push({
      kind: "group",
      key: `g:${group.key}`,
      title: group.title,
      count: group.entries.length,
      multiple,
      collapsed: isCollapsed,
      tags: unique(group.entries.flatMap((entry) => entry.tags)),
      categories: unique(group.entries.map((entry) => entry.category)),
    });
    if (isCollapsed) continue;
    for (const entry of group.entries) {
      rows.push({ kind: "entry", key: `e:${entry.id}`, entry });
    }
  }
  return rows;
}

function rowHeight(row: FlatRow): number {
  if (row.kind === "group") return GROUP_ROW_HEIGHT;
  return row.entry.has_totp ? ENTRY_ROW_HEIGHT_TOTP : ENTRY_ROW_HEIGHT;
}

type GroupHeadProps = {
  title: string;
  count: number;
  multiple: boolean;
  collapsed: boolean;
  tags: string[];
  categories: Category[];
  onToggle: (key: string, collapsed: boolean) => void;
  groupKey: string;
};

function GroupHead({
  title,
  count,
  multiple,
  collapsed,
  tags,
  categories,
  onToggle,
  groupKey,
}: GroupHeadProps) {
  return (
    <div className="group__head">
      {multiple ? (
        <button
          type="button"
          className="group__toggle"
          aria-expanded={!collapsed}
          aria-label={collapsed ? "展开账号" : "收起账号"}
          onClick={() => onToggle(groupKey, !collapsed)}
        >
          <ChevronIcon size={15} />
        </button>
      ) : (
        <span className="group__spacer" aria-hidden="true" />
      )}
      <h3 className="group__title">{title}</h3>
      <div className="group__chips">
        {categories.map((item) => (
          <span key={item} className="chip">
            {CATEGORY_LABELS[item]}
          </span>
        ))}
        {tags.map((item) => (
          <span key={item} className="chip chip--tag">
            {item}
          </span>
        ))}
      </div>
      <span className="group__fill" aria-hidden="true" />
      {multiple && <span className="count">{count} 个账号</span>}
    </div>
  );
}

type EntryRowProps = {
  entry: EntryView;
  revealedPassword?: string;
  confirming: boolean;
  busy: boolean;
  onToggleFavorite: (entry: EntryView) => void;
  onCopyText: (text: string | null, label: string) => void;
  onReveal: (id: string, isOpen: boolean) => void;
  onCopyPassword: (id: string) => void;
  onEdit: (id: string) => void;
  onAskDelete: (id: string) => void;
  onCancelDelete: () => void;
  onDelete: (id: string) => void;
  onFlash: (text: string) => void;
};

/** 行级 memo：显示/复制某一个条目的密码时，其它行不参与重渲染 */
const EntryRow = memo(function EntryRow({
  entry,
  revealedPassword,
  confirming,
  busy,
  onToggleFavorite,
  onCopyText,
  onReveal,
  onCopyPassword,
  onEdit,
  onAskDelete,
  onCancelDelete,
  onDelete,
  onFlash,
}: EntryRowProps) {
  const isRevealed = revealedPassword !== undefined;
  return (
    <li className="account">
      <button
        type="button"
        className={entry.favorite ? "star-btn star-btn--on" : "star-btn"}
        aria-label={entry.favorite ? "取消收藏" : "设为收藏"}
        aria-pressed={entry.favorite}
        onClick={() => onToggleFavorite(entry)}
      >
        <StarIcon size={15} filled={entry.favorite} />
      </button>

      <div className="account__main">
        <div className="account__line">
          <span className={entry.username ? "account__user" : "account__user account__user--empty"}>
            {entry.username || "未填写账号"}
          </span>
          {entry.username && (
            <button
              type="button"
              className="icon-btn"
              aria-label="复制账号"
              title="复制账号"
              onClick={() => onCopyText(entry.username, "账号")}
            >
              <CopyIcon size={12} />
            </button>
          )}
          {entry.url && (
            <span className="account__url" title={entry.url}>
              {entry.url}
            </span>
          )}
          {entry.url && (
            <button
              type="button"
              className="icon-btn"
              aria-label="复制网址"
              title="复制网址"
              onClick={() => onCopyText(entry.url, "网址")}
            >
              <CopyIcon size={12} />
            </button>
          )}
        </div>

        <div className="account__secret">
          <code className={isRevealed ? "is-open" : undefined}>
            {revealedPassword ?? "••••••••"}
          </code>
          <button
            type="button"
            className="btn btn--tiny btn--quiet"
            onClick={() => onReveal(entry.id, isRevealed)}
          >
            {isRevealed ? <EyeOffIcon size={13} /> : <EyeIcon size={13} />}
            {isRevealed ? "隐藏" : "显示"}
          </button>
          <button
            type="button"
            className="btn btn--tiny btn--quiet"
            onClick={() => onCopyPassword(entry.id)}
          >
            <CopyIcon size={13} />
            复制
          </button>
        </div>

        {(entry.host || entry.notes_preview || entry.attachment_count > 0) && (
          <div className="account__meta">
            {entry.host && <span>{entry.host}</span>}
            {entry.attachment_count > 0 && (
              <span className="chip">{entry.attachment_count} 个附件</span>
            )}
            {entry.notes_preview && <span className="entry__notes">{entry.notes_preview}</span>}
          </div>
        )}

        {entry.has_totp && (
          <div className="account__totp">
            <span className="account__totp-label">TOTP</span>
            <TotpBadge entryId={entry.id} onFlash={onFlash} />
          </div>
        )}
      </div>

      <div className="account__actions">
        <button type="button" className="btn btn--tiny btn--ghost" onClick={() => onEdit(entry.id)}>
          <PencilIcon size={13} />
          编辑
        </button>
        {confirming ? (
          <>
            <button
              type="button"
              className="btn btn--tiny btn--danger"
              disabled={busy}
              onClick={() => onDelete(entry.id)}
            >
              确认删除
            </button>
            <button type="button" className="btn btn--tiny btn--quiet" onClick={onCancelDelete}>
              取消
            </button>
          </>
        ) : (
          <button
            type="button"
            className="btn btn--tiny btn--quiet"
            onClick={() => onAskDelete(entry.id)}
          >
            <TrashIcon size={13} />
            删除
          </button>
        )}
      </div>
    </li>
  );
});

function EntryManager({ onChanged }: { onChanged: () => void }) {
  const [entries, setEntries] = useState<EntryView[]>([]);
  const [tags, setTags] = useState<string[]>([]);
  const [query, setQuery] = useState("");
  /** 输入防抖后的查询词：避免每敲一个字符就 invoke 一次后端搜索 */
  const [debouncedQuery, setDebouncedQuery] = useState("");
  const [category, setCategory] = useState<string>("all");
  const [tag, setTag] = useState<string>("all");
  const [favoriteOnly, setFavoriteOnly] = useState(false);
  const [revealed, setRevealed] = useState<Record<string, string>>({});
  const [collapsed, setCollapsed] = useState<Record<string, boolean>>({});
  const [editing, setEditing] = useState<Draft | null>(null);
  const [confirmDelete, setConfirmDelete] = useState<string | null>(null);
  const [undo, setUndo] = useState<EntryDetail | null>(null);
  const [message, setMessage] = useState("");
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const [attachments, setAttachments] = useState<AttachmentMeta[]>([]);
  const [history, setHistory] = useState<HistoryItem[] | null>(null);
  const [duplicates, setDuplicates] = useState<DuplicateGroup[] | null>(null);
  const [scrollTop, setScrollTop] = useState(0);
  const [viewportHeight, setViewportHeight] = useState(480);

  const revealTimers = useRef<Record<string, number>>({});
  const undoTimer = useRef<number | null>(null);
  const groupsRef = useRef<HTMLDivElement | null>(null);
  const tagsLoaded = useRef(false);

  useEffect(() => {
    const timer = window.setTimeout(() => setDebouncedQuery(query), 150);
    return () => window.clearTimeout(timer);
  }, [query]);

  const clearRevealTimer = useCallback((id: string) => {
    const timer = revealTimers.current[id];
    if (timer) {
      window.clearTimeout(timer);
      delete revealTimers.current[id];
    }
  }, []);

  const clearUndoTimer = useCallback(() => {
    if (undoTimer.current !== null) {
      window.clearTimeout(undoTimer.current);
      undoTimer.current = null;
    }
  }, []);

  useEffect(() => {
    return () => {
      Object.keys(revealTimers.current).forEach((id) => clearRevealTimer(id));
      clearUndoTimer();
    };
  }, [clearRevealTimer, clearUndoTimer]);

  const refresh = useCallback(
    async (withTags = false) => {
      try {
        const list = await searchEntries({
          query: debouncedQuery,
          category,
          tag,
          favoriteOnly,
        });
        setEntries(list);
        // 标签集合只在增删改后刷新，搜索打字时不再重复拉取
        if (withTags || !tagsLoaded.current) {
          tagsLoaded.current = true;
          setTags(await allTags());
        }
        Object.keys(revealTimers.current).forEach((id) => clearRevealTimer(id));
        setRevealed({});
      } catch (err) {
        setError(String(err));
      }
    },
    [debouncedQuery, category, tag, favoriteOnly, clearRevealTimer],
  );

  useEffect(() => {
    void refresh();
    // 过滤条件变化后回到列表顶部
    if (groupsRef.current) groupsRef.current.scrollTop = 0;
    setScrollTop(0);
  }, [refresh]);

  const groups = useMemo(() => groupEntries(entries), [entries]);

  const summary = useMemo(() => {
    const favorites = entries.filter((entry) => entry.favorite).length;
    return `${entries.length} 条结果 · ${groups.length} 个标题 · ${favorites} 条收藏`;
  }, [entries, groups]);

  // ---------- 虚拟列表 ----------
  const rows = useMemo(() => buildRows(groups, collapsed), [groups, collapsed]);
  const virtual = rows.length > VIRTUAL_THRESHOLD;
  const offsets = useMemo(() => {
    const acc = new Array<number>(rows.length + 1);
    acc[0] = 0;
    for (let i = 0; i < rows.length; i += 1) acc[i + 1] = acc[i] + rowHeight(rows[i]);
    return acc;
  }, [rows]);
  const totalHeight = offsets[rows.length] ?? 0;

  const range = useMemo(() => {
    if (!virtual) return { start: 0, end: rows.length };
    let lo = 0;
    let hi = rows.length;
    while (lo < hi) {
      const mid = (lo + hi) >> 1;
      if (offsets[mid + 1] <= scrollTop) lo = mid + 1;
      else hi = mid;
    }
    const bottom = scrollTop + viewportHeight;
    let end = lo;
    while (end < rows.length && offsets[end] < bottom) end += 1;
    return {
      start: Math.max(0, lo - VIRTUAL_OVERSCAN),
      end: Math.min(rows.length, end + VIRTUAL_OVERSCAN),
    };
  }, [virtual, rows.length, offsets, scrollTop, viewportHeight]);

  const visibleRows = useMemo(
    () => (virtual ? rows.slice(range.start, range.end) : rows),
    [virtual, rows, range],
  );

  useEffect(() => {
    const el = groupsRef.current;
    if (!el) return;
    const sync = () => setViewportHeight(el.clientHeight || 480);
    sync();
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(sync);
    observer.observe(el);
    return () => observer.disconnect();
  }, [virtual]);

  const handleScroll = useCallback((event: UIEvent<HTMLDivElement>) => {
    setScrollTop(event.currentTarget.scrollTop);
  }, []);

  const handleToggleGroup = useCallback((key: string, nextCollapsed: boolean) => {
    setCollapsed((prev) => ({ ...prev, [key]: nextCollapsed }));
  }, []);

  const flash = useCallback((text: string) => {
    setMessage(text);
    window.setTimeout(() => setMessage(""), 2000);
  }, []);

  const handleReveal = useCallback(
    async (id: string, isOpen: boolean) => {
      if (isOpen) {
        clearRevealTimer(id);
        setRevealed((prev) => {
          const next = { ...prev };
          delete next[id];
          return next;
        });
        return;
      }
      try {
        const password = await revealEntryPassword(id);
        setRevealed((prev) => ({ ...prev, [id]: password }));
        clearRevealTimer(id);
        // 30 秒后自动重新隐藏，与剪贴板清空策略一致
        revealTimers.current[id] = window.setTimeout(() => {
          setRevealed((prev) => {
            const next = { ...prev };
            delete next[id];
            return next;
          });
          delete revealTimers.current[id];
        }, REVEAL_HIDE_MS);
      } catch (err) {
        setError(String(err));
      }
    },
    [clearRevealTimer],
  );

  const handleCopy = useCallback(
    async (id: string) => {
      try {
        await copyEntryPassword(id);
        flash("密码已复制，30 秒后自动清空");
      } catch (err) {
        setError(String(err));
      }
    },
    [flash],
  );

  const handleCopyText = useCallback(
    async (text: string | null, label: string) => {
      if (!text) return;
      try {
        await copySecret(text);
        flash(`${label}已复制，30 秒后自动清空`);
      } catch (err) {
        setError(String(err));
      }
    },
    [flash],
  );

  const handleToggleFavorite = useCallback(
    async (entry: EntryView) => {
      try {
        await setFavorite(entry.id, !entry.favorite);
        await refresh(true);
        onChanged();
      } catch (err) {
        setError(String(err));
      }
    },
    [refresh, onChanged],
  );

  const handleEdit = useCallback(async (id: string) => {
    try {
      const detail = await getEntry(id);
      setEditing(toDraft(detail));
      setHistory(null);
      setAttachments(await listAttachments(id));
      setError("");
    } catch (err) {
      setError(String(err));
    }
  }, []);

  const startNewEntry = () => {
    setEditing(emptyDraft());
    setAttachments([]);
    setHistory(null);
    setError("");
  };

  const reloadAttachments = async (entryId: string) => {
    try {
      setAttachments(await listAttachments(entryId));
    } catch (err) {
      setError(String(err));
    }
  };

  const handleAddAttachment = async (kind: AttachmentKind) => {
    if (!editing?.id) return;
    const picked = await open({
      title: kind === "private_key" ? "选择私钥文件" : "选择附件",
      multiple: false,
      directory: false,
    });
    if (typeof picked !== "string") return;
    setBusy(true);
    try {
      await addAttachment({ entryId: editing.id, source: picked, kind });
      await reloadAttachments(editing.id);
      await refresh(true);
      onChanged();
      flash(kind === "private_key" ? "私钥已加密存入库中" : "附件已加密存入库中");
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  };

  const handleExportAttachment = async (item: AttachmentMeta) => {
    const dest = await save({ title: "导出附件", defaultPath: item.name });
    if (typeof dest !== "string") return;
    setBusy(true);
    try {
      const bytes = await exportAttachment(item.id, dest);
      flash(`已导出 ${item.name}（${formatBytes(bytes)}）`);
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  };

  const handleDeleteAttachment = async (item: AttachmentMeta) => {
    setBusy(true);
    try {
      await deleteAttachment(item.id);
      if (editing?.id) await reloadAttachments(editing.id);
      await refresh(true);
      onChanged();
      flash(`已删除附件 ${item.name}`);
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  };

  const handleOpenHistory = async () => {
    if (!editing?.id) return;
    try {
      setHistory(await entryPasswordHistory(editing.id));
    } catch (err) {
      setError(String(err));
    }
  };

  const handleCheckDuplicates = async () => {
    try {
      setDuplicates(await duplicatePasswords());
      setError("");
    } catch (err) {
      setError(String(err));
    }
  };

  const handleSubmit = async (event: FormEvent) => {
    event.preventDefault();
    if (!editing) return;
    if (!editing.title.trim()) {
      setError("标题不能为空");
      return;
    }
    setBusy(true);
    try {
      await saveEntry(toInput(editing));
      setEditing(null);
      setError("");
      await refresh(true);
      onChanged();
      flash("已保存并重新加密写入");
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  };

  const handleDelete = useCallback(
    async (id: string) => {
      setBusy(true);
      try {
        // 删除前先取完整明细，撤销时按原 id 原样写回
        const detail = await getEntry(id);
        await deleteEntry(id);
        setConfirmDelete(null);
        setUndo(detail);
        clearUndoTimer();
        undoTimer.current = window.setTimeout(() => setUndo(null), UNDO_WINDOW_MS);
        await refresh(true);
        onChanged();
      } catch (err) {
        setError(String(err));
      } finally {
        setBusy(false);
      }
    },
    [refresh, onChanged, clearUndoTimer],
  );

  const handleCancelDelete = useCallback(() => setConfirmDelete(null), []);

  const handleUndoDelete = async () => {
    if (!undo) return;
    setBusy(true);
    try {
      await saveEntry(toInput(toDraft(undo)));
      setUndo(null);
      clearUndoTimer();
      await refresh(true);
      onChanged();
      flash("已恢复删除的条目");
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  };

  const handleGeneratePassword = () => {
    const config = loadGeneratorConfig();
    const issue = checkCharOptions(config.options, config.symbolChars);
    if (issue) {
      setError(`随机密码设置不可用：${issue}`);
      return;
    }
    const next = generatePassword(
      config.length,
      config.options,
      normalizeSymbols(config.symbolChars),
    );
    if (!next) {
      setError("随机密码设置里没有可用的字符");
      return;
    }
    updateDraft({ password: next });
  };

  const updateDraft = (patch: Partial<Draft>) => {
    setEditing((prev) => (prev ? { ...prev, ...patch } : prev));
  };

  return (
    <section className="card entries" aria-labelledby="entries-title">
      <div className="entries__head">
        <h2 id="entries-title">
          条目
          <span className="count">{entries.length}</span>
        </h2>
        <button type="button" className="btn btn--primary" onClick={startNewEntry}>
          <PlusIcon size={14} />
          新建条目
        </button>
      </div>

      <div className="toolbar">
        <div className="search">
          <SearchIcon size={15} />
          <input
            type="search"
            value={query}
            placeholder="搜索标题 / 账号 / 网址 / 主机 / 标签 / 备注"
            onChange={(event) => setQuery(event.currentTarget.value)}
          />
        </div>
        <select
          value={category}
          aria-label="按分类筛选"
          onChange={(event) => setCategory(event.currentTarget.value)}
        >
          <option value="all">全部分类</option>
          {CATEGORIES.map((item) => (
            <option key={item} value={item}>
              {CATEGORY_LABELS[item]}
            </option>
          ))}
        </select>
        <select
          value={tag}
          aria-label="按标签筛选"
          onChange={(event) => setTag(event.currentTarget.value)}
        >
          <option value="all">全部标签</option>
          {tags.map((item) => (
            <option key={item} value={item}>
              {item}
            </option>
          ))}
        </select>
        <label className="check check--inline">
          <input
            type="checkbox"
            checked={favoriteOnly}
            onChange={(event) => setFavoriteOnly(event.currentTarget.checked)}
          />
          只看收藏
        </label>
        <button type="button" className="btn btn--ghost btn--tiny" onClick={handleCheckDuplicates}>
          重复密码检测
        </button>
      </div>

      <p className="entries__summary">{summary}</p>

      {message && <p className="notice">{message}</p>}
      {error && (
        <p className="alert" role="alert">
          {error}
        </p>
      )}

      <div
        className={virtual ? "entry-groups entry-groups--virtual" : "entry-groups"}
        ref={groupsRef}
        onScroll={virtual ? handleScroll : undefined}
      >
        {groups.length === 0 && <div className="entry-empty">还没有匹配的条目</div>}
        {!virtual &&
          groups.map((group) => {
          const multiple = group.entries.length > 1;
          const isCollapsed = multiple && collapsed[group.key] === true;
          const groupTags = unique(group.entries.flatMap((entry) => entry.tags));
          const groupCategories = unique(group.entries.map((entry) => entry.category));
          return (
            <section
              key={group.key}
              className="entry-group"
              aria-label={`${group.title}（${group.entries.length} 个账号）`}
            >
              <div className="group__head">
                {multiple ? (
                  <button
                    type="button"
                    className="group__toggle"
                    aria-expanded={!isCollapsed}
                    aria-label={isCollapsed ? "展开账号" : "收起账号"}
                    onClick={() =>
                      setCollapsed((prev) => ({ ...prev, [group.key]: !isCollapsed }))
                    }
                  >
                    <ChevronIcon size={15} />
                  </button>
                ) : (
                  <span className="group__spacer" aria-hidden="true" />
                )}
                <h3 className="group__title">{group.title}</h3>
                <div className="group__chips">
                  {groupCategories.map((item) => (
                    <span key={item} className="chip">
                      {CATEGORY_LABELS[item]}
                    </span>
                  ))}
                  {groupTags.map((item) => (
                    <span key={item} className="chip chip--tag">
                      {item}
                    </span>
                  ))}
                </div>
                <span className="group__fill" aria-hidden="true" />
                {multiple && <span className="count">{group.entries.length} 个账号</span>}
              </div>

              {!isCollapsed && (
                <ul className="accounts">
                  {group.entries.map((entry) => {
                    const isRevealed = revealed[entry.id] !== undefined;
                    return (
                      <li key={entry.id} className="account">
                        <button
                          type="button"
                          className={entry.favorite ? "star-btn star-btn--on" : "star-btn"}
                          aria-label={entry.favorite ? "取消收藏" : "设为收藏"}
                          aria-pressed={entry.favorite}
                          onClick={() => handleToggleFavorite(entry)}
                        >
                          <StarIcon size={15} filled={entry.favorite} />
                        </button>

                        <div className="account__main">
                          <div className="account__line">
                            <span
                              className={
                                entry.username ? "account__user" : "account__user account__user--empty"
                              }
                            >
                              {entry.username || "未填写账号"}
                            </span>
                            {entry.username && (
                              <button
                                type="button"
                                className="icon-btn"
                                aria-label="复制账号"
                                title="复制账号"
                                onClick={() => handleCopyText(entry.username, "账号")}
                              >
                                <CopyIcon size={12} />
                              </button>
                            )}
                            {entry.url && (
                              <span className="account__url" title={entry.url}>
                                {entry.url}
                              </span>
                            )}
                            {entry.url && (
                              <button
                                type="button"
                                className="icon-btn"
                                aria-label="复制网址"
                                title="复制网址"
                                onClick={() => handleCopyText(entry.url, "网址")}
                              >
                                <CopyIcon size={12} />
                              </button>
                            )}
                          </div>

                          <div className="account__secret">
                            <code className={isRevealed ? "is-open" : undefined}>
                              {revealed[entry.id] ?? "••••••••"}
                            </code>
                            <button
                              type="button"
                              className="btn btn--tiny btn--quiet"
                              onClick={() => handleReveal(entry.id, isRevealed)}
                            >
                              {isRevealed ? <EyeOffIcon size={13} /> : <EyeIcon size={13} />}
                              {isRevealed ? "隐藏" : "显示"}
                            </button>
                            <button
                              type="button"
                              className="btn btn--tiny btn--quiet"
                              onClick={() => handleCopy(entry.id)}
                            >
                              <CopyIcon size={13} />
                              复制
                            </button>
                          </div>

                          {(entry.host || entry.notes_preview || entry.attachment_count > 0) && (
                            <div className="account__meta">
                              {entry.host && <span>{entry.host}</span>}
                              {entry.attachment_count > 0 && (
                                <span className="chip">{entry.attachment_count} 个附件</span>
                              )}
                              {entry.notes_preview && (
                                <span className="entry__notes">{entry.notes_preview}</span>
                              )}
                            </div>
                          )}

                          {entry.has_totp && (
                            <div className="account__totp">
                              <span className="account__totp-label">TOTP</span>
                              <TotpBadge entryId={entry.id} onFlash={flash} />
                            </div>
                          )}
                        </div>

                        <div className="account__actions">
                          <button
                            type="button"
                            className="btn btn--tiny btn--ghost"
                            onClick={() => handleEdit(entry.id)}
                          >
                            <PencilIcon size={13} />
                            编辑
                          </button>
                          {confirmDelete === entry.id ? (
                            <>
                              <button
                                type="button"
                                className="btn btn--tiny btn--danger"
                                disabled={busy}
                                onClick={() => handleDelete(entry.id)}
                              >
                                确认删除
                              </button>
                              <button
                                type="button"
                                className="btn btn--tiny btn--quiet"
                                onClick={() => setConfirmDelete(null)}
                              >
                                取消
                              </button>
                            </>
                          ) : (
                            <button
                              type="button"
                              className="btn btn--tiny btn--quiet"
                              onClick={() => setConfirmDelete(entry.id)}
                            >
                              <TrashIcon size={13} />
                              删除
                            </button>
                          )}
                        </div>
                      </li>
                    );
                  })}
                </ul>
              )}
            </section>
          );
        })}

        {virtual && (
          <div className="vgroups" style={{ height: totalHeight }}>
            {visibleRows.map((row, index) => {
              const top = offsets[range.start + index];
              if (row.kind === "group") {
                return (
                  <div
                    key={row.key}
                    className="vrow vrow--group"
                    style={{ top, height: GROUP_ROW_HEIGHT }}
                  >
                    <GroupHead
                      title={row.title}
                      count={row.count}
                      multiple={row.multiple}
                      collapsed={row.collapsed}
                      tags={row.tags}
                      categories={row.categories}
                      groupKey={row.key.slice(2)}
                      onToggle={handleToggleGroup}
                    />
                  </div>
                );
              }
              return (
                <div key={row.key} className="vrow" style={{ top, height: rowHeight(row) }}>
                  <ul className="accounts">
                    <EntryRow
                      entry={row.entry}
                      revealedPassword={revealed[row.entry.id]}
                      confirming={confirmDelete === row.entry.id}
                      busy={busy}
                      onToggleFavorite={handleToggleFavorite}
                      onCopyText={handleCopyText}
                      onReveal={handleReveal}
                      onCopyPassword={handleCopy}
                      onEdit={handleEdit}
                      onAskDelete={setConfirmDelete}
                      onCancelDelete={handleCancelDelete}
                      onDelete={handleDelete}
                      onFlash={flash}
                    />
                  </ul>
                </div>
              );
            })}
          </div>
        )}
      </div>

      {undo && (
        <div className="undo-bar" role="status">
          <span className="undo-bar__text">已删除「{undo.title}」</span>
          <button
            type="button"
            className="undo-bar__action"
            onClick={handleUndoDelete}
            disabled={busy}
          >
            <UndoIcon size={13} /> 撤销
          </button>
          <button
            type="button"
            className="undo-bar__close"
            aria-label="关闭撤销提示"
            onClick={() => {
              setUndo(null);
              clearUndoTimer();
            }}
          >
            ×
          </button>
        </div>
      )}

      {editing && (
        <div className="modal" role="dialog" aria-modal="true" aria-labelledby="entry-form-title">
          <form className="card modal__card" onSubmit={handleSubmit}>
            <div className="modal__head">
              <h2 id="entry-form-title">{editing.id ? "编辑条目" : "新建条目"}</h2>
            </div>

            <div className="grid2">
              <label className="field">
                <span>分类</span>
                <select
                  value={editing.category}
                  onChange={(event) =>
                    updateDraft({ category: event.currentTarget.value as Category })
                  }
                >
                  {CATEGORIES.map((item) => (
                    <option key={item} value={item}>
                      {CATEGORY_LABELS[item]}
                    </option>
                  ))}
                </select>
              </label>
              <label className="field">
                <span>标题</span>
                <input
                  value={editing.title}
                  onChange={(event) => updateDraft({ title: event.currentTarget.value })}
                  placeholder="例如 GitHub"
                />
              </label>
            </div>

            <div className="grid2">
              <label className="field">
                <span>账号</span>
                <input
                  value={editing.username}
                  onChange={(event) => updateDraft({ username: event.currentTarget.value })}
                />
              </label>
              <div className="field">
                <span id="entry-password-label">密码</span>
                <div className="field__row">
                  <input
                    type="text"
                    aria-labelledby="entry-password-label"
                    value={editing.password}
                    onChange={(event) => updateDraft({ password: event.currentTarget.value })}
                  />
                  <button
                    type="button"
                    className="btn btn--ghost"
                    onClick={handleGeneratePassword}
                    title="按随机密码页签的当前参数生成"
                  >
                    <RefreshIcon size={14} />
                    生成
                  </button>
                </div>
              </div>
            </div>

            <label className="field">
              <span>TOTP 密钥（可选）</span>
              <input
                value={editing.totp}
                onChange={(event) => updateDraft({ totp: event.currentTarget.value })}
                placeholder="otpauth://totp/... 或纯 Base32 密钥"
                spellCheck={false}
              />
              <span className="field__hint">
                支持粘贴 otpauth 链接或 Base32 密钥；保存后条目列表会显示 6 位动态码与剩余秒数。
              </span>
            </label>

            {editing.category === "website" && (
              <label className="field">
                <span>网址</span>
                <input
                  value={editing.url}
                  onChange={(event) => updateDraft({ url: event.currentTarget.value })}
                  placeholder="https://example.com"
                />
              </label>
            )}

            {editing.category === "server" && (
              <div className="grid3">
                <label className="field">
                  <span>主机</span>
                  <input
                    value={editing.host}
                    onChange={(event) => updateDraft({ host: event.currentTarget.value })}
                  />
                </label>
                <label className="field">
                  <span>端口</span>
                  <input
                    value={editing.port}
                    onChange={(event) => updateDraft({ port: event.currentTarget.value })}
                    placeholder="22"
                  />
                </label>
                <label className="field">
                  <span>协议</span>
                  <select
                    value={editing.protocol}
                    onChange={(event) => updateDraft({ protocol: event.currentTarget.value })}
                  >
                    <option value="">未指定</option>
                    <option value="ssh">SSH</option>
                    <option value="rdp">RDP</option>
                    <option value="vnc">VNC</option>
                    <option value="sftp">SFTP</option>
                  </select>
                </label>
              </div>
            )}

            {editing.category === "server" && (
              <label className="field">
                <span>认证方式</span>
                <select
                  value={editing.auth_type}
                  onChange={(event) => updateDraft({ auth_type: event.currentTarget.value })}
                >
                  <option value="">未指定</option>
                  <option value="password">密码</option>
                  <option value="private_key">私钥</option>
                </select>
              </label>
            )}

            {editing.category === "database" && (
              <div className="grid2">
                <label className="field">
                  <span>引擎</span>
                  <select
                    value={editing.engine}
                    onChange={(event) => updateDraft({ engine: event.currentTarget.value })}
                  >
                    <option value="">未指定</option>
                    <option value="mysql">MySQL</option>
                    <option value="postgres">PostgreSQL</option>
                    <option value="sqlserver">SQL Server</option>
                    <option value="mongodb">MongoDB</option>
                    <option value="redis">Redis</option>
                  </select>
                </label>
                <label className="field">
                  <span>数据库名</span>
                  <input
                    value={editing.database}
                    onChange={(event) => updateDraft({ database: event.currentTarget.value })}
                  />
                </label>
              </div>
            )}

            {editing.category === "database" && (
              <div className="grid2">
                <label className="field">
                  <span>主机</span>
                  <input
                    value={editing.host}
                    onChange={(event) => updateDraft({ host: event.currentTarget.value })}
                  />
                </label>
                <label className="field">
                  <span>端口</span>
                  <input
                    value={editing.port}
                    onChange={(event) => updateDraft({ port: event.currentTarget.value })}
                    placeholder="3306"
                  />
                </label>
              </div>
            )}

            <label className="field">
              <span>标签（逗号分隔）</span>
              <input
                value={editing.tags}
                onChange={(event) => updateDraft({ tags: event.currentTarget.value })}
                placeholder="工作, 生产"
              />
            </label>

            <label className="field">
              <span>备注</span>
              <textarea
                rows={3}
                value={editing.notes}
                onChange={(event) => updateDraft({ notes: event.currentTarget.value })}
              />
            </label>

            <div className="custom-fields">
              <div className="custom-fields__head">
                <span>自定义字段</span>
                <button
                  type="button"
                  className="btn btn--tiny btn--ghost"
                  onClick={() =>
                    updateDraft({
                      custom_fields: [...editing.custom_fields, { key: "", value: "", secret: false }],
                    })
                  }
                >
                  添加
                </button>
              </div>
              {editing.custom_fields.map((field, index) => (
                <div key={index} className="custom-fields__row">
                  <input
                    value={field.key}
                    placeholder="名称"
                    onChange={(event) => {
                      const next = [...editing.custom_fields];
                      next[index] = { ...field, key: event.currentTarget.value };
                      updateDraft({ custom_fields: next });
                    }}
                  />
                  <input
                    type={field.secret ? "password" : "text"}
                    value={field.value}
                    placeholder="值"
                    onChange={(event) => {
                      const next = [...editing.custom_fields];
                      next[index] = { ...field, value: event.currentTarget.value };
                      updateDraft({ custom_fields: next });
                    }}
                  />
                  <label className="check check--inline">
                    <input
                      type="checkbox"
                      checked={field.secret}
                      onChange={(event) => {
                        const next = [...editing.custom_fields];
                        next[index] = { ...field, secret: event.currentTarget.checked };
                        updateDraft({ custom_fields: next });
                      }}
                    />
                    隐藏
                  </label>
                  <button
                    type="button"
                    className="btn btn--tiny btn--quiet"
                    onClick={() =>
                      updateDraft({
                        custom_fields: editing.custom_fields.filter((_, i) => i !== index),
                      })
                    }
                  >
                    移除
                  </button>
                </div>
              ))}
            </div>

            <div className="attachments">
              <div className="custom-fields__head">
                <span>附件与私钥（单文件 ≤ 10 MiB，加密存库）</span>
                {editing.id && (
                  <div className="attachments__actions">
                    <button
                      type="button"
                      className="btn btn--tiny btn--ghost"
                      onClick={() => handleAddAttachment("file")}
                      disabled={busy}
                    >
                      添加附件
                    </button>
                    <button
                      type="button"
                      className="btn btn--tiny btn--ghost"
                      onClick={() => handleAddAttachment("private_key")}
                      disabled={busy}
                    >
                      添加私钥
                    </button>
                  </div>
                )}
              </div>
              {!editing.id && <p className="muted">新条目保存后才能添加附件。</p>}
              {editing.id && attachments.length === 0 && <p className="muted">暂无附件</p>}
              {attachments.length > 0 && (
                <ul className="attachments__list">
                  {attachments.map((item) => (
                    <li key={item.id} className="attachments__item">
                      <span className="attachments__name" title={item.name}>
                        {item.name}
                      </span>
                      <span className="chip">{item.kind === "private_key" ? "私钥" : "文件"}</span>
                      <span className="muted">{formatBytes(item.size)}</span>
                      <button
                        type="button"
                        className="btn btn--tiny btn--quiet"
                        onClick={() => handleExportAttachment(item)}
                        disabled={busy}
                      >
                        导出
                      </button>
                      <button
                        type="button"
                        className="btn btn--tiny btn--quiet"
                        onClick={() => handleDeleteAttachment(item)}
                        disabled={busy}
                      >
                        删除
                      </button>
                    </li>
                  ))}
                </ul>
              )}
            </div>

            {editing.id && (
              <div className="history">
                <div className="custom-fields__head">
                  <span>密码历史（保留最近 5 条旧密码）</span>
                  <button
                    type="button"
                    className="btn btn--tiny btn--ghost"
                    onClick={handleOpenHistory}
                    disabled={busy}
                  >
                    查看历史
                  </button>
                </div>
                {history && history.length === 0 && <p className="muted">还没有历史密码</p>}
                {history && history.length > 0 && (
                  <ul className="history__list">
                    {history.map((item, index) => (
                      <li key={`${item.changed_at}-${index}`} className="history__item">
                        <code>{item.password}</code>
                        <span className="muted">{formatTime(item.changed_at)}</span>
                        <button
                          type="button"
                          className="icon-btn"
                          aria-label="复制历史密码"
                          title="复制历史密码"
                          onClick={() => handleCopyText(item.password, "历史密码")}
                        >
                          <CopyIcon size={12} />
                        </button>
                      </li>
                    ))}
                  </ul>
                )}
              </div>
            )}

            <label className="check check--inline">
              <input
                type="checkbox"
                checked={editing.favorite}
                onChange={(event) => updateDraft({ favorite: event.currentTarget.checked })}
              />
              收藏
            </label>

            <div className="form-actions">
              <button type="submit" className="btn btn--primary" disabled={busy}>
                {busy ? "正在保存…" : "保存"}
              </button>
              <button
                type="button"
                className="btn btn--quiet"
                onClick={() => setEditing(null)}
                disabled={busy}
              >
                取消
              </button>
            </div>
          </form>
        </div>
      )}
      {duplicates && (
        <div className="modal" role="dialog" aria-modal="true" aria-labelledby="dup-title">
          <div className="card modal__card">
            <div className="modal__head">
              <h2 id="dup-title">重复密码检测</h2>
            </div>
            <p className="muted">只显示条目名与分组，不显示任何密码内容。</p>
            {duplicates.length === 0 ? (
              <p className="banner-ok">没有发现重复使用的主密码</p>
            ) : (
              <ul className="dup-list">
                {duplicates.map((group, index) => (
                  <li key={index} className="dup-group">
                    <div className="dup-group__head">
                      第 {index + 1} 组 · {group.entries.length} 条
                    </div>
                    <ul className="dup-group__items">
                      {group.entries.map((item) => (
                        <li key={item.id}>
                          <button
                            type="button"
                            className="dup-group__entry"
                            onClick={() => {
                              setDuplicates(null);
                              void handleEdit(item.id);
                            }}
                          >
                            <span>{item.title}</span>
                            <span className="chip">{CATEGORY_LABELS[item.category]}</span>
                          </button>
                        </li>
                      ))}
                    </ul>
                  </li>
                ))}
              </ul>
            )}
            <div className="form-actions">
              <button type="button" className="btn btn--quiet" onClick={() => setDuplicates(null)}>
                关闭
              </button>
            </div>
          </div>
        </div>
      )}
    </section>
  );
}

export default EntryManager;
