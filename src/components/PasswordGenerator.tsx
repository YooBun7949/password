import { useCallback, useEffect, useMemo, useState } from "react";
import {
  MAX_LENGTH,
  MIN_LENGTH,
  estimateStrength,
  generatePassword,
  getPoolSize,
  type CharOptions,
  type Strength,
} from "../lib/password";
import { loadGeneratorConfig, saveGeneratorConfig } from "../lib/generatorSettings";
import { copySecret } from "../lib/vault";
import { CopyIcon, RefreshIcon } from "./icons";

const INITIAL_CONFIG = loadGeneratorConfig();

const OPTION_ITEMS: Array<{ key: keyof CharOptions; label: string; hint: string; wide?: boolean }> = [
  { key: "lowercase", label: "小写字母", hint: "a-z" },
  { key: "uppercase", label: "大写字母", hint: "A-Z" },
  { key: "numbers", label: "数字", hint: "0-9" },
  { key: "symbols", label: "符号", hint: "!@#$…" },
  { key: "excludeAmbiguous", label: "排除易混字符", hint: "0/O、1/l/I 等", wide: true },
];

async function copyToClipboard(text: string) {
  // 统一走 Rust 侧剪贴板通道（与条目密码共用，30 秒后自动清空）
  await copySecret(text);
}

type CopyState = "idle" | "done" | "error";

function StrengthMeter({ strength }: { strength: Strength }) {
  return (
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
        {strength.label}
        {strength.entropy > 0 && ` · 约 ${Math.round(strength.entropy)} bit`}
      </span>
    </div>
  );
}

function PasswordGenerator() {
  const [length, setLength] = useState(INITIAL_CONFIG.length);
  const [options, setOptions] = useState<CharOptions>(INITIAL_CONFIG.options);
  const [password, setPassword] = useState(() =>
    generatePassword(INITIAL_CONFIG.length, INITIAL_CONFIG.options),
  );
  const [copyState, setCopyState] = useState<CopyState>("idle");

  const poolSize = useMemo(() => getPoolSize(options), [options]);
  const strength = useMemo(() => estimateStrength(password, poolSize), [password, poolSize]);

  // 参数同步到本地存储：条目编辑弹窗里的「生成」按同一份参数出密码
  useEffect(() => {
    saveGeneratorConfig({ length, options });
  }, [length, options]);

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
      <header className="gen-head">
        <h2 id="generator-title">随机密码</h2>
        <p>调整后立即重新生成，条目编辑里的「生成」沿用这里的参数</p>
      </header>

      <div className={password ? "gen-result" : "gen-result gen-result--empty"}>
        <code aria-live="polite">{password || "请至少勾选一类字符"}</code>
        <StrengthMeter strength={strength} />
      </div>

      <div className="gen-toolbar">
        <button type="button" className="btn btn--ghost" onClick={regenerate} disabled={!password}>
          <RefreshIcon size={14} />
          重新生成
        </button>
        <button
          type="button"
          className="btn btn--primary btn--copy"
          onClick={handleCopy}
          disabled={!password}
        >
          <CopyIcon size={14} />
          {copyState === "done" ? "已复制" : copyState === "error" ? "复制失败" : "复制"}
        </button>
      </div>

      <p
        className={copyState === "error" ? "copy-status copy-status--error" : "copy-status"}
        role="status"
      >
        {copyState === "done" && "密码已复制，30 秒后自动清空"}
        {copyState === "error" && "当前环境无法访问剪贴板，请手动选中复制"}
      </p>

      <div className="gen-section">
        <div className="gen-label">
          <span id="length-label">长度</span>
          <span className="len-value">{length}</span>
        </div>
        <input
          type="range"
          className="slider"
          aria-labelledby="length-label"
          min={MIN_LENGTH}
          max={MAX_LENGTH}
          value={length}
          onChange={(event) => setLength(Number(event.currentTarget.value))}
        />
      </div>

      <div className="gen-section">
        <div className="gen-label">
          <span id="chars-label">字符类型</span>
        </div>
        <div className="char-grid" role="group" aria-labelledby="chars-label">
          {OPTION_ITEMS.map(({ key, label, hint, wide }) => (
            <label key={key} className={wide ? "check check--wide" : "check"}>
              <input type="checkbox" checked={options[key]} onChange={() => toggleOption(key)} />
              <span>{label}</span>
              <em>{hint}</em>
            </label>
          ))}
        </div>
      </div>
    </section>
  );
}

export default PasswordGenerator;
