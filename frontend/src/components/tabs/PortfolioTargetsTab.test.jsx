import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { PortfolioTargetsTab } from "./PortfolioTargetsTab";
import { usePortfolioTargets } from "../../hooks/usePortfolioTargets";
import * as api from "../../api/client";

vi.mock("../../hooks/usePortfolioTargets");
vi.mock("../../hooks/useCurrentPortfolio", () => ({
  useCurrentPortfolio: () => ({ id: 7, name: "Test", access: "manage" }),
}));
vi.mock("../../api/client", () => ({
  fetchBarcaTargets: vi.fn(),
  correctWalletQuantity: vi.fn(),
  fetchPositionSources: vi.fn(),
}));

// The row that "+ Add Asset" appended (the last row of the table body).
function lastRow() {
  const dataRows = screen.getAllByRole("row").slice(1); // drop the header row
  return dataRows[dataRows.length - 1];
}

function setupHook(overrides = {}) {
  const hookValue = {
    rows: [
      { symbol: "BTC", group_name: "Core", barca: "Base", asset_class: "crypto", target_percent: 60, current_quantity: 1, last_price: 10, notes: "", source_count: 1 },
      { symbol: "ETH", group_name: "Core", barca: "Base", asset_class: "crypto", target_percent: 40, current_quantity: 2, last_price: 5, notes: "", source_count: 1 },
    ],
    loading: false,
    error: "",
    save: vi.fn().mockResolvedValue(undefined),
    ...overrides,
  };
  usePortfolioTargets.mockReturnValue(hookValue);
  return hookValue;
}

