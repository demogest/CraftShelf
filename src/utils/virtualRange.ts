/** Default minimum item count before virtual rendering activates automatically. */
export const DEFAULT_VIRTUALIZE_THRESHOLD = 60;

export type ScrollAlign = "auto" | "start" | "center" | "end";

export interface VirtualListRangeInput {
  itemCount: number;
  itemHeight: number;
  viewportHeight: number;
  scrollTop: number;
  overscan?: number;
  gap?: number;
}

export interface VirtualListRange {
  /** Inclusive 0-based index of the first item to render. */
  startIndex: number;
  /** Exclusive 0-based end index (`items.slice(startIndex, endIndex)`). */
  endIndex: number;
  /** Pixel offset from the start of the list content to `startIndex`. */
  offsetTop: number;
  /** Total scrollable content height in pixels. */
  totalHeight: number;
  /** Distance in pixels between consecutive item starts (`itemHeight + gap`). */
  stride: number;
  /** Total number of items considered after sanitization. */
  itemCount: number;
}

export interface VirtualGridRangeInput {
  itemCount: number;
  columns: number;
  rowHeight: number;
  viewportHeight: number;
  scrollTop: number;
  overscanRows?: number;
  gap?: number;
}

export interface VirtualGridRange extends VirtualListRange {
  /** Effective sanitized column count (`>= 1`). */
  columns: number;
  /** Inclusive 0-based index of the first rendered row. */
  rowStart: number;
  /** Exclusive 0-based index of the last rendered row. */
  rowEnd: number;
  /** Total number of rows needed for all items. */
  totalRows: number;
}

export interface ScrollToIndexInput {
  index: number;
  itemCount: number;
  itemHeight: number;
  viewportHeight: number;
  scrollTop: number;
  columns?: number;
  gap?: number;
  align?: ScrollAlign;
  /** Offset in pixels from the scroll container top edge to the first row (padding + border). */
  offsetTop?: number;
  /** Trailing offset in pixels below the last row (bottom border + padding). */
  offsetBottom?: number;
}

function sanitizeNonNegativeInt(value: number): number {
  if (!Number.isFinite(value)) return 0;
  const floored = Math.floor(value);
  return floored > 0 ? floored : 0;
}

function sanitizePositiveNumber(value: number, fallback: number): number {
  if (!Number.isFinite(value) || value <= 0) return fallback;
  return value;
}

function sanitizeNonNegativeNumber(value: number): number {
  if (!Number.isFinite(value) || value <= 0) return 0;
  return value;
}

/**
 * Returns whether virtual rendering should be enabled for a list of `itemCount` items.
 */
export function shouldVirtualize(
  itemCount: number,
  threshold: number = DEFAULT_VIRTUALIZE_THRESHOLD,
): boolean {
  const safeCount = sanitizeNonNegativeInt(itemCount);
  const safeThreshold = Math.max(1, sanitizeNonNegativeInt(threshold));
  return safeCount >= safeThreshold;
}

/**
 * Computes total content height for `rowCount` uniform rows separated by `gap`.
 */
export function computeTotalHeight(rowCount: number, rowHeight: number, gap: number = 0): number {
  const safeRows = sanitizeNonNegativeInt(rowCount);
  if (safeRows === 0) return 0;
  const safeHeight = sanitizePositiveNumber(rowHeight, 1);
  const safeGap = sanitizeNonNegativeNumber(gap);
  return safeRows * safeHeight + (safeRows - 1) * safeGap;
}

/**
 * Computes the visible `[startIndex, endIndex)` slice, top offset, and total height
 * for a single-column uniform-height virtual list.
 */
export function computeVirtualListRange(input: VirtualListRangeInput): VirtualListRange {
  const itemCount = sanitizeNonNegativeInt(input.itemCount);
  const itemHeight = sanitizePositiveNumber(input.itemHeight, 1);
  const gap = sanitizeNonNegativeNumber(input.gap ?? 0);
  const stride = itemHeight + gap;

  if (itemCount === 0) {
    return {
      startIndex: 0,
      endIndex: 0,
      offsetTop: 0,
      totalHeight: 0,
      stride,
      itemCount: 0,
    };
  }

  const viewportHeight = sanitizeNonNegativeNumber(input.viewportHeight);
  const overscan = sanitizeNonNegativeInt(input.overscan ?? 4);
  const totalHeight = computeTotalHeight(itemCount, itemHeight, gap);
  const maxScrollTop = Math.max(0, totalHeight - viewportHeight);
  const clampedScrollTop = Math.min(Math.max(0, sanitizeNonNegativeNumber(input.scrollTop)), maxScrollTop);

  const visibleStart = Math.floor(clampedScrollTop / stride);
  const visibleBottom = clampedScrollTop + viewportHeight;
  const visibleEndExclusive =
    viewportHeight === 0
      ? Math.min(itemCount, visibleStart + 1)
      : Math.ceil(visibleBottom / stride);

  const startIndex = Math.max(0, Math.min(itemCount - 1, visibleStart - overscan));
  const endIndex = Math.max(startIndex, Math.min(itemCount, visibleEndExclusive + overscan));
  const offsetTop = startIndex * stride;

  return {
    startIndex,
    endIndex,
    offsetTop,
    totalHeight,
    stride,
    itemCount,
  };
}

