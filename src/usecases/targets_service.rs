//! Editing portfolio targets, BARCA targets and source quantities
//! (the Manager "Portfolio Targets" / "BARCA Targets" tabs).
//!
//! Every save is validated up front, so a bad request never touches the
//! database, and then written in a single transaction.

use crate::domain::models::{
    BarcaTarget, CorrectionRecord, LedgerEntry, NewBarcaTarget, NewPortfolioTarget, PortfolioId,
    PositionKey, PositionSource, SourceChange, WalletPosition,
};
use crate::domain::repository::{BarcaTargetRepo, PortfolioRepo, RepoError, StaleSource};
use crate::usecases::sources::{find_source, position_sources};
use crate::usecases::validation::{
    check_asset_class, check_not_blank, check_percent, check_quantity, check_sums_to_100,
};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::Arc;

#[derive(Debug)]
pub enum TargetsError {
    /// The request itself is wrong (HTTP 400). The message says why.
    Invalid(String),
    /// The position or source to correct doesn't exist (HTTP 404).
    NotFound(String),
    /// The source changed while the correction was being written (HTTP 409).
    Conflict(String),
    Repo(RepoError),
}

impl fmt::Display for TargetsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TargetsError::Invalid(message)
            | TargetsError::NotFound(message)
            | TargetsError::Conflict(message) => {
                write!(f, "{message}")
            }
            TargetsError::Repo(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for TargetsError {}

impl From<RepoError> for TargetsError {
    fn from(e: RepoError) -> Self {
        TargetsError::Repo(e)
    }
}

impl From<String> for TargetsError {
    fn from(message: String) -> Self {
        TargetsError::Invalid(message)
    }
}

/// One row of the "Save All" request from the Portfolio Targets table.
#[derive(Debug, Clone, Deserialize)]
pub struct TargetRow {
    pub symbol: String,
    pub group_name: Option<String>,
    pub barca: Option<String>,
    pub asset_class: String,
    pub target_percent: f64,
    /// Only used when this row is a brand-new position.
    #[serde(default)]
    pub current_quantity: Option<f64>,
    /// Only used when this row is a brand-new position.
    #[serde(default)]
    pub notes: Option<String>,
}

impl TargetRow {
    fn key(&self) -> PositionKey {
        PositionKey {
            symbol: self.symbol.clone(),
            group_name: self.group_name.clone().unwrap_or_default(),
            barca: self.barca.clone().unwrap_or_default(),
            asset_class: self.asset_class.clone(),
        }
    }

    fn validate(&self) -> Result<(), String> {
        check_not_blank("symbol", &self.symbol)?;
        check_asset_class(&self.asset_class)?;
        check_percent(self.target_percent)?;
        if let Some(quantity) = self.current_quantity {
            check_quantity(quantity)?;
        }
        Ok(())
    }
}

/// Names one existing position, e.g. one to remove.
#[derive(Debug, Clone, Deserialize)]
pub struct PositionRef {
    pub symbol: String,
    pub group_name: Option<String>,
    pub barca: Option<String>,
    pub asset_class: String,
}

impl PositionRef {
    fn key(&self) -> PositionKey {
        PositionKey {
            symbol: self.symbol.clone(),
            group_name: self.group_name.clone().unwrap_or_default(),
            barca: self.barca.clone().unwrap_or_default(),
            asset_class: self.asset_class.clone(),
        }
    }
}

/// A request to fix the quantity of one source of a position.
#[derive(Debug, Clone, Deserialize)]
pub struct QuantityCorrection {
    pub symbol: String,
    pub group_name: Option<String>,
    pub barca: Option<String>,
    pub asset_class: String,
    pub current_quantity: f64,
    /// The exchange/wallet to fix ("" for the unnamed one). Missing: the
    /// position's only source.
    #[serde(default)]
    pub source: Option<String>,
}

/// What a correction changed: the source's quantity before it, and the
/// position's new total (every source summed).
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct CorrectionOutcome {
    pub quantity_before: f64,
    pub position_quantity: f64,
}

/// The source a correction is for: the one it names, or the position's
/// only source when it names none.
fn pick_source<'a>(
    of_position: &[&'a PositionSource],
    correction: &QuantityCorrection,
) -> Result<&'a PositionSource, TargetsError> {
    match correction.source.as_deref() {
        Some(wanted) => find_source(of_position, wanted).ok_or_else(|| {
            let name = if wanted.trim().is_empty() {
                "an unnamed source".to_string()
            } else {
                format!("a source named \"{}\"", wanted.trim())
            };
            TargetsError::NotFound(format!(
                "{} has no {name}; use Record trade or Move balance to add one",
                correction.symbol
            ))
        }),
        None => match of_position {
            [only] => Ok(*only),
            _ => Err(TargetsError::Invalid(format!(
                "{} is held in {} sources; say which one to correct",
                correction.symbol,
                of_position.len()
            ))),
        },
    }
}

