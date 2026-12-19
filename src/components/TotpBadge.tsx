import { useEffect, useState } from "react";
import { copySecret, totpCode, type TotpCode } from "../lib/vault";
import { CopyIcon } from "./icons";

type Props = {
  entryId: string;
  onFlash: (text: string) => void;
};

/** 条目列表里的动态码：每秒刷新剩余秒数，归零时向后端取下一个时间片的码 */
function TotpBadge({ entryId, onFlash }: Props) {
  const [state, setState] = useState<TotpCode | null>(null);
  const [remaining, setRemaining] = useState(0);
  const [error, setError] = useState("");

  useEffect(() => {
    let cancelled = false;
    const load = async () => {
      try {
        const next = await totpCode(entryId);
        if (cancelled) return;
        setState(next);
        setRemaining(next.remaining);
        setError("");
      } catch (err) {
        if (!cancelled) setError(String(err));
      }
    };

    setState(null);
    setError("");
    void load();
    const timer = window.setInterval(() => {
      setRemaining((prev) => {
        if (prev <= 1) {
          void load();
          return 0;
        }
        return prev - 1;
      });
    }, 1000);

    return () => {
      cancelled = true;
      window.clearInterval(timer);
    };
  }, [entryId]);

  if (error) {
    return (
      <span className="totp totp--error" title={error}>
        TOTP 不可用
      </span>
    );
  }
  if (!state) {
    return <span className="totp totp--loading">读取动态码…</span>;
  }

  const percent = state.period > 0 ? Math.max(0, Math.min(100, (remaining / state.period) * 100)) : 0;
  const grouped = state.code.replace(/^(\d{3})(\d+)$/, "$1 $2");

  return (
    <span className="totp">
      <code className="totp__code" aria-label={`动态码 ${state.code}`}>
        {grouped}
      </code>
      <span className="totp__ring" role="img" aria-label={`动态码剩余 ${remaining} 秒`}>
        <span className="totp__ring-fill" style={{ width: `${percent}%` }} />
      </span>
      <span className={remaining <= 5 ? "totp__left warn" : "totp__left"}>{remaining}s</span>
      <button
        type="button"
        className="icon-btn"
        aria-label="复制动态码"
        title="复制动态码"
        onClick={async () => {
          try {
            await copySecret(state.code);
            onFlash("动态码已复制，30 秒后自动清空");
          } catch (err) {
            onFlash(String(err));
          }
        }}
      >
        <CopyIcon size={12} />
      </button>
    </span>
  );
}

export default TotpBadge;
