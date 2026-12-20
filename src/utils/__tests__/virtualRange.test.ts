import assert from "node:assert/strict";
import { describe, it } from "node:test";
import {
  DEFAULT_VIRTUALIZE_THRESHOLD,
  computeGridColumnCount,
  computeScrollTopForIndex,
  computeTotalHeight,
  computeVirtualGridRange,
  computeVirtualListRange,
  shouldVirtualize,
} from "../virtualRange.ts";

describe("shouldVirtualize", () => {
  it("uses threshold 60 by default", () => {
    assert.equal(DEFAULT_VIRTUALIZE_THRESHOLD, 60);
    assert.equal(shouldVirtualize(0), false);
    assert.equal(shouldVirtualize(59), false);
    assert.equal(shouldVirtualize(60), true);
    assert.equal(shouldVirtualize(2000), true);
  });

  it("supports custom threshold and sanitizes invalid inputs", () => {
    assert.equal(shouldVirtualize(10, 10), true);
    assert.equal(shouldVirtualize(9, 10), false);
    assert.equal(shouldVirtualize(Number.NaN, 10), false);
    assert.equal(shouldVirtualize(-5, 10), false);
    assert.equal(shouldVirtualize(1, 0), true);
  });
});

describe("computeTotalHeight", () => {
  it("returns 0 for empty lists and accounts for gaps between rows only", () => {
    assert.equal(computeTotalHeight(0, 44, 8), 0);
    assert.equal(computeTotalHeight(1, 44, 8), 44);
    assert.equal(computeTotalHeight(3, 44, 8), 44 * 3 + 16);
    assert.equal(computeTotalHeight(100, 44), 4400);
  });
});

describe("computeVirtualListRange", () => {
  it("handles empty list cleanly", () => {
    const range = computeVirtualListRange({
      itemCount: 0,
      itemHeight: 44,
      viewportHeight: 440,
      scrollTop: 0,
    });
    assert.deepEqual(range, {
      startIndex: 0,
      endIndex: 0,
      offsetTop: 0,
      totalHeight: 0,
      stride: 44,
      itemCount: 0,
    });
  });

  it("handles single item and lists smaller than viewport", () => {
    const single = computeVirtualListRange({
      itemCount: 1,
      itemHeight: 44,
      viewportHeight: 600,
      scrollTop: 0,
      overscan: 4,
    });
    assert.equal(single.startIndex, 0);
    assert.equal(single.endIndex, 1);
    assert.equal(single.offsetTop, 0);
    assert.equal(single.totalHeight, 44);

    const small = computeVirtualListRange({
      itemCount: 5,
      itemHeight: 44,
      viewportHeight: 600,
      scrollTop: 100,
      overscan: 4,
    });
    assert.equal(small.startIndex, 0);
    assert.equal(small.endIndex, 5);
    assert.equal(small.offsetTop, 0);
    assert.equal(small.totalHeight, 220);
  });

  it("computes exact window, offset, and overscan mid-scroll", () => {
    const range = computeVirtualListRange({
      itemCount: 1000,
      itemHeight: 44,
      viewportHeight: 440,
      scrollTop: 440, // starts at index 10, shows 10..20
      overscan: 4,
    });
    assert.equal(range.startIndex, 6);
    assert.equal(range.endIndex, 24);
    assert.equal(range.offsetTop, 6 * 44);
    assert.equal(range.totalHeight, 44000);
    assert.equal(range.stride, 44);
  });

  it("includes partial rows intersecting top and bottom edges", () => {
    const range = computeVirtualListRange({
      itemCount: 500,
      itemHeight: 44,
      viewportHeight: 440,
      scrollTop: 450, // inside row 10, bottom is 890 (inside row 20)
      overscan: 0,
    });
    assert.equal(range.startIndex, 10);
    assert.equal(range.endIndex, 21);
    assert.equal(range.offsetTop, 440);
  });

  it("clamps overscan and scrollTop at the bottom of the list", () => {
    const range = computeVirtualListRange({
      itemCount: 100,
      itemHeight: 44,
      viewportHeight: 440,
      scrollTop: 999999,
      overscan: 4,
    });
    // maxScrollTop = 4400 - 440 = 3960 -> visible 90..100
    assert.equal(range.startIndex, 86);
    assert.equal(range.endIndex, 100);
    assert.equal(range.offsetTop, 86 * 44);
  });

  it("accounts for gap in stride, offsetTop, and totalHeight", () => {
    const range = computeVirtualListRange({
      itemCount: 200,
      itemHeight: 40,
      gap: 10,
      viewportHeight: 200,
      scrollTop: 500, // stride 50 -> starts row 10, bottom 700 -> rows 10..14
      overscan: 2,
    });
    assert.equal(range.stride, 50);
    assert.equal(range.startIndex, 8);
    assert.equal(range.endIndex, 16);
    assert.equal(range.offsetTop, 8 * 50);
    assert.equal(range.totalHeight, 200 * 40 + 199 * 10);
  });

  it("sanitizes negative, NaN, Infinity, and zero inputs", () => {
    const range = computeVirtualListRange({
      itemCount: 100,
      itemHeight: -10,
      viewportHeight: Number.NaN,
      scrollTop: Number.NEGATIVE_INFINITY,
      overscan: -3,
      gap: Number.NaN,
    });
    assert.equal(range.startIndex, 0);
    assert.equal(range.endIndex, 1);
    assert.equal(range.offsetTop, 0);
    assert.equal(range.stride, 1);
    assert.equal(range.totalHeight, 100);
  });

  it("keeps rendered row count strictly under 40 for 2000 items", () => {
    const range = computeVirtualListRange({
      itemCount: 2000,
      itemHeight: 44,
      viewportHeight: 720,
      scrollTop: 32000,
      overscan: 4,
    });
    const renderedCount = range.endIndex - range.startIndex;
    assert.ok(renderedCount < 40, `Expected < 40 rendered rows, got ${renderedCount}`);
  });
});