impl QuantityCorrection {
    fn key(&self) -> PositionKey {
        PositionKey {
            symbol: self.symbol.clone(),
            group_name: self.group_name.clone().unwrap_or_default(),
            barca: self.barca.clone().unwrap_or_default(),
            asset_class: self.asset_class.clone(),
        }
    }
}

pub struct TargetsService {
    portfolio: Arc<dyn PortfolioRepo>,
    barca_targets: Arc<dyn BarcaTargetRepo>,
}

impl TargetsService {
    pub fn new(portfolio: Arc<dyn PortfolioRepo>, barca_targets: Arc<dyn BarcaTargetRepo>) -> Self {
        Self {
            portfolio,
            barca_targets,
        }
    }

    /// The Portfolio Targets list; with `include_removed`, the removed
    /// positions too (flagged `removed`).
    pub async fn list_positions(
        &self,
        portfolio: PortfolioId,
        include_removed: bool,
    ) -> Result<Vec<WalletPosition>, TargetsError> {
        let positions = if include_removed {
            self.portfolio
                .fetch_positions_including_removed(portfolio)
                .await?
        } else {
            self.portfolio.fetch_positions(portfolio).await?
        };
        Ok(positions)
    }

    /// Replaces every portfolio target with `rows` (they must sum to 100%)
    /// and removes the `remove` positions, in one transaction.
    ///
    /// A row for a position that doesn't exist yet also creates it, with
    /// the row's starting quantity/notes. For an existing position the
    /// submitted quantity/notes are ignored: the table shows a *sum* over
    /// sources, and writing that sum back as a new source would double the
    /// holding. A row for a removed position restores it.
    ///
    /// Only a position holding nothing can be removed (a soft delete: the
    /// ledger keeps it, and it shows up again if it gets a quantity).
    pub async fn save_portfolio_targets(
        &self,
        portfolio: PortfolioId,
        rows: Vec<TargetRow>,
        remove: Vec<PositionRef>,
        updated_by: Option<i64>,
    ) -> Result<(), TargetsError> {
        let mut seen = HashSet::new();
        for row in &rows {
            row.validate()?;
            if !seen.insert(row.key()) {
                return Err(TargetsError::Invalid(format!(
                    "duplicate row for {} (same group, BARCA and asset class)",
                    row.symbol
                )));
            }
        }
        check_sums_to_100(rows.iter().map(|r| r.target_percent))?;

        // Removed positions count as existing, so restoring one never
        // appends a ledger row for it.
        let positions: HashMap<PositionKey, WalletPosition> = self
            .portfolio
            .fetch_positions_including_removed(portfolio)
            .await?
            .into_iter()
            .map(|p| (p.key(), p))
            .collect();
        let existing: HashSet<PositionKey> = positions.keys().cloned().collect();
        let removed = removable_keys(&remove, &seen, &positions)?;

        let targets: Vec<NewPortfolioTarget> = rows
            .iter()
            .map(|row| NewPortfolioTarget {
                key: row.key(),
                target_percent: row.target_percent,
            })
            .collect();
        let new_entries: Vec<LedgerEntry> = rows
            .into_iter()
            .filter(|row| !existing.contains(&row.key()))
            .map(|row| LedgerEntry {
                symbol: row.symbol,
                group_name: row.group_name,
                barca: row.barca,
                asset_class: row.asset_class,
                current_quantity: row.current_quantity.unwrap_or(0.0),
                last_price: None,
                notes: row.notes,
            })
            .collect();

        self.portfolio
            .replace_targets(portfolio, &targets, &new_entries, &removed, updated_by)
            .await?;
        if !removed.is_empty() {
            tracing::info!(
                portfolio_id = %portfolio,
                removed = ?removed.iter().map(|k| &k.symbol).collect::<Vec<_>>(),
                "Removed empty positions"
            );
        }
        Ok(())
    }

