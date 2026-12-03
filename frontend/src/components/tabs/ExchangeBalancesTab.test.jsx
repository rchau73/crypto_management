import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { ExchangeBalancesTab } from "./ExchangeBalancesTab";
import * as api from "../../api/client";

vi.mock("../../hooks/useCurrentPortfolio", () => ({
  useCurrentPortfolio: () => ({ id: 7, name: "Test", access: "manage" }),
}));
vi.mock("../../api/client", () => ({
  fetchPositionSources: vi.fn(),
  correctWalletQuantity: vi.fn(),
}));

// Invented figures: USDT on Binance in two positions, BTC on Binance and in
// an unnamed wallet, ETH emptied on Binance, USDT on GateIO.
const source = (symbol, notes, current_quantity, extra = {}) => ({
  symbol,
  group_name: "Holding",
  barca: "Caixa",
  asset_class: "crypto",
  current_quantity,
  notes,
  ...extra,
});
const SOURCES = [
  source("USDT", "Binance", 600),
  source("USDT", "Binance", 200, { group_name: "DeFi" }),
  source("USDT", "GateIO", 400),
  source("BTC", "Binance", 2, { barca: "Base" }),
  source("BTC", null, 1, { barca: "Base" }),
  source("ETH", "Binance", 0, { barca: "Base" }),
];
const ALLOCATIONS = [
  { symbol: "USDT", price: 1 },
  { symbol: "BTC", price: 100 },
  { symbol: "ETH", price: 10 },
];

function renderTab(params = { tab: "exchange" }) {
  const onParamsChange = vi.fn();
  render(<ExchangeBalancesTab allocations={ALLOCATIONS} params={params} onParamsChange={onParamsChange} />);
  return onParamsChange;
}

describe("ExchangeBalancesTab", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    api.fetchPositionSources.mockResolvedValue(SOURCES);
    api.correctWalletQuantity.mockResolvedValue({ quantity_before: 600, position_quantity: 1050 });
  });

  it("opens on the biggest exchange, one row per asset, biggest value first", async () => {
    renderTab();

    expect(await screen.findByRole("heading", { name: /Balances on Binance in Test/ })).toBeInTheDocument();
    const rows = screen.getAllByTestId(/^asset-/);
    expect(rows.map((r) => r.dataset.testid)).toEqual(["asset-USDT", "asset-BTC"]);
    expect(screen.getByText("Total on Binance").closest("tr")).toHaveTextContent("$1,000.00");
  });

  it("sums an asset held in several positions on the exchange, with a line per position", async () => {
    renderTab();

    const usdt = await screen.findByTestId("asset-USDT");
    expect(within(usdt).getByText("800")).toBeInTheDocument();
    expect(within(usdt).getByText("2 positions — sum shown")).toBeInTheDocument();
    expect(within(usdt).queryByRole("button", { name: /Corrigir/ })).not.toBeInTheDocument();

    const holding = screen.getByTestId("position-USDT-Holding · Caixa");
    expect(within(holding).getByDisplayValue("600")).toBeInTheDocument();
    expect(within(holding).getByText("60.0% of this USDT position")).toBeInTheDocument();
    expect(within(screen.getByTestId("position-USDT-DeFi · Caixa")).getByDisplayValue("200")).toBeInTheDocument();
  });

  it("an asset in one position has its Corrigir on its own row", async () => {
    renderTab();
    const btc = await screen.findByTestId("asset-BTC");
    expect(within(btc).getByRole("button", { name: "Corrigir BTC on Binance" })).toBeInTheDocument();
    expect(within(btc).getByText("66.7% of this BTC position")).toBeInTheDocument();
  });

  it("corrects one position's balance on the exchange and reloads the balances", async () => {
    const user = userEvent.setup();
    renderTab();

    const holding = await screen.findByTestId("position-USDT-Holding · Caixa");
    await user.click(within(holding).getByRole("button", { name: "Corrigir USDT on Binance" }));
    const input = within(holding).getByRole("spinbutton", { name: /New quantity/ });
    await user.clear(input);
    await user.type(input, "650");
    expect(within(holding).getByText("600 → 650 · total 1,000 → 1,050")).toBeInTheDocument();
    await user.click(within(holding).getByRole("button", { name: "Salvar" }));

    await waitFor(() =>
      expect(api.correctWalletQuantity).toHaveBeenCalledWith(7, {
        symbol: "USDT",
        group_name: "Holding",
        barca: "Caixa",
        asset_class: "crypto",
        current_quantity: 650,
        source: "Binance",
      })
    );
    await waitFor(() => expect(api.fetchPositionSources).toHaveBeenCalledTimes(2));
  });

  it("switching exchange puts it in the URL", async () => {
    const user = userEvent.setup();
    const onParamsChange = renderTab();

    await user.click(await screen.findByRole("combobox", { name: "Exchange" }));
    await user.click(screen.getByRole("option", { name: /GateIO/ }));

    expect(onParamsChange).toHaveBeenCalledWith({ tab: "exchange", source: "GateIO" });
  });

  it("opens the exchange named in the URL, the unnamed wallet too", async () => {
    renderTab({ tab: "exchange", source: "-" });
    expect(await screen.findByRole("heading", { name: /Balances on No exchange named/ })).toBeInTheDocument();
    expect(screen.getAllByTestId(/^asset-/).map((r) => r.dataset.testid)).toEqual(["asset-BTC"]);
  });

  it("hides zero balances until asked", async () => {
    const user = userEvent.setup();
    renderTab();

    await screen.findByTestId("asset-USDT");
    expect(screen.queryByTestId("asset-ETH")).not.toBeInTheDocument();
    await user.click(screen.getByRole("checkbox", { name: "Show zero balances (1)" }));
    expect(screen.getByTestId("asset-ETH")).toBeInTheDocument();
  });

  it("flags an asset with no price and leaves it out of the total", async () => {
    api.fetchPositionSources.mockResolvedValue([source("NEW", "Binance", 5), source("USDT", "Binance", 10)]);
    renderTab();

    const asset = await screen.findByTestId("asset-NEW");
    expect(within(asset).getByText("no price")).toBeInTheDocument();
    const totalRow = screen.getByText("Total on Binance").closest("tr");
    expect(totalRow).toHaveTextContent("$10.00");
    expect(totalRow).toHaveTextContent("1 asset has no price and isn't counted");
  });

  it("explains an empty account", async () => {
    api.fetchPositionSources.mockResolvedValue([]);
    renderTab();
    expect(await screen.findByText("Test holds nothing yet")).toBeInTheDocument();
  });

  it("shows a load error", async () => {
    api.fetchPositionSources.mockRejectedValue(new Error("network down"));
    renderTab();
    expect(await screen.findByRole("alert")).toHaveTextContent("Couldn't load this account's exchanges: network down");
  });
});
