import { useEffect, useState } from "react";
import { getAvatarGradient, getModIconUrl } from "../utils/format";

interface ModIconProps {
  hash: string;
  name: string;
  hasIcon: boolean;
  size?: "sm" | "md" | "lg";
  dimmed?: boolean;
}

const SIZE_CLASSES = {
  sm: "w-9 h-9 rounded-lg text-xs",
  md: "w-11 h-11 rounded-xl text-sm",
  lg: "w-16 h-16 rounded-2xl text-xl",
};

export function ModIcon({ hash, name, hasIcon, size = "md", dimmed = false }: ModIconProps) {
  const [failed, setFailed] = useState(false);

  useEffect(() => {
    setFailed(false);
  }, [hash]);

  const letter = (name.trim().slice(0, 2) || "M").toUpperCase();
  const gradient = getAvatarGradient(name || hash);

  if (hasIcon && !failed) {
    return (
      <div
        className={`${SIZE_CLASSES[size]} shrink-0 overflow-hidden bg-[var(--bg-elevated)] border border-[var(--border-subtle)] flex items-center justify-center transition-[opacity,filter] ${
          dimmed ? "opacity-50 grayscale" : ""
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
      className={`${SIZE_CLASSES[size]} shrink-0 bg-gradient-to-br ${gradient} text-white font-bold tracking-tight flex items-center justify-center shadow-inner ring-1 ring-inset ring-white/15 [text-shadow:0_1px_2px_rgba(0,0,0,0.25)] select-none transition-[opacity,filter] ${
        dimmed ? "opacity-45 grayscale" : ""
      }`}
    >
      {letter}
    </div>
  );
}
