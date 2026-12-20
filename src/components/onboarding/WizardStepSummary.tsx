import confetti from "canvas-confetti";
import {
  ArrowRight,
  CheckCircle2,
  Compass,
  Cpu,
  FolderOpen,
  FolderUp,
  Gamepad2,
  Globe,
  Layers,
  Sparkles,
} from "lucide-react";
import { motion } from "motion/react";
import { useEffect, useMemo } from "react";
import { api } from "../../api/tauri";
import { isUsableJavaRuntime } from "../../config/java";
import { useAppStore } from "../../store/useAppStore";

interface WizardStepSummaryProps {
  onFinishAndNavigate: (view: "discover" | "versions" | "preset") => Promise<void>;
}

export function WizardStepSummary({ onFinishAndNavigate }: WizardStepSummaryProps) {
  const config = useAppStore((s) => s.config);
  const javaRuntimes = useAppStore((s) => s.javaRuntimes);
  const presets = useAppStore((s) => s.presets);
  const completeOnboarding = useAppStore((s) => s.completeOnboarding);
  const openModpackPreview = useAppStore((s) => s.openModpackPreview);

  const usableJavas = useMemo(() => javaRuntimes.filter(isUsableJavaRuntime), [javaRuntimes]);
  const highestJava = useMemo(
    () => (usableJavas.length > 0 ? Math.max(...usableJavas.map((r) => r.majorVersion)) : null),
    [usableJavas],
  );

  useEffect(() => {
    const prefersReduced = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
    if (prefersReduced) return;
    try {
      void confetti({
        particleCount: 42,
        spread: 60,
        startVelocity: 26,
        origin: { y: 0.62 },
        colors: ["#10b981", "#34d399", "#14b8a6", "#38bdf8", "#a78bfa"],
        disableForReducedMotion: true,
      });
    } catch {
      // Ignore confetti rendering errors in restricted environments
    }
  }, []);

  const summaryItems = [
    {
      icon: <Cpu className="w-4 h-4" />,
      label: "Java 运行环境",
      ready: usableJavas.length > 0,
      value:
        usableJavas.length > 0
          ? `已就绪 ${usableJavas.length} 个（最高 Java ${highestJava}）`
          : "暂未安装（可随时在运行环境页一键安装）",
    },
    {
      icon: <Globe className="w-4 h-4" />,
      label: "下载加速源",
      ready: true,
      value: config?.downloadMirror === "official" ? "官方源 (Official)" : "BMCLAPI 国内加速镜像",
    },
    {
      icon: <FolderOpen className="w-4 h-4" />,
      label: "目标 mods 目录",
      ready: Boolean(config?.gameModsDir),
      value: config?.gameModsDir
        ? config.gameModsDir.split(/[\\/]/).filter(Boolean).slice(-2).join("\\")
        : "暂未绑定（可点击顶部目录胶囊设置）",
    },
    {
      icon: <Layers className="w-4 h-4" />,
      label: "模组预设",
      ready: presets.length > 0,
      value: presets.length > 0 ? `已创建 ${presets.length} 套预设` : "暂未创建（随时可新建或拖入导入）",
    },
  ];

  return (
    <div className="space-y-5">
      {/* Hero Celebration */}
      <div className="text-center space-y-2 pt-1">
        <motion.div
          initial={{ scale: 0.72, opacity: 0 }}
          animate={{ scale: 1, opacity: 1 }}
          transition={{ type: "spring", stiffness: 360, damping: 24 }}
          className="relative w-14 h-14 mx-auto"
        >
          <div className="absolute inset-0 rounded-2xl bg-emerald-500/25 blur-lg" aria-hidden="true" />
          <div className="relative w-14 h-14 rounded-2xl bg-gradient-to-br from-emerald-400 to-teal-600 flex items-center justify-center shadow-lg shadow-emerald-500/25 ring-1 ring-inset ring-white/20">
            <CheckCircle2 className="w-7 h-7 text-white" />
          </div>
        </motion.div>
        <div className="space-y-1">
          <h3 className="text-base font-bold text-[var(--text-primary)]">配置向导已完成！</h3>
          <p className="text-xs text-[var(--text-secondary)]">
            以下是当前环境概览，你也可以直接选择一个目标模块立刻开始。
          </p>
        </div>
      </div>

      {/* 2x2 Status Grid */}
      <div className="grid grid-cols-1 sm:grid-cols-2 gap-2.5">
        {summaryItems.map((item) => (
          <div
            key={item.label}
            className="p-3 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] flex items-start gap-2.5"
          >
            <span
              className={`w-7 h-7 rounded-lg grid place-items-center shrink-0 ${
                item.ready
                  ? "bg-[var(--accent-soft)] text-[var(--accent-text)]"
                  : "bg-amber-500/12 text-amber-500"
              }`}
            >
              {item.icon}
            </span>
            <div className="min-w-0 space-y-0.5">
              <div className="flex items-center gap-1.5 text-[11px] font-semibold text-[var(--text-primary)]">
                <span>{item.label}</span>
                {item.ready && <CheckCircle2 className="w-3 h-3 text-[var(--accent)]" />}
              </div>
              <div className="text-[11px] text-[var(--text-muted)] truncate" title={item.value}>
                {item.value}
              </div>
            </div>
          </div>
        ))}
      </div>

      {/* Quick Start Destinations */}
      <div className="space-y-2">
        <div className="flex items-center gap-1.5 text-[11px] font-semibold text-[var(--text-muted)]">
          <Sparkles className="w-3.5 h-3.5 text-[var(--accent)]" />
          接下来想去哪里？
        </div>
        <div className="grid grid-cols-1 sm:grid-cols-2 gap-2">
          {[
            {
              key: "import-modpack",
              title: "导入整合包即刻游玩",
              desc: "支持 .mrpack / CF / HMCL / PCL2 / Prism",
              icon: <FolderUp className="w-4 h-4 text-amber-500" />,
              onClick: async () => {
                await completeOnboarding(true);
                const picked = await api.pickImportZip();
                if (picked) {
                  await openModpackPreview(picked);
                }
              },
            },
            {
              key: "versions",
              title: "游戏版本与整合包",
              desc: "安装加载器、导出整合包并启动",
              icon: <Gamepad2 className="w-4 h-4 text-sky-500" />,
              onClick: () => onFinishAndNavigate("versions"),
            },
            {
              key: "discover",
              title: "在线模组市场",
              desc: "搜索并下载模组、光影",
              icon: <Compass className="w-4 h-4 text-emerald-500" />,
              onClick: () => onFinishAndNavigate("discover"),
            },
            {
              key: "preset",
              title: "模组预设工作台",
              desc: "管理预设并一键同步",
              icon: <Layers className="w-4 h-4 text-violet-500" />,
              onClick: () => onFinishAndNavigate("preset"),
            },
          ].map((dest) => (
            <button
              key={dest.key}
              type="button"
              onClick={() => void dest.onClick()}
              className="group p-3 rounded-xl bg-[var(--bg-surface)] border border-[var(--border-subtle)] hover:border-[var(--accent-border)] hover:shadow-[var(--shadow-sm)] text-left transition-all space-y-1"
            >
              <div className="flex items-center justify-between gap-1">
                {dest.icon}
                <ArrowRight className="w-3.5 h-3.5 text-[var(--text-faint)] opacity-0 -translate-x-1 group-hover:opacity-100 group-hover:translate-x-0 transition-all" />
              </div>
              <div className="text-xs font-semibold text-[var(--text-primary)]">{dest.title}</div>
              <div className="text-[11px] text-[var(--text-muted)]">{dest.desc}</div>
            </button>
          ))}
        </div>
      </div>
    </div>
  );
}
