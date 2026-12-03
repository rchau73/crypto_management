// Pure helpers for the Portfolio Targets editor — no React, easy to test.
import { getTotalTargetPercent } from "./allocationMath";

export const ASSET_CLASSES = ["crypto", "br-equities", "us-indices", "brl-manual"];

// One line under each option of the asset-class dropdown.
export const ASSET_CLASS_HINTS = {
  crypto: "Priced by CoinMarketCap",
  "br-equities": "B3 ticker, priced by brapi",
  "us-indices": "US ticker, priced by Finnhub",
  "brl-manual": "No ticker (fund, Tesouro, cash) · quantity = value in R$",
};

// A brl-manual holding's quantity is its value in reais.
export function quantityUnit(assetClass) {
  return assetClass === "brl-manual" ? "R$" : "";
}

// Removing a position is a soft delete: it is hidden while it holds
// nothing, and shows up again by itself if it gets a quantity. On screen a
// saved row can be marked to flip on "Save All": `markedForRemoval` on an
// active row, `markedForRestore` on a removed one (`removed` comes from the
// server).

// True when the row is part of the portfolio once saved.
export function isKept(row) {
  return row.removed ? Boolean(row.markedForRestore) : !row.markedForRemoval;
}

// Only a position holding nothing can be removed (a new, unsaved row can
// always be dropped).
export function canRemove(row) {
  return row.isNew || Number(row.current_quantity) === 0;
}

// Floats that should add up to 100 (e.g. 33.34 + 33.33 + 33.33) — same
// tolerance the backend uses.
export const SUM_TOLERANCE = 0.01;

export function blankRow() {
  return {
    symbol: "",
    group_name: "",
    barca: "",
    asset_class: "crypto",
    target_percent: 0,
    current_quantity: 0,
    notes: "",
    isNew: true,
  };
}

// Returns the number typed in `value`, or null if it isn't a number >= 0.
// ("" is null too — an empty box is not the same as 0.)
export function parseNonNegative(value) {
  if (value === "" || value === null || value === undefined) return null;
  const number = Number(value);
  return Number.isFinite(number) && number >= 0 ? number : null;
}

function isValidPercent(value) {
  const number = parseNonNegative(value);
  return number !== null && number <= 100;
}

// A position backed by exactly one ledger source has its quantity
// corrected on its own row. With several sources there's no way to know
// which one a single number belongs to: each source is corrected on its own
// line instead (see `hasSources`).
export function canCorrectQuantity(row) {
  return !row.isNew && row.source_count === 1;
}

// A saved position held in several sources: its row expands to one line
// per source (exchange/wallet).
export function hasSources(row) {
  return !row.isNew && row.source_count > 1;
}

// The position a row or a source belongs to, as one string. Missing group
// or BARCA is "" (the ledger stores either NULL or "").
export function positionKey({ symbol, group_name, barca, asset_class }) {
  return [symbol, group_name ?? "", barca ?? "", asset_class].join("|");
}

// GET /sources grouped by position: Map(positionKey → sources), biggest
// first in each, so the line most likely to matter is on top. Equal
// quantities keep the server's order (by name).
export function sourcesByPosition(sources) {
  const byKey = new Map();
  for (const source of sources) {
    const key = positionKey(source);
    if (!byKey.has(key)) byKey.set(key, []);
    byKey.get(key).push(source);
  }
  for (const list of byKey.values()) list.sort((a, b) => b.current_quantity - a.current_quantity);
  return byKey;
}

// A source's share of its position's total, in %, or null when the total
// is 0 (no share to show).
export function sourceShare(quantity, total) {
  return total > 0 ? (quantity / total) * 100 : null;
}

export function validateRows(allRows) {
  const rows = allRows.filter(isKept);
  const sum = getTotalTargetPercent(rows);
  const everyRowValid = rows.every(
    (r) =>
      r.symbol.trim() !== "" &&
      isValidPercent(r.target_percent) &&
      (!r.isNew || parseNonNegative(r.current_quantity) !== null)
  );
  const isValid = rows.length > 0 && everyRowValid && Math.abs(sum - 100) <= SUM_TOLERANCE;
  return { sum, isValid };
}

// What "Save All" sends: the kept rows (`toSavePayload`) and the rows
// marked for removal. A removed row left alone is in neither, so it stays
// removed.
export function toSaveRequest(rows) {
  return {
    rows: toSavePayload(rows.filter(isKept)),
    remove: rows
      .filter((r) => !r.isNew && !r.removed && r.markedForRemoval)
      .map((r) => ({ symbol: r.symbol, group_name: r.group_name || null, barca: r.barca || null, asset_class: r.asset_class })),
  };
}

// The rows part of "Save All". An existing row never sends quantity/notes:
// the table shows a SUM over several sources, and writing that sum back
// would double the holding. Only a brand-new row carries a starting
// quantity.
export function toSavePayload(rows) {
  return rows.map((r) => {
    const row = {
      symbol: r.symbol.trim(),
      group_name: r.group_name?.trim() || null,
      barca: r.barca?.trim() || null,
      asset_class: r.asset_class,
      target_percent: Number(r.target_percent),
    };
    if (r.isNew) {
      row.current_quantity = parseNonNegative(r.current_quantity) ?? 0;
      row.notes = r.notes?.trim() || null;
    }
    return row;
  });
}

// Keeps the rows whose every filtered column contains the typed text
// (case-insensitive). Notes is the joined source list ("Binance | Ledger"),
// so filtering it by "binance" finds every position held there. A new,
// unsaved row always stays visible: it would vanish while being typed in.
export function filterRows(rows, filters) {
  const active = Object.entries(filters)
    .map(([key, text]) => [key, text.trim().toLowerCase()])
    .filter(([, text]) => text !== "");
  if (active.length === 0) return rows;
  return rows.filter(
    (row) => row.isNew || active.every(([key, text]) => String(row[key] ?? "").toLowerCase().includes(text))
  );
}

const NUMERIC_COLUMNS = new Set(["target_percent", "current_quantity"]);

// Sort value for a column: numbers as numbers (an edited Target % is a
// string), text with null/undefined as "" so they don't sort as "null".
export function sortValue(row, key) {
  if (NUMERIC_COLUMNS.has(key)) return Number(row[key]) || 0;
  return String(row[key] ?? "");
}

export function uniqueSorted(values) {
  return Array.from(new Set(values.filter(Boolean))).sort();
}