/**
 * Computes adaptive column count for a responsive grid based on container width.
 */
export function computeGridColumnCount(
  containerWidth: number,
  minColumnWidth: number,
  gap: number = 0,
  maxColumns: number = Number.POSITIVE_INFINITY,
): number {
  const width = sanitizeNonNegativeNumber(containerWidth);
  const minWidth = sanitizePositiveNumber(minColumnWidth, 1);
  const safeGap = sanitizeNonNegativeNumber(gap);
  const cap = Number.isFinite(maxColumns) ? Math.max(1, Math.floor(maxColumns)) : Number.POSITIVE_INFINITY;

  if (width <= 0) return 1;
  const raw = Math.floor((width + safeGap) / (minWidth + safeGap));
  return Math.max(1, Math.min(cap, raw));
}

/**
 * Computes the visible `[startIndex, endIndex)` slice, row bounds, top offset, and
 * total height for a uniform-row multi-column virtual grid.
 */
export function computeVirtualGridRange(input: VirtualGridRangeInput): VirtualGridRange {
  const itemCount = sanitizeNonNegativeInt(input.itemCount);
  const columns = Math.max(1, sanitizeNonNegativeInt(input.columns));
  const rowHeight = sanitizePositiveNumber(input.rowHeight, 1);
  const gap = sanitizeNonNegativeNumber(input.gap ?? 0);
  const stride = rowHeight + gap;

  if (itemCount === 0) {
    return {
      startIndex: 0,
      endIndex: 0,
      offsetTop: 0,
      totalHeight: 0,
      stride,
      itemCount: 0,
      columns,
      rowStart: 0,
      rowEnd: 0,
      totalRows: 0,
    };
  }

  const totalRows = Math.ceil(itemCount / columns);
  const rowRange = computeVirtualListRange({
    itemCount: totalRows,
    itemHeight: rowHeight,
    viewportHeight: input.viewportHeight,
    scrollTop: input.scrollTop,
    overscan: input.overscanRows ?? 1,
    gap,
  });

  const startIndex = Math.min(itemCount, rowRange.startIndex * columns);
  const endIndex = Math.min(itemCount, rowRange.endIndex * columns);

  return {
    startIndex,
    endIndex,
    offsetTop: rowRange.offsetTop,
    totalHeight: rowRange.totalHeight,
    stride: rowRange.stride,
    itemCount,
    columns,
    rowStart: rowRange.startIndex,
    rowEnd: rowRange.endIndex,
    totalRows,
  };
}

/**
 * Computes the target `scrollTop` that makes `index` visible within the viewport.
 */
export function computeScrollTopForIndex(input: ScrollToIndexInput): number {
  const itemCount = sanitizeNonNegativeInt(input.itemCount);
  const viewportHeight = sanitizeNonNegativeNumber(input.viewportHeight);
  const currentScrollTop = sanitizeNonNegativeNumber(input.scrollTop);

  if (itemCount === 0) return 0;

  const columns = Math.max(1, sanitizeNonNegativeInt(input.columns ?? 1));
  const itemHeight = sanitizePositiveNumber(input.itemHeight, 1);
  const gap = sanitizeNonNegativeNumber(input.gap ?? 0);
  const offsetTop = sanitizeNonNegativeNumber(input.offsetTop ?? 0);
  const offsetBottom = sanitizeNonNegativeNumber(input.offsetBottom ?? 0);
  const stride = itemHeight + gap;
  const totalRows = Math.ceil(itemCount / columns);
  const totalHeight = offsetTop + computeTotalHeight(totalRows, itemHeight, gap) + offsetBottom;
  const maxScrollTop = Math.max(0, totalHeight - viewportHeight);

  if (!Number.isFinite(input.index)) {
    return Math.min(currentScrollTop, maxScrollTop);
  }
  const safeIndex = Math.max(0, Math.min(itemCount - 1, Math.floor(input.index)));
  const row = Math.floor(safeIndex / columns);
  const itemTop = offsetTop + row * stride;
  const itemBottom = itemTop + itemHeight;
  const align = input.align ?? "auto";

  let target: number;
  switch (align) {
    case "start":
      target = itemTop;
      break;
    case "center":
      target = itemTop - (viewportHeight - itemHeight) / 2;
      break;
    case "end":
      target = itemBottom - viewportHeight;
      break;
    case "auto":
    default:
      if (itemTop < currentScrollTop) {
        target = itemTop;
      } else if (itemBottom > currentScrollTop + viewportHeight) {
        target = itemHeight >= viewportHeight ? itemTop : itemBottom - viewportHeight;
      } else {
        target = currentScrollTop;
      }
      break;
  }

  return Math.max(0, Math.min(maxScrollTop, target));
}
