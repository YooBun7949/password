import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

export type VaultKdf = {
  m_cost_kib: number;
  t_cost: number;
  p_cost: number;
};

export type VaultStatus = {
  state: "locked" | "unlocked";
  path: string | null;
  name: string | null;
  entry_count: number | null;
  auto_lock_secs: number | null;
  remaining_secs: number | null;
  kdf: VaultKdf | null;
  serial: number | null;
  format_version: number | null;
  params_upgrade_pending: boolean;
  epoch: number;
};

export type LockEvent = {
  reason: string;
  path: string | null;
  name: string | null;
};

export type TickEvent = {
  remaining_secs: number | null;
};

export const LOCK_REASON_TEXT: Record<string, string> = {
  idle: "因闲置已自动锁定",
  manual: "已手动锁定",
  sleep: "系统唤醒后已自动锁定",
  exit: "窗口关闭，已锁定",
  close: "已关闭当前库",
  tray_hide: "隐藏到托盘，已锁定",
};

export type Category = "website" | "server" | "database" | "other";

export const CATEGORY_LABELS: Record<Category, string> = {
  website: "网站",
  server: "服务器",
  database: "数据库",
  other: "其他",
};

export type EntryView = {
  id: string;
  category: Category;
  title: string;
  username: string | null;
  url: string | null;
  host: string | null;
  port: number | null;
  tags: string[];
  favorite: boolean;
  notes_preview: string;
  updated_at: number;
  has_totp: boolean;
  attachment_count: number;
};

export type CustomField = {
  key: string;
  value: string;
  secret: boolean;
};

export type TotpConfig = {
  secret: string;
  digits: number;
  period: number;
  algorithm: string;
  issuer: string | null;
  account: string | null;
};

export type EntryDetail = {
  id: string;
  category: Category;
  title: string;
  username: string | null;
  password: string;
  notes: string;
  tags: string[];
  favorite: boolean;
  url: string | null;
  host: string | null;
  port: number | null;
  protocol: string | null;
  auth_type: string | null;
  engine: string | null;
  database: string | null;
  custom_fields: CustomField[];
  totp: TotpConfig | null;
  attachment_count: number;
  password_history_len: number;
};

export type EntryInput = {
  id?: string;
  category: Category;
  title: string;
  username?: string | null;
  password: string;
  notes: string;
  tags: string[];
  favorite: boolean;
  url?: string | null;
  host?: string | null;
  port?: number | null;
  protocol?: string | null;
  auth_type?: string | null;
  engine?: string | null;
  database?: string | null;
  custom_fields: CustomField[];
  totp?: string | null;
};

export function vaultStatus(): Promise<VaultStatus> {
  return invoke<VaultStatus>("vault_status");
}

export function touchActivity(): Promise<void> {
  return invoke<void>("touch_activity");
}

export function lockVault(reason = "manual"): Promise<boolean> {
  return invoke<boolean>("lock_vault", { reason });
}

export function createVault(args: {
  path: string;
  password: string;
  name?: string;
  autoLockSecs?: number;
}): Promise<VaultStatus> {
  return invoke<VaultStatus>("create_vault", {
    path: args.path,
    password: args.password,
    name: args.name,
    autoLockSecs: args.autoLockSecs,
  });
}

export function unlockVault(args: { path: string; password: string }): Promise<VaultStatus> {
  return invoke<VaultStatus>("unlock_vault", {
    path: args.path,
    password: args.password,
  });
}

export function searchEntries(filters: {
  query?: string;
  category?: string;
  tag?: string;
  favoriteOnly?: boolean;
}): Promise<EntryView[]> {
  return invoke<EntryView[]>("search_entries", {
    query: filters.query ?? "",
    category: filters.category ?? "all",
    tag: filters.tag ?? "all",
    favoriteOnly: filters.favoriteOnly ?? false,
  });
}

export function allTags(): Promise<string[]> {
  return invoke<string[]>("all_tags");
}

export function getEntry(id: string): Promise<EntryDetail> {
  return invoke<EntryDetail>("get_entry", { id });
}

export function revealEntryPassword(id: string): Promise<string> {
  return invoke<string>("reveal_entry_password", { id });
}

export function saveEntry(input: EntryInput): Promise<VaultStatus> {
  return invoke<VaultStatus>("save_entry", { input });
}

export function deleteEntry(id: string): Promise<VaultStatus> {
  return invoke<VaultStatus>("delete_entry", { id });
}

export function setFavorite(id: string, favorite: boolean): Promise<VaultStatus> {
  return invoke<VaultStatus>("set_favorite", { id, favorite });
}

/** 统一剪贴板通道（生成器与条目密码共用） */
export function copySecret(text: string): Promise<void> {
  return invoke<void>("copy_secret", { text });
}

/** 导出加密备份，返回写入字节数 */
export function exportBackup(dest: string): Promise<number> {
  return invoke<number>("export_backup", { dest });
}

/** 导入加密备份并直接解锁 */
export function importBackup(args: {
  source: string;
  dest: string;
  password: string;
}): Promise<VaultStatus> {
  return invoke<VaultStatus>("import_backup", {
    source: args.source,
    dest: args.dest,
    password: args.password,
  });
}

