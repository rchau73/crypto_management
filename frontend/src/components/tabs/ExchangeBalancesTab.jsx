import { Fragment, useMemo, useState } from "react";
import {
  Alert,
  Box,
  CircularProgress,
  FormControlLabel,
  MenuItem,
  Paper,
  Switch,
  Table,
  TableBody,
  TableCell,
  TableContainer,
  TableRow,
  TextField,
  Typography,
} from "@mui/material";
import { usePositionSources } from "../../hooks/usePositionSources";
import { useCurrentPortfolio } from "../../hooks/useCurrentPortfolio";
import { useSortableData } from "../../hooks/useSortableData";
import { SortableTableHead } from "../SortableTableHead";
import { CorrectionControl } from "../CorrectionControl";
import { EmptyState } from "../EmptyState";
import { exchangeAssets, exchangeParam, listExchanges, pickExchange } from "../../utils/exchangeBalances";
import { formatNumber, formatPrice } from "../../utils/formatters";
import { formatQuantity, priceOf } from "../../utils/trade";
import { numericCellSx, zebraRowSx } from "../../styles/tableStyles";

const usd = (n) => (n === null ? "—" : `$${formatNumber(n)}`);
const where = (s) => [s.group_name, s.barca].filter(Boolean).join(" · ") || "No group or BARCA";

