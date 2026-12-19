import {
  cloneElement,
  isValidElement,
  useCallback,
  useEffect,
  useId,
  useLayoutEffect,
  useRef,
  useState,
  type FocusEvent,
  type KeyboardEvent,
  type MouseEvent,
  type ReactElement,
  type ReactNode,
  type Ref,
} from "react";
import { createPortal } from "react-dom";

export type TooltipSide = "top" | "bottom" | "left" | "right";

export interface TooltipProps {
  /** Tooltip text / node. Falsy => tooltip disabled, child rendered as-is. */
  content: ReactNode;
  /** Preferred side; flips automatically when there is no room. Default "top". */
  side?: TooltipSide;
  /** Hover delay in ms before showing. Default 400. */
  delay?: number;
  /** Force-disable the tooltip without unwrapping the child. */
  disabled?: boolean;
  /**
   * Exactly one element that can hold a ref and receives mouse/focus events
   * (button, a, div, span…). Disabled <button>s emit no mouse events — wrap
   * them in a <span className="inline-flex"> first.
   */
  children: ReactElement;
}

const GAP = 6;
const MARGIN = 8;

type ChildProps = {
  ref?: Ref<HTMLElement>;
  onMouseEnter?: (e: MouseEvent<HTMLElement>) => void;
  onMouseLeave?: (e: MouseEvent<HTMLElement>) => void;
  onMouseDown?: (e: MouseEvent<HTMLElement>) => void;
  onFocus?: (e: FocusEvent<HTMLElement>) => void;
  onBlur?: (e: FocusEvent<HTMLElement>) => void;
  onClick?: (e: MouseEvent<HTMLElement>) => void;
  onKeyDown?: (e: KeyboardEvent<HTMLElement>) => void;
  "aria-describedby"?: string;
  "aria-label"?: string;
};

function assignRef<T>(ref: Ref<T> | undefined, value: T | null) {
  if (!ref) return;
  if (typeof ref === "function") ref(value);
  else (ref as { current: T | null }).current = value;
}

function computePosition(trigger: DOMRect, tip: DOMRect, preferred: TooltipSide) {
  const vw = window.innerWidth;
  const vh = window.innerHeight;
  const fits: Record<TooltipSide, boolean> = {
    top: trigger.top - GAP - tip.height >= MARGIN,
    bottom: trigger.bottom + GAP + tip.height <= vh - MARGIN,
    left: trigger.left - GAP - tip.width >= MARGIN,
    right: trigger.right + GAP + tip.width <= vw - MARGIN,
  };
  const opposite: Record<TooltipSide, TooltipSide> = {
    top: "bottom",
    bottom: "top",
    left: "right",
    right: "left",
  };
  const side = fits[preferred] ? preferred : fits[opposite[preferred]] ? opposite[preferred] : preferred;

  let top: number;
  let left: number;
  if (side === "top" || side === "bottom") {
    top = side === "top" ? trigger.top - GAP - tip.height : trigger.bottom + GAP;
    left = trigger.left + trigger.width / 2 - tip.width / 2;
  } else {
    left = side === "left" ? trigger.left - GAP - tip.width : trigger.right + GAP;
    top = trigger.top + trigger.height / 2 - tip.height / 2;
  }
  left = Math.max(MARGIN, Math.min(left, vw - MARGIN - tip.width));
  top = Math.max(MARGIN, Math.min(top, vh - MARGIN - tip.height));
  return { top, left, side };
}

/**
 * Lightweight portal tooltip. Does not wrap the child in an extra element, so
 * layout is unaffected. Shows on hover (after `delay`) and keyboard focus,
 * hides on leave / blur / mousedown / scroll / Escape.
 *
 *   <Tooltip content="克隆预设"><button aria-label="克隆预设" className="btn-icon">…</button></Tooltip>
 */
