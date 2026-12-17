//! Adapter for brapi.dev's `/api/quote/{ticker}` endpoint — Brazilian B3
//! stocks and FIIs (e.g. HGRU11, XPML11). The free plan allows one ticker
//! per request, so this asks for one symbol at a time.
//!
//! The monthly quota counts requests (1,000 on the free plan). When brapi
//! answers 429 (quota or concurrency limit), this stops calling it until
//! the time its headers give, instead of spending one failed request per
//! symbol on every round. Wrap it in `CachedEquityProvider` so it is only
//! called when a quote is due.

use crate::domain::market_data::{EquityProvider, MarketDataResult};
use crate::domain::models::MarketQuote;
use crate::infra::http::{build_client, read_json};
use async_trait::async_trait;
use chrono::{DateTime, Duration, Utc};
use reqwest::header::HeaderMap;
use reqwest::{Client, StatusCode};
use serde::Deserialize;
use std::sync::Mutex;

const QUOTE_URL: &str = "https://brapi.dev/api/quote";

/// How long to back off after a 429 whose headers say nothing usable.
const DEFAULT_BACKOFF: Duration = Duration::hours(1);
/// A billing cycle is at most a month; never trust a reset further away.
const MAX_BACKOFF: Duration = Duration::days(32);
/// Below this, `RateLimit-Reset` is "seconds from now"; above, a Unix time.
const UNIX_TIME_THRESHOLD: i64 = 1_000_000_000;

#[derive(Deserialize)]
struct BrapiResponse {
    #[serde(default)]
    results: Vec<BrapiQuote>,
}

#[derive(Deserialize)]
struct BrapiQuote {
    symbol: String,
    #[serde(rename = "regularMarketPrice")]
    regular_market_price: Option<f64>,
    /// When B3 priced it, e.g. "2026-12-15T20:07:00.000Z". The free plan's
    /// data lags by up to 30 minutes, so this is the price's real age.
    #[serde(rename = "regularMarketTime")]
    regular_market_time: Option<String>,
}

/// The first positive price in the response, if any. A missing or zero
/// price means brapi couldn't price the symbol — skip it rather than
/// valuing the holding at zero.
fn first_quote(response: BrapiResponse) -> Option<MarketQuote> {
    let quote = response.results.into_iter().next()?;
    match quote.regular_market_price {
        Some(price) if price > 0.0 => Some(MarketQuote {
            symbol: quote.symbol,
            price,
            quoted_at: quote
                .regular_market_time
                .as_deref()
                .and_then(|raw| DateTime::parse_from_rfc3339(raw).ok())
                .map(|at| at.with_timezone(&Utc)),
        }),
        _ => None,
    }
}

/// Until when to stop calling brapi after a 429. Takes the later of
/// `Retry-After` (seconds) and `RateLimit-Reset` (seconds, or a Unix
/// time), falls back to `DEFAULT_BACKOFF`, and caps at `MAX_BACKOFF`.
fn blocked_until(
    retry_after: Option<&str>,
    rate_limit_reset: Option<&str>,
    now: DateTime<Utc>,
) -> DateTime<Utc> {
    let seconds = |raw: Option<&str>| raw.and_then(|v| v.trim().parse::<i64>().ok());
    let from_retry_after = seconds(retry_after).map(|secs| now + Duration::seconds(secs));
    let from_reset = seconds(rate_limit_reset).map(|value| {
        if value > UNIX_TIME_THRESHOLD {
            DateTime::from_timestamp(value, 0).unwrap_or(now)
        } else {
            now + Duration::seconds(value)
        }
    });
    let until = from_retry_after
        .into_iter()
        .chain(from_reset)
        .max()
        .unwrap_or(now + DEFAULT_BACKOFF);
    until.clamp(now, now + MAX_BACKOFF)
}

fn header<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers.get(name).and_then(|v| v.to_str().ok())
}

/// One symbol's outcome.
enum Fetched {
    Quote(Option<MarketQuote>),
    /// 429: no more calls until then.
    RateLimited(DateTime<Utc>),
}

pub struct BrapiProvider {
    client: Client,
    api_key: String,
    /// Set after a 429; no request is sent before this time.
    blocked_until: Mutex<Option<DateTime<Utc>>>,
}

impl BrapiProvider {
    pub fn new(api_key: String) -> Self {
        Self {
            client: build_client(),
            api_key,
            blocked_until: Mutex::new(None),
        }
    }

    async fn fetch_one(&self, symbol: &str) -> MarketDataResult<Fetched> {
        let response = self
            .client
            .get(format!("{QUOTE_URL}/{symbol}"))
            .query(&[("token", self.api_key.as_str())])
            .send()
            .await?;
        if response.status() == StatusCode::TOO_MANY_REQUESTS {
            let headers = response.headers();
            let until = blocked_until(
                header(headers, "retry-after"),
                header(headers, "ratelimit-reset"),
                Utc::now(),
            );
            tracing::warn!(
                %symbol,
                remaining = header(headers, "ratelimit-remaining"),
                limit = header(headers, "ratelimit-limit"),
                concurrency_limit = header(headers, "x-brapi-concurrency-limit"),
                blocked_until = %until,
                "brapi rate limit hit (429) — not calling it again until then"
            );
            return Ok(Fetched::RateLimited(until));
        }
        let parsed: BrapiResponse = read_json(response, "brapi").await?;
        Ok(Fetched::Quote(first_quote(parsed)))
    }

