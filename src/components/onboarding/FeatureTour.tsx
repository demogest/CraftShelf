import { driver, type Config, type DriveStep } from "driver.js";
import "driver.js/dist/driver.css";
import { useEffect, useRef } from "react";
import { api } from "../../api/tauri";
import {
  FEATURE_TOUR_STEPS,
  tourSelector,
  type FeatureTourStepDef,
} from "../../config/onboarding";
import { useAppStore } from "../../store/useAppStore";

export function FeatureTour() {
  const initialized = useAppStore((s) => s.initialized);
  const onboardingMode = useAppStore((s) => s.onboardingMode);
  const switchTourToWizard = useAppStore((s) => s.switchTourToWizard);
  const completeOnboarding = useAppStore((s) => s.completeOnboarding);
  const openModpackPreview = useAppStore((s) => s.openModpackPreview);

  const switchingToWizardRef = useRef(false);

  useEffect(() => {
    if (!initialized || onboardingMode !== "tour") return;

    let disposed = false;
    let instance: ReturnType<typeof driver> | null = null;
    switchingToWizardRef.current = false;

    const timer = window.setTimeout(() => {
      if (disposed) return;

      const resolvedDefs: FeatureTourStepDef[] = [];
      const driveSteps: DriveStep[] = [];

      for (const stepDef of FEATURE_TOUR_STEPS) {
        if (stepDef.anchor) {
          const sel = tourSelector(stepDef.anchor);
          const el = document.querySelector(sel);
          if (!el) continue;
          resolvedDefs.push(stepDef);
          driveSteps.push({
            element: sel,
            popover: {
              title: stepDef.title,
              description: stepDef.description,
              side: stepDef.side,
              align: stepDef.align,
            },
          });
        } else {
          resolvedDefs.push(stepDef);
          driveSteps.push({
            popover: {
              title: stepDef.title,
              description: stepDef.description,
              showButtons: ["next", "close"],
              showProgress: false,
            },
          });
        }
      }

      if (driveSteps.length === 0) {
        void completeOnboarding(true);
        return;
      }

      const hasWelcomeStep = resolvedDefs[0]?.id === "welcome";
      const spotlightTotal = hasWelcomeStep ? Math.max(1, resolvedDefs.length - 1) : resolvedDefs.length;
      const prefersReducedMotion = window.matchMedia("(prefers-reduced-motion: reduce)").matches;

      const config: Config = {
        animate: !prefersReducedMotion,
        smoothScroll: true,
        stagePadding: 6,
        stageRadius: 12,
        overlayOpacity: 0.62,
        overlayColor: "#02060c",
        showProgress: true,
        progressText: "{{current}} / {{total}}",
        showButtons: ["next", "previous", "close"],
        nextBtnText: "下一步 →",
        prevBtnText: "上一步",
        doneBtnText: "开始使用",
        allowClose: true,
        allowKeyboardControl: true,
        popoverClass: "craftshelf-tour-popover",
        steps: driveSteps,
        onPopoverRender: (popover, { state }) => {
          const idx = state.activeIndex ?? 0;
          const stepDef = resolvedDefs[idx];
          if (!stepDef) return;

          const isWelcome = stepDef.id === "welcome";

          if (stepDef.nextBtnText) {
            popover.nextButton.textContent = stepDef.nextBtnText;
          }

          // Clean up any previously injected elements before rendering the current step
          popover.wrapper
            .querySelectorAll(".craftshelf-tour-wizard-btn, .craftshelf-tour-skip-btn")
            .forEach((node) => node.remove());

          if (isWelcome) {
            const skipBtn = document.createElement("button");
            skipBtn.type = "button";
            skipBtn.className = "craftshelf-tour-skip-btn";
            skipBtn.textContent = "跳过";
            skipBtn.addEventListener("click", (e) => {
              e.preventDefault();
              e.stopPropagation();
              instance?.destroy();
            });
            popover.footer.insertAdjacentElement("afterbegin", skipBtn);
          } else if (hasWelcomeStep) {
            popover.progress.textContent = `${idx} / ${spotlightTotal}`;
          }

          if (stepDef.showImportCta) {
            const importBtn = document.createElement("button");
            importBtn.type = "button";
            importBtn.className = "craftshelf-tour-wizard-btn";
            importBtn.textContent = "导入整合包";
            importBtn.addEventListener("click", (e) => {
              e.preventDefault();
              e.stopPropagation();
              switchingToWizardRef.current = true;
              instance?.destroy();
              void (async () => {
                await completeOnboarding(true);
                const picked = await api.pickImportZip();
                if (picked) {
                  await openModpackPreview(picked);
                }
              })();
            });
            popover.nextButton.insertAdjacentElement("beforebegin", importBtn);
          }

          if (stepDef.showWizardCta) {
            const wizardBtn = document.createElement("button");
            wizardBtn.type = "button";
            wizardBtn.className = "craftshelf-tour-wizard-btn";
            wizardBtn.textContent = isWelcome ? "配置向导" : "配置向导";
            wizardBtn.addEventListener("click", (e) => {
              e.preventDefault();
              e.stopPropagation();
              switchingToWizardRef.current = true;
              instance?.destroy();
              switchTourToWizard();
            });

            popover.nextButton.insertAdjacentElement("beforebegin", wizardBtn);
          }
        },
        onDestroyed: () => {
          if (disposed || switchingToWizardRef.current) return;
          void completeOnboarding(true);
        },
      };

      instance = driver(config);
      instance.drive();
    }, 140);

    return () => {
      disposed = true;
      window.clearTimeout(timer);
      if (instance) {
        instance.destroy();
        instance = null;
      }
    };
  }, [initialized, onboardingMode, switchTourToWizard, completeOnboarding, openModpackPreview]);

  return null;
}