describe("PortfolioTargetsTab", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    api.fetchBarcaTargets.mockResolvedValue([]);
    api.correctWalletQuantity.mockResolvedValue({ ok: true });
    api.fetchPositionSources.mockResolvedValue([]);
  });

  it("lists existing rows", () => {
    setupHook();
    render(<PortfolioTargetsTab />);
    expect(screen.getByDisplayValue("BTC")).toBeInTheDocument();
    expect(screen.getByDisplayValue("ETH")).toBeInTheDocument();
  });

  it("shows a valid 100% sum and enables Save", () => {
    setupHook();
    render(<PortfolioTargetsTab />);
    expect(screen.getByText("Sum: 100.00%")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Save All" })).toBeEnabled();
  });

  it("disables Save when the sum is not 100%", async () => {
    const user = userEvent.setup();
    setupHook();
    render(<PortfolioTargetsTab />);

    const btcRow = screen.getByDisplayValue("BTC").closest("tr");
    const targetInput = within(btcRow).getAllByRole("spinbutton")[0];
    await user.clear(targetInput);
    await user.type(targetInput, "50");

    expect(screen.getByText("Sum: 90.00%")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Save All" })).toBeDisabled();
  });

  it("never sends quantity or notes for existing rows", async () => {
    // Regression coverage: a fetched row's quantity/notes can be a SUM over
    // several ledger sources; sending it back would double the holding.
    const user = userEvent.setup();
    const hook = setupHook();
    render(<PortfolioTargetsTab />);

    await user.click(screen.getByRole("button", { name: "Save All" }));

    const [btc, eth] = hook.save.mock.calls[0][0].rows;
    expect(btc).toEqual({ symbol: "BTC", group_name: "Core", barca: "Base", asset_class: "crypto", target_percent: 60 });
    expect(eth).not.toHaveProperty("current_quantity");
    expect(eth).not.toHaveProperty("notes");
  });

  it("only the target is editable on an existing row", () => {
    // Renaming symbol/group/BARCA/class would move the target away from the
    // holdings it belongs to, so those are read-only once saved.
    setupHook();
    render(<PortfolioTargetsTab />);

    const btcRow = screen.getByDisplayValue("BTC").closest("tr");
    const [targetInput, quantityInput] = within(btcRow).getAllByRole("spinbutton");
    expect(targetInput).toBeEnabled();
    expect(quantityInput).toBeDisabled();
    expect(screen.getByDisplayValue("BTC")).toBeDisabled();
    // Group/BARCA are Autocomplete inputs (disabled attribute); Asset Class
    // is a Select (aria-disabled).
    for (const combobox of within(btcRow).getAllByRole("combobox")) {
      const disabled = combobox.hasAttribute("disabled") || combobox.getAttribute("aria-disabled") === "true";
      expect(disabled).toBe(true);
    }
  });

  it("removing an empty row marks it, takes it out of the sum, and sends it as a removal", async () => {
    const user = userEvent.setup();
    const hook = setupHook({
      rows: [
        { symbol: "BTC", group_name: "Core", barca: "Base", asset_class: "crypto", target_percent: 0, current_quantity: 0, notes: "", source_count: 1 },
        { symbol: "ETH", group_name: "Core", barca: "Base", asset_class: "crypto", target_percent: 100, current_quantity: 2, notes: "", source_count: 1 },
      ],
    });
    render(<PortfolioTargetsTab />);

    const btcRow = screen.getByDisplayValue("BTC").closest("tr");
    await user.click(within(btcRow).getByRole("button", { name: "Remove" }));
    expect(within(btcRow).getByText("Removed on Save")).toBeInTheDocument();
    expect(within(btcRow).getAllByRole("spinbutton")[0]).toBeDisabled();
    expect(screen.getByText("Sum: 100.00%")).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Save All" }));
    const { rows, remove } = hook.save.mock.calls[0][0];
    expect(rows.map((r) => r.symbol)).toEqual(["ETH"]);
    expect(remove).toEqual([{ symbol: "BTC", group_name: "Core", barca: "Base", asset_class: "crypto" }]);
  });

  it("undo takes a row back before Save", async () => {
    const user = userEvent.setup();
    setupHook({
      rows: [{ symbol: "BTC", group_name: "Core", barca: "Base", asset_class: "crypto", target_percent: 100, current_quantity: 0, notes: "", source_count: 1 }],
    });
    render(<PortfolioTargetsTab />);

    const btcRow = screen.getByDisplayValue("BTC").closest("tr");
    await user.click(within(btcRow).getByRole("button", { name: "Remove" }));
    expect(screen.getByText("Sum: 0.00%")).toBeInTheDocument();
    await user.click(within(btcRow).getByRole("button", { name: "Undo" }));
    expect(screen.getByText("Sum: 100.00%")).toBeInTheDocument();
  });

  it("a row that still holds something can't be removed", () => {
    setupHook();
    render(<PortfolioTargetsTab />);
    const btcRow = screen.getByDisplayValue("BTC").closest("tr");
    expect(within(btcRow).getByRole("button", { name: "Remove" })).toBeDisabled();
  });

  it("removed rows are hidden until 'Show removed', and Restore brings one back on Save", async () => {
    const user = userEvent.setup();
    const hook = setupHook({
      rows: [
        { symbol: "BTC", group_name: "Core", barca: "Base", asset_class: "crypto", target_percent: 100, current_quantity: 1, notes: "", source_count: 1 },
        { symbol: "OLD", group_name: "Core", barca: "Base", asset_class: "crypto", target_percent: 0, current_quantity: 0, notes: "", source_count: 1, removed: true },
      ],
    });
    render(<PortfolioTargetsTab />);
    expect(screen.queryByDisplayValue("OLD")).not.toBeInTheDocument();

    await user.click(screen.getByRole("checkbox", { name: "Show removed (1)" }));
    const oldRow = screen.getByDisplayValue("OLD").closest("tr");
    expect(within(oldRow).getByText("Removed")).toBeInTheDocument();
    await user.click(within(oldRow).getByRole("button", { name: "Restore" }));
    expect(within(oldRow).getByText("Restored on Save")).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Save All" }));
    const { rows, remove } = hook.save.mock.calls[0][0];
    expect(rows.map((r) => r.symbol)).toEqual(["BTC", "OLD"]);
    expect(remove).toEqual([]);
  });

  it("a removed row left alone is neither saved nor removed again", async () => {
    const user = userEvent.setup();
    const hook = setupHook({
      rows: [
        { symbol: "BTC", group_name: "Core", barca: "Base", asset_class: "crypto", target_percent: 100, current_quantity: 1, notes: "", source_count: 1 },
        { symbol: "OLD", group_name: "Core", barca: "Base", asset_class: "crypto", target_percent: 0, current_quantity: 0, notes: "", source_count: 1, removed: true },
      ],
    });
    render(<PortfolioTargetsTab />);
    await user.click(screen.getByRole("button", { name: "Save All" }));
    expect(hook.save.mock.calls[0][0]).toEqual({ rows: [expect.objectContaining({ symbol: "BTC" })], remove: [] });
  });

  it("corrects a single-source row's quantity via a dedicated endpoint, updating only that row", async () => {
    const user = userEvent.setup();
    setupHook();
    render(<PortfolioTargetsTab />);

    const btcRow = screen.getByDisplayValue("BTC").closest("tr");
    await user.click(within(btcRow).getByRole("button", { name: "Corrigir" }));

    const correctionInput = within(btcRow).getAllByRole("spinbutton")[1];
    await user.clear(correctionInput);
    await user.type(correctionInput, "42");
    await user.click(within(btcRow).getByRole("button", { name: "Salvar" }));

    await waitFor(() => {
      expect(api.correctWalletQuantity).toHaveBeenCalledWith(7, {
        symbol: "BTC",
        group_name: "Core",
        barca: "Base",
        asset_class: "crypto",
        current_quantity: 42,
      });
    });
    // Back to the normal (non-editing) display, now showing the corrected value.
    expect(within(btcRow).getByRole("button", { name: "Corrigir" })).toBeInTheDocument();
    expect(within(btcRow).getByDisplayValue("42")).toBeInTheDocument();
  });

  it("correcting one row's quantity never discards an unsaved Target % edit on another row", async () => {
    // Regression coverage: this used to call the hook's `refresh()` after a
    // successful correction, which re-fetched and replaced the ENTIRE
    // `rows` state from the server — silently reverting any in-progress
    // batch edit (Target %, Group, BARCA, ...) on every other row that
    // hadn't been submitted via Save All yet.
    const user = userEvent.setup();
    setupHook();
    render(<PortfolioTargetsTab />);

    const ethRow = screen.getByDisplayValue("ETH").closest("tr");
    const ethTarget = within(ethRow).getAllByRole("spinbutton")[0];
    await user.clear(ethTarget);
    await user.type(ethTarget, "77");

    const btcRow = screen.getByDisplayValue("BTC").closest("tr");
    await user.click(within(btcRow).getByRole("button", { name: "Corrigir" }));
    const correctionInput = within(btcRow).getAllByRole("spinbutton")[1];
    await user.clear(correctionInput);
    await user.type(correctionInput, "42");
    await user.click(within(btcRow).getByRole("button", { name: "Salvar" }));

    await waitFor(() => {
      expect(api.correctWalletQuantity).toHaveBeenCalled();
    });
    expect(ethTarget).toHaveValue(77);
  });

  it("Cancelar closes the correction control without calling the API", async () => {
    const user = userEvent.setup();
    setupHook();
    render(<PortfolioTargetsTab />);

    const btcRow = screen.getByDisplayValue("BTC").closest("tr");
    await user.click(within(btcRow).getByRole("button", { name: "Corrigir" }));
    await user.click(within(btcRow).getByRole("button", { name: "Cancelar" }));

    expect(api.correctWalletQuantity).not.toHaveBeenCalled();
    expect(within(btcRow).getByRole("button", { name: "Corrigir" })).toBeInTheDocument();
  });

  it("an invalid correction value disables Salvar instead of saving 0", async () => {
    const user = userEvent.setup();
    setupHook();
    render(<PortfolioTargetsTab />);

    const btcRow = screen.getByDisplayValue("BTC").closest("tr");
    await user.click(within(btcRow).getByRole("button", { name: "Corrigir" }));
    const correctionInput = within(btcRow).getAllByRole("spinbutton")[1];
    await user.clear(correctionInput);
    await user.type(correctionInput, "-5");

    expect(within(btcRow).getByRole("button", { name: "Salvar" })).toBeDisabled();
    await user.clear(correctionInput);
    expect(within(btcRow).getByRole("button", { name: "Salvar" })).toBeDisabled();
  });

  it("shows a server error from a refused correction inline", async () => {
    const user = userEvent.setup();
    api.correctWalletQuantity.mockRejectedValue(new Error("BTC is held in 2 sources"));
    setupHook();
    render(<PortfolioTargetsTab />);

    const btcRow = screen.getByDisplayValue("BTC").closest("tr");
    await user.click(within(btcRow).getByRole("button", { name: "Corrigir" }));
    await user.click(within(btcRow).getByRole("button", { name: "Salvar" }));

    expect(await within(btcRow).findByText("BTC is held in 2 sources")).toBeInTheDocument();
  });

  it("a multi-source row shows its source count, not Corrigir, even when its notes have no ' | '", () => {
    // Regression: a NULL-notes source is invisible in the joined notes, so
    // the old " | " check offered Corrigir on 2-source rows.
    setupHook({
      rows: [
        {
          symbol: "BTC",
          group_name: "Core",
          barca: "Base",
          asset_class: "crypto",
          target_percent: 100,
          current_quantity: 3,
          last_price: 10,
          notes: "Binance",
          source_count: 2,
        },
      ],
    });
    render(<PortfolioTargetsTab />);

    const btcRow = screen.getByDisplayValue("BTC").closest("tr");
    expect(within(btcRow).queryByRole("button", { name: "Corrigir" })).not.toBeInTheDocument();
    expect(within(btcRow).getByText("2 sources")).toBeInTheDocument();
  });

  describe("multi-source rows", () => {
    // Invented figures: USDT held on two exchanges and one unnamed wallet.
    const usdt = {
      symbol: "USDT",
      group_name: "Holding",
      barca: "Caixa",
      asset_class: "crypto",
      target_percent: 60,
      current_quantity: 1250,
      last_price: 1,
      notes: "Binance | GateIO",
      source_count: 3,
    };
    const usdtSource = (notes, current_quantity) => ({ ...usdt, notes, current_quantity });
    const sources = [usdtSource("GateIO", 400), usdtSource("Binance", 800), usdtSource(null, 50)];

    function setupMulti() {
      setupHook({
        rows: [
          usdt,
          { symbol: "ETH", group_name: "Core", barca: "Base", asset_class: "crypto", target_percent: 40, current_quantity: 2, last_price: 5, notes: "", source_count: 1 },
        ],
      });
      api.fetchPositionSources.mockResolvedValue(sources);
    }
    const usdtRow = () => screen.getByDisplayValue("USDT").closest("tr");
    const expandButton = () => within(usdtRow()).getByRole("button", { name: /sources of USDT/ });

    it("start collapsed and expand to one line per source, biggest first", async () => {
      const user = userEvent.setup();
      setupMulti();
      render(<PortfolioTargetsTab />);

      expect(expandButton()).toHaveAttribute("aria-expanded", "false");
      expect(screen.queryByText("Binance")).not.toBeInTheDocument();

      await user.click(expandButton());

      expect(expandButton()).toHaveAttribute("aria-expanded", "true");
      const lines = await screen.findAllByTestId(/^source-USDT-/);
      expect(lines.map((l) => l.dataset.testid)).toEqual([
        "source-USDT-Binance",
        "source-USDT-GateIO",
        "source-USDT-No exchange named",
      ]);
      expect(within(lines[0]).getByDisplayValue("800")).toBeInTheDocument();
      expect(within(lines[0]).getByText("64.0% of USDT")).toBeInTheDocument();
      // Source lines carry no target or remove action.
      expect(within(lines[0]).queryByRole("button", { name: "Remove" })).not.toBeInTheDocument();

      await user.click(expandButton());
      expect(screen.queryByTestId("source-USDT-Binance")).not.toBeInTheDocument();
    });

    it("corrects one source, naming the account and exchange, and updates the row total", async () => {
      const user = userEvent.setup();
      setupMulti();
      api.correctWalletQuantity.mockResolvedValue({ quantity_before: 800, position_quantity: 1200 });
      render(<PortfolioTargetsTab />);
      await user.click(expandButton());

      const binance = await screen.findByTestId("source-USDT-Binance");
      await user.click(within(binance).getByRole("button", { name: "Corrigir USDT on Binance" }));
      const input = within(binance).getByRole("spinbutton", { name: "New quantity for USDT · Binance in Test" });
      await user.clear(input);
      await user.type(input, "750");
      expect(within(binance).getByText(/USDT · Binance in Test · saved right away/)).toBeInTheDocument();
      expect(within(binance).getByText("800 → 750 · total 1,250 → 1,200")).toBeInTheDocument();
      await user.click(within(binance).getByRole("button", { name: "Salvar" }));

      await waitFor(() =>
        expect(api.correctWalletQuantity).toHaveBeenCalledWith(7, {
          symbol: "USDT",
          group_name: "Holding",
          barca: "Caixa",
          asset_class: "crypto",
          current_quantity: 750,
          source: "Binance",
        })
      );
      expect(await within(usdtRow()).findByDisplayValue("1200")).toBeInTheDocument();
      // The lines are fetched again so they show the new balance.
      expect(api.fetchPositionSources).toHaveBeenCalledTimes(2);
    });

    it("the unnamed source is corrected with an empty source name", async () => {
      const user = userEvent.setup();
      setupMulti();
      render(<PortfolioTargetsTab />);
      await user.click(expandButton());

      const unnamed = await screen.findByTestId("source-USDT-No exchange named");
      await user.click(within(unnamed).getByRole("button", { name: /Corrigir/ }));
      await user.clear(within(unnamed).getByRole("spinbutton", { name: /New quantity/ }));
      await user.type(within(unnamed).getByRole("spinbutton", { name: /New quantity/ }), "0");
      await user.click(within(unnamed).getByRole("button", { name: "Salvar" }));

      await waitFor(() =>
        expect(api.correctWalletQuantity).toHaveBeenCalledWith(7, expect.objectContaining({ source: "", current_quantity: 0 }))
      );
      // Without a total from the server, the row works it out: 1250 - 50 + 0.
      expect(await within(usdtRow()).findByDisplayValue("1200")).toBeInTheDocument();
    });

    it("a source correction keeps unsaved Target % edits", async () => {
      const user = userEvent.setup();
      setupMulti();
      render(<PortfolioTargetsTab />);
      const ethTarget = within(screen.getByDisplayValue("ETH").closest("tr")).getAllByRole("spinbutton")[0];
      await user.clear(ethTarget);
      await user.type(ethTarget, "77");

      await user.click(expandButton());
      const gate = await screen.findByTestId("source-USDT-GateIO");
      await user.click(within(gate).getByRole("button", { name: /Corrigir/ }));
      await user.click(within(gate).getByRole("button", { name: "Salvar" }));

      await waitFor(() => expect(api.correctWalletQuantity).toHaveBeenCalled());
      expect(ethTarget).toHaveValue(77);
    });

    it("shows a refused source correction inline, on that line", async () => {
      const user = userEvent.setup();
      setupMulti();
      api.correctWalletQuantity.mockRejectedValue(new Error("This balance changed while saving"));
      render(<PortfolioTargetsTab />);
      await user.click(expandButton());

      const binance = await screen.findByTestId("source-USDT-Binance");
      await user.click(within(binance).getByRole("button", { name: /Corrigir/ }));
      await user.click(within(binance).getByRole("button", { name: "Salvar" }));

      expect(await within(binance).findByRole("alert")).toHaveTextContent("This balance changed while saving");
      expect(within(usdtRow()).getByDisplayValue("1250")).toBeInTheDocument();
    });

    it("'Show every source' expands and collapses every multi-source row", async () => {
      const user = userEvent.setup();
      setupMulti();
      render(<PortfolioTargetsTab />);

      await user.click(screen.getByRole("checkbox", { name: "Show every source (1 row)" }));
      expect(await screen.findByTestId("source-USDT-Binance")).toBeInTheDocument();
      expect(expandButton()).toHaveAttribute("aria-expanded", "true");

      await user.click(screen.getByRole("checkbox", { name: "Show every source (1 row)" }));
      expect(screen.queryByTestId("source-USDT-Binance")).not.toBeInTheDocument();
    });

    it("says so on the expanded row when the sources can't be loaded", async () => {
      const user = userEvent.setup();
      setupMulti();
      api.fetchPositionSources.mockRejectedValue(new Error("network down"));
      render(<PortfolioTargetsTab />);
      await user.click(expandButton());

      expect(await screen.findByText("Couldn't load the sources: network down")).toBeInTheDocument();
    });
  });

  it("adding a new row requires a symbol before Save is enabled", async () => {
    const user = userEvent.setup();
    setupHook();
    render(<PortfolioTargetsTab />);

    await user.click(screen.getByRole("button", { name: "+ Add Asset" }));
    expect(screen.getByRole("button", { name: "Save All" })).toBeDisabled();

    await user.type(within(lastRow()).getAllByRole("textbox")[0], "HGRU11");
    // Valid now: 60 + 40 + the new row's default 0% still sums to 100.
    expect(screen.getByRole("button", { name: "Save All" })).toBeEnabled();
  });

  it("a brand-new row's quantity and notes are editable and saved as typed", async () => {
    const user = userEvent.setup();
    const hook = setupHook({
      rows: [{ symbol: "BTC", group_name: "Core", barca: "Base", asset_class: "crypto", target_percent: 0, current_quantity: 1, last_price: 10, notes: "" }],
    });
    render(<PortfolioTargetsTab />);

    await user.click(screen.getByRole("button", { name: "+ Add Asset" }));
    const newRow = lastRow();
    const newRowSymbol = within(newRow).getAllByRole("textbox")[0];
    await user.type(newRowSymbol, "HGRU11");
    const quantityInput = within(newRow).getAllByRole("spinbutton")[1];
    expect(quantityInput).toBeEnabled();
    await user.clear(quantityInput);
    await user.type(quantityInput, "10");

    const targetInput = within(newRow).getAllByRole("spinbutton")[0];
    await user.clear(targetInput);
    await user.type(targetInput, "100");

    const btcRow = screen.getByDisplayValue("BTC").closest("tr");
    const btcTarget = within(btcRow).getAllByRole("spinbutton")[0];
    await user.clear(btcTarget);
    await user.type(btcTarget, "0");

    await user.click(screen.getByRole("button", { name: "Save All" }));

    expect(hook.save.mock.calls[0][0].rows).toEqual(
      expect.arrayContaining([expect.objectContaining({ symbol: "HGRU11", current_quantity: 10, target_percent: 100 })])
    );
  });

  it("suggests existing Group and BARCA values to avoid typos, while still allowing a new one", async () => {
    const user = userEvent.setup();
    setupHook();
    render(<PortfolioTargetsTab />);
    await user.click(screen.getByRole("button", { name: "+ Add Asset" }));
    const newRow = lastRow();

    const groupInput = within(newRow).getAllByRole("combobox")[0];
    await user.click(groupInput);
    expect(screen.getByRole("option", { name: "Core" })).toBeInTheDocument();

    const barcaInput = within(newRow).getAllByRole("combobox")[1];
    await user.click(barcaInput);
    expect(screen.getByRole("option", { name: "Base" })).toBeInTheDocument();

    // freeSolo: typing something new is still accepted, not restricted to suggestions.
    await user.clear(barcaInput);
    await user.type(barcaInput, "Renda Variavel");
    expect(barcaInput).toHaveValue("Renda Variavel");
  });

  it("fetches BARCA names from both markets for the barca suggestions", async () => {
    setupHook();
    render(<PortfolioTargetsTab />);
    await waitFor(() => {
      expect(api.fetchBarcaTargets).toHaveBeenCalledWith(7, "BullMarket");
      expect(api.fetchBarcaTargets).toHaveBeenCalledWith(7, "BearMarket");
    });
  });

  describe("filters and sorting", () => {
    const threeRows = [
      { symbol: "BTC", group_name: "Holding", barca: "Base", asset_class: "crypto", target_percent: 60, current_quantity: 1, notes: "Binance | Ledger", source_count: 2 },
      { symbol: "ETH", group_name: "DeFi", barca: "Altcoins", asset_class: "crypto", target_percent: 30, current_quantity: 2, notes: "Ledger", source_count: 1 },
      { symbol: "ADA", group_name: "Holding", barca: "Altcoins", asset_class: "crypto", target_percent: 10, current_quantity: 3, notes: "Binance", source_count: 1 },
    ];
    // Symbol inputs of the body rows, top to bottom.
    const shownSymbols = () =>
      screen
        .getAllByRole("row")
        .slice(2) // header + filter rows
        .map((row) => within(row).queryAllByRole("textbox")[0]?.value)
        .filter((value) => value !== undefined);

    it("filters a column by the text typed under its header", async () => {
      const user = userEvent.setup();
      setupHook({ rows: threeRows });
      render(<PortfolioTargetsTab />);

      await user.type(screen.getByLabelText("Filter Notes"), "binance");

      expect(shownSymbols()).toEqual(["BTC", "ADA"]);
      expect(screen.getByText(/Showing 2 of 3 rows · filtered sum 70.00%/)).toBeInTheDocument();
    });

    it("Clear removes every filter", async () => {
      const user = userEvent.setup();
      setupHook({ rows: threeRows });
      render(<PortfolioTargetsTab />);
      await user.type(screen.getByLabelText("Filter Group"), "defi");
      expect(shownSymbols()).toEqual(["ETH"]);

      await user.click(screen.getByRole("button", { name: "Clear" }));

      expect(shownSymbols()).toEqual(["BTC", "ETH", "ADA"]);
      expect(screen.getByLabelText("Filter Group")).toHaveValue("");
    });

    it("shows a message when no row matches", async () => {
      const user = userEvent.setup();
      setupHook({ rows: threeRows });
      render(<PortfolioTargetsTab />);
      await user.type(screen.getByLabelText("Filter Symbol"), "XYZ");
      expect(screen.getByText("No rows match the filters.")).toBeInTheDocument();
    });

    it("sorts by a column, toggling direction on a second click", async () => {
      const user = userEvent.setup();
      setupHook({ rows: threeRows });
      render(<PortfolioTargetsTab />);

      await user.click(screen.getByRole("button", { name: "Symbol" }));
      expect(shownSymbols()).toEqual(["ADA", "BTC", "ETH"]);

      await user.click(screen.getByRole("button", { name: /Symbol/ }));
      expect(shownSymbols()).toEqual(["ETH", "BTC", "ADA"]);
    });

    it("sorts Target % numerically", async () => {
      const user = userEvent.setup();
      setupHook({ rows: threeRows });
      render(<PortfolioTargetsTab />);
      await user.click(screen.getByRole("button", { name: "Target %" }));
      expect(shownSymbols()).toEqual(["ADA", "ETH", "BTC"]);
    });

    it("an edit on a sorted, filtered table changes the right row", async () => {
      // Rows used to be edited by their index on screen; once sorted or
      // filtered, that index points at another asset.
      const user = userEvent.setup();
      const hook = setupHook({ rows: threeRows });
      render(<PortfolioTargetsTab />);
      await user.click(screen.getByRole("button", { name: "Symbol" }));
      await user.type(screen.getByLabelText("Filter Notes"), "binance");

      const adaRow = screen.getByDisplayValue("ADA").closest("tr");
      const target = within(adaRow).getAllByRole("spinbutton")[0];
      await user.clear(target);
      await user.type(target, "40");
      await user.click(screen.getByRole("button", { name: "Clear" }));
      const ethRow = screen.getByDisplayValue("ETH").closest("tr");
      const ethTarget = within(ethRow).getAllByRole("spinbutton")[0];
      await user.clear(ethTarget);
      await user.type(ethTarget, "0");
      await user.click(screen.getByRole("button", { name: "Save All" }));

      const saved = Object.fromEntries(hook.save.mock.calls[0][0].rows.map((r) => [r.symbol, r.target_percent]));
      expect(saved).toEqual({ BTC: 60, ETH: 0, ADA: 40 });
    });

    it("Sum and Save All cover rows hidden by a filter", async () => {
      const user = userEvent.setup();
      const hook = setupHook({ rows: threeRows });
      render(<PortfolioTargetsTab />);
      await user.type(screen.getByLabelText("Filter Symbol"), "BTC");

      expect(screen.getByText("Sum: 100.00%")).toBeInTheDocument();
      await user.click(screen.getByRole("button", { name: "Save All" }));
      expect(hook.save.mock.calls[0][0].rows.map((r) => r.symbol)).toEqual(["BTC", "ETH", "ADA"]);
    });

    it("removing a row while filtered removes that row, not another one", async () => {
      const user = userEvent.setup();
      const emptyAda = threeRows.map((r) => (r.symbol === "ADA" ? { ...r, current_quantity: 0 } : r));
      setupHook({ rows: emptyAda });
      render(<PortfolioTargetsTab />);
      await user.type(screen.getByLabelText("Filter Symbol"), "ADA");

      const [adaRow] = screen.getAllByRole("row").slice(2); // the only row left under the filter
      await user.click(within(adaRow).getByRole("button", { name: "Remove" }));
      await user.click(screen.getByRole("button", { name: "Clear" }));

      const marked = screen.getAllByText("Removed on Save").map((el) => within(el.closest("tr")).getAllByRole("textbox")[0].value);
      expect(marked).toEqual(["ADA"]);
    });

    it("a new row stays visible at the bottom while filtered and sorted", async () => {
      const user = userEvent.setup();
      setupHook({ rows: threeRows });
      render(<PortfolioTargetsTab />);
      await user.click(screen.getByRole("button", { name: "Symbol" }));
      await user.type(screen.getByLabelText("Filter Symbol"), "BTC");

      await user.click(screen.getByRole("button", { name: "+ Add Asset" }));
      await user.type(within(lastRow()).getAllByRole("textbox")[0], "ZZZ");

      expect(shownSymbols()).toEqual(["BTC", "ZZZ"]);
    });
  });

  it("surfaces a fetch error from the hook", () => {
    setupHook({ error: "network down" });
    render(<PortfolioTargetsTab />);
    expect(screen.getByText("network down")).toBeInTheDocument();
  });

  it("shows an empty-state row when there are no rows", () => {
    setupHook({ rows: [] });
    render(<PortfolioTargetsTab />);
    expect(screen.getByText("No portfolio targets yet.")).toBeInTheDocument();
  });
});
