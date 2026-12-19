import { ShieldCheck, User } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { getAvatarGradient, getMcSkinUrl } from "../utils/format";

interface PlayerAvatarProps {
  uuid: string;
  username: string;
  accountType: string;
  hasAvatar: boolean;
  size?: "xs" | "sm" | "md" | "lg";
  cacheKey?: number;
}

const SIZE_CLASSES = {
  xs: "w-5 h-5 rounded-md text-[10px]",
  sm: "w-8 h-8 rounded-lg text-xs",
  md: "w-10 h-10 rounded-xl text-sm",
  lg: "w-12 h-12 rounded-xl text-base",
};

/**
 * Renders a crisp pixel-art Minecraft player head cropped from the locally cached skin PNG
 * (`mcskin://`), compositing the base face layer (8,8,8x8) and hat overlay layer (40,8,8x8).
 * Falls back cleanly to a styled initial/icon tile for offline accounts or missing skins.
 */
export function PlayerAvatar({
  uuid,
  username,
  accountType,
  hasAvatar,
  size = "sm",
  cacheKey,
}: PlayerAvatarProps) {
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const [loaded, setLoaded] = useState(false);
  const [failed, setFailed] = useState(false);

  const isMicrosoft = accountType === "microsoft";
  const shouldLoadSkin = isMicrosoft && hasAvatar && Boolean(uuid);

  useEffect(() => {
    if (!shouldLoadSkin) {
      setLoaded(false);
      setFailed(false);
      return;
    }

    let cancelled = false;
    setFailed(false);

    const img = new Image();
    img.crossOrigin = "anonymous";
    img.onload = () => {
      if (cancelled) return;
      const canvas = canvasRef.current;
      if (!canvas) return;
      const ctx = canvas.getContext("2d");
      if (!ctx) {
        setFailed(true);
        return;
      }
      ctx.imageSmoothingEnabled = false;
      ctx.clearRect(0, 0, canvas.width, canvas.height);
      // Base face: (8, 8, 8, 8)
      ctx.drawImage(img, 8, 8, 8, 8, 0, 0, canvas.width, canvas.height);
      // Hat / overlay layer: (40, 8, 8, 8) present in both 64x64 and 64x32 skins
      if (img.width >= 64 && img.height >= 32) {
        ctx.drawImage(img, 40, 8, 8, 8, 0, 0, canvas.width, canvas.height);
      }
      setLoaded(true);
    };
    img.onerror = () => {
      if (!cancelled) {
        setLoaded(false);
        setFailed(true);
      }
    };
    img.src = getMcSkinUrl(uuid, cacheKey);

    return () => {
      cancelled = true;
    };
  }, [shouldLoadSkin, uuid, cacheKey]);

  const gradient = getAvatarGradient(username || uuid || "Player");
  const initial = (username.trim().slice(0, 1) || "P").toUpperCase();

  return (
    <div
      className={`${SIZE_CLASSES[size]} relative shrink-0 overflow-hidden select-none flex items-center justify-center border ${
        isMicrosoft
          ? "border-emerald-500/30 bg-[var(--bg-elevated)]"
          : "border-[var(--border-subtle)] bg-[var(--bg-elevated)]"
      }`}
    >
      {shouldLoadSkin && !failed && (
        <canvas
          ref={canvasRef}
          width={64}
          height={64}
          aria-hidden="true"
          className={`w-full h-full [image-rendering:pixelated] transition-opacity ${
            loaded ? "opacity-100" : "opacity-0"
          }`}
        />
      )}

      {(!shouldLoadSkin || failed || !loaded) && (
        <div
          aria-hidden="true"
          className={`absolute inset-0 flex items-center justify-center font-bold text-white shadow-inner ${
            isMicrosoft ? `bg-gradient-to-br ${gradient}` : "bg-gradient-to-br from-slate-500/80 to-slate-600/80"
          }`}
        >
          {size === "xs" ? (
            isMicrosoft ? (
              <ShieldCheck className="w-3 h-3" />
            ) : (
              <User className="w-3 h-3" />
            )
          ) : (
            initial
          )}
        </div>
      )}
    </div>
  );
}
