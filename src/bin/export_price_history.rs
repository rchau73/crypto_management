// Standalone CLI: export historical OHLCV price data for a symbol to CSV.
//
// Data source: Binance public REST API (no API key required, free, deep
// history). Works for any symbol Binance lists (BTC, ETH, SOL, ...).
//
// Usage:
//   cargo run --bin export_price_history -- --symbol BTC --timeframe 1d --months 24
//   cargo run --bin export_price_history -- --symbol ETH --timeframe 4h --months 6
//   cargo run --bin export_price_history -- --symbol SOL --timeframe 1w --months 36 --output sol.csv
//   cargo run --bin export_price_history -- --symbol BTC --timeframe 30s --days 1
//
// Sub-minute candles: Binance serves 1s klines but nothing between 1s and 1m.
// For `--timeframe Ns` (N a divisor of 60, e.g. 5s, 15s, 30s) the tool fetches
// 1s klines and groups them into N-second candles locally.
//
// Run with --help for the full option list.

use chrono::{DateTime, Duration as ChronoDuration, Months, TimeZone, Utc};
use csv::Writer;
use reqwest::blocking::Client;
use serde_json::Value;
use std::env;
use std::error::Error;
use std::fs;
use std::process;
use std::thread::sleep;
use std::time::Duration;

const BINANCE_KLINES_URL: &str = "https://api.binance.com/api/v3/klines";
const DEFAULT_SYMBOL: &str = "BTC";
const DEFAULT_QUOTE: &str = "USDT";
const DEFAULT_TIMEFRAME: &str = "1d";
const DEFAULT_MONTHS: u32 = 24;
const PAGE_LIMIT: u32 = 1000;
const KNOWN_QUOTES: [&str; 6] = ["USDT", "USDC", "BUSD", "USD", "BTC", "ETH"];
/// Attempts per page before giving up (the first try plus retries).
const MAX_ATTEMPTS: u32 = 8;
/// Longest single wait between retries, including a server's Retry-After.
const MAX_RETRY_WAIT_SECS: u64 = 120;
/// Print a progress line every this many pages.
const PROGRESS_EVERY_PAGES: u32 = 200;

/// The lookback window, expressed in exactly one unit. `--months`, `--weeks`
/// and `--days` are mutually exclusive; when none is given it defaults to
/// `Months(DEFAULT_MONTHS)`.
enum Lookback {
    Months(u32),
    Weeks(u32),
    Days(u32),
}

impl Lookback {
    /// Suffix used in the auto-generated output filename, e.g. `24mo`, `2w`, `7d`.
    fn label(&self) -> String {
        match self {
            Lookback::Months(n) => format!("{n}mo"),
            Lookback::Weeks(n) => format!("{n}w"),
            Lookback::Days(n) => format!("{n}d"),
        }
    }
}

struct Args {
    symbol: String,
    quote: String,
    timeframe: String,
    lookback: Lookback,
    output: Option<String>,
}

fn print_help() {
    println!(
        "export_price_history - download historical OHLCV candles as CSV\n\n\
Usage:\n  cargo run --bin export_price_history -- [OPTIONS]\n\n\
Options:\n  \
--symbol <SYM>    Base asset, e.g. BTC, ETH, SOL (default: {DEFAULT_SYMBOL})\n  \
--quote <SYM>     Quote asset, e.g. USDT, USD, BTC (default: {DEFAULT_QUOTE}).\n                    Ignored if --symbol already includes a quote (e.g. BTCUSDT).\n  \
--timeframe <TF>  Candle interval: 4h, 1d (day), 1w (week) - also accepts\n                    any raw Binance interval (1s,1m,3m,5m,15m,30m,1h,2h,4h,6h,8h,12h,1d,3d,1w).\n                    Ns where N divides 60 (e.g. 5s, 15s, 30s) is built locally\n                    by grouping 1s candles. (default: {DEFAULT_TIMEFRAME})\n  \
--months <N>      Lookback window in months, e.g. 24 = 2 years (default: {DEFAULT_MONTHS})\n  \
--weeks <N>       Lookback window in weeks, e.g. 4 = last 4 weeks.\n                    Mutually exclusive with --months and --days.\n  \
--days <N>        Lookback window in days, e.g. 7 = last 7 days.\n                    Mutually exclusive with --months and --weeks.\n  \
--output <PATH>   Output CSV path (default: exports/<PAIR>_<interval>_<window>.csv,\n                    e.g. exports/BTCUSDT_1d_24mo.csv or exports/BTCUSDT_1d_7d.csv)\n  \
-h, --help        Show this help\n\n\
Examples:\n  \
cargo run --bin export_price_history -- --symbol BTC --timeframe 1d --months 24\n  \
cargo run --bin export_price_history -- --symbol ETH --timeframe 4h --months 6\n  \
cargo run --bin export_price_history -- --symbol SOL --timeframe 1w --months 36\n  \
cargo run --bin export_price_history -- --symbol BTC --timeframe 1d --days 7\n  \
cargo run --bin export_price_history -- --symbol ETH --timeframe 1d --weeks 4\n  \
cargo run --bin export_price_history -- --symbol BTC --timeframe 30s --days 1\n"
    );
}

