import {
  forwardRef,
  useCallback,
  useEffect,
  useImperativeHandle,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type ReactNode,
  type Ref,
  type UIEvent,
} from "react";
import {
  DEFAULT_VIRTUALIZE_THRESHOLD,
  computeScrollTopForIndex,
  computeVirtualGridRange,
  computeVirtualListRange,
  shouldVirtualize,
  type ScrollAlign,
} from "../../utils/virtualRange";

export interface VirtualListHandle {
  scrollToIndex: (index: number, align?: ScrollAlign) => void;
  focusIndex: (index: number, align?: ScrollAlign) => void;
  getScrollElement: () => HTMLDivElement | null;
}

export interface VirtualListRenderMeta {
  isGrid: boolean;
  columns: number;
  isVirtualized: boolean;
}

export interface VirtualListProps<T> {
  items: readonly T[];
  getKey: (item: T, index: number) => string;
  /** Row height in pixels (used for virtualization math and grid row height). */
  itemHeight: number;
  renderItem: (item: T, index: number, meta: VirtualListRenderMeta) => ReactNode;
  /** Overscan rows above/below viewport (defaults to 4 for list, 1 for grid). */
  overscan?: number;
  /** Vertical gap between rows in pixels (default 0). */
  gap?: number;
  /** Horizontal gap between grid columns in pixels (defaults to `gap`). */
  columnGap?: number;
  /** Fixed column count or responsive resolver receiving container content width. */
  columns?: number | ((containerWidth: number) => number);
  /** Minimum item count to enable virtualization automatically (default 60). */
  threshold?: number;
  /** Override automatic threshold check. */
  virtualize?: boolean;
  /** When this index changes to a valid index, scroll it into view automatically. */
  activeIndex?: number | null;
  /** Changing this key resets scroll position to the top (e.g. switching presets). */
  resetScrollKey?: string | number | null;
  /** Outer scrollable container className. */
  className?: string;
  /** Inner list/grid container className (receives rounded border/surface styles). */
  innerClassName?: string;
  /** Non-virtualized grid className override (e.g. Tailwind container-query grid). */
  nonVirtualizedInnerClassName?: string;
  /** Render a subtle bottom divider between rows when in single-column mode. */
  rowDivider?: boolean;
  onScroll?: (scrollTop: number) => void;
  role?: string;
  ariaLabel?: string;
  testId?: string;
}

const DEFAULT_FALLBACK_VIEWPORT_HEIGHT = 600;

