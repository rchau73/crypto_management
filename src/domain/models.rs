//! Plain data shared by every layer. No I/O and no business rules live
//! here — just the shapes of things, plus tiny parse/format helpers for the
//! enums.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::FromRow;
use std::collections::HashMap;

// ---------------------------------------------------------------------------
// Market data
// ---------------------------------------------------------------------------

/// The current price of one asset, whichever provider it came from
/// (CoinMarketCap, brapi or Finnhub). Each `infra` adapter maps its own
/// wire format into this, so nothing past the adapter knows which API
/// answered.
#[derive(Debug, Clone, PartialEq)]
pub struct MarketQuote {
    pub symbol: String,
    pub price: f64,
    /// When the market priced it, if the provider says (brapi does). A
    /// cached quote keeps it, so the UI can show how old the price is.
    pub quoted_at: Option<DateTime<Utc>>,
}

/// How many reais one US dollar costs, per the Banco Central's PTAX
/// (selling rate, "cotação de venda"). Brazilian quotes arrive in BRL and
/// the portfolio is managed in USD, so they are divided by this.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct FxRate {
    pub brl_per_usd: f64,
    /// When the Banco Central published this rate (`YYYY-MM-DD HH:MM:SS`,
    /// Brasília time) — a weekend refresh uses Friday's rate.
    pub quoted_at: String,
}

/// Which market an asset belongs to — decides which provider prices it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AssetClass {
    Crypto,
    BrEquities,
    UsIndices,
    /// Something with no market ticker (a fixed-income fund, a Tesouro
    /// bond, cash in reais): the quantity *is* its value in BRL, so it is
    /// priced at R$1 and converted with PTAX, without calling any API.
    BrlManual,
}

impl AssetClass {
    pub fn parse(s: &str) -> Option<AssetClass> {
        match s {
            "crypto" => Some(AssetClass::Crypto),
            "br-equities" => Some(AssetClass::BrEquities),
            "us-indices" => Some(AssetClass::UsIndices),
            "brl-manual" => Some(AssetClass::BrlManual),
            _ => None,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            AssetClass::Crypto => "crypto",
            AssetClass::BrEquities => "br-equities",
            AssetClass::UsIndices => "us-indices",
            AssetClass::BrlManual => "brl-manual",
        }
    }
}

// ---------------------------------------------------------------------------
// Portfolio: the append-only ledger and the positions derived from it
// ---------------------------------------------------------------------------

/// Identifies one displayed portfolio row. Missing group/barca are stored
/// as NULL in the ledger but compared as "" everywhere, matching the
/// `COALESCE(..., '')` in the `wallet_allocations_current` view.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct PositionKey {
    pub symbol: String,
    pub group_name: String,
    pub barca: String,
    pub asset_class: String,
}

/// One row written to the append-only `wallet_allocations` ledger. Rows are
/// never updated or deleted: a newer row for the same source (same key +
/// same `notes`) supersedes the older one.
#[derive(Debug, Clone, PartialEq)]
pub struct LedgerEntry {
    pub symbol: String,
    pub group_name: Option<String>,
    pub barca: Option<String>,
    pub asset_class: String,
    pub current_quantity: f64,
    pub last_price: Option<f64>,
    /// Names the funding source (wallet, exchange, broker...). Each distinct
    /// value is a separate source whose quantity is added to the others.
    pub notes: Option<String>,
}

/// A ledger row worked out from a source's quantity at the time it was read
/// (`before`, 0 for a new source). The write checks the source still holds
/// `before`, so two writes at once can't both start from the same quantity.
#[derive(Debug, Clone, PartialEq)]
pub struct SourceChange {
    pub entry: LedgerEntry,
    pub before: f64,
}

/// One row of the `wallet_allocations_current` view: the latest quantity of
/// every source for a key, summed, plus that key's target percent.
#[derive(Debug, Clone, Serialize, Deserialize, FromRow, PartialEq)]
pub struct WalletPosition {
    pub symbol: String,
    pub group_name: Option<String>,
    pub barca: Option<String>,
    pub asset_class: String,
    pub target_percent: f64,
    pub current_quantity: f64,
    pub last_price: Option<f64>,
    /// Every source's notes joined with " | ".
    pub notes: Option<String>,
    /// How many ledger sources were summed into `current_quantity`. Only a
    /// single-source position can have its quantity corrected directly.
    pub source_count: i64,
    /// Removed by the manager (Portfolio Targets) and holding nothing.
    #[serde(default)]
    pub removed: bool,
}

impl WalletPosition {
    pub fn key(&self) -> PositionKey {
        PositionKey {
            symbol: self.symbol.clone(),
            group_name: self.group_name.clone().unwrap_or_default(),
            barca: self.barca.clone().unwrap_or_default(),
            asset_class: self.asset_class.clone(),
        }
    }
}

