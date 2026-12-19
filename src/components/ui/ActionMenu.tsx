import {
  useCallback,
  useEffect,
  useId,
  useLayoutEffect,
  useRef,
  useState,
  type KeyboardEvent,
  type ReactNode,
} from "react";
import { createPortal } from "react-dom";
import { Tooltip } from "./Tooltip";

export interface ActionMenuItem {
  id: string;
  label: ReactNode;
  icon?: ReactNode;
  hint?: string;
  disabled?: boolean;
  danger?: boolean;
  dividerBefore?: boolean;
  onSelect: () => void;
}

export interface ActionMenuProps {
  trigger: ReactNode;
  triggerLabel: string;
  triggerClassName?: string;
  triggerTooltip?: ReactNode;
  items: ActionMenuItem[];
  align?: "left" | "right";
  widthClass?: string;
}

const GAP = 4;
const MARGIN = 8;

function computeMenuPosition(
  trigger: DOMRect,
  menu: DOMRect,
  align: "left" | "right",
) {
  const vw = window.innerWidth;
  const vh = window.innerHeight;

  const fitsBelow = trigger.bottom + GAP + menu.height <= vh - MARGIN;
  const fitsAbove = trigger.top - GAP - menu.height >= MARGIN;
  const openAbove = !fitsBelow && fitsAbove;

  let top = openAbove ? trigger.top - GAP - menu.height : trigger.bottom + GAP;
  top = Math.max(MARGIN, Math.min(top, vh - MARGIN - menu.height));

  let left = align === "left" ? trigger.left : trigger.right - menu.width;
  left = Math.max(MARGIN, Math.min(left, vw - MARGIN - menu.width));

  return { top, left };
}

