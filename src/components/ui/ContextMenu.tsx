import {
  ClipboardCopy,
  ClipboardPaste,
  FolderOpen,
  FolderUp,
  Plus,
  RefreshCw,
  Scissors,
  Settings,
  TextSelect,
} from "lucide-react";
import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type KeyboardEvent as ReactKeyboardEvent,
  type MouseEvent as ReactMouseEvent,
} from "react";
import { createPortal } from "react-dom";
import { api } from "../../api/tauri";
import { ModpackUpgradeModal } from "../modals/ModpackUpgradeModal";
import { useAppStore } from "../../store/useAppStore";
import type { ActionMenuItem } from "./ActionMenu";

interface ContextMenuPayload {
  x: number;
  y: number;
  label: string;
  items: ActionMenuItem[];
}

type Listener = (payload: ContextMenuPayload | null) => void;
const listeners = new Set<Listener>();

function emitContextMenu(payload: ContextMenuPayload | null) {
  for (const fn of listeners) {
    fn(payload);
  }
}

export function openContextMenu(
  e: ReactMouseEvent | globalThis.MouseEvent,
  items: ActionMenuItem[],
  label = "快捷菜单",
) {
  e.preventDefault();
  e.stopPropagation();
  if (items.length === 0) {
    emitContextMenu(null);
    return;
  }
  emitContextMenu({
    x: e.clientX,
    y: e.clientY,
    label,
    items,
  });
}

export function closeContextMenu() {
  emitContextMenu(null);
}

const MARGIN = 8;

function clampPosition(x: number, y: number, rect: DOMRect) {
  const vw = window.innerWidth;
  const vh = window.innerHeight;
  const left = x + rect.width > vw - MARGIN ? Math.max(MARGIN, x - rect.width) : Math.max(MARGIN, x);
  const top = y + rect.height > vh - MARGIN ? Math.max(MARGIN, y - rect.height) : Math.max(MARGIN, y);
  return {
    left: Math.min(left, Math.max(MARGIN, vw - rect.width - MARGIN)),
    top: Math.min(top, Math.max(MARGIN, vh - rect.height - MARGIN)),
  };
}

function isEditableInput(el: Element | null): el is HTMLInputElement | HTMLTextAreaElement {
  if (!el) return false;
  if (el instanceof HTMLTextAreaElement) return true;
  if (el instanceof HTMLInputElement) {
    const nonText = new Set([
      "checkbox",
      "radio",
      "button",
      "submit",
      "reset",
      "range",
      "color",
      "file",
    ]);
    return !nonText.has(el.type.toLowerCase());
  }
  return false;
}

function setNativeInputValue(
  el: HTMLInputElement | HTMLTextAreaElement,
  nextValue: string,
  selectionPos: number,
) {
  const proto =
    el instanceof HTMLTextAreaElement
      ? HTMLTextAreaElement.prototype
      : HTMLInputElement.prototype;
  const descriptor = Object.getOwnPropertyDescriptor(proto, "value");
  if (descriptor?.set) {
    descriptor.set.call(el, nextValue);
  } else {
    el.value = nextValue;
  }
  el.dispatchEvent(new Event("input", { bubbles: true }));
  el.focus();
  try {
    el.setSelectionRange(selectionPos, selectionPos);
  } catch {
    // Some input types do not support setSelectionRange
  }
}

export interface GlobalContextMenuProps {
  onCreatePreset: () => void;
  onImportPresetClick: () => void;
}