fn parse_args() -> Result<Args, String> {
    let mut symbol = DEFAULT_SYMBOL.to_string();
    let mut quote = DEFAULT_QUOTE.to_string();
    let mut timeframe = DEFAULT_TIMEFRAME.to_string();
    let mut months: Option<u32> = None;
    let mut weeks: Option<u32> = None;
    let mut days: Option<u32> = None;
    let mut output: Option<String> = None;

    let raw: Vec<String> = env::args().skip(1).collect();
    let mut i = 0;
    while i < raw.len() {
        let arg = raw[i].clone();
        if arg == "-h" || arg == "--help" {
            print_help();
            process::exit(0);
        }

        let (key, inline_val) = match arg.split_once('=') {
            Some((k, v)) => (k.to_string(), Some(v.to_string())),
            None => (arg.clone(), None),
        };

        let value = if let Some(v) = inline_val {
            v
        } else {
            i += 1;
            raw.get(i)
                .cloned()
                .ok_or_else(|| format!("Missing value for {}", key))?
        };

        match key.as_str() {
            "--symbol" => symbol = value,
            "--quote" => quote = value,
            "--timeframe" | "--interval" => timeframe = value,
            "--months" => {
                months = Some(
                    value
                        .parse::<u32>()
                        .map_err(|_| format!("Invalid --months value: {}", value))?,
                );
            }
            "--weeks" => {
                weeks = Some(
                    value
                        .parse::<u32>()
                        .map_err(|_| format!("Invalid --weeks value: {}", value))?,
                );
            }
            "--days" => {
                days = Some(
                    value
                        .parse::<u32>()
                        .map_err(|_| format!("Invalid --days value: {}", value))?,
                );
            }
            "--output" | "--out" => output = Some(value),
            other => return Err(format!("Unknown argument: {}", other)),
        }
        i += 1;
    }

    let lookback = match (months, weeks, days) {
        (Some(_), Some(_), _) | (Some(_), _, Some(_)) | (_, Some(_), Some(_)) => {
            return Err("Only one of --months, --weeks, --days may be given at a time".to_string());
        }
        (Some(n), None, None) => Lookback::Months(n),
        (None, Some(n), None) => Lookback::Weeks(n),
        (None, None, Some(n)) => Lookback::Days(n),
        (None, None, None) => Lookback::Months(DEFAULT_MONTHS),
    };

    let window_is_zero = match lookback {
        Lookback::Months(n) | Lookback::Weeks(n) | Lookback::Days(n) => n == 0,
    };
    if window_is_zero {
        return Err("--months/--weeks/--days must be greater than 0".to_string());
    }

    Ok(Args {
        symbol,
        quote,
        timeframe,
        lookback,
        output,
    })
}

/// What to ask Binance for, and whether to group the result locally.
#[derive(Debug, PartialEq)]
enum Interval {
    /// A native Binance kline interval, written out as returned.
    Native(String),
    /// N-second candles (N > 1, N divides 60) built from 1s klines.
    Seconds(u32),
}

impl Interval {
    /// The interval passed to Binance's klines endpoint.
    fn binance_interval(&self) -> String {
        match self {
            Interval::Native(s) => s.clone(),
            Interval::Seconds(_) => "1s".to_string(),
        }
    }

    /// The label used in messages and the default output filename.
    fn label(&self) -> String {
        match self {
            Interval::Native(s) => s.clone(),
            Interval::Seconds(n) => format!("{n}s"),
        }
    }
}

