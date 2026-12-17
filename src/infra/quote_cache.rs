//! A caching decorator for an `EquityProvider` with a tight request quota
//! (brapi's free plan: 1,000 requests a month, one ticker per request).
//!
//! Each symbol is asked for at most once per `ttl`, and only while its
//! market is open: outside trading hours the price can't change, so the
//! last one is reused. A symbol never asked for yet is always fetched, so
//! a fresh import gets its price at once. A symbol the provider couldn't
//! price is not retried before `ttl` either, so a bad ticker can't burn
//! the quota on every round.

use crate::domain::market_data::{EquityProvider, MarketDataResult};
use crate::domain::models::MarketQuote;
use async_trait::async_trait;
use chrono::{DateTime, Datelike, FixedOffset, NaiveTime, Utc, Weekday};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// Brasília time. Brazil has had no daylight saving since 2019.
const BRT_OFFSET_SECS: i32 = -3 * 3600;

/// Whether B3 may publish a new price at `now`: weekdays, 10:00 to 18:30
/// Brasília time. That covers the session and closing call (until about
/// 17:00, 18:00 in some periods) plus the free plan's 30-minute data lag.
/// Holidays count as open: a few wasted requests a year.
pub fn b3_may_publish(now: DateTime<Utc>) -> bool {
    let brt = FixedOffset::east_opt(BRT_OFFSET_SECS).expect("valid offset");
    let local = now.with_timezone(&brt);
    let weekday = !matches!(local.weekday(), Weekday::Sat | Weekday::Sun);
    let opens = NaiveTime::from_hms_opt(10, 0, 0).expect("valid time");
    let stops = NaiveTime::from_hms_opt(18, 30, 0).expect("valid time");
    let time = local.time();
    weekday && time >= opens && time < stops
}

type Clock = Arc<dyn Fn() -> DateTime<Utc> + Send + Sync>;

/// What is known about one symbol.
struct Entry {
    /// The last price the provider gave, if it ever gave one.
    quote: Option<MarketQuote>,
    /// When the provider was last asked for it, priced or not.
    checked_at: DateTime<Utc>,
}

pub struct CachedEquityProvider {
    inner: Arc<dyn EquityProvider>,
    name: &'static str,
    ttl: chrono::Duration,
    market_open: fn(DateTime<Utc>) -> bool,
    clock: Clock,
    entries: Mutex<HashMap<String, Entry>>,
}

impl CachedEquityProvider {
    pub fn new(
        inner: Arc<dyn EquityProvider>,
        name: &'static str,
        ttl: std::time::Duration,
        market_open: fn(DateTime<Utc>) -> bool,
    ) -> Self {
        Self::with_clock(inner, name, ttl, market_open, Arc::new(Utc::now))
    }