// Targets → Exchange balances: everything this account holds on one
// exchange or wallet, to check line by line against that exchange's own
// report, and fix a wrong balance there with "Corrigir".
//
// An exchange report has one line per asset, so an asset held in several
// positions on the exchange (USDT in Holding·Caixa and DeFi·Caixa) is one
// row with their sum, and one line per position under it, each with its own
// Corrigir. The exchange is a URL param (`?source=`), so a bookmark or
// reload keeps it. Prices are the live ones (`allocations`); values are USD.
export function ExchangeBalancesTab({ allocations = [], params, onParamsChange }) {
  const { name: accountName } = useCurrentPortfolio();
  const { sources, error, reload } = usePositionSources();
  const [showZero, setShowZero] = useState(false);

  const price = useMemo(() => (symbol) => priceOf(allocations, symbol), [allocations]);
  const exchanges = useMemo(() => (sources ? listExchanges(sources, price) : []), [sources, price]);
  const exchange = pickExchange(exchanges, params.source);
  const { assets, zeroCount, total, unpricedCount } = useMemo(
    () =>
      exchange && sources
        ? exchangeAssets(sources, exchange.key, price, { showZero })
        : { assets: [], zeroCount: 0, total: 0, unpricedCount: 0 },
    [sources, exchange, price, showZero]
  );
  const { sortConfig, toggleSort, sortedRows } = useSortableData(assets, { getValue: sortValue });

  if (sources === null) {
    return (
      <Box sx={{ py: 6, textAlign: "center" }}>
        <CircularProgress size={28} />
      </Box>
    );
  }
  if (error && sources.length === 0) {
    return <Alert severity="error">Couldn't load this account's exchanges: {error}</Alert>;
  }
  if (!exchange) {
    return (
      <EmptyState
        title={`${accountName} holds nothing yet`}
        description="Import the wallet CSV, or record a trade, and each exchange's balances will show here."
      />
    );
  }

  const columns = [
    { key: "symbol", label: "Asset" },
    { key: "quantity", label: `Quantity on ${exchange.label}`, align: "right" },
    { key: "price", label: "Price (USD)", align: "right" },
    { key: "value", label: "Value (USD)", align: "right" },
    { key: "where", label: "Position in this account", sortable: false },
  ];

  return (
    <Box>
      <Typography variant="body2" sx={{ color: "text.secondary", mb: 2, maxWidth: 680 }}>
        Everything {accountName} holds on one exchange or wallet, to compare line by line with that exchange's
        own report. An asset kept in several positions here (e.g. in two BARCAs) shows their sum, with each
        position below it. Fix a wrong balance with "Corrigir": it is applied immediately.
      </Typography>

      {error && (
        <Alert severity="warning" sx={{ mb: 2 }}>
          Couldn't refresh the balances: {error}. Showing the last ones loaded.
        </Alert>
      )}

      <Box sx={{ display: "flex", alignItems: "center", gap: 2, flexWrap: "wrap", mb: 1 }}>
        <TextField
          select
          size="small"
          label="Exchange"
          value={exchange.key}
          onChange={(e) => {
            const next = exchanges.find((x) => x.key === e.target.value);
            onParamsChange({ tab: "exchange", source: exchangeParam(next) });
          }}
          sx={{ minWidth: 320 }}
        >
          {exchanges.map((x) => (
            <MenuItem key={x.key} value={x.key}>
              {x.label}
              <Typography component="span" variant="body2" sx={{ color: "text.secondary", ml: 1 }}>
                · {x.assetCount} {x.assetCount === 1 ? "asset" : "assets"} · {usd(x.value)}
              </Typography>
            </MenuItem>
          ))}
        </TextField>
        {(zeroCount > 0 || showZero) && (
          <FormControlLabel
            control={<Switch size="small" checked={showZero} onChange={(e) => setShowZero(e.target.checked)} />}
            label={showZero ? "Show zero balances" : `Show zero balances (${zeroCount})`}
          />
        )}
      </Box>

      <Typography variant="h6" component="h2" sx={{ mb: 1 }}>
        Balances on {exchange.label}{" "}
        <Typography component="span" sx={{ color: "text.secondary" }}>
          in {accountName}
        </Typography>
      </Typography>

      <TableContainer component={Paper} sx={{ maxWidth: "100%", overflowX: "auto", mb: 2 }}>
        <Table size="small" sx={{ minWidth: 820 }}>
          <SortableTableHead columns={columns} sortConfig={sortConfig} onSort={toggleSort} />
          <TableBody>
            {sortedRows.map((asset) => {
              const single = asset.positions.length === 1;
              return (
                <Fragment key={asset.id}>
                  <TableRow sx={zebraRowSx} data-testid={`asset-${asset.symbol}`}>
                    <TableCell sx={{ fontWeight: 700 }}>{asset.symbol}</TableCell>
                    <TableCell align="right" sx={numericCellSx}>
                      {single ? (
                        <PositionCorrection asset={asset} position={asset.positions[0]} onCorrected={reload} />
                      ) : (
                        <Typography sx={{ fontVariantNumeric: "tabular-nums", fontWeight: 700, pr: 1 }}>
                          {formatQuantity(asset.quantity)}
                        </Typography>
                      )}
                    </TableCell>
                    <TableCell align="right" sx={numericCellSx}>
                      {asset.price === null ? "—" : `$${formatPrice(asset.price)}`}
                    </TableCell>
                    <TableCell align="right" sx={numericCellSx}>
                      {asset.price === null ? (
                        <Typography variant="caption" sx={{ color: "warning.main" }}>
                          no price
                        </Typography>
                      ) : (
                        usd(asset.value)
                      )}
                    </TableCell>
                    <TableCell>
                      {single ? (
                        <PositionWhere position={asset.positions[0]} symbol={asset.symbol} />
                      ) : (
                        <Typography variant="body2" sx={{ color: "text.secondary" }}>
                          {asset.positions.length} positions — sum shown
                        </Typography>
                      )}
                    </TableCell>
                  </TableRow>
                  {!single &&
                    asset.positions.map((position) => (
                      <TableRow
                        key={where(position.source)}
                        sx={{ bgcolor: "action.hover", "& td": { py: 0.5, borderBottomStyle: "dashed" } }}
                        data-testid={`position-${asset.symbol}-${where(position.source)}`}
                      >
                        <TableCell />
                        <TableCell align="right">
                          <PositionCorrection asset={asset} position={position} onCorrected={reload} />
                        </TableCell>
                        <TableCell />
                        <TableCell align="right" sx={{ ...numericCellSx, color: "text.secondary" }}>
                          {asset.price === null ? "" : usd(position.source.current_quantity * asset.price)}
                        </TableCell>
                        <TableCell>
                          <PositionWhere position={position} symbol={asset.symbol} indent />
                        </TableCell>
                      </TableRow>
                    ))}
                </Fragment>
              );
            })}
            <TableRow>
              <TableCell colSpan={3} sx={{ fontWeight: 700 }}>
                Total on {exchange.label}
              </TableCell>
              <TableCell align="right" sx={{ ...numericCellSx, fontWeight: 700 }}>
                {usd(total)}
              </TableCell>
              <TableCell>
                {unpricedCount > 0 && (
                  <Typography variant="caption" sx={{ color: "warning.main" }}>
                    {unpricedCount} {unpricedCount === 1 ? "asset has" : "assets have"} no price and {unpricedCount === 1 ? "isn't" : "aren't"} counted
                  </Typography>
                )}
              </TableCell>
            </TableRow>
          </TableBody>
        </Table>
      </TableContainer>
    </Box>
  );
}

function sortValue(asset, key) {
  if (key === "quantity") return asset.quantity;
  if (key === "price") return asset.price ?? -1;
  if (key === "value") return asset.value ?? -1;
  return asset[key];
}

// Corrigir for one position's balance on this exchange.
function PositionCorrection({ asset, position, onCorrected }) {
  const s = position.source;
  return (
    <CorrectionControl
      row={{ symbol: asset.symbol, group_name: s.group_name, barca: s.barca, asset_class: s.asset_class }}
      source={s.notes}
      quantity={s.current_quantity}
      total={position.positionTotal}
      onCorrected={onCorrected}
    />
  );
}

function PositionWhere({ position, symbol, indent = false }) {
  return (
    <Typography variant="body2">
      {indent && <span aria-hidden="true">└ </span>}
      {where(position.source)}
      {position.share !== null && position.share < 99.95 && (
        <Typography component="span" variant="caption" sx={{ color: "text.secondary", ml: 1 }}>
          {position.share.toFixed(1)}% of this {symbol} position
        </Typography>
      )}
    </Typography>
  );
}
