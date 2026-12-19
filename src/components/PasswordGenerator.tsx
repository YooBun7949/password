import { useCallback, useEffect, useMemo, useState } from "react";
import {
  DEFAULT_LENGTH,
  MAX_LENGTH,
  MIN_LENGTH,
  estimateStrength,
  generatePassword,
  getPoolSize,
  type CharOptions,
} from "../lib/password";

const DEFAULT_OPTIONS: CharOptions = {
  lowercase: true,
  uppercase: true,
  numbers: true,
  symbols: true,
  excludeAmbiguous: false,
};

const OPTION_ITEMS: Array<{ key: keyof CharOptions; label: string; hint: string }> = [
  { key: "lowercase", label: "小写字母", hint: "a-z" },
  { key: "uppercase", label: "大写字母", hint: "A-Z" },
  { key: "numbers", label: "数字", hint: "0-9" },
  { key: "symbols", label: "符号", hint: "!@#$…" },
  { key: "excludeAmbiguous", label: "排除易混字符", hint: "0/O、1/l/I 等" },
];

async function copyToClipboard(text: string) {
  if (navigator.clipboard?.writeText) {
    try {
      await navigator.clipboard.writeText(text);
      return;
    } catch {
      // 剪贴板接口不可用时回退到 execCommand
    }
  }

  const textarea = document.createElement("textarea");
  textarea.value = text;
  textarea.setAttribute("readonly", "");
  textarea.style.position = "fixed";
  textarea.style.opacity = "0";
  document.body.appendChild(textarea);
  textarea.select();
  const copied = document.execCommand("copy");
  document.body.removeChild(textarea);
  if (!copied) {
    throw new Error("clipboard unavailable");
  }
}

type CopyState = "idle" | "done" | "error";

function PasswordGenerator() {
  const [length, setLength] = useState(DEFAULT_LENGTH);
  const [options, setOptions] = useState<CharOptions>(DEFAULT_OPTIONS);
  const [password, setPassword] = useState(() => generatePassword(DEFAULT_LENGTH, DEFAULT_OPTIONS));
  const [copyState, setCopyState] = useState<CopyState>("idle");

  const poolSize = useMemo(() => getPoolSize(options), [options]);
  const strength = useMemo(() => estimateStrength(password, poolSize), [password, poolSize]);

  const regenerate = useCallback(() => {
    setPassword(generatePassword(length, options));
    setCopyState("idle");
  }, [length, options]);

  useEffect(() => {
    setPassword(generatePassword(length, options));
  }, [length, options]);

  useEffect(() => {
    if (copyState === "idle") return;
    const timer = window.setTimeout(() => setCopyState("idle"), 1600);
    return () => window.clearTimeout(timer);
  }, [copyState]);

  const toggleOption = (key: keyof CharOptions) => {
    setOptions((prev) => ({ ...prev, [key]: !prev[key] }));
  };

  const handleCopy = async () => {
    if (!password) return;
    try {
      await copyToClipboard(password);
      setCopyState("done");
    } catch {
      setCopyState("error");
    }
  };

  return (
    <section className="card generator" aria-labelledby="generator-title">
      <h2 id="generator-title">密码生成器</h2>

      <div className="output">
        <code className={password ? "password" : "password password--empty"} aria-live="polite">
          {password || "请至少勾选一类字符"}
        </code>
        <button type="button" className="copy" onClick={handleCopy} disabled={!password}>
          {copyState === "done" ? "已复制" : copyState === "error" ? "复制失败" : "复制"}
        </button>
      </div>
      <p className="copy-status" role="status">
        {copyState === "done" && "密码已复制到剪贴板"}
        {copyState === "error" && "当前环境无法访问剪贴板，请手动选中复制"}
      </p>

      <div className="strength">
        <div className="strength__bar" role="img" aria-label={`密码强度：${strength.label}`}>
          {[1, 2, 3, 4].map((segment) => (
            <span
              key={segment}
              className={
                segment <= strength.level
                  ? `strength__seg strength__seg--level-${strength.level}`
                  : "strength__seg strength__seg--empty"
              }
            />
          ))}
        </div>
        <span className="strength__text">
          强度：{strength.label}
          {strength.entropy > 0 && `（约 ${Math.round(strength.entropy)} bit）`}
        </span>
      </div>

      <label className="length">
        <span>
          长度 <strong>{length}</strong>
        </span>
        <input
          type="range"
          min={MIN_LENGTH}
          max={MAX_LENGTH}
          value={length}
          onChange={(event) => setLength(Number(event.currentTarget.value))}
        />
      </label>

      <fieldset className="options">
        <legend>字符类型</legend>
        {OPTION_ITEMS.map(({ key, label, hint }) => (
          <label key={key} className="option">
            <input type="checkbox" checked={options[key]} onChange={() => toggleOption(key)} />
            <span>{label}</span>
            <em>{hint}</em>
          </label>
        ))}
      </fieldset>

      <button type="button" className="regenerate" onClick={regenerate} disabled={!password}>
        重新生成
      </button>
    </section>
  );
}

export default PasswordGenerator;