export function ActionMenu({
  trigger,
  triggerLabel,
  triggerClassName,
  triggerTooltip,
  items,
  align = "right",
  widthClass,
}: ActionMenuProps) {
  const menuId = useId();
  const triggerRef = useRef<HTMLButtonElement | null>(null);
  const menuRef = useRef<HTMLDivElement | null>(null);
  const pendingFocusRef = useRef<"first" | "last" | "container" | null>(null);

  const [open, setOpen] = useState(false);
  const [pos, setPos] = useState<{ top: number; left: number } | null>(null);

  const getEnabledButtons = useCallback((): HTMLButtonElement[] => {
    if (!menuRef.current) return [];
    return Array.from(
      menuRef.current.querySelectorAll<HTMLButtonElement>(
        '[role="menuitem"]:not(:disabled)',
      ),
    );
  }, []);

  const close = useCallback((restoreFocus = false) => {
    setOpen(false);
    setPos(null);
    if (restoreFocus) {
      window.requestAnimationFrame(() => {
        triggerRef.current?.focus();
      });
    }
  }, []);

  const openMenu = useCallback((focusTarget: "first" | "last" | "container") => {
    pendingFocusRef.current = focusTarget;
    setOpen(true);
  }, []);

  useLayoutEffect(() => {
    if (!open || !triggerRef.current || !menuRef.current) return;
    const updatePosition = () => {
      if (!triggerRef.current || !menuRef.current) return;
      setPos(
        computeMenuPosition(
          triggerRef.current.getBoundingClientRect(),
          menuRef.current.getBoundingClientRect(),
          align,
        ),
      );
    };
    updatePosition();
  }, [open, align, items.length]);

  useEffect(() => {
    if (!open) return;

    const target = pendingFocusRef.current;
    pendingFocusRef.current = null;
    if (target === "first") {
      const buttons = getEnabledButtons();
      (buttons[0] ?? menuRef.current)?.focus();
    } else if (target === "last") {
      const buttons = getEnabledButtons();
      (buttons[buttons.length - 1] ?? menuRef.current)?.focus();
    } else {
      menuRef.current?.focus();
    }
  }, [open, getEnabledButtons]);

  useEffect(() => {
    if (!open) return;

    const handlePointerDown = (e: PointerEvent) => {
      const node = e.target as Node | null;
      if (!node) return;
      if (triggerRef.current?.contains(node) || menuRef.current?.contains(node)) {
        return;
      }
      close(false);
    };

    const handleScroll = (e: Event) => {
      const node = e.target as Node | null;
      if (node && menuRef.current?.contains(node)) return;
      close(false);
    };

    const handleResize = () => close(false);

    const handleKeyDown = (e: globalThis.KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        close(true);
      }
    };

    window.addEventListener("pointerdown", handlePointerDown, true);
    window.addEventListener("scroll", handleScroll, true);
    window.addEventListener("resize", handleResize);
    window.addEventListener("keydown", handleKeyDown, true);

    return () => {
      window.removeEventListener("pointerdown", handlePointerDown, true);
      window.removeEventListener("scroll", handleScroll, true);
      window.removeEventListener("resize", handleResize);
      window.removeEventListener("keydown", handleKeyDown, true);
    };
  }, [open, close]);

  const handleTriggerKeyDown = (e: KeyboardEvent<HTMLButtonElement>) => {
    if (e.key === "ArrowDown") {
      e.preventDefault();
      openMenu("first");
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      openMenu("last");
    }
  };

  const handleMenuKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    if (e.key === "Tab") {
      close(false);
      return;
    }

    const buttons = getEnabledButtons();
    if (buttons.length === 0) return;

    const currentIndex = buttons.indexOf(document.activeElement as HTMLButtonElement);

    if (e.key === "ArrowDown") {
      e.preventDefault();
      const nextIndex = currentIndex < 0 ? 0 : (currentIndex + 1) % buttons.length;
      buttons[nextIndex]?.focus();
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      const prevIndex =
        currentIndex < 0
          ? buttons.length - 1
          : (currentIndex - 1 + buttons.length) % buttons.length;
      buttons[prevIndex]?.focus();
    } else if (e.key === "Home") {
      e.preventDefault();
      buttons[0]?.focus();
    } else if (e.key === "End") {
      e.preventDefault();
      buttons[buttons.length - 1]?.focus();
    }
  };

  const triggerButton = (
    <button
      ref={triggerRef}
      type="button"
      aria-label={triggerLabel}
      aria-haspopup="menu"
      aria-expanded={open}
      aria-controls={open ? menuId : undefined}
      onClick={() => {
        if (open) {
          close(false);
        } else {
          openMenu("container");
        }
      }}
      onKeyDown={handleTriggerKeyDown}
      className={triggerClassName ?? "btn-icon"}
    >
      {trigger}
    </button>
  );

  return (
    <>
      <Tooltip content={triggerTooltip} disabled={open || !triggerTooltip}>
        {triggerButton}
      </Tooltip>

      {open &&
        createPortal(
          <div
            ref={menuRef}
            id={menuId}
            role="menu"
            aria-label={triggerLabel}
            tabIndex={-1}
            onKeyDown={handleMenuKeyDown}
            className={`menu-panel fixed z-50 max-h-[calc(100vh-16px)] overflow-y-auto focus:outline-none ${widthClass ?? "w-48"}`}
            style={
              pos
                ? { top: pos.top, left: pos.left }
                : { top: -9999, left: -9999, visibility: "hidden" }
            }
          >
            {items.map((item, idx) => (
              <div key={item.id}>
                {item.dividerBefore && idx > 0 && (
                  <div role="separator" className="menu-divider" />
                )}
                <button
                  type="button"
                  role="menuitem"
                  disabled={item.disabled}
                  onClick={() => {
                    if (item.disabled) return;
                    close(false);
                    item.onSelect();
                  }}
                  className={`menu-item ${item.danger ? "menu-item-danger" : ""}`}
                >
                  {item.icon && (
                    <span
                      aria-hidden="true"
                      className="inline-flex items-center justify-center shrink-0 w-3.5 h-3.5 [&>svg]:w-3.5 [&>svg]:h-3.5 opacity-85"
                    >
                      {item.icon}
                    </span>
                  )}
                  <span className="flex-1 min-w-0 truncate">{item.label}</span>
                  {item.hint && (
                    <span className="ml-2 shrink-0 text-[11px] font-normal text-[var(--text-muted)]">
                      {item.hint}
                    </span>
                  )}
                </button>
              </div>
            ))}
          </div>,
          document.body,
        )}
    </>
  );
}