export function GlobalContextMenu({
  onCreatePreset,
  onImportPresetClick,
}: GlobalContextMenuProps) {
  const [menu, setMenu] = useState<ContextMenuPayload | null>(null);
  const [upgrade, setUpgrade] = useState(false);
  const [pos, setPos] = useState<{ left: number; top: number } | null>(null);
  const menuRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    const onEmit: Listener = (payload) => {
      setPos(null);
      setMenu(payload);
    };
    listeners.add(onEmit);
    return () => {
      listeners.delete(onEmit);
    };
  }, []);

  // Globally disable WebView2 debug context menu & browser shortcuts, replacing with CraftShelf menu
  useEffect(() => {
    const handleContextMenu = (e: globalThis.MouseEvent) => {
      if (e.defaultPrevented) return;
      e.preventDefault();

      const target = e.target instanceof Element ? e.target : null;
      const store = useAppStore.getState();

      // 1. Editable input / textarea menu
      if (isEditableInput(target)) {
        const disabled = target.disabled;
        const readOnly = target.readOnly;
        const start = target.selectionStart ?? 0;
        const end = target.selectionEnd ?? 0;
        const hasSelection = end > start;
        const selectedText = hasSelection ? target.value.slice(start, end) : "";

        const items: ActionMenuItem[] = [
          {
            id: "edit-cut",
            label: "剪切",
            icon: <Scissors className="w-3.5 h-3.5" />,
            hint: "Ctrl+X",
            disabled: disabled || readOnly || !hasSelection,
            onSelect: () => {
              void navigator.clipboard.writeText(selectedText).then(() => {
                const next = target.value.slice(0, start) + target.value.slice(end);
                setNativeInputValue(target, next, start);
              });
            },
          },
          {
            id: "edit-copy",
            label: "复制",
            icon: <ClipboardCopy className="w-3.5 h-3.5" />,
            hint: "Ctrl+C",
            disabled: !hasSelection,
            onSelect: () => {
              void navigator.clipboard.writeText(selectedText);
            },
          },
          {
            id: "edit-paste",
            label: "粘贴",
            icon: <ClipboardPaste className="w-3.5 h-3.5" />,
            hint: "Ctrl+V",
            disabled: disabled || readOnly,
            onSelect: () => {
              void navigator.clipboard
                .readText()
                .then((clip) => {
                  if (clip == null) return;
                  const next = target.value.slice(0, start) + clip + target.value.slice(end);
                  setNativeInputValue(target, next, start + clip.length);
                })
                .catch(() => {
                  store.pushToast("error", "无法读取剪贴板内容");
                });
            },
          },
          {
            id: "edit-select-all",
            label: "全选",
            icon: <TextSelect className="w-3.5 h-3.5" />,
            hint: "Ctrl+A",
            dividerBefore: true,
            disabled: target.value.length === 0,
            onSelect: () => {
              target.focus();
              target.select();
            },
          },
        ];

        emitContextMenu({ x: e.clientX, y: e.clientY, label: "编辑菜单", items });
        return;
      }

      // 2. Non-editable selected text menu
      const selected = window.getSelection()?.toString().trim() ?? "";
      if (selected.length > 0) {
        emitContextMenu({
          x: e.clientX,
          y: e.clientY,
          label: "文本菜单",
          items: [
            {
              id: "copy-selection",
              label: "复制选中文本",
              icon: <ClipboardCopy className="w-3.5 h-3.5" />,
              hint: "Ctrl+C",
              onSelect: () => {
                void navigator.clipboard
                  .writeText(selected)
                  .then(() => store.pushToast("success", "已复制到剪贴板"))
                  .catch(() => store.pushToast("error", "复制失败"));
              },
            },
          ],
        });
        return;
      }

      // 3. App canvas default menu
      const items: ActionMenuItem[] = [
        {
          id: "app-refresh",
          label: "刷新数据",
          icon: <RefreshCw className="w-3.5 h-3.5" />,
          onSelect: () => {
            void store.refreshAll();
            void store.refreshEnvironment();
          },
        },
        {
          id: "app-new-preset",
          label: "新建空白预设",
          icon: <Plus className="w-3.5 h-3.5" />,
          dividerBefore: true,
          onSelect: onCreatePreset,
        },
        {
          id: "app-import-preset",
          label: "导入分享包 (.mcpreset.zip)",
          icon: <FolderUp className="w-3.5 h-3.5" />,
          onSelect: onImportPresetClick,
        },
        {
          id: "app-upgrade-modpack",
          label: "整合包升级",
          icon: <RefreshCw className="w-3.5 h-3.5" />,
          onSelect: () => setUpgrade(true),
        },
      ];

      const gameModsDir = store.config?.gameModsDir;
      if (gameModsDir) {
        items.push({
          id: "app-open-mods-dir",
          label: "打开游戏 mods 目录",
          icon: <FolderOpen className="w-3.5 h-3.5" />,
          dividerBefore: true,
          onSelect: () => {
            void api
              .openFolderInExplorer(gameModsDir)
              .catch((err) => store.pushToast("error", `打开目录失败: ${String(err)}`));
          },
        });
      }

      items.push({
        id: "app-open-settings",
        label: "设置与偏好",
        icon: <Settings className="w-3.5 h-3.5" />,
        dividerBefore: !gameModsDir,
        onSelect: () => store.openSettings("appearance"),
      });

      emitContextMenu({ x: e.clientX, y: e.clientY, label: "CraftShelf 菜单", items });
    };

    const handleGlobalKeyDown = (e: globalThis.KeyboardEvent) => {
      const key = e.key.toLowerCase();
      const ctrlOrMeta = e.ctrlKey || e.metaKey;
      // Disable browser debug / print / save shortcuts inside desktop shell
      if (
        e.key === "F12" ||
        (ctrlOrMeta && e.shiftKey && (key === "i" || key === "j" || key === "c")) ||
        (ctrlOrMeta && (key === "p" || key === "s" || key === "u"))
      ) {
        e.preventDefault();
      }
    };

    window.addEventListener("contextmenu", handleContextMenu);
    window.addEventListener("keydown", handleGlobalKeyDown, true);
    return () => {
      window.removeEventListener("contextmenu", handleContextMenu);
      window.removeEventListener("keydown", handleGlobalKeyDown, true);
    };
  }, [onCreatePreset, onImportPresetClick]);

  useLayoutEffect(() => {
    if (!menu || !menuRef.current) return;
    setPos(clampPosition(menu.x, menu.y, menuRef.current.getBoundingClientRect()));
  }, [menu]);

  useEffect(() => {
    if (!menu) return;
    menuRef.current?.focus();

    const handlePointerDown = (e: PointerEvent) => {
      const node = e.target as Node | null;
      if (node && menuRef.current?.contains(node)) return;
      setMenu(null);
    };
    const handleDismiss = () => setMenu(null);
    const handleKeyDown = (e: globalThis.KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        setMenu(null);
      }
    };

    window.addEventListener("pointerdown", handlePointerDown, true);
    window.addEventListener("scroll", handleDismiss, true);
    window.addEventListener("resize", handleDismiss);
    window.addEventListener("blur", handleDismiss);
    window.addEventListener("keydown", handleKeyDown, true);
    return () => {
      window.removeEventListener("pointerdown", handlePointerDown, true);
      window.removeEventListener("scroll", handleDismiss, true);
      window.removeEventListener("resize", handleDismiss);
      window.removeEventListener("blur", handleDismiss);
      window.removeEventListener("keydown", handleKeyDown, true);
    };
  }, [menu]);

  const handleMenuKeyDown = useCallback((e: ReactKeyboardEvent<HTMLDivElement>) => {
    if (e.key === "Tab") {
      setMenu(null);
      return;
    }
    const buttons = menuRef.current
      ? Array.from(
          menuRef.current.querySelectorAll<HTMLButtonElement>('[role="menuitem"]:not(:disabled)'),
        )
      : [];
    if (buttons.length === 0) return;

    const currentIndex = buttons.indexOf(document.activeElement as HTMLButtonElement);
    if (e.key === "ArrowDown") {
      e.preventDefault();
      buttons[currentIndex < 0 ? 0 : (currentIndex + 1) % buttons.length]?.focus();
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      buttons[
        currentIndex < 0 ? buttons.length - 1 : (currentIndex - 1 + buttons.length) % buttons.length
      ]?.focus();
    } else if (e.key === "Home") {
      e.preventDefault();
      buttons[0]?.focus();
    } else if (e.key === "End") {
      e.preventDefault();
      buttons[buttons.length - 1]?.focus();
    }
  }, []);

  if (upgrade) return <ModpackUpgradeModal onClose={() => setUpgrade(false)} />;
  if (!menu) return null;

  return createPortal(
    <div
      ref={menuRef}
      role="menu"
      aria-label={menu.label}
      tabIndex={-1}
      onKeyDown={handleMenuKeyDown}
      onContextMenu={(e) => {
        e.preventDefault();
        e.stopPropagation();
      }}
      className="menu-panel fixed z-[70] w-52 max-h-[calc(100vh-16px)] overflow-y-auto focus:outline-none select-none"
      style={
        pos
          ? { top: pos.top, left: pos.left }
          : { top: -9999, left: -9999, visibility: "hidden" }
      }
    >
      {menu.items.map((item, idx) => (
        <div key={item.id}>
          {item.dividerBefore && idx > 0 && <div role="separator" className="menu-divider" />}
          <button
            type="button"
            role="menuitem"
            disabled={item.disabled}
            onClick={() => {
              if (item.disabled) return;
              setMenu(null);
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
  );
}