/// Parse a timeframe, accepting native Binance intervals plus `Ns` buckets.
fn parse_interval(input: &str) -> Result<Interval, String> {
    let lower = input.trim().to_lowercase();
    if let Some(n) = lower.strip_suffix('s').and_then(|d| d.parse::<u32>().ok()) {
        return match n {
            1 => Ok(Interval::Native("1s".to_string())),
            n if n > 1 && 60 % n == 0 => Ok(Interval::Seconds(n)),
            _ => Err(format!(
                "Unsupported timeframe '{}'. Second candles must divide 60 \
                 (1s, 2s, 3s, 4s, 5s, 6s, 10s, 12s, 15s, 20s, 30s).",
                input
            )),
        };
    }
    normalize_interval(input).map(Interval::Native)
}

/// Map user-friendly timeframe aliases (day/week/4hours/...) onto the raw
/// interval strings Binance's klines endpoint expects, while still allowing
/// any valid Binance interval to pass through untouched.
fn normalize_interval(input: &str) -> Result<String, String> {
    let lower = input.trim().to_lowercase();
    let mapped: &str = match lower.as_str() {
        "4h" | "4hr" | "4hrs" | "4hour" | "4hours" => "4h",
        "1h" | "h" | "hr" | "hour" | "hours" | "hourly" => "1h",
        "1d" | "d" | "day" | "days" | "daily" => "1d",
        "1w" | "w" | "week" | "weeks" | "weekly" => "1w",
        "1m" | "3m" | "5m" | "15m" | "30m" | "2h" | "6h" | "8h" | "12h" | "3d" => lower.as_str(),
        _ => {
            return Err(format!(
                "Unsupported timeframe '{}'. Use one of: 4h, 1d (day), 1w (week), \
                 or a raw Binance interval (1s,1m,3m,5m,15m,30m,1h,2h,4h,6h,8h,12h,1d,3d,1w), \
                 or Ns where N divides 60 (e.g. 30s).",
                input
            ));
        }
    };
    Ok(mapped.to_string())
}

/// Turn a bare base symbol (BTC) plus a default quote (USDT) into a Binance
/// trading pair (BTCUSDT). If the symbol already ends in a known quote asset
/// (e.g. the user passed "BTCUSDT" or "ETHBTC" directly), it's used as-is.
fn resolve_pair(symbol: &str, quote: &str) -> String {
    let sym_upper = symbol.trim().to_uppercase();
    let already_pair = KNOWN_QUOTES
        .iter()
        .any(|q| sym_upper.ends_with(q) && sym_upper.len() > q.len());
    if already_pair {
        sym_upper
    } else {
        format!("{}{}", sym_upper, quote.trim().to_uppercase())
    }
}

/// How long to wait before retrying a failed page, or `None` if the error is
/// not worth retrying. Server errors (5xx), rate limiting (429) and Binance's
/// temporary ban (418) are retried; other client errors (bad symbol, bad
/// interval) are not. Honours `Retry-After` when Binance sends one; otherwise
/// backs off 2, 4, 8, 16, 32, 64, 120 seconds.
fn retry_wait(status: u16, retry_after: Option<u64>, attempt: u32) -> Option<u64> {
    let retryable = status >= 500 || status == 429 || status == 418;
    if !retryable {
        return None;
    }
    Some(retry_after.unwrap_or_else(|| backoff(attempt)))
}

/// Exponential backoff for retry `attempt` (1-based): 2, 4, 8 ... capped at
/// `MAX_RETRY_WAIT_SECS`.
fn backoff(attempt: u32) -> u64 {
    2u64.saturating_pow(attempt).min(MAX_RETRY_WAIT_SECS)
}

