import {
  ArrowLeft,
  ArrowRight,
  Check,
  Compass,
  Wand2,
  X,
} from "lucide-react";
import { AnimatePresence, motion, MotionConfig } from "motion/react";
import { useCallback, useState } from "react";
import { WIZARD_STEPS } from "../../config/onboarding";
import { useEscapeKey } from "../../hooks/useEscapeKey";
import { useAppStore } from "../../store/useAppStore";
import { Tooltip } from "../ui/Tooltip";
import { WizardStepDirectories } from "./WizardStepDirectories";
import { WizardStepEnvironment } from "./WizardStepEnvironment";
import { WizardStepFirstPreset } from "./WizardStepFirstPreset";
import { WizardStepSummary } from "./WizardStepSummary";

const STEP_SLIDE_VARIANTS = {
  enter: (dir: number) => ({
    x: dir > 0 ? 24 : -24,
    opacity: 0,
  }),
  center: {
    x: 0,
    opacity: 1,
  },
  exit: (dir: number) => ({
    x: dir > 0 ? -24 : 24,
    opacity: 0,
  }),
};

export function SetupWizardModal() {
  const installingJava = useAppStore((s) => s.installingJava);
  const startFeatureTour = useAppStore((s) => s.startFeatureTour);
  const completeOnboarding = useAppStore((s) => s.completeOnboarding);
  const setActiveView = useAppStore((s) => s.setActiveView);

  const [stepIndex, setStepIndex] = useState(0);
  const [direction, setDirection] = useState(1);
  const [stepBusy, setStepBusy] = useState(false);

  const busy = installingJava || stepBusy;
  const currentStep = WIZARD_STEPS[stepIndex];
  const isFirst = stepIndex === 0;
  const isLast = stepIndex === WIZARD_STEPS.length - 1;

  const handleClose = useCallback(() => {
    if (busy) return;
    void completeOnboarding(true);
  }, [busy, completeOnboarding]);

  useEscapeKey(handleClose, busy);

  const goToStep = useCallback(
    (nextIndex: number) => {
      if (busy) return;
      if (nextIndex < 0 || nextIndex >= WIZARD_STEPS.length || nextIndex === stepIndex) return;
      setDirection(nextIndex > stepIndex ? 1 : -1);
      setStepIndex(nextIndex);
    },
    [busy, stepIndex],
  );

  const handleFinishAndNavigate = useCallback(
    async (view: "discover" | "versions" | "preset") => {
      await completeOnboarding(true);
      setActiveView(view);
    },
    [completeOnboarding, setActiveView],
  );

  return (
    <MotionConfig reducedMotion="user">
      <motion.div
        role="dialog"
        aria-modal="true"
        aria-labelledby="setup-wizard-title"
        initial={{ opacity: 0 }}
        animate={{ opacity: 1 }}
        exit={{ opacity: 0 }}
        transition={{ duration: 0.16 }}
        onClick={(e) => {
          if (e.target === e.currentTarget && !busy) handleClose();
        }}
        className="modal-backdrop"
      >
        <motion.div
          initial={{ opacity: 0, y: 12, scale: 0.97 }}
          animate={{ opacity: 1, y: 0, scale: 1 }}
          exit={{ opacity: 0, y: 8, scale: 0.98 }}
          transition={{ type: "spring", stiffness: 380, damping: 32 }}
          className="modal-panel max-w-2xl"
        >
          {/* Header */}
          <div className="modal-header">
            <div className="flex items-start gap-3 min-w-0">
              <div className="modal-icon">
                <Wand2 />
              </div>
              <div className="min-w-0">
                <h2 id="setup-wizard-title" className="modal-title">
                  <span className="truncate">{currentStep.title}</span>
                  <span className="badge badge-accent font-mono shrink-0">
                    {stepIndex + 1} / {WIZARD_STEPS.length}
                  </span>
                </h2>
                <p className="modal-subtitle">{currentStep.subtitle}</p>
              </div>
            </div>
            <Tooltip content={busy ? "当前操作进行中，请稍候" : "关闭向导 (Esc)"} side="bottom">
              <button
                type="button"
                disabled={busy}
                aria-label="关闭配置向导"
                onClick={handleClose}
                className="modal-close"
              >
                <X />
              </button>
            </Tooltip>
          </div>

          {/* 4-Step Visual Stepper */}
          <nav
            aria-label="配置向导步骤"
            className="shrink-0 px-5 py-2.5 bg-[var(--bg-elevated)] border-b border-[var(--border-subtle)]"
          >
            <ol className="grid grid-cols-4 gap-1.5">
              {WIZARD_STEPS.map((step, idx) => {
                const isActive = idx === stepIndex;
                const isVisited = idx < stepIndex;
                return (
                  <li key={step.id}>
                    <button
                      type="button"
                      disabled={busy}
                      onClick={() => goToStep(idx)}
                      aria-current={isActive ? "step" : undefined}
                      className={`relative w-full h-8 px-2.5 rounded-lg flex items-center justify-center gap-1.5 text-[11px] font-medium transition-colors ${
                        isActive
                          ? "text-[var(--accent-text)] font-semibold"
                          : isVisited
                            ? "text-[var(--text-primary)] hover:bg-[var(--bg-hover)]"
                            : "text-[var(--text-muted)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-hover)]"
                      }`}
                    >
                      {isActive && (
                        <motion.span
                          layoutId="wizard-step-active-bg"
                          transition={{ type: "spring", stiffness: 420, damping: 34 }}
                          className="absolute inset-0 rounded-lg bg-[var(--bg-surface)] border border-[var(--accent-border)] shadow-[var(--shadow-sm)]"
                        />
                      )}
                      <span
                        className={`relative z-10 w-4 h-4 rounded-full text-[10px] font-bold grid place-items-center shrink-0 ${
                          isActive
                            ? "bg-[var(--accent)] text-white"
                            : isVisited
                              ? "bg-[var(--accent-soft)] text-[var(--accent-text)]"
                              : "bg-[var(--bg-hover)] text-[var(--text-muted)]"
                        }`}
                      >
                        {isVisited ? <Check className="w-2.5 h-2.5 stroke-[3]" /> : idx + 1}
                      </span>
                      <span className="relative z-10 truncate">{step.shortTitle}</span>
                    </button>
                  </li>
                );
              })}
            </ol>
          </nav>

          {/* Animated Step Content */}
          <div className="modal-body overflow-x-hidden">
            <AnimatePresence mode="wait" custom={direction}>
              <motion.div
                key={currentStep.id}
                custom={direction}
                variants={STEP_SLIDE_VARIANTS}
                initial="enter"
                animate="center"
                exit="exit"
                transition={{ duration: 0.18, ease: "easeOut" }}
              >
                {currentStep.id === "environment" && <WizardStepEnvironment />}
                {currentStep.id === "directories" && <WizardStepDirectories />}
                {currentStep.id === "preset" && (
                  <WizardStepFirstPreset
                    onGoToDirectories={() => goToStep(1)}
                    onBusyChange={setStepBusy}
                  />
                )}
                {currentStep.id === "summary" && (
                  <WizardStepSummary onFinishAndNavigate={handleFinishAndNavigate} />
                )}
              </motion.div>
            </AnimatePresence>
          </div>

          {/* Footer */}
          <div className="modal-footer justify-between">
            <div>
              {isFirst ? (
                <button
                  type="button"
                  disabled={busy}
                  onClick={() => startFeatureTour()}
                  className="btn btn-ghost text-[var(--text-secondary)]"
                >
                  <Compass />
                  改看功能导览
                </button>
              ) : (
                <button
                  type="button"
                  disabled={busy}
                  onClick={() => goToStep(stepIndex - 1)}
                  className="btn btn-secondary"
                >
                  <ArrowLeft />
                  上一步
                </button>
              )}
            </div>

            <div className="flex items-center gap-2">
              {!isLast && (
                <button
                  type="button"
                  disabled={busy}
                  onClick={() => goToStep(stepIndex + 1)}
                  className="btn btn-ghost"
                >
                  跳过此步
                </button>
              )}
              {isLast ? (
                <button
                  type="button"
                  disabled={busy}
                  onClick={handleClose}
                  className="btn btn-primary"
                >
                  <Check />
                  完成并开始使用
                </button>
              ) : (
                <button
                  type="button"
                  disabled={busy}
                  onClick={() => goToStep(stepIndex + 1)}
                  className="btn btn-primary"
                >
                  下一步
                  <ArrowRight />
                </button>
              )}
            </div>
          </div>
        </motion.div>
      </motion.div>
    </MotionConfig>
  );
}