describe("computeGridColumnCount", () => {
  it("computes responsive columns accurately with gap and cap", () => {
    assert.equal(computeGridColumnCount(0, 260, 10), 1);
    assert.equal(computeGridColumnCount(500, 260, 10), 1);
    assert.equal(computeGridColumnCount(530, 260, 10), 2);
    assert.equal(computeGridColumnCount(1000, 260, 10), 3);
    assert.equal(computeGridColumnCount(2000, 260, 10, 3), 3);
  });
});

describe("computeVirtualGridRange", () => {
  it("handles empty grid", () => {
    const range = computeVirtualGridRange({
      itemCount: 0,
      columns: 3,
      rowHeight: 148,
      viewportHeight: 720,
      scrollTop: 0,
    });
    assert.equal(range.startIndex, 0);
    assert.equal(range.endIndex, 0);
    assert.equal(range.totalRows, 0);
    assert.equal(range.totalHeight, 0);
    assert.equal(range.columns, 3);
  });

  it("maps row slice to exact item indices with partial last row", () => {
    // 10 items, 3 columns -> 4 rows
    const range = computeVirtualGridRange({
      itemCount: 10,
      columns: 3,
      rowHeight: 100,
      gap: 10,
      viewportHeight: 500,
      scrollTop: 0,
      overscanRows: 1,
    });
    assert.equal(range.totalRows, 4);
    assert.equal(range.rowStart, 0);
    assert.equal(range.rowEnd, 4);
    assert.equal(range.startIndex, 0);
    assert.equal(range.endIndex, 10);
    assert.equal(range.totalHeight, 4 * 100 + 3 * 10);
  });

  it("keeps rendered grid cards strictly under 40 for 2000 mods", () => {
    const range = computeVirtualGridRange({
      itemCount: 2000,
      columns: 3,
      rowHeight: 148,
      gap: 10,
      viewportHeight: 720,
      scrollTop: 5000,
      overscanRows: 1,
    });
    const renderedCount = range.endIndex - range.startIndex;
    assert.ok(renderedCount < 40, `Expected < 40 rendered cards, got ${renderedCount}`);
    assert.equal(range.offsetTop, range.rowStart * 158);
  });
});