/// The latest ledger row of one funding source of a position (same key +
/// same `notes`) — what `wallet_allocations_current` sums per position.
/// Used to export the wallet one line per source, like the wallet CSV, and
/// by the "Record trade" dialog to pick the exchange a trade happened on.
#[derive(Debug, Clone, FromRow, PartialEq, Serialize)]
pub struct PositionSource {
    pub symbol: String,
    pub group_name: Option<String>,
    pub barca: Option<String>,
    pub asset_class: String,
    pub current_quantity: f64,
    pub notes: Option<String>,
}

impl PositionSource {
    pub fn key(&self) -> PositionKey {
        PositionKey {
            symbol: self.symbol.clone(),
            group_name: self.group_name.clone().unwrap_or_default(),
            barca: self.barca.clone().unwrap_or_default(),
            asset_class: self.asset_class.clone(),
        }
    }
}

/// What "Record trade", "Move balance" and "Corrigir" have written to a
/// portfolio, so the import can warn that an older CSV would put back the
/// balances from before.
#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct RecordedActivity {
    pub trades: i64,
    pub transfers: i64,
    pub corrections: i64,
    /// When the latest one was recorded (UTC, ISO 8601), if any.
    pub latest_at: Option<String>,
}

/// Whether a recorded trade added to the position or took from it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TradeSide {
    Buy,
    Sell,
}

impl TradeSide {
    pub fn as_str(&self) -> &'static str {
        match self {
            TradeSide::Buy => "buy",
            TradeSide::Sell => "sell",
        }
    }
}

/// One row of the `trades` log: a buy or sell recorded in the app (instead
/// of editing the wallet CSV), and the cash it moved, if any. The quantity
/// change itself is a new ledger row written in the same transaction.
#[derive(Debug, Clone, PartialEq)]
pub struct TradeRecord {
    pub side: TradeSide,
    pub symbol: String,
    pub group_name: Option<String>,
    pub barca: Option<String>,
    pub asset_class: String,
    /// The exchange/wallet (ledger `notes`) the trade happened on.
    pub source: Option<String>,
    pub quantity: f64,
    /// Fill price in USD.
    pub price: f64,
    /// The position that paid (buy) or took the proceeds (sell): Caixa
    /// cash, or any other holding (e.g. BTC on a SOL/BTC pair).
    pub cash_symbol: Option<String>,
    pub cash_group_name: Option<String>,
    pub cash_barca: Option<String>,
    pub cash_source: Option<String>,
    /// Units of the pay asset spent (buy) or received (sell).
    pub cash_quantity: Option<f64>,
    /// The price as the exchange showed it: "USD" or the pay asset's symbol,
    /// and the price in it (e.g. "BTC", 0.00105). `price` is always USD.
    pub price_currency: Option<String>,
    pub price_in_currency: Option<f64>,
    pub recorded_by: Option<i64>,
}

/// One row of the `transfers` log: a quantity moved from one source (BARCA,
/// group, exchange) to another of the same asset. No price: the value only
/// changes place. `quantity_sent - quantity_received` is the fee, if any.
#[derive(Debug, Clone, PartialEq)]
pub struct TransferRecord {
    pub symbol: String,
    pub asset_class: String,
    pub from_group_name: Option<String>,
    pub from_barca: Option<String>,
    pub from_source: Option<String>,
    pub to_group_name: Option<String>,
    pub to_barca: Option<String>,
    pub to_source: Option<String>,
    pub quantity_sent: f64,
    pub quantity_received: f64,
    pub recorded_by: Option<i64>,
}

/// One row of the `corrections` log: one source of a position set to the
/// quantity the manager typed ("Corrigir" on Portfolio Targets). The new
/// quantity itself is a ledger row written in the same transaction.
#[derive(Debug, Clone, PartialEq)]
pub struct CorrectionRecord {
    pub symbol: String,
    pub group_name: Option<String>,
    pub barca: Option<String>,
    pub asset_class: String,
    /// The exchange/wallet (ledger `notes`) corrected; None is unnamed.
    pub source: Option<String>,
    pub quantity_before: f64,
    pub quantity_after: f64,
    pub recorded_by: Option<i64>,
}

/// A target percent for one position key (the `portfolio_targets` table).
#[derive(Debug, Clone, PartialEq)]
pub struct NewPortfolioTarget {
    pub key: PositionKey,
    pub target_percent: f64,
}

// ---------------------------------------------------------------------------
// BARCA targets
// ---------------------------------------------------------------------------