export function Tooltip({ content, side = "top", delay = 400, disabled, children }: TooltipProps) {
  const id = useId();
  const triggerRef = useRef<HTMLElement | null>(null);
  const tipRef = useRef<HTMLDivElement | null>(null);
  const timerRef = useRef<number | null>(null);
  const [open, setOpen] = useState(false);
  const [pos, setPos] = useState<{ top: number; left: number; side: TooltipSide } | null>(null);

  const enabled = !disabled && content !== null && content !== undefined && content !== false && content !== "";

  const clearTimer = () => {
    if (timerRef.current !== null) {
      window.clearTimeout(timerRef.current);
      timerRef.current = null;
    }
  };

  const hide = useCallback(() => {
    clearTimer();
    setOpen(false);
    setPos(null);
  }, []);

  const show = useCallback(
    (immediate: boolean) => {
      clearTimer();
      if (immediate) setOpen(true);
      else timerRef.current = window.setTimeout(() => setOpen(true), delay);
    },
    [delay],
  );

  useLayoutEffect(() => {
    if (!open || !triggerRef.current || !tipRef.current) return;
    setPos(
      computePosition(
        triggerRef.current.getBoundingClientRect(),
        tipRef.current.getBoundingClientRect(),
        side,
      ),
    );
  }, [open, side, content]);

  useEffect(() => {
    if (!open) return;
    const onKey = (e: globalThis.KeyboardEvent) => {
      if (e.key === "Escape") hide();
    };
    window.addEventListener("scroll", hide, true);
    window.addEventListener("resize", hide);
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener("scroll", hide, true);
      window.removeEventListener("resize", hide);
      window.removeEventListener("keydown", onKey);
    };
  }, [open, hide]);

  useEffect(() => {
    if (!enabled) hide();
  }, [enabled, hide]);

  useEffect(() => clearTimer, []);

  if (!isValidElement(children)) return children;
  if (!enabled) return children;

  const childProps = children.props as ChildProps;
  // Avoid screen readers announcing the same text twice for icon buttons.
  const duplicatesLabel = typeof content === "string" && content === childProps["aria-label"];

  const trigger = cloneElement(children as ReactElement<ChildProps>, {
    ref: (node: HTMLElement | null) => {
      triggerRef.current = node;
      assignRef(childProps.ref, node);
    },
    onMouseEnter: (e: MouseEvent<HTMLElement>) => {
      childProps.onMouseEnter?.(e);
      show(false);
    },
    onMouseLeave: (e: MouseEvent<HTMLElement>) => {
      childProps.onMouseLeave?.(e);
      hide();
    },
    onMouseDown: (e: MouseEvent<HTMLElement>) => {
      childProps.onMouseDown?.(e);
      hide();
    },
    onFocus: (e: FocusEvent<HTMLElement>) => {
      childProps.onFocus?.(e);
      let visible = true;
      try {
        visible = e.currentTarget.matches(":focus-visible");
      } catch {
        /* older engines */
      }
      if (visible) show(true);
    },
    onBlur: (e: FocusEvent<HTMLElement>) => {
      childProps.onBlur?.(e);
      hide();
    },
    // Hide on activation too: the trigger may become disabled (no mouseleave/blur afterwards).
    onClick: (e: MouseEvent<HTMLElement>) => {
      childProps.onClick?.(e);
      hide();
    },
    onKeyDown: (e: KeyboardEvent<HTMLElement>) => {
      childProps.onKeyDown?.(e);
      if (e.key === "Enter" || e.key === " ") hide();
    },
    "aria-describedby":
      open && !duplicatesLabel
        ? [childProps["aria-describedby"], id].filter(Boolean).join(" ")
        : childProps["aria-describedby"],
  });

  return (
    <>
      {trigger}
      {open &&
        createPortal(
          <div
            ref={tipRef}
            id={id}
            role="tooltip"
            data-side={pos?.side ?? side}
            className="tooltip"
            style={
              pos
                ? { top: pos.top, left: pos.left }
                : { top: -9999, left: -9999, visibility: "hidden" }
            }
          >
            {content}
          </div>,
          document.body,
        )}
    </>
  );
}