    /// `Some(until)` while a 429 back-off is running.
    fn blocked(&self) -> Option<DateTime<Utc>> {
        let mut blocked = self.blocked_until.lock().unwrap_or_else(|e| e.into_inner());
        match *blocked {
            Some(until) if until > Utc::now() => Some(until),
            _ => {
                *blocked = None;
                None
            }
        }
    }

    fn block_until(&self, until: DateTime<Utc>) {
        *self.blocked_until.lock().unwrap_or_else(|e| e.into_inner()) = Some(until);
    }
}

#[async_trait]
impl EquityProvider for BrapiProvider {
    async fn fetch_quotes(&self, symbols: &[String]) -> MarketDataResult<Vec<MarketQuote>> {
        if let Some(until) = self.blocked() {
            tracing::debug!(blocked_until = %until, ?symbols, "brapi is backing off after a 429 — skipping");
            return Ok(Vec::new());
        }
        // Sequential on purpose: the free plan allows one request at a
        // time, and a portfolio holds only a handful of these.
        let mut quotes = Vec::with_capacity(symbols.len());
        for symbol in symbols {
            match self.fetch_one(symbol).await {
                Ok(Fetched::Quote(Some(quote))) => quotes.push(quote),
                Ok(Fetched::Quote(None)) => {
                    tracing::warn!(%symbol, "brapi returned no price — skipping symbol")
                }
                Ok(Fetched::RateLimited(until)) => {
                    // The rest would fail too, and each try costs a request.
                    self.block_until(until);
                    break;
                }
                Err(e) => {
                    tracing::warn!(error = %e, %symbol, "brapi request failed — skipping symbol")
                }
            }
        }
        Ok(quotes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(raw: &str) -> Option<MarketQuote> {
        first_quote(serde_json::from_str(raw).unwrap())
    }

    #[test]
    fn maps_a_brapi_quote() {
        let quote = parse(
            r#"{"results": [{"symbol": "HGRU11", "regularMarketPrice": 128.5, "marketCap": 1.0}]}"#,
        );
        assert_eq!(
            quote,
            Some(MarketQuote {
                symbol: "HGRU11".into(),
                price: 128.5,
                quoted_at: None,
            })
        );
    }

    #[test]
    fn a_missing_or_zero_price_is_skipped_not_valued_at_zero() {
        assert_eq!(parse(r#"{"results": [{"symbol": "XPML11"}]}"#), None);
        assert_eq!(
            parse(r#"{"results": [{"symbol": "XPML11", "regularMarketPrice": 0}]}"#),
            None
        );
    }

    #[test]
    fn an_empty_or_missing_results_array_means_no_quote() {
        assert_eq!(parse(r#"{"results": []}"#), None);
        assert_eq!(parse(r#"{"error": true}"#), None);
    }

    #[test]
    fn keeps_the_time_b3_priced_the_quote() {
        let quote = parse(
            r#"{"results": [{"symbol": "HGRU11", "regularMarketPrice": 128.5, "regularMarketTime": "2026-12-15T20:07:00.000Z"}]}"#,
        )
        .unwrap();
        assert_eq!(
            quote.quoted_at,
            Some("2026-12-15T20:07:00Z".parse::<DateTime<Utc>>().unwrap())
        );
    }

    #[test]
    fn an_unparseable_market_time_still_gives_the_price() {
        let quote = parse(
            r#"{"results": [{"symbol": "HGRU11", "regularMarketPrice": 128.5, "regularMarketTime": "yesterday"}]}"#,
        )
        .unwrap();
        assert_eq!(quote.price, 128.5);
        assert_eq!(quote.quoted_at, None);
    }

    fn now() -> DateTime<Utc> {
        "2026-12-15T15:00:00Z".parse().unwrap()
    }

    #[test]
    fn a_429_backs_off_for_the_later_of_retry_after_and_reset() {
        assert_eq!(
            blocked_until(Some("120"), None, now()),
            now() + Duration::seconds(120)
        );
        assert_eq!(
            blocked_until(Some("60"), Some("3600"), now()),
            now() + Duration::hours(1)
        );
    }

    #[test]
    fn a_large_rate_limit_reset_is_a_unix_time() {
        let reset = now() + Duration::days(5);
        assert_eq!(
            blocked_until(None, Some(&reset.timestamp().to_string()), now()),
            reset
        );
    }

    #[test]
    fn a_429_without_usable_headers_backs_off_an_hour() {
        assert_eq!(blocked_until(None, None, now()), now() + DEFAULT_BACKOFF);
        assert_eq!(
            blocked_until(Some("soon"), Some(""), now()),
            now() + DEFAULT_BACKOFF
        );
    }

    #[test]
    fn the_back_off_is_never_in_the_past_nor_beyond_a_billing_cycle() {
        assert_eq!(blocked_until(Some("-5"), None, now()), now());
        assert_eq!(
            blocked_until(None, Some("99999999"), now()),
            now() + MAX_BACKOFF
        );
    }
}
