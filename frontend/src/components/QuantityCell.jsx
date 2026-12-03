import { Box, InputAdornment, TextField, Typography } from "@mui/material";
import { canCorrectQuantity, parseNonNegative, quantityUnit } from "../utils/portfolioTargets";
import { CorrectionControl } from "./CorrectionControl";
import { quantityFieldSx } from "../styles/tableStyles";

// The Quantity cell of one Portfolio Targets row:
// - new row: an editable starting quantity (saved with "Save All");
// - existing single-source row: read-only, with "Corrigir" to fix it right
//   away (CorrectionControl, not part of "Save All");
// - existing multi-source row: the read-only total and how many sources it
//   sums. Each source is corrected on its own line (SourceRows) once the
//   row is expanded.
export function QuantityCell({ row, onChange, onCorrected }) {
  if (row.isNew) {
    const unit = quantityUnit(row.asset_class);
    return (
      <TextField
        size="small"
        type="number"
        value={row.current_quantity}
        onChange={(e) => onChange(e.target.value)}
        error={parseNonNegative(row.current_quantity) === null}
        sx={quantityFieldSx}
        slotProps={{
          htmlInput: { step: "any", min: 0, "aria-label": unit ? "Value in R$" : "Quantity" },
          input: unit ? { startAdornment: <InputAdornment position="start">{unit}</InputAdornment> } : undefined,
        }}
      />
    );
  }

  if (canCorrectQuantity(row)) {
    return <CorrectionControl row={row} quantity={row.current_quantity} onCorrected={onCorrected} />;
  }

  return (
    <Box sx={{ display: "flex", alignItems: "center", gap: 0.5, justifyContent: "flex-end" }}>
      <TextField
        size="small"
        type="number"
        value={row.current_quantity}
        disabled
        title={`Total of ${row.source_count} sources — expand the row to correct one`}
        sx={quantityFieldSx}
        slotProps={{ htmlInput: { "aria-label": "Quantity" } }}
      />
      <Typography variant="caption" sx={{ color: "text.secondary", px: 0.5, whiteSpace: "nowrap" }}>
        {row.source_count} sources
      </Typography>
    </Box>
  );
}
