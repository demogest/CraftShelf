export interface PaginationInput {
  page: number;
  pageSize: number;
  totalHits: number;
  itemCount: number;
}

export interface PaginationInfo {
  page: number;
  pageSize: number;
  totalHits: number;
  totalPages: number;
  displayTotalPages: number;
  itemCount: number;
  hasPrev: boolean;
  hasNext: boolean;
  isOutOfRangeEmptyPage: boolean;
  fallbackPage: number;
}

export function normalizePositiveInt(value: number, fallback = 1): number {
  if (!Number.isFinite(value)) return fallback;
  const floored = Math.floor(value);
  return floored >= 1 ? floored : fallback;
}

export function normalizeNonNegativeInt(value: number): number {
  if (!Number.isFinite(value)) return 0;
  const floored = Math.floor(value);
  return floored >= 0 ? floored : 0;
}

export function clampPage(page: number, totalPages: number): number {
  const safeTotal = normalizePositiveInt(totalPages, 1);
  const safePage = normalizePositiveInt(page, 1);
  return Math.min(safePage, safeTotal);
}

export function computePagination(input: PaginationInput): PaginationInfo {
  const page = normalizePositiveInt(input.page, 1);
  const pageSize = normalizePositiveInt(input.pageSize, 1);
  const totalHits = normalizeNonNegativeInt(input.totalHits);
  const itemCount = normalizeNonNegativeInt(input.itemCount);

  const rawTotalPages = totalHits > 0 ? Math.ceil(totalHits / pageSize) : 1;
  const totalPages = Math.max(1, rawTotalPages);

  // When a page past page 1 returns no items, the backend totalHits is stale,
  // overstated across merged providers, or the user navigated past the real end.
  const isOutOfRangeEmptyPage = page > 1 && itemCount === 0;

  let displayTotalPages: number;
  if (isOutOfRangeEmptyPage) {
    displayTotalPages = Math.max(1, Math.min(totalPages, page - 1));
  } else if (itemCount > 0 && page > totalPages) {
    // Aggregated sources can return items even if reported totalHits undercounted.
    displayTotalPages = page;
  } else {
    displayTotalPages = totalPages;
  }

  const fallbackPage = isOutOfRangeEmptyPage
    ? Math.max(1, Math.min(page - 1, displayTotalPages))
    : clampPage(page, displayTotalPages);

  const hasPrev = page > 1;
  const hasNext = !isOutOfRangeEmptyPage && itemCount > 0 && page < displayTotalPages;

  return {
    page,
    pageSize,
    totalHits,
    totalPages,
    displayTotalPages,
    itemCount,
    hasPrev,
    hasNext,
    isOutOfRangeEmptyPage,
    fallbackPage,
  };
}

export function getPrevPage(page: number, totalPages?: number): number {
  const safePage = normalizePositiveInt(page, 1);
  if (totalPages !== undefined) {
    const safeTotal = normalizePositiveInt(totalPages, 1);
    if (safePage > safeTotal) {
      return safeTotal;
    }
  }
  return Math.max(1, safePage - 1);
}

export function getNextPage(page: number, totalPages: number, hasNext: boolean): number {
  const safePage = normalizePositiveInt(page, 1);
  if (!hasNext) return safePage;
  const safeTotal = normalizePositiveInt(totalPages, 1);
  return Math.min(safeTotal, safePage + 1);
}