    fn with_clock(
        inner: Arc<dyn EquityProvider>,
        name: &'static str,
        ttl: std::time::Duration,
        market_open: fn(DateTime<Utc>) -> bool,
        clock: Clock,
    ) -> Self {
        Self {
            inner,
            name,
            ttl: chrono::Duration::from_std(ttl).unwrap_or(chrono::Duration::MAX),
            market_open,
            clock,
            entries: Mutex::new(HashMap::new()),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, Entry>> {
        // The map stays consistent even if a holder panicked.
        self.entries.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The symbols to ask the provider for now.
    fn due(&self, symbols: &[String], now: DateTime<Utc>, open: bool) -> Vec<String> {
        let entries = self.lock();
        symbols
            .iter()
            .filter(|symbol| match entries.get(*symbol) {
                None => true,
                Some(entry) => open && now - entry.checked_at >= self.ttl,
            })
            .cloned()
            .collect()
    }
}

#[async_trait]
impl EquityProvider for CachedEquityProvider {
    async fn fetch_quotes(&self, symbols: &[String]) -> MarketDataResult<Vec<MarketQuote>> {
        let now = (self.clock)();
        let open = (self.market_open)(now);
        let due = self.due(symbols, now, open);

        if !due.is_empty() {
            let fresh = match self.inner.fetch_quotes(&due).await {
                Ok(quotes) => quotes,
                Err(e) => {
                    // Not retried before the ttl either: keep the old prices.
                    tracing::warn!(provider = self.name, error = %e, ?due, "Quote fetch failed — using cached prices");
                    Vec::new()
                }
            };
            let priced = fresh.len();
            let mut entries = self.lock();
            for symbol in &due {
                entries
                    .entry(symbol.clone())
                    .and_modify(|entry| entry.checked_at = now)
                    .or_insert(Entry {
                        quote: None,
                        checked_at: now,
                    });
            }
            for mut quote in fresh {
                // Without the market's own time, the fetch time is the best age.
                quote.quoted_at = quote.quoted_at.or(Some(now));
                if let Some(entry) = entries.get_mut(&quote.symbol) {
                    entry.quote = Some(quote);
                }
            }
            tracing::info!(
                provider = self.name,
                requested = symbols.len(),
                fetched = due.len(),
                priced,
                market_open = open,
                "Refreshed due quotes; the rest come from the cache"
            );
        } else {
            tracing::debug!(
                provider = self.name,
                requested = symbols.len(),
                market_open = open,
                "All quotes served from the cache"
            );
        }

        let entries = self.lock();
        Ok(symbols
            .iter()
            .filter_map(|symbol| entries.get(symbol)?.quote.clone())
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::market_data::FakeProvider;
    use std::time::Duration;

    const HOUR: Duration = Duration::from_secs(3600);

    fn at(rfc3339: &str) -> DateTime<Utc> {
        rfc3339.parse().unwrap()
    }

    fn symbols(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    /// A cache over `inner` whose clock the test moves.
    fn cache(
        inner: Arc<FakeProvider>,
        open: fn(DateTime<Utc>) -> bool,
        start: &str,
    ) -> (CachedEquityProvider, Arc<Mutex<DateTime<Utc>>>) {
        let now = Arc::new(Mutex::new(at(start)));
        let clock_now = now.clone();
        let clock: Clock = Arc::new(move || *clock_now.lock().unwrap());
        (
            CachedEquityProvider::with_clock(inner, "test", HOUR, open, clock),
            now,
        )
    }

    fn always_open(_: DateTime<Utc>) -> bool {
        true
    }

    fn never_open(_: DateTime<Utc>) -> bool {
        false
    }

    #[tokio::test]
    async fn asks_the_provider_at_most_once_per_ttl() {
        let inner = Arc::new(FakeProvider::with_prices(&[("AAAA11", 10.0)]));
        let (cache, now) = cache(inner.clone(), always_open, "2026-12-15T14:00:00Z");
        let wanted = symbols(&["AAAA11"]);

        assert_eq!(cache.fetch_quotes(&wanted).await.unwrap()[0].price, 10.0);
        *now.lock().unwrap() = at("2026-12-15T14:59:00Z");
        assert_eq!(cache.fetch_quotes(&wanted).await.unwrap()[0].price, 10.0);
        assert_eq!(inner.calls(), 1, "within the ttl the cache answers");

        *now.lock().unwrap() = at("2026-12-15T15:00:00Z");
        cache.fetch_quotes(&wanted).await.unwrap();
        assert_eq!(
            inner.calls(),
            2,
            "after the ttl the provider is asked again"
        );
    }

    #[tokio::test]
    async fn a_closed_market_reuses_old_prices_however_old() {
        let inner = Arc::new(FakeProvider::with_prices(&[("AAAA11", 10.0)]));
        let (cache, now) = cache(inner.clone(), never_open, "2026-12-12T14:00:00Z");
        let wanted = symbols(&["AAAA11"]);

        cache.fetch_quotes(&wanted).await.unwrap();
        *now.lock().unwrap() = at("2026-12-14T09:00:00Z");
        let quotes = cache.fetch_quotes(&wanted).await.unwrap();
        assert_eq!(quotes[0].price, 10.0);
        assert_eq!(inner.calls(), 1);
    }

    #[tokio::test]
    async fn a_new_symbol_is_fetched_at_once_even_with_the_market_closed() {
        let inner = Arc::new(FakeProvider::with_prices(&[
            ("AAAA11", 10.0),
            ("BBBB11", 20.0),
        ]));
        let (cache, _) = cache(inner.clone(), never_open, "2026-12-13T14:00:00Z");

        cache.fetch_quotes(&symbols(&["AAAA11"])).await.unwrap();
        let quotes = cache
            .fetch_quotes(&symbols(&["AAAA11", "BBBB11"]))
            .await
            .unwrap();

        assert_eq!(quotes.len(), 2);
        assert_eq!(inner.calls(), 2, "the second call asks only for BBBB11");
    }

    #[tokio::test]
    async fn an_unpriced_symbol_is_not_retried_before_the_ttl() {
        let inner = Arc::new(FakeProvider::empty());
        let (cache, _) = cache(inner.clone(), always_open, "2026-12-15T14:00:00Z");
        let wanted = symbols(&["BADX11"]);

        assert!(cache.fetch_quotes(&wanted).await.unwrap().is_empty());
        assert!(cache.fetch_quotes(&wanted).await.unwrap().is_empty());
        assert_eq!(inner.calls(), 1);
    }

    #[tokio::test]
    async fn a_failing_provider_is_not_an_error_and_is_not_hammered() {
        let inner = Arc::new(FakeProvider::failing());
        let (cache, _) = cache(inner.clone(), always_open, "2026-12-15T14:00:00Z");
        let wanted = symbols(&["AAAA11"]);

        assert!(cache.fetch_quotes(&wanted).await.unwrap().is_empty());
        cache.fetch_quotes(&wanted).await.unwrap();
        assert_eq!(inner.calls(), 1);
    }

    #[tokio::test]
    async fn a_quote_without_a_market_time_is_stamped_with_the_fetch_time() {
        let inner = Arc::new(FakeProvider::with_prices(&[("AAAA11", 10.0)]));
        let (cache, _) = cache(inner, always_open, "2026-12-15T14:00:00Z");

        let quotes = cache.fetch_quotes(&symbols(&["AAAA11"])).await.unwrap();
        assert_eq!(quotes[0].quoted_at, Some(at("2026-12-15T14:00:00Z")));
    }

    #[test]
    fn b3_may_publish_on_weekdays_from_10_to_18_30_brasilia_time() {
        // 2026-12-15 is a Tuesday; Brasília is UTC-3.
        assert!(!b3_may_publish(at("2026-12-15T12:59:00Z")), "09:59 BRT");
        assert!(b3_may_publish(at("2026-12-15T13:00:00Z")), "10:00 BRT");
        assert!(b3_may_publish(at("2026-12-15T21:29:00Z")), "18:29 BRT");
        assert!(!b3_may_publish(at("2026-12-15T21:30:00Z")), "18:30 BRT");
        // Tuesday 01:00 UTC is still Monday night in Brasília.
        assert!(!b3_may_publish(at("2026-12-15T01:00:00Z")));
    }

    #[test]
    fn b3_is_closed_at_weekends() {
        assert!(!b3_may_publish(at("2026-12-12T15:00:00Z")), "Saturday noon");
        assert!(!b3_may_publish(at("2026-12-13T15:00:00Z")), "Sunday noon");
    }
}
