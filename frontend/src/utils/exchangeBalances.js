// "Exchange balances": every source (exchange/wallet) of the account seen
// from the exchange's side, to compare with that exchange's own report.
// Pure functions over GET /sources — no React, easy to test.
import { positionKey } from "./portfolioTargets";
import { sourceLabel, sourceName } from "./trade";

// The key an exchange is matched by: its name trimmed and lowercased, so
// "binance" and "Binance " are the same exchange (as the server matches
// them). The unnamed source is "".
export function exchangeKey(notes) {
  return sourceName(notes).toLowerCase();
}

// Each position's total over all its sources, by positionKey.
function positionTotals(sources) {
  const totals = new Map();
  for (const s of sources) {
    const key = positionKey(s);
    totals.set(key, (totals.get(key) ?? 0) + s.current_quantity);
  }
  return totals;
}

// `priceOf(symbol)` is the live USD price, or null when unpriced.
function valueOf(quantity, price) {
  return price === null ? null : quantity * price;
}

// Every exchange that holds something, biggest USD value first:
// [{ key, label, assetCount, value, unpricedCount }]. An asset counts once
// per exchange even when held in several positions there. `label` is the
// spelling of the exchange's biggest source.
export function listExchanges(sources, priceOf) {
  const byKey = new Map();
  for (const s of sources) {
    if (!(s.current_quantity > 0)) continue;
    const key = exchangeKey(s.notes);
    if (!byKey.has(key)) byKey.set(key, { key, label: sourceLabel(s.notes), biggest: -1, assets: new Set(), unpriced: new Set(), value: 0 });
    const exchange = byKey.get(key);
    const price = priceOf(s.symbol);
    exchange.assets.add(`${s.symbol}|${s.asset_class}`);
    if (price === null) exchange.unpriced.add(s.symbol);
    else exchange.value += s.current_quantity * price;
    const value = valueOf(s.current_quantity, price) ?? 0;
    if (value > exchange.biggest) {
      exchange.biggest = value;
      exchange.label = sourceLabel(s.notes);
    }
  }
  return [...byKey.values()]
    .map(({ key, label, assets, unpriced, value }) => ({
      key,
      label,
      assetCount: assets.size,
      value,
      unpricedCount: unpriced.size,
    }))
    .sort((a, b) => b.value - a.value || a.label.localeCompare(b.label));
}

// The assets held on exchange `key`, biggest USD value first (unpriced
// last, by symbol). An exchange report has one line per asset, so an asset
// held in several positions on this exchange (USDT in Holding·Caixa and
// DeFi·Caixa) is one row whose quantity is their sum, with `positions`
// listing each:
// [{ id, symbol, asset_class, quantity, price, value, positions: [{ source,
//    positionTotal, share }] }]
// `share` is the % of that position's total sitting on this exchange.
// Zero balances are left out unless `showZero`; `zeroCount` says how many
// assets that hides.
export function exchangeAssets(sources, key, priceOf, { showZero = false } = {}) {
  const totals = positionTotals(sources);
  const byAsset = new Map();
  for (const s of sources) {
    if (exchangeKey(s.notes) !== key) continue;
    const id = `${s.symbol}|${s.asset_class}`;
    if (!byAsset.has(id)) {
      const price = priceOf(s.symbol);
      byAsset.set(id, { id, symbol: s.symbol, asset_class: s.asset_class, quantity: 0, price, value: null, positions: [] });
    }
    const asset = byAsset.get(id);
    const positionTotal = totals.get(positionKey(s)) ?? 0;
    asset.quantity += s.current_quantity;
    asset.positions.push({
      source: s,
      positionTotal,
      share: positionTotal > 0 ? (s.current_quantity / positionTotal) * 100 : null,
    });
  }

  let zeroCount = 0;
  const assets = [];
  for (const asset of byAsset.values()) {
    asset.value = valueOf(asset.quantity, asset.price);
    if (!showZero) asset.positions = asset.positions.filter((p) => p.source.current_quantity > 0);
    if (asset.quantity > 0 || showZero) {
      asset.positions.sort((a, b) => b.source.current_quantity - a.source.current_quantity);
      assets.push(asset);
    } else {
      zeroCount += 1;
    }
  }
  assets.sort((a, b) => (b.value ?? -1) - (a.value ?? -1) || a.symbol.localeCompare(b.symbol));
  const total = assets.reduce((sum, a) => sum + (a.value ?? 0), 0);
  const unpricedCount = assets.filter((a) => a.value === null && a.quantity > 0).length;
  return { assets, zeroCount, total, unpricedCount };
}

// The URL param for an exchange (`?source=`): its name as shown, or "-" for
// the unnamed source (an empty param would be dropped from the URL).
const UNNAMED_PARAM = "-";
export function exchangeParam(exchange) {
  return exchange.key === "" ? UNNAMED_PARAM : exchange.label;
}

// The exchange the page shows: the one named in the URL (`exchangeParam`,
// any case) if the account uses it, else the biggest. null when the account
// holds nothing anywhere.
export function pickExchange(exchanges, requested) {
  const wanted = !requested ? null : requested === UNNAMED_PARAM ? "" : exchangeKey(requested);
  return exchanges.find((e) => e.key === wanted) ?? exchanges[0] ?? null;
}
