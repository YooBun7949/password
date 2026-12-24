import { DEFAULT_LENGTH, DEFAULT_SYMBOLS, normalizeSymbols, type CharOptions } from "./password";

export type GeneratorConfig = {
  length: number;
  options: CharOptions;
  /** 自定义符号集（去重后的字符串），随参数一起持久化 */
  symbolChars: string;
};

export const DEFAULT_GENERATOR_CONFIG: GeneratorConfig = {
  length: DEFAULT_LENGTH,
  options: {
    lowercase: true,
    uppercase: true,
    numbers: true,
    symbols: true,
    excludeAmbiguous: false,
  },
  symbolChars: DEFAULT_SYMBOLS,
};

const STORAGE_KEY = "vault.generator";

/** 生成器参数单独持久化：条目编辑里的「生成」按钮按这里的最新值生成 */
export function loadGeneratorConfig(): GeneratorConfig {
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    if (!raw) return DEFAULT_GENERATOR_CONFIG;
    const parsed = JSON.parse(raw) as Partial<GeneratorConfig>;
    const options = (parsed.options ?? {}) as Partial<CharOptions>;
    return {
      length:
        typeof parsed.length === "number" ? parsed.length : DEFAULT_GENERATOR_CONFIG.length,
      options: {
        lowercase: options.lowercase ?? true,
        uppercase: options.uppercase ?? true,
        numbers: options.numbers ?? true,
        symbols: options.symbols ?? true,
        excludeAmbiguous: options.excludeAmbiguous ?? false,
      },
      symbolChars:
        typeof parsed.symbolChars === "string"
          ? normalizeSymbols(parsed.symbolChars)
          : DEFAULT_GENERATOR_CONFIG.symbolChars,
    };
  } catch {
    return DEFAULT_GENERATOR_CONFIG;
  }
}

export function saveGeneratorConfig(config: GeneratorConfig) {
  try {
    localStorage.setItem(
      STORAGE_KEY,
      JSON.stringify({ ...config, symbolChars: normalizeSymbols(config.symbolChars) }),
    );
  } catch {
    // 持久化失败不影响本次使用
  }
}