    /// Sets one source of a position to the quantity the manager typed, by
    /// logging the correction and appending a ledger row for that source
    /// (which supersedes its old one), in one transaction.
    ///
    /// `correction.source` names the exchange/wallet ("" for the unnamed
    /// one). Without it, the position must have exactly one source: there
    /// is no way to know which source the new number belongs to. Only an
    /// existing source can be corrected; a new exchange comes from Record
    /// trade or Move balance.
    pub async fn correct_quantity(
        &self,
        portfolio: PortfolioId,
        correction: QuantityCorrection,
        recorded_by: Option<i64>,
    ) -> Result<CorrectionOutcome, TargetsError> {
        check_asset_class(&correction.asset_class)?;
        check_quantity(correction.current_quantity)?;

        let key = correction.key();
        // A removed position can be corrected too (a quantity above 0
        // brings it back).
        let position = self
            .portfolio
            .fetch_positions_including_removed(portfolio)
            .await?
            .into_iter()
            .find(|p| p.key() == key)
            .ok_or_else(|| {
                TargetsError::NotFound(format!("no position for {}", correction.symbol))
            })?;
        let sources = self.portfolio.fetch_position_sources(portfolio).await?;
        let of_position = position_sources(&sources, &key);
        let source = pick_source(&of_position, &correction)?;

        let before = source.current_quantity;
        let after = correction.current_quantity;
        let entry = LedgerEntry {
            // The source's own key and notes, exactly as stored (NULL vs
            // ''), so the new row replaces that source instead of being
            // added as a second one.
            symbol: source.symbol.clone(),
            group_name: source.group_name.clone(),
            barca: source.barca.clone(),
            asset_class: source.asset_class.clone(),
            current_quantity: after,
            last_price: position.last_price,
            notes: source.notes.clone(),
        };
        let record = CorrectionRecord {
            symbol: entry.symbol.clone(),
            group_name: entry.group_name.clone(),
            barca: entry.barca.clone(),
            asset_class: entry.asset_class.clone(),
            source: entry.notes.clone(),
            quantity_before: before,
            quantity_after: after,
            recorded_by,
        };
        let change = SourceChange { entry, before };
        self.portfolio
            .record_correction(portfolio, &record, &change)
            .await
            .map_err(|e| {
                if e.downcast_ref::<StaleSource>().is_some() {
                    TargetsError::Conflict(
                        "This balance changed while saving (another tab or an import?). \
                         Check it and try again."
                            .into(),
                    )
                } else {
                    TargetsError::Repo(e)
                }
            })?;

        let others: f64 = of_position
            .iter()
            .filter(|s| !std::ptr::eq(**s, source))
            .map(|s| s.current_quantity)
            .sum();
        let outcome = CorrectionOutcome {
            quantity_before: before,
            position_quantity: others + after,
        };
        tracing::info!(
            symbol = %record.symbol,
            source = record.source.as_deref().unwrap_or(""),
            before,
            after,
            position_quantity = outcome.position_quantity,
            "Corrected source quantity"
        );
        Ok(outcome)
    }

    pub async fn list_barca_targets(
        &self,
        portfolio: PortfolioId,
        market: &str,
    ) -> Result<Vec<BarcaTarget>, TargetsError> {
        Ok(self
            .barca_targets
            .fetch_barca_targets(portfolio, market)
            .await?)
    }

