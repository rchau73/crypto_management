//! Finding the sources (exchanges/wallets) of a position, shared by the
//! services that write to one source: Record trade, Move balance and the
//! per-source quantity correction on Portfolio Targets.

use crate::domain::models::{PositionKey, PositionSource};

/// A source's name, trimmed. Blank and missing both mean "the unnamed
/// source", as in the `wallet_allocations_current` view
/// (`COALESCE(notes, '')`).
pub fn source_name(notes: Option<&str>) -> &str {
    notes.map(str::trim).unwrap_or("")
}

/// The sources of the position `key`. An exact key match wins; otherwise
/// the group and BARCA are compared ignoring case, as the ledger may hold
/// "Caixa" where a request says "caixa".
pub fn position_sources<'a>(
    sources: &'a [PositionSource],
    key: &PositionKey,
) -> Vec<&'a PositionSource> {
    let exact: Vec<_> = sources.iter().filter(|s| &s.key() == key).collect();
    if !exact.is_empty() {
        return exact;
    }
    sources
        .iter()
        .filter(|s| {
            let k = s.key();
            k.symbol == key.symbol
                && k.asset_class == key.asset_class
                && k.group_name.eq_ignore_ascii_case(&key.group_name)
                && k.barca.eq_ignore_ascii_case(&key.barca)
        })
        .collect()
}

/// The source named `wanted` among one position's sources. "binance" is the
/// existing "Binance", not a second exchange; an exact match wins if both
/// spellings are stored.
pub fn find_source<'a>(
    of_position: &[&'a PositionSource],
    wanted: &str,
) -> Option<&'a PositionSource> {
    let wanted = wanted.trim();
    of_position
        .iter()
        .find(|s| source_name(s.notes.as_deref()) == wanted)
        .or_else(|| {
            of_position
                .iter()
                .find(|s| source_name(s.notes.as_deref()).eq_ignore_ascii_case(wanted))
        })
        .copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(barca: &str, notes: Option<&str>) -> PositionSource {
        PositionSource {
            symbol: "USDT".into(),
            group_name: Some("Holding".into()),
            barca: Some(barca.into()),
            asset_class: "crypto".into(),
            current_quantity: 1.0,
            notes: notes.map(str::to_string),
        }
    }

    fn key(barca: &str) -> PositionKey {
        source(barca, None).key()
    }

    #[test]
    fn position_sources_prefers_the_exact_key_and_falls_back_to_any_case() {
        let sources = [source("Caixa", Some("A")), source("caixa", Some("B"))];
        assert_eq!(position_sources(&sources, &key("caixa")).len(), 1);
        assert_eq!(position_sources(&sources[..1], &key("CAIXA")).len(), 1);
        assert!(position_sources(&sources, &key("Base")).is_empty());
    }

    #[test]
    fn find_source_matches_exact_then_ignoring_case_then_unnamed() {
        let sources = [
            source("Caixa", Some("Binance")),
            source("Caixa", Some("binance")),
            source("Caixa", None),
        ];
        let of_position: Vec<_> = sources.iter().collect();
        let notes = |wanted| find_source(&of_position, wanted).map(|s| s.notes.clone());

        assert_eq!(notes("binance"), Some(Some("binance".into())));
        assert_eq!(notes(" Binance "), Some(Some("Binance".into())));
        assert_eq!(notes("BINANCE"), Some(Some("Binance".into())));
        assert_eq!(notes(""), Some(None), "empty means the unnamed source");
        assert_eq!(notes("GateIO"), None);
    }
}
