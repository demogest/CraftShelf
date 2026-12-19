import { driver, type Config, type DriveStep } from "driver.js";
import "driver.js/dist/driver.css";
import { useEffect, useRef } from "react";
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
        doneBtnText: "完成并开始使用",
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
            .querySelectorAll(".craftshelf-tour-wizard-cta, .craftshelf-tour-skip-btn")
            .forEach((node) => node.remove());

          if (isWelcome) {
            // Replace progress text on welcome card with a subtle "skip" action on footer left
            const skipBtn = document.createElement("button");
            skipBtn.type = "button";
            skipBtn.className = "craftshelf-tour-skip-btn";
            skipBtn.textContent = "跳过导览";
            skipBtn.addEventListener("click", (e) => {
              e.preventDefault();
              e.stopPropagation();
              instance?.destroy();
            });
            popover.footer.insertAdjacentElement("afterbegin", skipBtn);
          } else if (hasWelcomeStep) {
            popover.progress.textContent = `${idx} / ${spotlightTotal}`;
          }

          if (stepDef.showWizardCta) {
            const ctaWrap = document.createElement("div");
            ctaWrap.className = "craftshelf-tour-wizard-cta";

            const ctaBtn = document.createElement("button");
            ctaBtn.type = "button";
            ctaBtn.className = "craftshelf-tour-wizard-btn";
            ctaBtn.innerHTML = `
              <span class="craftshelf-tour-wizard-body">
                <span class="craftshelf-tour-wizard-title">${
                  isWelcome ? "改用「全套配置向导」" : "继续进入「全套配置向导」"
                }</span>
                <span class="craftshelf-tour-wizard-sub">${
                  isWelcome
                    ? "跳过导览，分步完成 Java、游戏目录与首个预设配置"
                    : "按向导一步步配好 Java、游戏目录与首个模组预设"
                }</span>
              </span>
              <span class="craftshelf-tour-wizard-arrow" aria-hidden="true">›</span>
            `;

            ctaBtn.addEventListener("click", (e) => {
              e.preventDefault();
              e.stopPropagation();
              switchingToWizardRef.current = true;
              instance?.destroy();
              switchTourToWizard();
            });

            ctaWrap.appendChild(ctaBtn);
            popover.description.insertAdjacentElement("afterend", ctaWrap);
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
  }, [initialized, onboardingMode, switchTourToWizard, completeOnboarding]);

  return null;
}
