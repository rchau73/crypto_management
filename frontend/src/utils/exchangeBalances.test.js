import { describe, expect, it } from "vitest";
import { exchangeAssets, exchangeKey, exchangeParam, listExchanges, pickExchange } from "./exchangeBalances";

// Invented figures.
const source = (symbol, notes, current_quantity, extra = {}) => ({
  symbol,
  group_name: "Holding",
  barca: "Caixa",
  asset_class: "crypto",
  current_quantity,
  notes,
  ...extra,
});
const prices = { USDT: 1, BTC: 100, ETH: 10 };
const priceOf = (symbol) => prices[symbol] ?? null;

const sources = [
  source("USDT", "Binance", 600),
  source("USDT", "binance ", 200, { group_name: "DeFi" }),
  source("USDT", "GateIO", 400),
  source("USDT", "GateIO", 100, { group_name: "DeFi" }),
  source("BTC", "Binance", 2, { barca: "Base" }),
  source("ETH", "Binance", 0, { barca: "Base" }),
  source("NEW", "Binance", 5),
  source("BTC", null, 1, { barca: "Base" }),
];

describe("exchangeKey", () => {
  it("ignores case and surrounding spaces; the unnamed source is ''", () => {
    expect(exchangeKey(" Binance")).toBe(exchangeKey("binance"));
    expect(exchangeKey(null)).toBe("");
  });
});

describe("listExchanges", () => {
  it("lists exchanges by value, counting an asset once and noting unpriced ones", () => {
    expect(listExchanges(sources, priceOf)).toEqual([
      { key: "binance", label: "Binance", assetCount: 3, value: 1000, unpricedCount: 1 },
      { key: "gateio", label: "GateIO", assetCount: 1, value: 500, unpricedCount: 0 },
      { key: "", label: "No exchange named", assetCount: 1, value: 100, unpricedCount: 0 },
    ]);
  });

  it("leaves out an exchange holding nothing", () => {
    expect(listExchanges([source("ETH", "Kraken", 0)], priceOf)).toEqual([]);
  });
});

describe("exchangeAssets", () => {
  it("sums an asset across its positions on the exchange, with each position's share", () => {
    const { assets, total, zeroCount, unpricedCount } = exchangeAssets(sources, "binance", priceOf);

    expect(assets.map((a) => [a.symbol, a.quantity, a.value])).toEqual([
      ["USDT", 800, 800],
      ["BTC", 2, 200],
      ["NEW", 5, null],
    ]);
    const usdt = assets[0];
    expect(usdt.positions.map((p) => [p.source.group_name, p.source.current_quantity, p.positionTotal])).toEqual([
      ["Holding", 600, 1000],
      ["DeFi", 200, 300],
    ]);
    expect(usdt.positions[0].share).toBeCloseTo(60);
    expect(total).toBe(1000);
    expect(zeroCount).toBe(1);
    expect(unpricedCount).toBe(1);
  });

  it("shows zero balances only when asked", () => {
    const { assets, zeroCount } = exchangeAssets(sources, "binance", priceOf, { showZero: true });
    expect(assets.map((a) => a.symbol)).toContain("ETH");
    expect(zeroCount).toBe(0);
  });

  it("is empty for an exchange the account doesn't use", () => {
    expect(exchangeAssets(sources, "kraken", priceOf)).toEqual({ assets: [], zeroCount: 0, total: 0, unpricedCount: 0 });
  });
});

describe("pickExchange", () => {
  const exchanges = listExchanges(sources, priceOf);
  it("takes the exchange in the URL whatever its case, else the biggest", () => {
    expect(pickExchange(exchanges, "GATEIO").key).toBe("gateio");
    expect(pickExchange(exchanges, "Kraken").key).toBe("binance");
    expect(pickExchange(exchanges, undefined).key).toBe("binance");
    expect(pickExchange([], "Binance")).toBeNull();
  });

  it("round-trips every exchange through its URL param, the unnamed one too", () => {
    for (const exchange of exchanges) expect(pickExchange(exchanges, exchangeParam(exchange))).toBe(exchange);
    expect(exchangeParam(exchanges[2])).toBe("-");
  });
});
