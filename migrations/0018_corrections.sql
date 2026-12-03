-- 0018_corrections.sql
--
-- Quantity corrections made in the app ("Corrigir" on Portfolio Targets):
-- one source (exchange/wallet) of one position set to the quantity the
-- manager typed, e.g. USDT on Binance from 800 to 750 because the import
-- had it wrong. The new quantity is a normal ledger row in
-- wallet_allocations, written in the same transaction; this table keeps
-- what was changed, so the CSV import can warn before an older file puts
-- the wrong balance back.

CREATE TABLE corrections (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  portfolio_id INTEGER NOT NULL REFERENCES portfolios(id),
  symbol TEXT NOT NULL,
  group_name TEXT,
  barca TEXT,
  asset_class TEXT NOT NULL,
  source TEXT,
  quantity_before REAL NOT NULL CHECK (quantity_before >= 0),
  quantity_after REAL NOT NULL CHECK (quantity_after >= 0),
  recorded_by INTEGER REFERENCES users(id),
  created_at TEXT DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);
CREATE INDEX idx_corrections_portfolio ON corrections(portfolio_id, created_at);
