export type ThemeMode = "system" | "light" | "dark";

export const THEME_STORAGE_KEY = "vault.theme";

const DARK_QUERY = "(prefers-color-scheme: dark)";

export function loadThemeMode(): ThemeMode {
  try {
    const raw = localStorage.getItem(THEME_STORAGE_KEY);
    if (raw === "light" || raw === "dark" || raw === "system") return raw;
  } catch {
    // 隐私模式下 localStorage 可能不可用，退回跟随系统
  }
  return "system";
}

export function saveThemeMode(mode: ThemeMode) {
  try {
    localStorage.setItem(THEME_STORAGE_KEY, mode);
  } catch {
    // 忽略持久化失败，本次运行仍然生效
  }
}

/** 把三态解析成实际生效的主题 */
export function resolveTheme(mode: ThemeMode): "light" | "dark" {
  if (mode !== "system") return mode;
  return window.matchMedia(DARK_QUERY).matches ? "dark" : "light";
}

export function applyTheme(mode: ThemeMode) {
  document.documentElement.dataset.theme = resolveTheme(mode);
}

/** 监听系统主题变化（仅「跟随系统」时使用） */
export function watchSystemTheme(handler: () => void): () => void {
  const media = window.matchMedia(DARK_QUERY);
  media.addEventListener("change", handler);
  return () => media.removeEventListener("change", handler);
}
