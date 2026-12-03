import { useState } from "react";
import { Box, Button, TextField, Typography } from "@mui/material";
import { correctWalletQuantity } from "../api/client";
import { useCurrentPortfolio } from "../hooks/useCurrentPortfolio";
import { parseNonNegative, quantityUnit } from "../utils/portfolioTargets";
import { formatQuantity, sourceLabel } from "../utils/trade";
import { quantityFieldSx } from "../styles/tableStyles";

// A read-only quantity with "Corrigir", which turns into an inline editor
// that saves right away through its own endpoint (not part of "Save All").
//
// - `source` undefined: the position's only source (a single-source row).
// - `source` a string or null: that source of a multi-source position (its
//   ledger `notes`; null/"" is the unnamed one). `total` is then the
//   position's total, so the editor can show what it becomes.
//
// While editing, a line says what will change and where ("USDT · Binance in
// Spouse: 800 → 750 · total 1,250 → 1,200"), so a fix is never applied to
// the wrong account or exchange by mistake. `onCorrected` gets the
// position's new total.
export function CorrectionControl({ row, source, quantity, total, onCorrected }) {
  const { id: portfolioId, name: accountName } = useCurrentPortfolio();
  const [editing, setEditing] = useState(false);
  const [value, setValue] = useState("");
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState("");

  const perSource = source !== undefined;
  const label = perSource ? sourceLabel(source) : "";
  const unit = quantityUnit(row.asset_class);
  const shown = (n) => (unit ? `${unit} ${formatQuantity(n)}` : formatQuantity(n));
  const newQuantity = parseNonNegative(value);
  // The position's total once this source holds `newQuantity`.
  const newTotal = newQuantity === null ? null : (perSource ? total : quantity) - quantity + newQuantity;

  const startEditing = () => {
    setValue(String(quantity ?? 0));
    setError("");
    setEditing(true);
  };

  const submit = async () => {
    setSaving(true);
    setError("");
    try {
      const outcome = await correctWalletQuantity(portfolioId, {
        symbol: row.symbol,
        group_name: row.group_name || null,
        barca: row.barca || null,
        asset_class: row.asset_class,
        current_quantity: newQuantity,
        ...(perSource ? { source: source ?? "" } : {}),
      });
      setEditing(false);
      onCorrected(outcome?.position_quantity ?? newTotal);
    } catch (err) {
      setError(err.message);
    } finally {
      setSaving(false);
    }
  };

  if (!editing) {
    return (
      <Box sx={{ display: "flex", alignItems: "center", gap: 0.5, justifyContent: "flex-end" }}>
        <TextField
          size="small"
          type="number"
          value={quantity}
          disabled
          title="Managed by CSV import — use Corrigir to fix a wrong value"
          sx={quantityFieldSx}
          slotProps={{ htmlInput: { "aria-label": perSource ? `${row.symbol} on ${label}` : "Quantity" } }}
        />
        <Button
          size="small"
          onClick={startEditing}
          aria-label={perSource ? `Corrigir ${row.symbol} on ${label}` : undefined}
        >
          Corrigir
        </Button>
      </Box>
    );
  }

  const where = `${row.symbol}${perSource ? ` · ${label}` : ""} in ${accountName}`;
  return (
    <Box sx={{ display: "flex", flexDirection: "column", alignItems: "flex-end", gap: 0.5 }}>
      <Box sx={{ display: "flex", gap: 0.5 }}>
        <TextField
          size="small"
          type="number"
          autoFocus
          value={value}
          onChange={(e) => setValue(e.target.value)}
          error={newQuantity === null}
          sx={quantityFieldSx}
          slotProps={{ htmlInput: { step: "any", min: 0, "aria-label": `New quantity for ${where}` } }}
        />
        <Button size="small" disabled={saving || newQuantity === null} onClick={submit}>
          Salvar
        </Button>
        <Button size="small" disabled={saving} onClick={() => setEditing(false)}>
          Cancelar
        </Button>
      </Box>
      {newQuantity === null ? (
        <Typography variant="caption" sx={{ color: "text.secondary" }}>
          Type a quantity of 0 or more.
        </Typography>
      ) : (
        // Where on one line, the numbers on the next (kept whole, never
        // wrapped mid-number), so it reads at a glance.
        <Typography variant="caption" sx={{ color: "text.secondary", textAlign: "right", lineHeight: 1.4 }}>
          {where} · saved right away
          <br />
          <Box component="span" sx={{ whiteSpace: "nowrap", fontVariantNumeric: "tabular-nums" }}>
            {shown(quantity)} → {shown(newQuantity)}
            {perSource && ` · total ${shown(total)} → ${shown(newTotal)}`}
          </Box>
        </Typography>
      )}
      {error && (
        <Typography variant="caption" sx={{ color: "error.main" }} role="alert">
          {error}
        </Typography>
      )}
    </Box>
  );
}