/// Fetch one page of klines, retrying transient failures.
fn get_page(
    client: &Client,
    pair: &str,
    interval: &str,
    start_ms: i64,
    end_ms: i64,
) -> Result<Vec<Value>, Box<dyn Error>> {
    let mut attempt = 1;
    loop {
        let result = client
            .get(BINANCE_KLINES_URL)
            .query(&[
                ("symbol", pair.to_string()),
                ("interval", interval.to_string()),
                ("startTime", start_ms.to_string()),
                ("endTime", end_ms.to_string()),
                ("limit", PAGE_LIMIT.to_string()),
            ])
            .send();

        let (problem, wait) = match result {
            Ok(resp) if resp.status().is_success() => match resp.json::<Vec<Value>>() {
                Ok(page) => return Ok(page),
                // A cut-off body is a network hiccup, not bad data.
                Err(e) => (format!("unreadable response ({e})"), backoff(attempt)),
            },
            Ok(resp) => {
                let status = resp.status();
                let retry_after = resp
                    .headers()
                    .get(reqwest::header::RETRY_AFTER)
                    .and_then(|v| v.to_str().ok())
                    .and_then(|v| v.trim().parse::<u64>().ok());
                let body = resp.text().unwrap_or_default();
                let body: String = body.split_whitespace().collect::<Vec<_>>().join(" ");
                let body: String = body.chars().take(200).collect();
                let Some(wait) = retry_wait(status.as_u16(), retry_after, attempt) else {
                    return Err(format!(
                        "Binance rejected the request ({status}) for {pair} \
                         - check the symbol/quote pair and timeframe. Body: {body}"
                    )
                    .into());
                };
                if wait > MAX_RETRY_WAIT_SECS {
                    return Err(format!(
                        "Binance error {status} and it asked to wait {wait}s, longer than \
                         {MAX_RETRY_WAIT_SECS}s; try again later. Body: {body}"
                    )
                    .into());
                }
                (format!("Binance error {status}: {body}"), wait)
            }
            Err(e) => (format!("network error: {e}"), backoff(attempt)),
        };

        if attempt >= MAX_ATTEMPTS {
            return Err(format!("{problem} (gave up after {MAX_ATTEMPTS} attempts)").into());
        }
        eprintln!(
            "  {problem}; retrying in {wait}s (attempt {}/{MAX_ATTEMPTS})",
            attempt + 1
        );
        sleep(Duration::from_secs(wait));
        attempt += 1;
    }
}

/// Receives each page of raw klines as it arrives.
type PageHandler<'a> = dyn FnMut(&[Value]) -> Result<(), Box<dyn Error>> + 'a;

/// Page through klines from `start_ms` to `end_ms`, handing each page to
/// `on_page` as it arrives so nothing has to be held in memory. Prints a
/// progress line every `PROGRESS_EVERY_PAGES` pages.
fn fetch_klines(
    client: &Client,
    pair: &str,
    interval: &str,
    start_ms: i64,
    end_ms: i64,
    on_page: &mut PageHandler,
) -> Result<(), Box<dyn Error>> {
    let mut cursor = start_ms;
    let mut pages: u32 = 0;

    loop {
        let page = get_page(client, pair, interval, cursor, end_ms)?;
        if page.is_empty() {
            break;
        }
        pages += 1;

        let page_len = page.len();
        let last_open_time = page
            .last()
            .and_then(|k| k.get(0))
            .and_then(|v| v.as_i64())
            .unwrap_or(cursor);

        on_page(&page)?;

        if pages % PROGRESS_EVERY_PAGES == 0 {
            let done = (last_open_time - start_ms) as f64 / (end_ms - start_ms).max(1) as f64;
            let at = Utc
                .timestamp_millis_opt(last_open_time)
                .single()
                .map(|t| t.to_rfc3339())
                .unwrap_or_default();
            println!("  {pages} pages, up to {at} ({:.1}%)", done * 100.0);
        }

        if page_len < PAGE_LIMIT as usize || last_open_time >= end_ms {
            break;
        }
        cursor = last_open_time + 1;

        // Be a good citizen re: Binance's public rate limits between pages.
        sleep(Duration::from_millis(250));
    }

    Ok(())
}

/// One candle as written to the CSV. Prices and volume keep Binance's strings.
#[derive(Debug, Clone, PartialEq)]
struct Candle {
    open_ms: i64,
    open: String,
    high: String,
    low: String,
    close: String,
    volume: String,
}

impl Candle {
    fn from_kline(row: &Value) -> Result<Self, Box<dyn Error>> {
        let malformed = || format!("Malformed kline row: {row}");
        let text = |i: usize| -> Result<String, String> {
            row.get(i)
                .and_then(|v| v.as_str())
                .map(str::to_string)
                .ok_or_else(malformed)
        };
        Ok(Candle {
            open_ms: row.get(0).and_then(|v| v.as_i64()).ok_or_else(malformed)?,
            open: text(1)?,
            high: text(2)?,
            low: text(3)?,
            close: text(4)?,
            volume: text(5)?,
        })
    }
}