/// A target percent for one top-level bucket ("barca") in one market
/// profile ("BullMarket", "BearMarket", ...).
#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct BarcaTarget {
    pub id: Option<i64>,
    pub market: String,
    pub barca: String,
    pub target_percent: f64,
    pub updated_by: Option<i64>,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct NewBarcaTarget {
    pub barca: String,
    pub target_percent: f64,
}

// ---------------------------------------------------------------------------
// Allocation report (the /api/allocations response)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct AssetAllocation {
    pub symbol: String,
    pub group: String,
    pub barca: String,
    pub price: f64,
    pub current_quantity: f64,
    pub value: f64,
    pub target_percent: f64,
    pub current_percent: f64,
    pub deviation: f64,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct GroupAllocation {
    pub group: String,
    pub value: f64,
    pub target_percent: f64,
    pub current_percent: f64,
    pub deviation: f64,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct BarcaAllocation {
    pub barca: String,
    pub value: f64,
    pub target_percent: f64,
    pub current_percent: f64,
    pub deviation: f64,
}

/// Actual value of a barca, without a target (a barca may have holdings but
/// no target, or a target but no holdings yet).
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct BarcaActual {
    pub barca: String,
    pub value: f64,
    pub current_percent: f64,
}

/// A holding the price round has no price for (e.g. a name brapi doesn't
/// know as a B3 ticker). It is left out of every total, and listed here so
/// the UI can say so instead of the holding silently vanishing.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct UnpricedPosition {
    pub symbol: String,
    pub group: String,
    pub barca: String,
    pub asset_class: String,
    pub current_quantity: f64,
}

#[derive(Debug, Clone, Serialize, PartialEq, Default)]
pub struct AllocationReport {
    pub total_value: f64,
    pub per_asset: Vec<AssetAllocation>,
    pub per_group: Vec<GroupAllocation>,
    pub per_barca: Vec<BarcaAllocation>,
    pub per_barca_actual: Vec<BarcaActual>,
    /// Holdings (quantity > 0) with no price, sorted like `per_asset`.
    pub unpriced: Vec<UnpricedPosition>,
}

/// A portfolio's live allocations and the prices they were computed with.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct PricedReport {
    #[serde(flatten)]
    pub report: AllocationReport,
    /// The USD/BRL rate of the price round, so the UI can show the total
    /// in reais at the official rate. `None` when the rate couldn't be
    /// fetched (the UI then shows no R$ total rather than a guessed one).
    pub usd_brl: Option<FxRate>,
    /// When the prices were fetched (RFC 3339, UTC).
    pub prices_as_of: String,
    /// How often prices are refreshed, so the UI can tell when they're old.
    pub refresh_interval_secs: u64,
    /// When the oldest B3 (brapi) quote was priced (RFC 3339, UTC). B3
    /// quotes refresh less often than crypto and only while B3 is open, to
    /// stay within the brapi plan. `None` when no B3 asset is priced.
    pub b3_prices_as_of: Option<String>,
}

// ---------------------------------------------------------------------------
// History snapshots
// ---------------------------------------------------------------------------

/// Everything recorded for one "Update Prices" click, written atomically.
#[derive(Debug, Clone)]
pub struct AllocationSnapshot {
    pub timestamp: String, // RFC 3339
    pub report: AllocationReport,
    /// Optional per-symbol audit note (JSON) stored in `history_assets.extra`,
    /// e.g. the original BRL price and the PTAX used to convert it.
    pub asset_notes: HashMap<String, String>,
}

#[derive(Debug, Clone, Serialize, FromRow)]
pub struct AssetHistoryRow {
    pub timestamp: String,
    pub symbol: String,
    #[serde(rename = "group")]
    pub group_name: Option<String>,
    pub barca: Option<String>,
    pub price: Option<f64>,
    pub current_quantity: Option<f64>,
    pub value: Option<f64>,
    pub target_percent: Option<f64>,
    pub current_percent: Option<f64>,
    #[serde(rename = "deviation")]
    pub deviation_percent: Option<f64>,
    pub value_deviation: Option<f64>,
}

#[derive(Debug, Clone, Serialize, FromRow)]
pub struct GroupHistoryRow {
    pub timestamp: String,
    #[serde(rename = "group")]
    pub group_name: String,
    pub value: Option<f64>,
    pub current_percent: Option<f64>,
    pub target_percent: Option<f64>,
    #[serde(rename = "deviation")]
    pub deviation_percent: Option<f64>,
}

#[derive(Debug, Clone, Serialize, FromRow)]
pub struct BarcaHistoryRow {
    pub timestamp: String,
    pub barca: String,
    pub value: Option<f64>,
    pub current_percent: Option<f64>,
    pub target_percent: Option<f64>,
    #[serde(rename = "deviation")]
    pub deviation_percent: Option<f64>,
}