    /// Replaces every BARCA target of `market` (they must sum to 100%).
    pub async fn save_barca_targets(
        &self,
        portfolio: PortfolioId,
        market: &str,
        targets: &[NewBarcaTarget],
        updated_by: Option<i64>,
    ) -> Result<(), TargetsError> {
        check_not_blank("market", market)?;
        let mut seen = HashSet::new();
        for target in targets {
            check_not_blank("barca", &target.barca)?;
            check_percent(target.target_percent)?;
            if !seen.insert(target.barca.as_str()) {
                return Err(TargetsError::Invalid(format!(
                    "duplicate BARCA: {}",
                    target.barca
                )));
            }
        }
        check_sums_to_100(targets.iter().map(|t| t.target_percent))?;

        self.barca_targets
            .replace_barca_targets(portfolio, market, targets, updated_by)
            .await?;
        Ok(())
    }
}

/// The keys of `remove`, once each is checked: it exists, holds nothing,
/// and isn't also kept in the saved rows (`kept`).
fn removable_keys(
    remove: &[PositionRef],
    kept: &HashSet<PositionKey>,
    positions: &HashMap<PositionKey, WalletPosition>,
) -> Result<Vec<PositionKey>, TargetsError> {
    let mut keys = Vec::new();
    for position_ref in remove {
        let key = position_ref.key();
        let Some(position) = positions.get(&key) else {
            return Err(TargetsError::NotFound(format!(
                "no position for {}",
                position_ref.symbol
            )));
        };
        if kept.contains(&key) {
            return Err(TargetsError::Invalid(format!(
                "{} is both kept and removed",
                position_ref.symbol
            )));
        }
        if position.current_quantity > 0.0 {
            return Err(TargetsError::Invalid(format!(
                "{} still holds {}; set its quantity to 0 with Corrigir before removing it",
                position_ref.symbol, position.current_quantity
            )));
        }
        if !keys.contains(&key) {
            keys.push(key);
        }
    }
    Ok(keys)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::infra::sqlite::repo::test_support::{barca, entry};
    use crate::infra::sqlite::{SqliteRepo, test_repo};

    /// These tests are about one wallet; isolation between portfolios is
    /// tested in `infra::sqlite::repo` and `tests::integration`.
    const PORTFOLIO: PortfolioId = PortfolioId::FIRST;

    async fn setup() -> (Arc<SqliteRepo>, TargetsService) {
        let repo = test_repo().await;
        (repo.clone(), TargetsService::new(repo.clone(), repo))
    }

    fn row(symbol: &str, target: f64) -> TargetRow {
        TargetRow {
            symbol: symbol.to_string(),
            group_name: Some("Core".to_string()),
            barca: Some("Base".to_string()),
            asset_class: "crypto".to_string(),
            target_percent: target,
            current_quantity: Some(1.0),
            notes: None,
        }
    }

    fn correction(symbol: &str, quantity: f64) -> QuantityCorrection {
        QuantityCorrection {
            symbol: symbol.to_string(),
            group_name: Some("Core".to_string()),
            barca: Some("Base".to_string()),
            asset_class: "crypto".to_string(),
            current_quantity: quantity,
            source: None,
        }
    }

    fn source_correction(symbol: &str, source: &str, quantity: f64) -> QuantityCorrection {
        QuantityCorrection {
            source: Some(source.to_string()),
            ..correction(symbol, quantity)
        }
    }

    /// The latest quantity of each source of `symbol`, by name.
    async fn source_quantities(repo: &SqliteRepo, symbol: &str) -> Vec<(String, f64)> {
        repo.fetch_position_sources(PORTFOLIO)
            .await
            .unwrap()
            .into_iter()
            .filter(|s| s.symbol == symbol)
            .map(|s| (s.notes.unwrap_or_default(), s.current_quantity))
            .collect()
    }

    async fn assert_rejected_and_nothing_written(
        repo: &SqliteRepo,
        service: &TargetsService,
        rows: Vec<TargetRow>,
    ) -> String {
        let err = service
            .save_portfolio_targets(PORTFOLIO, rows, vec![], None)
            .await
            .unwrap_err();
        assert!(matches!(err, TargetsError::Invalid(_)), "{err:?}");
        assert!(repo.fetch_positions(PORTFOLIO).await.unwrap().is_empty());
        err.to_string()
    }

    // --- save_portfolio_targets ------------------------------------------

    #[tokio::test]
    async fn rejects_a_sum_other_than_100() {
        let (repo, service) = setup().await;
        let msg = assert_rejected_and_nothing_written(
            &repo,
            &service,
            vec![row("BTC", 50.0), row("ETH", 30.0)],
        )
        .await;
        assert!(msg.contains("80.00%"));
        assert_rejected_and_nothing_written(
            &repo,
            &service,
            vec![row("BTC", 60.0), row("ETH", 60.0)],
        )
        .await;
    }

    #[tokio::test]
    async fn rejects_invalid_rows() {
        let (repo, service) = setup().await;

        let mut bad_class = row("HGRU11", 100.0);
        bad_class.asset_class = "not-a-class".to_string();
        let mut negative_quantity = row("BTC", 100.0);
        negative_quantity.current_quantity = Some(-1.0);
        let blank_symbol = row("  ", 100.0);

        for bad in [bad_class, negative_quantity, blank_symbol] {
            assert_rejected_and_nothing_written(&repo, &service, vec![bad]).await;
        }
        // Negative targets can't be used to game the 100% sum.
        assert_rejected_and_nothing_written(
            &repo,
            &service,
            vec![row("BTC", -50.0), row("ETH", 150.0)],
        )
        .await;
    }

    #[tokio::test]
    async fn rejects_duplicate_rows_as_a_client_error_not_a_db_error() {
        let (repo, service) = setup().await;
        let msg = assert_rejected_and_nothing_written(
            &repo,
            &service,
            vec![row("BTC", 50.0), row("BTC", 50.0)],
        )
        .await;
        assert!(msg.contains("duplicate"));
    }

    #[tokio::test]
    async fn accepts_a_sum_within_rounding_tolerance() {
        let (_, service) = setup().await;
        service
            .save_portfolio_targets(
                PORTFOLIO,
                vec![row("BTC", 33.34), row("ETH", 33.33), row("SOL", 33.33)],
                vec![],
                None,
            )
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn a_new_symbol_gets_a_seed_ledger_row_with_its_starting_quantity() {
        let (repo, service) = setup().await;
        service
            .save_portfolio_targets(PORTFOLIO, vec![row("HGRU11", 100.0)], vec![], None)
            .await
            .unwrap();

        let positions = repo.fetch_positions(PORTFOLIO).await.unwrap();
        assert_eq!(positions[0].current_quantity, 1.0);
        assert_eq!(positions[0].target_percent, 100.0);
    }

    #[tokio::test]
    async fn editing_a_multi_source_position_never_touches_the_ledger() {
        // Regression: re-submitting the displayed (summed) quantity used to
        // be written back as one more source, doubling the holding.
        let (repo, service) = setup().await;
        repo.append_ledger_entries(
            PORTFOLIO,
            &[
                entry("BTC", 1.0, Some("Binance")),
                entry("BTC", 2.0, Some("Ledger")),
            ],
        )
        .await
        .unwrap();

        let mut edited = row("BTC", 100.0);
        edited.current_quantity = Some(3.0);
        edited.notes = Some("Binance | Ledger".to_string());
        service
            .save_portfolio_targets(PORTFOLIO, vec![edited], vec![], None)
            .await
            .unwrap();

        let position = &repo.fetch_positions(PORTFOLIO).await.unwrap()[0];
        assert_eq!(position.current_quantity, 3.0);
        assert_eq!(position.target_percent, 100.0);
        assert_eq!(repo.count_ledger_rows("BTC").await, 2);
    }

    #[tokio::test]
    async fn a_later_save_can_lower_a_target() {
        let (repo, service) = setup().await;
        service
            .save_portfolio_targets(
                PORTFOLIO,
                vec![row("BTC", 60.0), row("ETH", 40.0)],
                vec![],
                None,
            )
            .await
            .unwrap();
        service
            .save_portfolio_targets(
                PORTFOLIO,
                vec![row("BTC", 30.0), row("ETH", 70.0)],
                vec![],
                None,
            )
            .await
            .unwrap();
        assert_eq!(repo.target_of("BTC").await, Some(30.0));
    }

    // --- removing positions ------------------------------------------------

    fn position_ref(symbol: &str) -> PositionRef {
        PositionRef {
            symbol: symbol.to_string(),
            group_name: Some("Core".to_string()),
            barca: Some("Base".to_string()),
            asset_class: "crypto".to_string(),
        }
    }

    /// BTC holds 1, ETH holds `eth`.
    async fn btc_and_eth(eth: f64) -> (Arc<SqliteRepo>, TargetsService) {
        let (repo, service) = setup().await;
        repo.append_ledger_entries(
            PORTFOLIO,
            &[entry("BTC", 1.0, None), entry("ETH", eth, None)],
        )
        .await
        .unwrap();
        (repo, service)
    }

    #[tokio::test]
    async fn an_empty_position_can_be_removed_and_restored() {
        let (repo, service) = btc_and_eth(0.0).await;
        service
            .save_portfolio_targets(
                PORTFOLIO,
                vec![row("BTC", 100.0)],
                vec![position_ref("ETH")],
                None,
            )
            .await
            .unwrap();
        assert_eq!(
            service
                .list_positions(PORTFOLIO, false)
                .await
                .unwrap()
                .len(),
            1
        );
        let all = service.list_positions(PORTFOLIO, true).await.unwrap();
        assert!(all.iter().any(|p| p.symbol == "ETH" && p.removed));

        let ledger_rows = repo.fetch_position_sources(PORTFOLIO).await.unwrap().len();
        service
            .save_portfolio_targets(
                PORTFOLIO,
                vec![row("BTC", 90.0), row("ETH", 10.0)],
                vec![],
                None,
            )
            .await
            .unwrap();
        let positions = service.list_positions(PORTFOLIO, false).await.unwrap();
        assert_eq!(positions.len(), 2);
        assert_eq!(positions[1].target_percent, 10.0);
        assert_eq!(
            repo.fetch_position_sources(PORTFOLIO).await.unwrap().len(),
            ledger_rows,
            "restoring never appends a seed ledger row"
        );
    }

    #[tokio::test]
    async fn a_position_that_holds_something_cannot_be_removed() {
        let (repo, service) = btc_and_eth(2.0).await;
        let err = service
            .save_portfolio_targets(
                PORTFOLIO,
                vec![row("BTC", 100.0)],
                vec![position_ref("ETH")],
                None,
            )
            .await
            .unwrap_err();

        assert!(matches!(err, TargetsError::Invalid(_)), "{err:?}");
        assert!(err.to_string().contains("Corrigir"), "{err}");
        assert_eq!(repo.fetch_positions(PORTFOLIO).await.unwrap().len(), 2);
    }

    #[tokio::test]
    async fn removing_an_unknown_position_is_not_found() {
        let (_, service) = btc_and_eth(0.0).await;
        let err = service
            .save_portfolio_targets(
                PORTFOLIO,
                vec![row("BTC", 100.0)],
                vec![position_ref("SOL")],
                None,
            )
            .await
            .unwrap_err();
        assert!(matches!(err, TargetsError::NotFound(_)), "{err:?}");
    }

    #[tokio::test]
    async fn a_position_cannot_be_both_kept_and_removed() {
        let (_, service) = btc_and_eth(0.0).await;
        let err = service
            .save_portfolio_targets(
                PORTFOLIO,
                vec![row("BTC", 100.0), row("ETH", 0.0)],
                vec![position_ref("ETH")],
                None,
            )
            .await
            .unwrap_err();
        assert!(matches!(err, TargetsError::Invalid(_)), "{err:?}");
    }

    // --- correct_quantity --------------------------------------------------

    #[tokio::test]
    async fn correcting_a_single_source_replaces_its_quantity() {
        let (repo, service) = setup().await;
        repo.append_ledger_entries(PORTFOLIO, &[entry("HGRU11", 10.0, Some("XP"))])
            .await
            .unwrap();

        service
            .correct_quantity(PORTFOLIO, correction("HGRU11", 67.0), None)
            .await
            .unwrap();

        let position = &repo.fetch_positions(PORTFOLIO).await.unwrap()[0];
        assert_eq!(position.current_quantity, 67.0, "replaced, not added");
        assert_eq!(position.source_count, 1);
    }

    #[tokio::test]
    async fn correcting_a_source_without_notes_works_too() {
        let (repo, service) = setup().await;
        repo.append_ledger_entries(PORTFOLIO, &[entry("BTC", 1.0, None)])
            .await
            .unwrap();

        service
            .correct_quantity(PORTFOLIO, correction("BTC", 2.0), None)
            .await
            .unwrap();

        assert_eq!(
            repo.fetch_positions(PORTFOLIO).await.unwrap()[0].current_quantity,
            2.0
        );
    }

    #[tokio::test]
    async fn correcting_a_multi_source_position_is_refused() {
        // Includes the NULL-notes case the old " | " check missed.
        let (repo, service) = setup().await;
        repo.append_ledger_entries(
            PORTFOLIO,
            &[entry("BTC", 1.0, None), entry("BTC", 2.0, Some("Binance"))],
        )
        .await
        .unwrap();

        let err = service
            .correct_quantity(PORTFOLIO, correction("BTC", 5.0), None)
            .await
            .unwrap_err();

        assert!(matches!(err, TargetsError::Invalid(_)));
        assert_eq!(
            repo.fetch_positions(PORTFOLIO).await.unwrap()[0].current_quantity,
            3.0
        );
    }

    #[tokio::test]
    async fn correcting_one_source_leaves_the_others_untouched_and_is_logged() {
        let (repo, service) = setup().await;
        repo.append_ledger_entries(
            PORTFOLIO,
            &[
                entry("USDT", 800.0, Some("Binance")),
                entry("USDT", 400.0, Some("GateIO")),
                entry("USDT", 50.0, None),
            ],
        )
        .await
        .unwrap();

        let outcome = service
            .correct_quantity(PORTFOLIO, source_correction("USDT", "Binance", 750.0), None)
            .await
            .unwrap();

        assert_eq!(
            outcome,
            CorrectionOutcome {
                quantity_before: 800.0,
                position_quantity: 1200.0
            }
        );
        assert_eq!(
            source_quantities(&repo, "USDT").await,
            vec![
                ("".to_string(), 50.0),
                ("Binance".to_string(), 750.0),
                ("GateIO".to_string(), 400.0)
            ]
        );
        let position = &repo.fetch_positions(PORTFOLIO).await.unwrap()[0];
        assert_eq!(position.current_quantity, 1200.0);
        assert_eq!(position.source_count, 3, "no source added");

        let activity = repo.fetch_recorded_activity(PORTFOLIO).await.unwrap();
        assert_eq!(activity.corrections, 1);
        assert!(activity.latest_at.is_some());
        let (source, before, after): (Option<String>, f64, f64) =
            sqlx::query_as("SELECT source, quantity_before, quantity_after FROM corrections")
                .fetch_one(repo.pool())
                .await
                .unwrap();
        assert_eq!(
            (source.as_deref(), before, after),
            (Some("Binance"), 800.0, 750.0)
        );
    }

    #[tokio::test]
    async fn a_source_is_found_ignoring_case_and_the_unnamed_one_by_an_empty_name() {
        let (repo, service) = setup().await;
        repo.append_ledger_entries(
            PORTFOLIO,
            &[
                entry("USDT", 800.0, Some("Binance")),
                entry("USDT", 50.0, None),
            ],
        )
        .await
        .unwrap();

        service
            .correct_quantity(PORTFOLIO, source_correction("USDT", "binance", 700.0), None)
            .await
            .unwrap();
        service
            .correct_quantity(PORTFOLIO, source_correction("USDT", "", 0.0), None)
            .await
            .unwrap();

        assert_eq!(
            source_quantities(&repo, "USDT").await,
            vec![("".to_string(), 0.0), ("Binance".to_string(), 700.0)],
            "the stored spelling is kept: no second Binance"
        );
    }

    #[tokio::test]
    async fn correcting_a_source_the_position_does_not_have_is_not_found() {
        let (repo, service) = setup().await;
        repo.append_ledger_entries(
            PORTFOLIO,
            &[
                entry("USDT", 800.0, Some("Binance")),
                entry("USDT", 1.0, Some("GateIO")),
            ],
        )
        .await
        .unwrap();

        for name in ["Kraken", ""] {
            let err = service
                .correct_quantity(PORTFOLIO, source_correction("USDT", name, 10.0), None)
                .await
                .unwrap_err();
            assert!(matches!(err, TargetsError::NotFound(_)), "{name}: {err:?}");
            assert!(err.to_string().contains("Record trade"), "{err}");
        }
        assert_eq!(source_quantities(&repo, "USDT").await.len(), 2);
        assert_eq!(
            repo.fetch_recorded_activity(PORTFOLIO)
                .await
                .unwrap()
                .corrections,
            0,
            "nothing logged"
        );
    }

    #[tokio::test]
    async fn correcting_a_source_of_a_removed_position_brings_it_back() {
        let (repo, service) = setup().await;
        repo.append_ledger_entries(
            PORTFOLIO,
            &[
                entry("USDT", 0.0, Some("Binance")),
                entry("USDT", 0.0, Some("GateIO")),
            ],
        )
        .await
        .unwrap();
        let usdt = PositionRef {
            symbol: "USDT".into(),
            group_name: Some("Core".into()),
            barca: Some("Base".into()),
            asset_class: "crypto".into(),
        };
        service
            .save_portfolio_targets(PORTFOLIO, vec![row("BTC", 100.0)], vec![usdt], None)
            .await
            .unwrap();
        let usdt_listed =
            |positions: Vec<WalletPosition>| positions.into_iter().find(|p| p.symbol == "USDT");
        assert!(usdt_listed(repo.fetch_positions(PORTFOLIO).await.unwrap()).is_none());

        service
            .correct_quantity(PORTFOLIO, source_correction("USDT", "GateIO", 5.0), None)
            .await
            .unwrap();

        let usdt = usdt_listed(repo.fetch_positions(PORTFOLIO).await.unwrap()).unwrap();
        assert_eq!(usdt.current_quantity, 5.0);
    }

    #[tokio::test]
    async fn correcting_an_unknown_position_is_not_found() {
        let (_, service) = setup().await;
        let err = service
            .correct_quantity(PORTFOLIO, correction("GHOST", 1.0), None)
            .await
            .unwrap_err();
        assert!(matches!(err, TargetsError::NotFound(_)));
    }

    #[tokio::test]
    async fn correcting_with_a_bad_value_is_refused() {
        let (repo, service) = setup().await;
        repo.append_ledger_entries(PORTFOLIO, &[entry("BTC", 1.0, None)])
            .await
            .unwrap();

        let mut bad_class = correction("BTC", 1.0);
        bad_class.asset_class = "nope".to_string();
        for bad in [correction("BTC", -1.0), bad_class] {
            let err = service
                .correct_quantity(PORTFOLIO, bad, None)
                .await
                .unwrap_err();
            assert!(matches!(err, TargetsError::Invalid(_)));
        }
    }

    // --- save_barca_targets --------------------------------------------------

    #[tokio::test]
    async fn barca_targets_are_validated_before_anything_is_written() {
        let (repo, service) = setup().await;
        let bad_requests: Vec<(&str, Vec<NewBarcaTarget>)> = vec![
            ("BullMarket", vec![barca("Base", 70.0)]),
            ("BullMarket", vec![barca("Base", 50.0), barca("Base", 50.0)]),
            ("BullMarket", vec![barca(" ", 100.0)]),
            ("", vec![barca("Base", 100.0)]),
        ];
        for (market, targets) in bad_requests {
            let err = service
                .save_barca_targets(PORTFOLIO, market, &targets, None)
                .await
                .unwrap_err();
            assert!(matches!(err, TargetsError::Invalid(_)));
        }
        assert!(
            repo.fetch_barca_targets(PORTFOLIO, "BullMarket")
                .await
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn barca_targets_replace_the_full_set() {
        let (repo, service) = setup().await;
        service
            .save_barca_targets(PORTFOLIO, "BullMarket", &[barca("Base", 100.0)], None)
            .await
            .unwrap();
        service
            .save_barca_targets(
                PORTFOLIO,
                "BullMarket",
                &[barca("Base", 60.0), barca("IBOVE", 40.0)],
                None,
            )
            .await
            .unwrap();
        assert_eq!(
            repo.fetch_barca_targets(PORTFOLIO, "BullMarket")
                .await
                .unwrap()
                .len(),
            2
        );
    }
}
