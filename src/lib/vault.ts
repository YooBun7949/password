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

export function onLocked(handler: (payload: LockEvent) => void): Promise<UnlistenFn> {
  return listen<LockEvent>("vault:locked", (event) => handler(event.payload));
}

export function onTick(handler: (payload: TickEvent) => void): Promise<UnlistenFn> {
  return listen<TickEvent>("vault:tick", (event) => handler(event.payload));
}
