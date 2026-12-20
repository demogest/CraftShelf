import assert from "node:assert/strict";
import { describe, it } from "node:test";
import {
  clampPage,
  computePagination,
  getNextPage,
  getPrevPage,
} from "../pagination.ts";

describe("computePagination", () => {
  it("handles empty first page without flagging out-of-range", () => {
    const info = computePagination({ page: 1, pageSize: 18, totalHits: 0, itemCount: 0 });
    assert.equal(info.totalPages, 1);
    assert.equal(info.displayTotalPages, 1);
    assert.equal(info.hasPrev, false);
    assert.equal(info.hasNext, false);
    assert.equal(info.isOutOfRangeEmptyPage, false);
    assert.equal(info.fallbackPage, 1);
  });

  it("computes normal middle page bounds accurately", () => {
    const info = computePagination({ page: 2, pageSize: 18, totalHits: 55, itemCount: 18 });
    assert.equal(info.totalPages, 4);
    assert.equal(info.displayTotalPages, 4);
    assert.equal(info.hasPrev, true);
    assert.equal(info.hasNext, true);
    assert.equal(info.isOutOfRangeEmptyPage, false);
    assert.equal(info.fallbackPage, 2);
  });

  it("disables next on exact last page", () => {
    const info = computePagination({ page: 2, pageSize: 18, totalHits: 36, itemCount: 18 });
    assert.equal(info.totalPages, 2);
    assert.equal(info.hasPrev, true);
    assert.equal(info.hasNext, false);
    assert.equal(info.isOutOfRangeEmptyPage, false);
  });

  it("detects out-of-range empty page when totalHits was overstated", () => {
    const info = computePagination({ page: 4, pageSize: 18, totalHits: 120, itemCount: 0 });
    assert.equal(info.isOutOfRangeEmptyPage, true);
    assert.equal(info.displayTotalPages, 3);
    assert.equal(info.fallbackPage, 3);
    assert.equal(info.hasPrev, true);
    assert.equal(info.hasNext, false);
  });

  it("clamps fallbackPage to totalPages when jumping far past results", () => {
    const info = computePagination({ page: 10, pageSize: 18, totalHits: 18, itemCount: 0 });
    assert.equal(info.isOutOfRangeEmptyPage, true);
    assert.equal(info.displayTotalPages, 1);
    assert.equal(info.fallbackPage, 1);
    assert.equal(info.hasNext, false);
  });

  it("prevents displaying page > totalPages when provider undercounts totalHits", () => {
    const info = computePagination({ page: 3, pageSize: 18, totalHits: 30, itemCount: 5 });
    assert.equal(info.totalPages, 2);
    assert.equal(info.displayTotalPages, 3);
    assert.equal(info.isOutOfRangeEmptyPage, false);
    assert.equal(info.hasNext, false);
  });

  it("sanitizes invalid, negative, zero, and NaN inputs", () => {
    const info = computePagination({
      page: Number.NaN,
      pageSize: 0,
      totalHits: -10,
      itemCount: Number.POSITIVE_INFINITY,
    });
    assert.equal(info.page, 1);
    assert.equal(info.pageSize, 1);
    assert.equal(info.totalHits, 0);
    assert.equal(info.itemCount, 0);
    assert.equal(info.totalPages, 1);
  });
});

describe("page transition helpers", () => {
  it("clamps page within [1, totalPages]", () => {
    assert.equal(clampPage(0, 5), 1);
    assert.equal(clampPage(3, 5), 3);
    assert.equal(clampPage(9, 5), 5);
    assert.equal(clampPage(2, 0), 1);
  });

  it("moves to previous page safely and clamps jumps from beyond totalPages", () => {
    assert.equal(getPrevPage(1), 1);
    assert.equal(getPrevPage(3, 5), 2);
    assert.equal(getPrevPage(8, 3), 3);
  });

  it("advances only when hasNext is true and caps at totalPages", () => {
    assert.equal(getNextPage(1, 3, true), 2);
    assert.equal(getNextPage(3, 3, true), 3);
    assert.equal(getNextPage(1, 3, false), 1);
  });
});
