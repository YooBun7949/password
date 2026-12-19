const LOWERCASE = "abcdefghijklmnopqrstuvwxyz";
const UPPERCASE = "ABCDEFGHIJKLMNOPQRSTUVWXYZ";
const NUMBERS = "0123456789";
const SYMBOLS = "!@#$%^&*()-_=+[]{}:,.?/";
const AMBIGUOUS = "0Oo1lI|";

export type CharOptions = {
  lowercase: boolean;
  uppercase: boolean;
  numbers: boolean;
  symbols: boolean;
  excludeAmbiguous: boolean;
};

export const MIN_LENGTH = 8;
export const MAX_LENGTH = 64;
export const DEFAULT_LENGTH = 16;

const SETS: Array<{ key: keyof Omit<CharOptions, "excludeAmbiguous">; chars: string }> = [
  { key: "lowercase", chars: LOWERCASE },
  { key: "uppercase", chars: UPPERCASE },
  { key: "numbers", chars: NUMBERS },
  { key: "symbols", chars: SYMBOLS },
];

/** 拒绝采样取随机整数，避免取模偏差 */
function randomInt(max: number): number {
  if (max <= 1) return 0;
  const limit = Math.floor(0x100000000 / max) * max;
  const buf = new Uint32Array(1);
  let value = 0;
  do {
    crypto.getRandomValues(buf);
    value = buf[0];
  } while (value >= limit);
  return value % max;
}

/** 按勾选项得到可用字符集（已剔除易混字符） */
function getPools(options: CharOptions): string[] {
  return SETS.filter((set) => options[set.key])
    .map((set) =>
      options.excludeAmbiguous
        ? [...set.chars].filter((c) => !AMBIGUOUS.includes(c)).join("")
        : set.chars,
    )
    .filter((pool) => pool.length > 0);
}

export function getPoolSize(options: CharOptions): number {
  return getPools(options).reduce((sum, pool) => sum + pool.length, 0);
}

/** 估算一段已有文本（如主密码）的字符池大小，用于强度提示 */
export function poolSizeForText(text: string): number {
  let size = 0;
  if (/[a-z]/.test(text)) size += LOWERCASE.length;
  if (/[A-Z]/.test(text)) size += UPPERCASE.length;
  if (/[0-9]/.test(text)) size += NUMBERS.length;
  if (/[^a-zA-Z0-9]/.test(text)) size += SYMBOLS.length;
  return size;
}

export function generatePassword(length: number, options: CharOptions): string {
  const pools = getPools(options);
  if (pools.length === 0) return "";

  const all = pools.join("");
  const size = Math.max(length, pools.length);
  const chars: string[] = pools.map((pool) => pool[randomInt(pool.length)]);
  while (chars.length < size) {
    chars.push(all[randomInt(all.length)]);
  }

  for (let i = chars.length - 1; i > 0; i -= 1) {
    const j = randomInt(i + 1);
    [chars[i], chars[j]] = [chars[j], chars[i]];
  }

  return chars.slice(0, length).join("");
}

export type Strength = {
  level: 0 | 1 | 2 | 3 | 4;
  label: string;
  /** 估算熵值（比特） */
  entropy: number;
};

export function estimateStrength(password: string, poolSize: number): Strength {
  if (!password || poolSize <= 1) {
    return { level: 0, label: "无", entropy: 0 };
  }

  const entropy = password.length * Math.log2(poolSize);
  if (entropy < 40) return { level: 1, label: "弱", entropy };
  if (entropy < 60) return { level: 2, label: "中", entropy };
  if (entropy < 80) return { level: 3, label: "强", entropy };
  return { level: 4, label: "极强", entropy };
}
