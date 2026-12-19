import { useCallback, useEffect, useMemo, useState, type FormEvent } from "react";
import {
  CATEGORY_LABELS,
  allTags,
  copyEntryPassword,
  deleteEntry,
  getEntry,
  revealEntryPassword,
  saveEntry,
  searchEntries,
  setFavorite,
  type Category,
  type CustomField,
  type EntryDetail,
  type EntryInput,
  type EntryView,
} from "../lib/vault";
import {
  CopyIcon,
  EyeIcon,
  EyeOffIcon,
  PencilIcon,
  PlusIcon,
  SearchIcon,
  StarIcon,
  TrashIcon,
} from "./icons";

const CATEGORIES: Category[] = ["website", "server", "database", "other"];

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
  };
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
  };
}

function EntryManager({ onChanged }: { onChanged: () => void }) {
  const [entries, setEntries] = useState<EntryView[]>([]);
  const [tags, setTags] = useState<string[]>([]);
  const [query, setQuery] = useState("");
  const [category, setCategory] = useState<string>("all");
  const [tag, setTag] = useState<string>("all");
  const [favoriteOnly, setFavoriteOnly] = useState(false);
  const [revealed, setRevealed] = useState<Record<string, string>>({});
  const [editing, setEditing] = useState<Draft | null>(null);
  const [confirmDelete, setConfirmDelete] = useState<string | null>(null);
  const [message, setMessage] = useState("");
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);

  const refresh = useCallback(async () => {
    try {
      const [list, tagList] = await Promise.all([
        searchEntries({ query, category, tag, favoriteOnly }),
        allTags(),
      ]);
      setEntries(list);
      setTags(tagList);
      setRevealed({});
    } catch (err) {
      setError(String(err));
    }
  }, [query, category, tag, favoriteOnly]);

  useEffect(() => {
    void refresh();
  }, [refresh]);

  const summary = useMemo(() => {
    const favorites = entries.filter((entry) => entry.favorite).length;
    return `${entries.length} 条结果 · ${favorites} 条收藏`;
  }, [entries]);

  const flash = (text: string) => {
    setMessage(text);
    window.setTimeout(() => setMessage(""), 1800);
  };

  const handleReveal = async (id: string) => {
    if (revealed[id] !== undefined) {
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
    } catch (err) {
      setError(String(err));
    }
  };

  const handleCopy = async (id: string) => {
    try {
      await copyEntryPassword(id);
      flash("密码已复制，30 秒后自动清空");
    } catch (err) {
      setError(String(err));
    }
  };

  const handleToggleFavorite = async (entry: EntryView) => {
    try {
      await setFavorite(entry.id, !entry.favorite);
      await refresh();
      onChanged();
    } catch (err) {
      setError(String(err));
    }
  };

  const handleEdit = async (id: string) => {
    try {
      const detail = await getEntry(id);
      setEditing(toDraft(detail));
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
      await refresh();
      onChanged();
      flash("已保存并重新加密写入");
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  };

  const handleDelete = async (id: string) => {
    setBusy(true);
    try {
      await deleteEntry(id);
      setConfirmDelete(null);
      await refresh();
      onChanged();
      flash("已删除");
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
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
        <button type="button" className="btn btn--primary" onClick={() => setEditing(emptyDraft())}>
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
      </div>

      <p className="entries__summary">{summary}</p>

      {message && <p className="notice">{message}</p>}
      {error && (
        <p className="alert" role="alert">
          {error}
        </p>
      )}

      <ul className="entry-list">
        {entries.length === 0 && <li className="entry-empty">还没有匹配的条目</li>}
        {entries.map((entry) => {
          const isRevealed = revealed[entry.id] !== undefined;
          return (
            <li key={entry.id} className="entry">
              <button
                type="button"
                className={entry.favorite ? "star-btn star-btn--on" : "star-btn"}
                aria-label={entry.favorite ? "取消收藏" : "设为收藏"}
                aria-pressed={entry.favorite}
                onClick={() => handleToggleFavorite(entry)}
              >
                <StarIcon size={16} filled={entry.favorite} />
              </button>

              <div className="entry__body">
                <div className="entry__row">
                  <div className="entry__ident">
                    <h3 className="entry__title">{entry.title}</h3>
                    <div className="entry__chips">
                      <span className="chip">{CATEGORY_LABELS[entry.category]}</span>
                      {entry.tags.map((item) => (
                        <span key={item} className="chip chip--tag">
                          {item}
                        </span>
                      ))}
                    </div>
                  </div>

                  <div className="entry__actions">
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
                </div>

                <div className="entry__secret-row">
                  <code className={isRevealed ? "entry__secret entry__secret--open" : "entry__secret"}>
                    {revealed[entry.id] ?? "••••••••"}
                  </code>
                  <button
                    type="button"
                    className="btn btn--tiny btn--quiet"
                    onClick={() => handleReveal(entry.id)}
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

                {(entry.username || entry.host || entry.url || entry.notes_preview) && (
                  <div className="entry__meta">
                    {entry.username && <span>{entry.username}</span>}
                    {entry.host && <span>{entry.host}</span>}
                    {entry.url && <span>{entry.url}</span>}
                    {entry.notes_preview && (
                      <span className="entry__notes">{entry.notes_preview}</span>
                    )}
                  </div>
                )}
              </div>
            </li>
          );
        })}
      </ul>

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
              <label className="field">
                <span>密码</span>
                <input
                  type="text"
                  value={editing.password}
                  onChange={(event) => updateDraft({ password: event.currentTarget.value })}
                />
              </label>
            </div>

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
    </section>
  );
}

export default EntryManager;