/// Parse a Binance decimal string ("123.45600000") into an integer scaled by
/// 10^8, so volumes can be summed exactly. Binance quotes at most 8 decimals.
fn parse_scaled(s: &str) -> Result<i128, String> {
    const SCALE: usize = 8;
    let (int_part, frac_part) = s.split_once('.').unwrap_or((s, ""));
    if frac_part.len() > SCALE {
        return Err(format!("Value '{s}' has more than {SCALE} decimals"));
    }
    let int: i128 = if int_part.is_empty() {
        0
    } else {
        int_part
            .parse()
            .map_err(|_| format!("Invalid number '{s}'"))?
    };
    let frac_padded = format!("{frac_part:0<SCALE$}");
    let frac: i128 = frac_padded
        .parse()
        .map_err(|_| format!("Invalid number '{s}'"))?;
    Ok(int * 100_000_000 + frac)
}

fn format_scaled(v: i128) -> String {
    format!("{}.{:08}", v / 100_000_000, v % 100_000_000)
}

/// Groups 1s candles into `bucket_secs`-second candles as they stream in.
/// Each bucket starts on a multiple of `bucket_secs` (UTC): open = first open,
/// high = max high, low = min low, close = last close, volume = exact sum.
/// Price strings are kept verbatim. Input must be sorted by open time, as
/// Binance returns it; a gap in the input just means fewer 1s candles in a
/// bucket (or no bucket), never an invented candle.
struct SecondsGrouper {
    bucket_ms: i64,
    cur: Option<Bucket>,
}

struct Bucket {
    candle: Candle,
    high: f64,
    low: f64,
    volume: i128,
}

impl SecondsGrouper {
    fn new(bucket_secs: u32) -> Self {
        SecondsGrouper {
            bucket_ms: bucket_secs as i64 * 1000,
            cur: None,
        }
    }

    /// Add the next 1s candle. Returns the previous bucket once it is complete.
    fn push(&mut self, c: Candle) -> Result<Option<Candle>, Box<dyn Error>> {
        let price = |s: &str| -> Result<f64, String> {
            s.parse::<f64>().map_err(|_| format!("Invalid price '{s}'"))
        };
        let bucket = c.open_ms.div_euclid(self.bucket_ms) * self.bucket_ms;
        let (high, low, volume) = (price(&c.high)?, price(&c.low)?, parse_scaled(&c.volume)?);

        if let Some(b) = self.cur.as_mut().filter(|b| b.candle.open_ms == bucket) {
            if high > b.high {
                b.high = high;
                b.candle.high = c.high;
            }
            if low < b.low {
                b.low = low;
                b.candle.low = c.low;
            }
            b.candle.close = c.close;
            b.volume += volume;
            return Ok(None);
        }

        let done = self.finish();
        self.cur = Some(Bucket {
            candle: Candle {
                open_ms: bucket,
                ..c
            },
            high,
            low,
            volume,
        });
        Ok(done)
    }

    /// Take the bucket in progress, if any.
    fn finish(&mut self) -> Option<Candle> {
        self.cur.take().map(|b| Candle {
            volume: format_scaled(b.volume),
            ..b.candle
        })
    }
}

/// Writes candles to a CSV and keeps count of what was written.
struct CsvSink {
    wtr: Writer<fs::File>,
    written: usize,
    last_ms: Option<i64>,
}

impl CsvSink {
    fn create(path: &str) -> Result<Self, Box<dyn Error>> {
        if let Some(parent) = std::path::Path::new(path).parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)?;
            }
        }
        let mut wtr = Writer::from_path(path)?;
        wtr.write_record(["timestamp", "open", "high", "low", "close", "volume"])?;
        Ok(CsvSink {
            wtr,
            written: 0,
            last_ms: None,
        })
    }

    fn write(&mut self, c: &Candle) -> Result<(), Box<dyn Error>> {
        let ts: DateTime<Utc> = Utc
            .timestamp_millis_opt(c.open_ms)
            .single()
            .ok_or("Encountered an invalid candle timestamp")?;
        self.wtr.write_record([
            ts.to_rfc3339().as_str(),
            &c.open,
            &c.high,
            &c.low,
            &c.close,
            &c.volume,
        ])?;
        self.written += 1;
        self.last_ms = Some(c.open_ms);
        Ok(())
    }
}