#[derive(Debug, Clone, Serialize, FromRow)]
pub struct TotalHistoryRow {
    pub timestamp: String,
    pub total_value: Option<f64>,
}

// ---------------------------------------------------------------------------
// Portfolios (separate wallets in one database)
// ---------------------------------------------------------------------------

/// Which portfolio a read or write belongs to. Its own type rather than a
/// bare `i64`, so a portfolio id can't be passed where a user id is
/// expected (or the other way round) without the compiler noticing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, sqlx::Type)]
#[sqlx(transparent)]
#[serde(transparent)]
pub struct PortfolioId(pub i64);

impl PortfolioId {
    /// The portfolio migration 0013 created for the data that existed
    /// before there were several. First-run seeding also goes here.
    pub const FIRST: PortfolioId = PortfolioId(1);
}

impl std::fmt::Display for PortfolioId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// What a member may do in one portfolio. Ordered `View < Manage`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PortfolioAccess {
    View,
    Manage,
}

impl PortfolioAccess {
    pub fn parse(s: &str) -> Option<PortfolioAccess> {
        match s {
            "manage" => Some(PortfolioAccess::Manage),
            "view" => Some(PortfolioAccess::View),
            _ => None,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            PortfolioAccess::Manage => "manage",
            PortfolioAccess::View => "view",
        }
    }
}

/// A portfolio as one of its members sees it: the account switcher's rows.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PortfolioSummary {
    pub id: PortfolioId,
    pub name: String,
    pub access: PortfolioAccess,
}

// ---------------------------------------------------------------------------
// Users and sessions
// ---------------------------------------------------------------------------

/// The three permission tiers. Ordered `User < Manager < Admin`, so
/// `role.satisfies(minimum)` is a plain `>=` comparison.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    User,
    Manager,
    Admin,
}

impl Role {
    pub fn parse(s: &str) -> Option<Role> {
        match s {
            "admin" => Some(Role::Admin),
            "manager" => Some(Role::Manager),
            "user" => Some(Role::User),
            _ => None,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Role::Admin => "admin",
            Role::Manager => "manager",
            Role::User => "user",
        }
    }

    pub fn satisfies(&self, minimum: Role) -> bool {
        *self >= minimum
    }
}

/// A user account. `role` is stored as plain TEXT and validated with
/// `Role::parse` at the use-case boundary.
#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct User {
    pub id: Option<i64>,
    pub username: String,
    #[serde(skip_serializing)]
    pub password_hash: String,
    pub role: String,
    pub email: String,
    pub phone: Option<String>,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
}

/// A stored refresh token. Only the SHA-256 hash of the token is kept; a
/// revoked or expired row is kept (marked) rather than deleted, for audit.
#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct RefreshToken {
    pub id: Option<i64>,
    pub user_id: i64,
    pub token_hash: String,
    pub expires_at: String,
    pub revoked_at: Option<String>,
    pub created_at: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn role_parses_known_strings_case_sensitively() {
        assert_eq!(Role::parse("admin"), Some(Role::Admin));
        assert_eq!(Role::parse("manager"), Some(Role::Manager));
        assert_eq!(Role::parse("user"), Some(Role::User));
        assert_eq!(Role::parse("superuser"), None);
        assert_eq!(Role::parse(""), None);
        assert_eq!(Role::parse("Admin"), None);
    }

    #[test]
    fn role_as_str_round_trips_through_parse() {
        for role in [Role::Admin, Role::Manager, Role::User] {
            assert_eq!(Role::parse(role.as_str()), Some(role));
        }
    }

    #[test]
    fn role_satisfies_is_a_minimum_rank_check() {
        assert!(Role::Admin.satisfies(Role::Manager));
        assert!(Role::Manager.satisfies(Role::User));
        assert!(Role::User.satisfies(Role::User));
        assert!(!Role::Manager.satisfies(Role::Admin));
        assert!(!Role::User.satisfies(Role::Manager));
    }

    #[test]
    fn asset_class_round_trips_and_rejects_unknown_values() {
        for class in [
            AssetClass::Crypto,
            AssetClass::BrEquities,
            AssetClass::UsIndices,
            AssetClass::BrlManual,
        ] {
            assert_eq!(AssetClass::parse(class.as_str()), Some(class));
        }
        assert_eq!(AssetClass::parse("stocks"), None);
    }

    #[test]
    fn position_key_treats_missing_group_and_barca_as_empty() {
        let position = WalletPosition {
            symbol: "BTC".into(),
            group_name: None,
            barca: None,
            asset_class: "crypto".into(),
            target_percent: 0.0,
            current_quantity: 1.0,
            last_price: None,
            notes: None,
            source_count: 1,
            removed: false,
        };
        let key = position.key();
        assert_eq!(key.group_name, "");
        assert_eq!(key.barca, "");
    }
}