function VirtualListInner<T>(
  {
    items,
    getKey,
    itemHeight,
    renderItem,
    overscan,
    gap = 0,
    columnGap,
    columns,
    threshold = DEFAULT_VIRTUALIZE_THRESHOLD,
    virtualize,
    activeIndex,
    resetScrollKey,
    className = "",
    innerClassName = "",
    nonVirtualizedInnerClassName,
    rowDivider = false,
    onScroll,
    role,
    ariaLabel,
    testId,
  }: VirtualListProps<T>,
  ref: Ref<VirtualListHandle>,
) {
  const scrollRef = useRef<HTMLDivElement | null>(null);
  const canvasRef = useRef<HTMLDivElement | null>(null);
  const prevResetKeyRef = useRef<string | number | null | undefined>(resetScrollKey);
  const prevActiveIndexRef = useRef<number | null | undefined>(undefined);
  const pendingFocusRafRef = useRef<number | null>(null);

  const [scrollTop, setScrollTop] = useState(0);
  const [viewportHeight, setViewportHeight] = useState(DEFAULT_FALLBACK_VIEWPORT_HEIGHT);
  const [contentWidth, setContentWidth] = useState(0);

  const isVirtualized = virtualize ?? shouldVirtualize(items.length, threshold);
  const isResponsiveGrid = typeof columns === "function";

  const resolvedColumns = useMemo(() => {
    if (typeof columns === "function") {
      const value = columns(contentWidth);
      return Number.isFinite(value) && value >= 1 ? Math.floor(value) : 1;
    }
    if (typeof columns === "number" && Number.isFinite(columns) && columns >= 1) {
      return Math.floor(columns);
    }
    return 1;
  }, [columns, contentWidth]);

  const isGrid = isResponsiveGrid || resolvedColumns > 1;
  const effectiveOverscan = overscan ?? (isGrid ? 1 : 4);
  const effectiveColumnGap = columnGap ?? gap;

  const measure = useCallback(() => {
    const el = scrollRef.current;
    if (!el) return;
    const style = window.getComputedStyle(el);
    const padX =
      (Number.parseFloat(style.paddingLeft) || 0) +
      (Number.parseFloat(style.paddingRight) || 0);
    const nextWidth = Math.max(0, el.clientWidth - padX);
    const nextHeight = Math.max(0, el.clientHeight);
    if (nextWidth > 0) setContentWidth((prev) => (prev === nextWidth ? prev : nextWidth));
    if (nextHeight > 0) {
      setViewportHeight((prev) => (prev === nextHeight ? prev : nextHeight));
    }
    const canvasOffsetTop = canvasRef.current ? canvasRef.current.offsetTop : 0;
    const localScrollTop = Math.max(0, el.scrollTop - canvasOffsetTop);
    setScrollTop((prev) => (prev === localScrollTop ? prev : localScrollTop));
  }, []);

  useLayoutEffect(() => {
    if (!isVirtualized && !isResponsiveGrid) return;
    measure();
  }, [isVirtualized, isResponsiveGrid, measure]);

  useEffect(() => {
    if (!isVirtualized && !isResponsiveGrid) return;
    const el = scrollRef.current;
    if (!el || typeof ResizeObserver === "undefined") return;

    const ro = new ResizeObserver((entries) => {
      const entry = entries[0];
      if (!entry) return;
      const nextWidth = Math.max(0, entry.contentRect.width);
      // Use clientHeight so scrolled content covering the scrollport's vertical padding stays rendered.
      const nextHeight = Math.max(0, el.clientHeight || entry.contentRect.height);
      if (nextWidth > 0) setContentWidth((prev) => (prev === nextWidth ? prev : nextWidth));
      if (nextHeight > 0) {
        setViewportHeight((prev) => (prev === nextHeight ? prev : nextHeight));
      }
    });
    ro.observe(el);
    return () => ro.disconnect();
  }, [isVirtualized, isResponsiveGrid]);

  useEffect(() => {
    return () => {
      if (pendingFocusRafRef.current !== null) {
        window.cancelAnimationFrame(pendingFocusRafRef.current);
      }
    };
  }, []);

  useEffect(() => {
    if (prevResetKeyRef.current === resetScrollKey) return;
    prevResetKeyRef.current = resetScrollKey;
    const el = scrollRef.current;
    if (el) el.scrollTop = 0;
    setScrollTop(0);
  }, [resetScrollKey]);

  const range = useMemo(() => {
    if (!isVirtualized) {
      return {
        startIndex: 0,
        endIndex: items.length,
        offsetTop: 0,
        totalHeight: 0,
        stride: itemHeight + gap,
        itemCount: items.length,
      };
    }
    if (isGrid) {
      return computeVirtualGridRange({
        itemCount: items.length,
        columns: resolvedColumns,
        rowHeight: itemHeight,
        viewportHeight,
        scrollTop,
        overscanRows: effectiveOverscan,
        gap,
      });
    }
    return computeVirtualListRange({
      itemCount: items.length,
      itemHeight,
      viewportHeight,
      scrollTop,
      overscan: effectiveOverscan,
      gap,
    });
  }, [
    isVirtualized,
    isGrid,
    items.length,
    resolvedColumns,
    itemHeight,
    viewportHeight,
    scrollTop,
    effectiveOverscan,
    gap,
  ]);

  // Clamp scrollTop when filtering shrinks the list below the previous scroll offset.
  useEffect(() => {
    if (!isVirtualized) return;
    const el = scrollRef.current;
    if (!el) return;
    const maxElScrollTop = Math.max(0, el.scrollHeight - el.clientHeight);
    if (el.scrollTop > maxElScrollTop) {
      el.scrollTop = maxElScrollTop;
    }
    const canvasOffsetTop = canvasRef.current ? canvasRef.current.offsetTop : 0;
    const localScrollTop = Math.max(0, el.scrollTop - canvasOffsetTop);
    const maxLocalScrollTop = Math.max(0, range.totalHeight - viewportHeight);
    const clampedLocal = Math.min(localScrollTop, maxLocalScrollTop);
    setScrollTop((prev) => (prev === clampedLocal ? prev : clampedLocal));
  }, [isVirtualized, range.totalHeight, viewportHeight]);

  const scrollToIndex = useCallback(
    (index: number, align: ScrollAlign = "auto") => {
      const el = scrollRef.current;
      if (!el || items.length === 0) return;
      const clampedIndex = Math.max(0, Math.min(items.length - 1, Math.floor(index)));

      if (!isVirtualized) {
        const target = el.querySelector<HTMLElement>(`[data-virtual-index="${clampedIndex}"]`);
        if (target && typeof target.scrollIntoView === "function") {
          const block = align === "auto" ? "nearest" : align;
          target.scrollIntoView({ block });
        }
        return;
      }

      const canvasOffsetTop = canvasRef.current ? canvasRef.current.offsetTop : 0;
      const localScrollTop = Math.max(0, el.scrollTop - canvasOffsetTop);
      const targetLocalScrollTop = computeScrollTopForIndex({
        index: clampedIndex,
        itemCount: items.length,
        itemHeight,
        viewportHeight,
        scrollTop: localScrollTop,
        columns: isGrid ? resolvedColumns : 1,
        gap,
        align,
      });
      const nextScrollTop =
        targetLocalScrollTop === localScrollTop
          ? el.scrollTop
          : targetLocalScrollTop + (targetLocalScrollTop === 0 ? 0 : canvasOffsetTop);

      if (el.scrollTop !== nextScrollTop) {
        el.scrollTop = nextScrollTop;
      }
      setScrollTop(Math.max(0, targetLocalScrollTop));
    },
    [items.length, isVirtualized, itemHeight, viewportHeight, isGrid, resolvedColumns, gap],
  );

  const focusIndex = useCallback(
    (index: number, align: ScrollAlign = "auto") => {
      if (items.length === 0) return;
      const clampedIndex = Math.max(0, Math.min(items.length - 1, Math.floor(index)));
      scrollToIndex(clampedIndex, align);

      if (pendingFocusRafRef.current !== null) {
        window.cancelAnimationFrame(pendingFocusRafRef.current);
      }

      const attemptFocus = () => {
        const el = scrollRef.current;
        if (!el) return;
        const wrapper = el.querySelector<HTMLElement>(`[data-virtual-index="${clampedIndex}"]`);
        if (!wrapper) return;
        const focusable = wrapper.matches('[tabindex]:not([tabindex="-1"])')
          ? wrapper
          : wrapper.querySelector<HTMLElement>('[tabindex="0"], [data-mod-row="true"], [data-library-row="true"]');
        (focusable ?? wrapper).focus({ preventScroll: true });
      };

      const existing = scrollRef.current?.querySelector<HTMLElement>(
        `[data-virtual-index="${clampedIndex}"]`,
      );
      if (existing) {
        attemptFocus();
      } else {
        pendingFocusRafRef.current = window.requestAnimationFrame(() => {
          pendingFocusRafRef.current = null;
          attemptFocus();
        });
      }
    },
    [items.length, scrollToIndex],
  );

  useImperativeHandle(
    ref,
    () => ({
      scrollToIndex,
      focusIndex,
      getScrollElement: () => scrollRef.current,
    }),
    [scrollToIndex, focusIndex],
  );

  useEffect(() => {
    if (activeIndex === undefined || activeIndex === null || activeIndex < 0) {
      prevActiveIndexRef.current = activeIndex;
      return;
    }
    if (prevActiveIndexRef.current === activeIndex) return;
    prevActiveIndexRef.current = activeIndex;
    scrollToIndex(activeIndex, "auto");
  }, [activeIndex, scrollToIndex]);

  const handleScroll = useCallback(
    (e: UIEvent<HTMLDivElement>) => {
      const rawTop = e.currentTarget.scrollTop;
      const canvasOffsetTop = canvasRef.current ? canvasRef.current.offsetTop : 0;
      const localTop = Math.max(0, rawTop - canvasOffsetTop);
      setScrollTop(localTop);
      onScroll?.(rawTop);
    },
    [onScroll],
  );

  const meta: VirtualListRenderMeta = useMemo(
    () => ({
      isGrid,
      columns: isGrid ? resolvedColumns : 1,
      isVirtualized,
    }),
    [isGrid, resolvedColumns, isVirtualized],
  );

  const visibleItems = useMemo(() => {
    const slice = items.slice(range.startIndex, range.endIndex);
    const isTableBody = role === "rowgroup";
    return slice.map((item, offset) => {
      const index = range.startIndex + offset;
      const key = getKey(item, index);
      const showDivider = rowDivider && !isGrid && index < items.length - 1;
      const content = renderItem(item, index, meta);
      const itemStyle =
        isVirtualized || (rowDivider && !isGrid)
          ? { height: itemHeight }
          : undefined;

      return (
        <div
          key={key}
          role={isTableBody ? "none" : undefined}
          data-virtual-index={index}
          style={itemStyle}
          className={showDivider ? "border-b border-[var(--border-subtle)]" : undefined}
        >
          {content}
        </div>
      );
    });
  }, [items, range.startIndex, range.endIndex, role, getKey, rowDivider, isGrid, renderItem, meta, isVirtualized, itemHeight]);

  const isTableBody = role === "rowgroup";

  return (
    <div
      ref={scrollRef}
      role={role}
      aria-label={ariaLabel}
      data-testid={testId}
      data-virtualized={isVirtualized ? "true" : "false"}
      onScroll={handleScroll}
      className={`relative overflow-y-auto ${className}`}
    >
      {isVirtualized ? (
        <div
          ref={canvasRef}
          role={isTableBody ? "none" : undefined}
          className={`relative ${innerClassName}`}
          style={{ height: range.totalHeight, boxSizing: "content-box" }}
        >
          <div
            role={isTableBody ? "none" : undefined}
            style={
              isGrid
                ? {
                    position: "absolute",
                    top: range.offsetTop,
                    left: 0,
                    right: 0,
                    display: "grid",
                    gridTemplateColumns: `repeat(${resolvedColumns}, minmax(0, 1fr))`,
                    columnGap: effectiveColumnGap,
                    rowGap: gap,
                  }
                : {
                    position: "absolute",
                    top: range.offsetTop,
                    left: 0,
                    right: 0,
                  }
            }
          >
            {visibleItems}
          </div>
        </div>
      ) : (
        <div
          ref={canvasRef}
          role={isTableBody ? "none" : undefined}
          className={nonVirtualizedInnerClassName ?? innerClassName}
          style={
            !nonVirtualizedInnerClassName && isGrid
              ? {
                  display: "grid",
                  gridTemplateColumns: `repeat(${resolvedColumns}, minmax(0, 1fr))`,
                  columnGap: effectiveColumnGap,
                  rowGap: gap,
                }
              : undefined
          }
        >
          {visibleItems}
        </div>
      )}
    </div>
  );
}

export const VirtualList = forwardRef(VirtualListInner) as <T>(
  props: VirtualListProps<T> & { ref?: Ref<VirtualListHandle> },
) => ReactNode;