fn run(args: Args) -> Result<(), Box<dyn Error>> {
    let interval = parse_interval(&args.timeframe)?;
    let pair = resolve_pair(&args.symbol, &args.quote);

    let mut end = Utc::now();
    let start = match args.lookback {
        Lookback::Months(n) => end
            .checked_sub_months(Months::new(n))
            .ok_or("Failed to compute start date from --months")?,
        Lookback::Weeks(n) => end
            .checked_sub_signed(ChronoDuration::weeks(n as i64))
            .ok_or("Failed to compute start date from --weeks")?,
        Lookback::Days(n) => end
            .checked_sub_signed(ChronoDuration::days(n as i64))
            .ok_or("Failed to compute start date from --days")?,
    };

    // For grouped second candles, align the window to whole buckets so the
    // first and last candles are complete (the one still forming is left out).
    let mut start = start;
    if let Interval::Seconds(n) = interval {
        let bucket_ms = n as i64 * 1000;
        let align = |t: DateTime<Utc>| -> Result<DateTime<Utc>, Box<dyn Error>> {
            let ms = t.timestamp_millis().div_euclid(bucket_ms) * bucket_ms;
            Ok(Utc
                .timestamp_millis_opt(ms)
                .single()
                .ok_or("Failed to align window to candle size")?)
        };
        start = align(start)?;
        end = align(end)? - ChronoDuration::milliseconds(1);
    }

    let output = args.output.clone().unwrap_or_else(|| {
        format!(
            "exports/{}_{}_{}.csv",
            pair,
            interval.label(),
            args.lookback.label()
        )
    });

    if let Interval::Seconds(n) = interval {
        let secs = (end - start).num_seconds().max(0) + 1;
        let pages = (secs + PAGE_LIMIT as i64 - 1) / PAGE_LIMIT as i64;
        println!(
            "{}s candles are built from 1s candles: ~{} seconds = ~{} API pages.",
            n, secs, pages
        );
    }

    println!(
        "Fetching {} candles for {} from {} to {}...",
        interval.label(),
        pair,
        start.to_rfc3339(),
        end.to_rfc3339()
    );

    let client = Client::builder()
        .user_agent("crypto_management/price-history-export")
        .timeout(Duration::from_secs(30))
        .build()?;

    // Write to a .partial file and rename it at the end, so a failed run never
    // leaves something that looks like a complete export.
    let partial = format!("{output}.partial");
    let mut sink = CsvSink::create(&partial)?;
    let mut grouper = match interval {
        Interval::Seconds(n) => Some(SecondsGrouper::new(n)),
        Interval::Native(_) => None,
    };

    let fetched = fetch_klines(
        &client,
        &pair,
        &interval.binance_interval(),
        start.timestamp_millis(),
        end.timestamp_millis(),
        &mut |page| {
            for row in page {
                let candle = Candle::from_kline(row)?;
                match grouper.as_mut() {
                    Some(g) => {
                        if let Some(done) = g.push(candle)? {
                            sink.write(&done)?;
                        }
                    }
                    None => sink.write(&candle)?,
                }
            }
            Ok(())
        },
    );

    if let Err(e) = fetched {
        sink.wtr.flush()?;
        if sink.written == 0 {
            fs::remove_file(&partial).ok();
            return Err(e);
        }
        let last = sink
            .last_ms
            .and_then(|ms| Utc.timestamp_millis_opt(ms).single())
            .map(|t| t.to_rfc3339())
            .unwrap_or_default();
        return Err(format!(
            "{e}\nStopped after {} candles (last one {last}). They are kept in {partial}.",
            sink.written
        )
        .into());
    }

    if let Some(done) = grouper.as_mut().and_then(SecondsGrouper::finish) {
        sink.write(&done)?;
    }
    sink.wtr.flush()?;
    let written = sink.written;
    drop(sink);

    if written == 0 {
        fs::remove_file(&partial).ok();
        println!(
            "No data returned for {} ({}). Double-check the symbol/quote pair exists on Binance.",
            pair,
            interval.label()
        );
        return Ok(());
    }

    fs::rename(&partial, &output)?;
    println!("Wrote {written} candles to {output}");
    Ok(())
}