/** 修改主密码：校验旧密码后整库重加密 */
export function changeMasterPassword(args: {
  oldPassword: string;
  newPassword: string;
}): Promise<VaultStatus> {
  return invoke<VaultStatus>("change_master_password", {
    oldPassword: args.oldPassword,
    newPassword: args.newPassword,
  });
}

export function copyEntryPassword(id: string): Promise<void> {
  return invoke<void>("copy_entry_password", { id });
}

export function onLocked(handler: (payload: LockEvent) => void): Promise<UnlistenFn> {
  return listen<LockEvent>("vault:locked", (event) => handler(event.payload));
}

export function onTick(handler: (payload: TickEvent) => void): Promise<UnlistenFn> {
  return listen<TickEvent>("vault:tick", (event) => handler(event.payload));
}

// ---------------------------------------------------------------- v2 新增

export type TotpCode = {
  code: string;
  period: number;
  remaining: number;
  issuer: string | null;
  account: string | null;
};

export type HistoryItem = {
  password: string;
  changed_at: number;
};

export type DuplicateEntry = {
  id: string;
  title: string;
  category: Category;
  username: string | null;
};

export type DuplicateGroup = {
  label: string;
  entries: DuplicateEntry[];
};

export type AttachmentKind = "file" | "private_key";

export type AttachmentMeta = {
  id: string;
  entry_id: string;
  name: string;
  kind: AttachmentKind;
  size: number;
  sha256: string;
  created_at: number;
};

export type RecentVault = {
  path: string;
  name: string;
  exists: boolean;
};

export type AppSettings = {
  minimize_to_tray: boolean;
  lock_on_hide: boolean;
};

export type ScanHit = {
  path: string;
  size: number;
  created_ms: number;
  modified_ms: number;
  format_version: number;
  serial: number;
  m_cost_kib: number;
  t_cost: number;
  p_cost: number;
  suspected_empty: boolean;
  note: string | null;
  /** 位于临时目录，随时可能被系统清理 */
  transient: boolean;
  /** 扫描结束时回查：文件是否仍存在 */
  exists: boolean;
};

export type ScanSkip = {
  path: string;
  reason: string;
};

export type ScanRootReport = {
  path: string;
  state: string;
};

export type ScanProgress = {
  scanned: number;
  hits: number;
  current: string;
};

export type ScanDone = {
  scanned: number;
  elapsed_ms: number;
  cancelled: boolean;
  hits: ScanHit[];
  roots: ScanRootReport[];
  skipped: ScanSkip[];
  skipped_total: number;
};

export function totpCode(id: string): Promise<TotpCode> {
  return invoke<TotpCode>("totp_code", { id });
}

export function entryPasswordHistory(id: string): Promise<HistoryItem[]> {
  return invoke<HistoryItem[]>("entry_password_history", { id });
}

export function duplicatePasswords(): Promise<DuplicateGroup[]> {
  return invoke<DuplicateGroup[]>("duplicate_passwords");
}

export function listAttachments(entryId: string): Promise<AttachmentMeta[]> {
  return invoke<AttachmentMeta[]>("list_attachments", { entryId });
}

export function addAttachment(args: {
  entryId: string;
  source: string;
  kind?: AttachmentKind;
}): Promise<VaultStatus> {
  return invoke<VaultStatus>("add_attachment", {
    entryId: args.entryId,
    source: args.source,
    kind: args.kind ?? "file",
  });
}

export function exportAttachment(id: string, dest: string): Promise<number> {
  return invoke<number>("export_attachment", { id, dest });
}

export function deleteAttachment(id: string): Promise<VaultStatus> {
  return invoke<VaultStatus>("delete_attachment", { id });
}

export function recentVaults(): Promise<RecentVault[]> {
  return invoke<RecentVault[]>("recent_vaults");
}

export function forgetVault(path: string): Promise<RecentVault[]> {
  return invoke<RecentVault[]>("forget_vault", { path });
}

export function closeVault(): Promise<VaultStatus> {
  return invoke<VaultStatus>("close_vault");
}

export function appSettings(): Promise<AppSettings> {
  return invoke<AppSettings>("app_settings");
}

export function setMinimizeToTray(value: boolean): Promise<AppSettings> {
  return invoke<AppSettings>("set_minimize_to_tray", { value });
}

export function setLockOnHide(value: boolean): Promise<AppSettings> {
  return invoke<AppSettings>("set_lock_on_hide", { value });
}

export function autostartEnabled(): Promise<boolean> {
  return invoke<boolean>("autostart_enabled");
}

export function setAutostart(enabled: boolean): Promise<boolean> {
  return invoke<boolean>("set_autostart", { enabled });
}

export function scanPresetRoots(): Promise<string[]> {
  return invoke<string[]>("scan_preset_roots");
}

export function startVaultScan(roots: string[]): Promise<void> {
  return invoke<void>("start_vault_scan", { roots });
}

export function cancelVaultScan(): Promise<void> {
  return invoke<void>("cancel_vault_scan");
}

export function revealInExplorer(path: string): Promise<void> {
  return invoke<void>("reveal_in_explorer", { path });
}

export function onScanProgress(handler: (payload: ScanProgress) => void): Promise<UnlistenFn> {
  return listen<ScanProgress>("scan:progress", (event) => handler(event.payload));
}

export function onScanDone(handler: (payload: ScanDone) => void): Promise<UnlistenFn> {
  return listen<ScanDone>("scan:done", (event) => handler(event.payload));
}