describe("computeScrollTopForIndex", () => {
  it("handles empty list and invalid index", () => {
    assert.equal(
      computeScrollTopForIndex({
        index: 5,
        itemCount: 0,
        itemHeight: 44,
        viewportHeight: 440,
        scrollTop: 100,
      }),
      0,
    );
    assert.equal(
      computeScrollTopForIndex({
        index: Number.NaN,
        itemCount: 20,
        itemHeight: 44,
        viewportHeight: 440,
        scrollTop: 120,
      }),
      120,
    );
  });

  it("keeps scrollTop unchanged when item is already fully visible in auto mode", () => {
    const next = computeScrollTopForIndex({
      index: 12,
      itemCount: 100,
      itemHeight: 44,
      viewportHeight: 440,
      scrollTop: 440, // rows 10..20 visible
      align: "auto",
    });
    assert.equal(next, 440);
  });

  it("scrolls minimally up or down in auto mode", () => {
    const up = computeScrollTopForIndex({
      index: 5,
      itemCount: 100,
      itemHeight: 44,
      viewportHeight: 440,
      scrollTop: 440,
      align: "auto",
    });
    assert.equal(up, 5 * 44);

    const down = computeScrollTopForIndex({
      index: 25,
      itemCount: 100,
      itemHeight: 44,
      viewportHeight: 440,
      scrollTop: 440,
      align: "auto",
    });
    assert.equal(down, 26 * 44 - 440);
  });

  it("supports start, center, end alignment and clamps to bounds", () => {
    assert.equal(
      computeScrollTopForIndex({
        index: 20,
        itemCount: 100,
        itemHeight: 44,
        viewportHeight: 440,
        scrollTop: 0,
        align: "start",
      }),
      20 * 44,
    );
    assert.equal(
      computeScrollTopForIndex({
        index: 20,
        itemCount: 100,
        itemHeight: 44,
        viewportHeight: 440,
        scrollTop: 0,
        align: "center",
      }),
      20 * 44 - (440 - 44) / 2,
    );
    assert.equal(
      computeScrollTopForIndex({
        index: 20,
        itemCount: 100,
        itemHeight: 44,
        viewportHeight: 440,
        scrollTop: 0,
        align: "end",
      }),
      21 * 44 - 440,
    );
    assert.equal(
      computeScrollTopForIndex({
        index: 999,
        itemCount: 100,
        itemHeight: 44,
        viewportHeight: 440,
        scrollTop: 0,
        align: "start",
      }),
      100 * 44 - 440,
    );
  });

  it("computes target row scrollTop accurately for multi-column grids", () => {
    // index 10 in 3-column grid is row 3 (0-based)
    const next = computeScrollTopForIndex({
      index: 10,
      itemCount: 100,
      itemHeight: 148,
      gap: 10,
      columns: 3,
      viewportHeight: 316, // fits 2 rows + gap
      scrollTop: 0,
      align: "auto",
    });
    const row3Top = 3 * 158;
    const row3Bottom = row3Top + 148;
    assert.equal(next, row3Bottom - 316);
  });

  it("aligns to itemTop in auto mode when item is taller than viewport", () => {
    const next = computeScrollTopForIndex({
      index: 0,
      itemCount: 20,
      itemHeight: 148,
      viewportHeight: 100,
      scrollTop: 0,
      align: "auto",
    });
    assert.equal(next, 0);

    const lower = computeScrollTopForIndex({
      index: 2,
      itemCount: 20,
      itemHeight: 148,
      gap: 10,
      viewportHeight: 100,
      scrollTop: 0,
      align: "auto",
    });
    assert.equal(lower, 2 * 158);
  });

  it("accounts for top padding/border offset and bottom offset to avoid clipping", () => {
    // 10px top padding + 1px top border = 11px; viewport is 180px.
    // Row 3 spans [11 + 132, 11 + 176] = [143, 187], so bottom 7px is clipped at scrollTop=0.
    const scrolledDown = computeScrollTopForIndex({
      index: 3,
      itemCount: 50,
      itemHeight: 44,
      viewportHeight: 180,
      scrollTop: 0,
      offsetTop: 11,
      offsetBottom: 17,
      align: "auto",
    });
    assert.equal(scrolledDown, 7);

    // Scrolling up to index 0 stops at offsetTop (11) when current scrollTop is below it.
    const scrolledUp = computeScrollTopForIndex({
      index: 0,
      itemCount: 50,
      itemHeight: 44,
      viewportHeight: 180,
      scrollTop: 40,
      offsetTop: 11,
      offsetBottom: 17,
      align: "auto",
    });
    assert.equal(scrolledUp, 11);

    // Bottom clamping: item 9 spans [11 + 396, 11 + 440] = [407, 451].
    // With viewportHeight=180, align="end" scrolls to 451 - 180 = 271 (<= maxScrollTop 288).
    const atEnd = computeScrollTopForIndex({
      index: 9,
      itemCount: 10,
      itemHeight: 44,
      viewportHeight: 180,
      scrollTop: 0,
      offsetTop: 11,
      offsetBottom: 17,
      align: "end",
    });
    assert.equal(atEnd, 271);

    // Row 0 already fully visible when scrollTop=0 keeps scrollTop=0.
    const stayTop = computeScrollTopForIndex({
      index: 0,
      itemCount: 50,
      itemHeight: 44,
      viewportHeight: 180,
      scrollTop: 0,
      offsetTop: 11,
      offsetBottom: 17,
      align: "auto",
    });
    assert.equal(stayTop, 0);
  });

  it("re-evaluates visibility cleanly when grid columns shrink", () => {
    // At scrollTop=200 with viewportHeight=316, visible range is [200, 516].
    // Index 6 in 3-col grid is row 2 [326, 474] (fully visible -> stays at 200).
    const threeCol = computeScrollTopForIndex({
      index: 6,
      itemCount: 60,
      itemHeight: 148,
      gap: 10,
      columns: 3,
      viewportHeight: 316,
      scrollTop: 200,
      offsetTop: 10,
      offsetBottom: 16,
      align: "auto",
    });
    assert.equal(threeCol, 200);

    // Same index 6 in 2-col grid shifts to row 3 [484, 632] -> must scroll down to 632 - 316 = 316.
    const twoCol = computeScrollTopForIndex({
      index: 6,
      itemCount: 60,
      itemHeight: 148,
      gap: 10,
      columns: 2,
      viewportHeight: 316,
      scrollTop: threeCol,
      offsetTop: 10,
      offsetBottom: 16,
      align: "auto",
    });
    assert.equal(twoCol, 316);
  });
});