fn main() {
    let args = match parse_args() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("Error: {}\n", e);
            print_help();
            process::exit(1);
        }
    };

    if let Err(e) = run(args) {
        eprintln!("Error: {}", e);
        process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn k(t: i64, o: &str, h: &str, l: &str, c: &str, v: &str) -> Value {
        json!([t, o, h, l, c, v, t + 999, "0", 1, "0", "0", "0"])
    }

    #[test]
    fn parse_interval_accepts_seconds_that_divide_60() {
        assert_eq!(parse_interval("1s"), Ok(Interval::Native("1s".into())));
        assert_eq!(parse_interval("30s"), Ok(Interval::Seconds(30)));
        assert_eq!(parse_interval("15S"), Ok(Interval::Seconds(15)));
        assert!(parse_interval("7s").is_err());
        assert!(parse_interval("0s").is_err());
        assert!(parse_interval("90s").is_err());
        assert_eq!(parse_interval("day"), Ok(Interval::Native("1d".into())));
    }

    #[test]
    fn scaled_decimals_round_trip_and_sum_exactly() {
        assert_eq!(
            parse_scaled("0.10000000").unwrap() + parse_scaled("0.2").unwrap(),
            parse_scaled("0.3").unwrap()
        );
        assert_eq!(
            format_scaled(parse_scaled("123456789012.12345678").unwrap()),
            "123456789012.12345678"
        );
        assert_eq!(format_scaled(parse_scaled("5").unwrap()), "5.00000000");
        assert!(parse_scaled("1.123456789").is_err());
    }

    fn group_seconds(rows: &[Value], secs: u32) -> Vec<Candle> {
        let mut g = SecondsGrouper::new(secs);
        let mut out = Vec::new();
        for row in rows {
            if let Some(done) = g.push(Candle::from_kline(row).unwrap()).unwrap() {
                out.push(done);
            }
        }
        out.extend(g.finish());
        out
    }

    fn c(t: i64, o: &str, h: &str, l: &str, cl: &str, v: &str) -> Candle {
        Candle {
            open_ms: t,
            open: o.into(),
            high: h.into(),
            low: l.into(),
            close: cl.into(),
            volume: v.into(),
        }
    }

    #[test]
    fn retry_wait_retries_server_and_rate_limit_errors_only() {
        assert_eq!(retry_wait(500, None, 1), Some(2));
        assert_eq!(retry_wait(503, None, 3), Some(8));
        assert_eq!(retry_wait(502, None, 10), Some(MAX_RETRY_WAIT_SECS));
        assert_eq!(retry_wait(429, Some(5), 1), Some(5));
        assert_eq!(retry_wait(418, Some(600), 1), Some(600));
        assert_eq!(retry_wait(400, None, 1), None);
        assert_eq!(backoff(6), 64);
        assert_eq!(backoff(7), MAX_RETRY_WAIT_SECS);
        assert_eq!(backoff(40), MAX_RETRY_WAIT_SECS);
        assert_eq!(retry_wait(404, None, 1), None);
    }

    #[test]
    fn group_seconds_builds_ohlcv_per_aligned_bucket() {
        // Two 30s buckets: [60_000, 90_000) and [90_000, 120_000).
        let rows = vec![
            k(60_000, "10", "12", "9", "11", "1.5"),
            k(61_000, "11", "15", "10", "14", "0.25"),
            k(89_000, "14", "14", "8", "9", "0.25"),
            k(90_000, "9", "9.5", "9", "9.2", "3"),
        ];
        let out = group_seconds(&rows, 30);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0], c(60_000, "10", "15", "8", "9", "2.00000000"));
        assert_eq!(out[1], c(90_000, "9", "9.5", "9", "9.2", "3.00000000"));
    }

    #[test]
    fn group_seconds_compares_prices_numerically_not_as_text() {
        let rows = vec![
            k(0, "9.5", "9.5", "9.5", "9.5", "1"),
            k(1_000, "10", "10", "10", "10", "1"),
        ];
        let out = group_seconds(&rows, 30);
        assert_eq!(out[0], c(0, "9.5", "10", "9.5", "10", "2.00000000"));
    }

    #[test]
    fn group_seconds_starts_buckets_on_boundaries_even_mid_bucket() {
        // The first 1s candle lands at 75s: its bucket still starts at 60s.
        let rows = vec![k(75_000, "1", "1", "1", "1", "1")];
        assert_eq!(group_seconds(&rows, 30)[0].open_ms, 60_000);
    }

    #[test]
    fn group_seconds_skips_gaps_without_inventing_candles() {
        let rows = vec![
            k(0, "1", "1", "1", "1", "1"),
            k(120_000, "2", "2", "2", "2", "1"),
        ];
        let out = group_seconds(&rows, 30);
        assert_eq!(out.len(), 2);
        assert_eq!(out[1].open_ms, 120_000);
    }
}
