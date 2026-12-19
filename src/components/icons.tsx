import type { ReactNode } from "react";

type SvgProps = { size?: number; children: ReactNode };

function Svg({ size = 16, children }: SvgProps) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth={1.8}
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
      focusable="false"
    >
      {children}
    </svg>
  );
}

export function ShieldIcon({ size }: { size?: number }) {
  return (
    <Svg size={size}>
      <path d="M12 3 5 6v5.2c0 4.3 2.9 8.2 7 9.3 4.1-1.1 7-5 7-9.3V6l-7-3Z" />
      <path d="m9.2 12.2 2 2 3.6-3.9" />
    </Svg>
  );
}

export function KeyIcon({ size }: { size?: number }) {
  return (
    <Svg size={size}>
      <circle cx="8" cy="15.5" r="3.6" />
      <path d="m10.6 13 8.4-8.4" />
      <path d="m15.4 8.2 2.2 2.2" />
      <path d="m18 5.6 2.2 2.2" />
    </Svg>
  );
}

export function LockIcon({ size }: { size?: number }) {
  return (
    <Svg size={size}>
      <rect x="4.5" y="10.5" width="15" height="9.5" rx="2.5" />
      <path d="M8 10.5V8a4 4 0 0 1 8 0v2.5" />
      <path d="M12 14.6v1.8" />
    </Svg>
  );
}

export function CopyIcon({ size }: { size?: number }) {
  return (
    <Svg size={size}>
      <rect x="8.5" y="8.5" width="11" height="11" rx="2.2" />
      <path d="M15.5 5.5v-.3a2 2 0 0 0-2-2h-8a2 2 0 0 0-2 2v8a2 2 0 0 0 2 2h.3" />
    </Svg>
  );
}

export function RefreshIcon({ size }: { size?: number }) {
  return (
    <Svg size={size}>
      <path d="M20.5 12a8.5 8.5 0 1 1-2.5-6" />
      <path d="M20.5 3.5v6h-6" />
    </Svg>
  );
}

export function SearchIcon({ size }: { size?: number }) {
  return (
    <Svg size={size}>
      <circle cx="11" cy="11" r="6.5" />
      <path d="m16 16 4.2 4.2" />
    </Svg>
  );
}

export function StarIcon({ size, filled }: { size?: number; filled?: boolean }) {
  return (
    <Svg size={size}>
      <path
        d="m12 3.8 2.6 5.2 5.8.9-4.2 4.1 1 5.8-5.2-2.8-5.2 2.8 1-5.8-4.2-4.1 5.8-.9L12 3.8Z"
        fill={filled ? "currentColor" : "none"}
      />
    </Svg>
  );
}

export function PlusIcon({ size }: { size?: number }) {
  return (
    <Svg size={size}>
      <path d="M12 5.5v13" />
      <path d="M5.5 12h13" />
    </Svg>
  );
}

export function EyeIcon({ size }: { size?: number }) {
  return (
    <Svg size={size}>
      <path d="M2.8 12S6.3 5.8 12 5.8 21.2 12 21.2 12 17.7 18.2 12 18.2 2.8 12 2.8 12Z" />
      <circle cx="12" cy="12" r="2.8" />
    </Svg>
  );
}

export function EyeOffIcon({ size }: { size?: number }) {
  return (
    <Svg size={size}>
      <path d="M4.2 4.2 19.8 19.8" />
      <path d="M9.6 6.2c.8-.25 1.6-.4 2.4-.4 5.7 0 9.2 6.2 9.2 6.2a17 17 0 0 1-2.5 3.2" />
      <path d="M6.4 7.7A17 17 0 0 0 2.8 12S6.3 18.2 12 18.2c1.2 0 2.3-.3 3.3-.7" />
      <path d="M10.2 10.3a2.6 2.6 0 0 0 3.5 3.5" />
    </Svg>
  );
}

export function PencilIcon({ size }: { size?: number }) {
  return (
    <Svg size={size}>
      <path d="M4 20h4l10.6-10.6a2.8 2.8 0 0 0-4-4L4 16v4Z" />
      <path d="m14.2 6.8 3.9 3.9" />
    </Svg>
  );
}

export function TrashIcon({ size }: { size?: number }) {
  return (
    <Svg size={size}>
      <path d="M4 7h16" />
      <path d="M9.5 7V5.6c0-.9.7-1.6 1.6-1.6h1.8c.9 0 1.6.7 1.6 1.6V7" />
      <path d="m6.6 7 .8 11.2a2 2 0 0 0 2 1.8h5.2a2 2 0 0 0 2-1.8L17.4 7" />
      <path d="M10.5 11v5" />
      <path d="M13.5 11v5" />
    </Svg>
  );
}

export function MonitorIcon({ size }: { size?: number }) {
  return (
    <Svg size={size}>
      <rect x="3.5" y="4.5" width="17" height="11.5" rx="2" />
      <path d="M9 20h6" />
      <path d="M12 16v4" />
    </Svg>
  );
}

export function SunIcon({ size }: { size?: number }) {
  return (
    <Svg size={size}>
      <circle cx="12" cy="12" r="4" />
      <path d="M12 2.8v2.2" />
      <path d="M12 19v2.2" />
      <path d="M4.5 4.5 6 6" />
      <path d="M18 18l1.5 1.5" />
      <path d="M2.8 12H5" />
      <path d="M19 12h2.2" />
      <path d="M4.5 19.5 6 18" />
      <path d="M18 6l1.5-1.5" />
    </Svg>
  );
}

export function MoonIcon({ size }: { size?: number }) {
  return (
    <Svg size={size}>
      <path d="M20 14.5A8.2 8.2 0 0 1 9.5 4a8.5 8.5 0 1 0 10.5 10.5Z" />
    </Svg>
  );
}

export function ChevronIcon({ size }: { size?: number }) {
  return (
    <Svg size={size}>
      <path d="m6 9 6 6 6-6" />
    </Svg>
  );
}

export function UndoIcon({ size }: { size?: number }) {
  return (
    <Svg size={size}>
      <path d="M9 13 4 8l5-5" />
      <path d="M4 8h9.5a6.5 6.5 0 0 1 0 13H10" />
    </Svg>
  );
}

export function GearIcon({ size }: { size?: number }) {
  return (
    <Svg size={size}>
      <circle cx="12" cy="12" r="3.2" />
      <path d="M19.4 13.5a7.6 7.6 0 0 0 0-3l1.7-1.3-1.9-3.2-2 .8a7.6 7.6 0 0 0-2.6-1.5L14.2 3h-3.8l-.4 2.3A7.6 7.6 0 0 0 7.4 6.8l-2-.8-1.9 3.2L5.2 10.5a7.6 7.6 0 0 0 0 3l-1.7 1.3 1.9 3.2 2-.8a7.6 7.6 0 0 0 2.6 1.5l.4 2.3h3.8l.4-2.3a7.6 7.6 0 0 0 2.6-1.5l2 .8 1.9-3.2-1.7-1.3Z" />
    </Svg>
  );
}

export function FolderIcon({ size }: { size?: number }) {
  return (
    <Svg size={size}>
      <path d="M3.5 7.5A2 2 0 0 1 5.5 5.5h3.7l1.8 2h7.5a2 2 0 0 1 2 2v7.9a2 2 0 0 1-2 2H5.5a2 2 0 0 1-2-2V7.5Z" />
    </Svg>
  );
}
