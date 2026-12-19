import { useEffect, useState } from "react";
import { getModIconUrl } from "../utils/format";

interface ModIconProps {
  hash: string;
  name: string;
  hasIcon: boolean;
  size?: "xs" | "sm" | "md" | "lg";
  dimmed?: boolean;
}

const SIZE_CLASSES = {
  xs: "w-7 h-7 rounded-md text-[11px]",
  sm: "w-8 h-8 rounded-lg text-xs",
  md: "w-10 h-10 rounded-lg text-xs",
  lg: "w-10 h-10 rounded-lg text-sm",
};

export function ModIcon({ hash, name, hasIcon, size = "md", dimmed = false }: ModIconProps) {
  const [failed, setFailed] = useState(false);

  useEffect(() => {
    setFailed(false);
  }, [hash, hasIcon]);

  const letter = (name.trim().slice(0, 2) || "M").toUpperCase();

  if (hasIcon && !failed) {
    return (
      <div
        className={`${SIZE_CLASSES[size]} shrink-0 overflow-hidden bg-[var(--bg-elevated)] border border-[var(--border-subtle)] flex items-center justify-center transition-[opacity,filter] ${
          dimmed ? "opacity-60 grayscale" : ""
        }`}
      >
        <img
          src={getModIconUrl(hash)}
          alt=""
          draggable={false}
          loading="lazy"
          onError={() => setFailed(true)}
          className="w-full h-full object-cover [image-rendering:pixelated]"
        />
      </div>
    );
  }

  return (
    <div
      aria-hidden="true"
      className={`${SIZE_CLASSES[size]} shrink-0 bg-[var(--bg-elevated)] border border-[var(--border-subtle)] text-[var(--text-secondary)] font-semibold tracking-tight flex items-center justify-center select-none transition-[opacity,filter] ${
        dimmed ? "opacity-60 grayscale" : ""
      }`}
    >
      {letter}
    </div>
  );
}
