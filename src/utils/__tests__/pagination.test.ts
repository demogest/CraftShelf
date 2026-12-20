import assert from "node:assert/strict";
import { describe, it } from "node:test";
import {
  buildSearchPaginationKey,
  clampPage,
  computePagination,
  getNextPage,
  getPrevPage,
  recordEmptyPageBound,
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

describe("confirmedMaxPage empty-page capping", () => {
  it("disables next page after returning from an empty out-of-range page", () => {
    const emptyHit = computePagination({ page: 4, pageSize: 18, totalHits: 120, itemCount: 0 });
    assert.equal(emptyHit.isOutOfRangeEmptyPage, true);
    const cap = recordEmptyPageBound(null, 4, 0);
    assert.equal(cap, 3);

    const backOnLastValid = computePagination({
      page: 3,
      pageSize: 18,
      totalHits: 120,
      itemCount: 12,
      confirmedMaxPage: cap,
    });
    assert.equal(backOnLastValid.displayTotalPages, 3);
    assert.equal(backOnLastValid.hasNext, false);
    assert.equal(backOnLastValid.hasPrev, true);

    const onEarlierPage = computePagination({
      page: 2,
      pageSize: 18,
      totalHits: 120,
      itemCount: 18,
      confirmedMaxPage: cap,
    });
    assert.equal(onEarlierPage.displayTotalPages, 3);
    assert.equal(onEarlierPage.hasNext, true);
  });

  it("keeps the tightest cap and ignores page 1, non-empty pages, warnings, and invalid caps", () => {
    assert.equal(recordEmptyPageBound(null, 1, 0), null);
    assert.equal(recordEmptyPageBound(null, 3, 5), null);
    assert.equal(recordEmptyPageBound(null, 4, 0, true), null);
    assert.equal(recordEmptyPageBound(5, 4, 0, true), 5);
    assert.equal(recordEmptyPageBound(5, 4, 0), 3);
    assert.equal(recordEmptyPageBound(2, 6, 0), 2);
    assert.equal(recordEmptyPageBound(Number.NaN, 4, 0), 3);
    assert.equal(recordEmptyPageBound(0, 3, 5), null);

    const info = computePagination({
      page: 2,
      pageSize: 18,
      totalHits: 90,
      itemCount: 18,
      confirmedMaxPage: Number.NaN,
    });
    assert.equal(info.displayTotalPages, 5);
    assert.equal(info.hasNext, true);
  });

  it("does not hide actual items if a retry returns results past a cached cap", () => {
    const info = computePagination({
      page: 4,
      pageSize: 18,
      totalHits: 120,
      itemCount: 7,
      confirmedMaxPage: 3,
    });
    assert.equal(info.displayTotalPages, 4);
    assert.equal(info.hasNext, false);
    assert.equal(info.isOutOfRangeEmptyPage, false);
  });

  it("separates modpack pages by loader but ignores the loader for datapacks", () => {
    const key = (projectType: string, loader: string) =>
      buildSearchPaginationKey({
        query: "world",
        source: "all",
        projectType,
        mcVersion: "1.21.1",
        loader,
        sortBy: "downloads",
      });
    assert.notEqual(key("modpack", "fabric"), key("modpack", "forge"));
    assert.equal(key("datapack", "fabric"), key("datapack", "forge"));
  });

  it("builds distinct search cache keys across active filter fields", () => {
    const base = buildSearchPaginationKey({
      query: "sodium",
      source: "all",
      projectType: "mod",
      mcVersion: " 1.21.1 ",
      loader: "fabric",
      sortBy: "downloads",
    });
    assert.equal(
      base,
      buildSearchPaginationKey({
        query: "sodium",
        source: "all",
        projectType: "mod",
        mcVersion: "1.21.1",
        loader: "fabric",
        sortBy: "downloads",
      }),
    );
    assert.notEqual(
      base,
      buildSearchPaginationKey({
        query: "iris",
        source: "all",
        projectType: "mod",
        mcVersion: "1.21.1",
        loader: "fabric",
        sortBy: "downloads",
      }),
    );
    assert.notEqual(
      base,
      buildSearchPaginationKey({
        query: "sodium",
        source: "modrinth",
        projectType: "mod",
        mcVersion: "1.21.1",
        loader: "fabric",
        sortBy: "downloads",
      }),
    );
    assert.notEqual(
      base,
      buildSearchPaginationKey({
        query: "sodium",
        source: "all",
        projectType: "shader",
        mcVersion: "1.21.1",
        loader: "fabric",
        sortBy: "downloads",
      }),
    );
    assert.notEqual(
      base,
      buildSearchPaginationKey({
        query: "sodium",
        source: "all",
        projectType: "mod",
        mcVersion: "1.20.1",
        loader: "fabric",
        sortBy: "downloads",
      }),
    );
    assert.notEqual(
      base,
      buildSearchPaginationKey({
        query: "sodium",
        source: "all",
        projectType: "mod",
        mcVersion: "1.21.1",
        loader: "neoforge",
        sortBy: "downloads",
      }),
    );
    assert.notEqual(
      base,
      buildSearchPaginationKey({
        query: "sodium",
        source: "all",
        projectType: "mod",
        mcVersion: "1.21.1",
        loader: "fabric",
        sortBy: "relevance",
      }),
    );
    // Shaders ignore loader filter
    assert.equal(
      buildSearchPaginationKey({
        query: "bsl",
        source: "all",
        projectType: "shader",
        mcVersion: "1.21.1",
        loader: "fabric",
        sortBy: "downloads",
      }),
      buildSearchPaginationKey({
        query: "bsl",
        source: "all",
        projectType: "shader",
        mcVersion: "1.21.1",
        loader: "forge",
        sortBy: "downloads",
      }),
    );
  });
});
