import { TableCell, TableRow, Typography } from "@mui/material";
import { sourceShare } from "../utils/portfolioTargets";
import { sourceLabel } from "../utils/trade";
import { CorrectionControl } from "./CorrectionControl";

// The lines under an expanded multi-source row of Portfolio Targets: one per
// source (exchange/wallet), each with its quantity, its share of the
// position and its own "Corrigir". They are indented, on a tinted
// background and have no Target % or Remove, so they never read as
// positions. `columns` is how many cells a full row has.
//
// `sources` is this position's list (null while loading); `loadError` is
// the last load error, if any. `onCorrected` gets the position's new total.
export function SourceRows({ row, sources, loadError, columns, onCorrected }) {
  const lineSx = { bgcolor: "action.hover", "& td": { py: 0.5, borderBottomStyle: "dashed" } };

  if (sources === null || sources.length === 0) {
    const message =
      sources === null
        ? "Loading sources…"
        : loadError
          ? `Couldn't load the sources: ${loadError}`
          : "No sources found for this position. Reload the page.";
    return (
      <TableRow sx={lineSx}>
        <TableCell colSpan={columns} sx={{ pl: 7, color: loadError ? "error.main" : "text.secondary" }}>
          {message}
        </TableCell>
      </TableRow>
    );
  }

  const total = Number(row.current_quantity) || 0;
  return sources.map((source) => {
    const label = sourceLabel(source.notes);
    const share = sourceShare(source.current_quantity, total);
    return (
      <TableRow key={source.notes ?? ""} sx={lineSx} data-testid={`source-${row.symbol}-${label}`}>
        <TableCell colSpan={columns - 3} sx={{ pl: 7 }}>
          <Typography variant="body2" sx={{ color: "text.secondary" }}>
            <span aria-hidden="true">└ </span>
            <Typography
              component="span"
              variant="body2"
              sx={{ color: "text.primary", fontStyle: source.notes?.trim() ? "normal" : "italic" }}
            >
              {label}
            </Typography>
          </Typography>
        </TableCell>
        <TableCell align="right">
          <CorrectionControl
            row={row}
            source={source.notes}
            quantity={source.current_quantity}
            total={total}
            onCorrected={onCorrected}
          />
        </TableCell>
        <TableCell>
          <Typography variant="caption" sx={{ color: "text.secondary", fontVariantNumeric: "tabular-nums" }}>
            {share === null ? "—" : `${share.toFixed(1)}% of ${row.symbol}`}
          </Typography>
        </TableCell>
        <TableCell />
      </TableRow>
    );
  });
}
