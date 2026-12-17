# Crypto Management Dashboard

A full-stack Rust + React dashboard for managing and visualizing your crypto wallet allocations.

**New here? Start with [BARCA.md](BARCA.md)**: the investment model this app implements (BARCA buckets, the ±20% rebalancing bands, Fear & Greed–driven DCA). This README covers the technical side.

> [!CAUTION]
> ## ⚠️ Disclaimer — not investment advice
>
> **This project is a software engineering study.** It deals with crypto and
> financial-market data, but it is **not** meant to recommend any investment,
> asset, strategy, trade or timing, and nothing in the app or its
> documentation is financial advice.
>
> - **Use at your own risk.** Anyone who uses this software, or the BARCA
>   model described here, to make real investment decisions does so entirely
>   at their own risk.
> - **The app sees only part of the picture.** Real decisions depend on
>   external and macroeconomic information (interest rates, liquidity,
>   regulation, news, market sentiment, personal circumstances...) that the
>   app does not collect or analyse.
> - **Data can be wrong or late.** Prices come from third-party APIs and may be
>   delayed, missing or incorrect, and the software may contain bugs.
> - **100% the user's responsibility.** Every investment decision, and its
>   outcome, is solely the responsibility of the person who makes it. The
>   authors accept no liability for any loss.
> - **The BARCA model is not an original creation of this project.** It was
>   compiled from several sources and approaches by other people. All rights
>   to the model and its ideas belong to their respective authors; this
>   project only implements and documents them as part of the study.

---

## Features

- **Live Price Updates:** Fetches current prices and wallet values from CoinMarketCap.
- **Rebalance (start page):** where each BARCA bucket stands against its ±20% band, a "market sentiment today" question (asked on every visit and account switch), and this round's buy/sell steps following BARCA.md's rules, with the reason for any bucket that waits. Tick steps off as you place the orders elsewhere.
- **Holdings:** one table of every holding against its target, viewed by position, asset, group or BARCA, with the ±20% band status and each row's next DCA step ("Buy $…" / "Sell $…"). Filter by name, group or BARCA, or show only rows outside their band.
- **Find anything:** the header search (Ctrl/⌘K) jumps to an asset, BARCA, group or page.
- **Side menu:** Rebalance, Holdings, History, Targets, Settings; the URL keeps the page and view, so reload and Back work.
- **Responsive UI:** Built with Material UI and Recharts, with dark mode enabled.

---

## Architecture

The backend follows **ports-and-adapters** (a.k.a. hexagonal / clean architecture): business logic never talks to SQLite, CoinMarketCap, or the filesystem directly — it only talks to small traits, and concrete implementations of those traits are plugged in at startup. The goal is that any of those external systems (swap SQLite for Postgres, CoinMarketCap for another price feed) can be replaced without touching a single line of business logic.

Source: [`docs/architecture.mmd`](docs/architecture.mmd)

![Backend architecture: composition root, usecases, domain ports, and infra adapters](docs/architecture.png)

**Dependency direction always points inward**: `main`/`api` depend on `usecases`; `usecases` depends only on `domain`; `infra` implements `domain`'s traits. Nothing in `domain/` or `usecases/` imports `sqlx` or `reqwest` — that's what makes the pure logic trivially unit-testable and the adapters swappable.

| Layer | Path | Responsibility |
|---|---|---|
| Domain | `src/domain/models.rs` | Plain structs shared across layers (`LedgerEntry` = a row written to the ledger, `WalletPosition` = a row of the current-positions view, `AllocationReport`, `User`, `Role`). No business logic, no I/O. |
| Domain (ports) | `src/domain/repository.rs`, `src/domain/market_data.rs` | Small traits the use cases depend on: `PortfolioRepo`, `BarcaTargetRepo`, `SnapshotRepo`, `UserRepo`, `RefreshTokenRepo`, `CryptoProvider`, `EquityProvider`. |
| Use cases | `src/usecases/compute_allocations.rs` | Pure function: positions + prices + BARCA targets in, typed `AllocationReport` out. No I/O — the easiest thing in the codebase to unit test. |
| Use cases | `src/usecases/*_service.rs`, `wallet_import.rs`, `validation.rs` | One service per feature: `AllocationsService` (live allocations at shared, cached prices), `HistoryService`, `TargetsService`, `WalletImportService` (CSV), `AuthService`, `UserService`. All input validation happens here, before anything is written. |
| Infra (adapters) | `src/infra/sqlite/` | `SqliteRepo` implements every repo trait; `connect()` opens the pool (WAL, busy timeout) and runs migrations. Multi-table writes are single transactions. |
| Infra (adapters) | `src/infra/coinmarketcap.rs`, `brapi.rs`, `finnhub.rs`, `http.rs`, `quote_cache.rs` | Price providers. Each owns its API key and wire format; `http.rs` adds timeouts and checks the HTTP status before parsing. `quote_cache.rs` wraps brapi so each B3 quote is fetched at most once per `BRAPI_REFRESH_MINUTES`, and only while B3 is open. |
| HTTP layer | `src/api/` | `build_router()` (used by `main` **and** the integration tests), `AppState` (services built once), thin handlers, and `ApiError`, which maps service errors to status codes and logs internal details instead of returning them. |
| Composition root | `src/main.rs`, `src/config.rs` | Reads `AppConfig` from the environment once (fails fast), wires the concrete adapters, seeds first-run data, serves with graceful shutdown. |
| Scripts | `src/bin/*.rs` | CLI tools built on the same library (`import_wallet_allocations` reuses `WalletImportService`). |

### Sequence diagram: `GET /api/allocations`

This is the core workflow: fetch live prices, read the wallet and its targets, compute the allocation breakdown, persist it, and answer the request — with every hop logging structured `tracing` events so a failure anywhere is traceable from the logs alone.

Source: [`docs/sequence-allocations.mmd`](docs/sequence-allocations.mmd)

![Sequence diagram for GET /api/allocations, from the Axum handler through AllocationsService, the CryptoProvider and AllocationStore ports, compute_allocations, and snapshot persistence](docs/sequence-allocations.png)

Every route above requires a valid `access_token` cookie — see the login handshake below for how that cookie gets there.

### Sequence diagram: the login handshake

Source: [`docs/sequence-login.mmd`](docs/sequence-login.mmd)

![Sequence diagram for the login handshake: POST /api/auth/login verifying a password with argon2, issuing a JWT access token and an opaque refresh token, then the CurrentUser extractor verifying that access token on every subsequent request](docs/sequence-login.png)

### Testing strategy

- **Unit tests** for `compute_allocations` (`src/usecases/compute_allocations.rs`) cover the happy path plus edge cases: unknown symbols, zero total value (division-by-zero guard), and duplicate wallet rows for the same asset aggregating correctly.
- **Unit tests** for `auth_service.rs` / `user_service.rs` cover password hashing (never stores or compares plaintext, two hashes of the same password differ), JWT round-tripping (wrong secret / garbage input rejected), refresh-token generation, and role validation on user create/update.
- **Repository tests** (`src/infra/sqlite/repo.rs`) run against a real in-memory SQLite database and the actual migrations, not a mock — verifying the SQL and the schema together, including the user/refresh-token tables (duplicate usernames rejected, partial updates only touch the fields passed, deleting a user clears their refresh tokens).
- **End-to-end integration tests** (`src/tests/integration.rs`) drive the real Axum router in-process, with fake `CryptoProvider`/`AllocationStore` implementations standing in for the network and the CSV file. One test performs a real login (POST credentials → real argon2 verify → real JWT issued → cookie extracted from the response) and then uses that cookie for every subsequent request, proving the whole handshake works end to end; another asserts the protected routes return 401 with no cookie at all.

Run everything with `cargo test`; `cargo clippy --all-targets` is kept warning-free.

### Known, intentional trade-offs

- The DB (`portfolio_targets`/`barca_targets` for config, the append-only `wallet_allocations` ledger for quantity history) is authoritative; `wallet_allocations.csv` is only a one-time seed for brand-new assets, never re-applied on top of existing data. This trades "one-file, no-tooling portfolio editing" for "safe concurrent edits with an audit trail and no silent overwrite risk" — the right call once the admin UI exists, even for a single-user dashboard.
- Allocations are computed synchronously per request rather than cached/pre-aggregated — simple and fine at this data volume; would need revisiting only if history tables or request volume grew by orders of magnitude.

## Data Model

`wallet_allocations` is the only hand-fed table (via the CSV importer); everything else is either a derived view or an append-only snapshot written by `/api/allocations`. SQLite has no `FOREIGN KEY` constraints anywhere in this schema — every relationship below is logical (joined by `symbol` or `timestamp` in a view or in application code), not enforced by the database, which is why they're drawn as dotted lines.

Source: [`docs/data-model.mmd`](docs/data-model.mmd)

![Data model: wallet_allocations ledger, its latest-per-symbol view, live Crypto price feed, the four history_* snapshot tables sharing a timestamp, their *_variance_history views, and the allocations audit table](docs/data-model.png)

- **`wallet_allocations`** — append-only ledger fed by `import_wallet_allocations` from `wallet_allocations.csv`; every edit is a new row, never an update.
- **`wallet_allocations_current`** (view) — aggregates the latest row per `(symbol, group_name, barca)`, summing `current_quantity` across ledger entries (e.g. the same coin held on two exchanges).
- **`CRYPTO`** — live market data from CoinMarketCap; never persisted directly, only joined by `symbol` against `wallet_allocations_current` at request time inside `compute_allocations`.
- **`history_assets` / `history_groups` / `history_barca` / `history_totals`** — one snapshot batch per `timestamp`, written together by `SnapshotRepo::record_snapshot` every time the shared prices refresh (one batch per portfolio that holds anything).
- **`asset_variance_history` / `group_variance_history` / `barca_variance_history`** (views) — add `deviation_percent` (and, for assets, `value_deviation`) on top of the raw snapshots; these are what `/api/history` actually serves.
- **`trades`** — one row per trade recorded in the app (**Rebalance → Record trade**): side, quantity, fill price, exchange (`source` = the ledger's `notes`), the cash moved and who recorded it. The quantity change itself is a normal `wallet_allocations` row written in the same transaction.
- **`transfers`** — one row per balance move (**Rebalance → Move balance**): the asset, where it left (group, BARCA, exchange), where it arrived, the quantity sent and received (the difference is a fee) and who recorded it. The two quantity changes are `wallet_allocations` rows written in the same transaction.
- **`allocations`** — audit trail of the full computed JSON payload per run, independent of the per-row snapshots.
- **`users`** — one row per account (`username`, an argon2id `password_hash`, and a `role` of `admin`/`manager`/`user`). No public sign-up endpoint exists anywhere — every row is created by an Admin via the Admin tab, except the one bootstrap Admin seeded from env vars on first boot.
- **`refresh_tokens`** — one row per login. Stores only a SHA-256 hash of the opaque token the client actually holds, so a database leak alone can't be used to forge a session; `revoked_at` is set on logout.

---

## Authentication & Authorization

Three fixed roles, checked with a plain rank comparison (`Admin > Manager > User`) — no policy engine, no external identity provider, nothing beyond what a single-digit-user app actually needs:

| Role | Can do |
|---|---|
| **User** | View allocations, per-group/BARCA tables, and the history dashboard. |
| **Manager** | Everything User can, plus edit portfolio/BARCA targets, correct a source's quantity, and upload a wallet CSV (`POST /api/import_wallets/upload`). |
| **Admin** | Everything Manager can, plus create/edit/delete user accounts (`/api/admin/users*`). |

- **Session**: a short-lived (15 min) JWT access token plus a longer-lived (14 day) opaque refresh token, both `HttpOnly`/`SameSite=Lax` cookies — never `localStorage`, which is readable by any injected script. The frontend's `api/client.js` transparently calls `/api/auth/refresh` once on a 401 and retries, so an expired access token never interrupts an active session.
- **Passwords**: `argon2id` via the `argon2` crate. Never compared or stored in plaintext.
- **No public registration**: every account is created by an Admin. The very first Admin is seeded from `ADMIN_USERNAME`/`ADMIN_PASSWORD`/`ADMIN_EMAIL` env vars on first boot, if the `users` table is empty and all three are set (see `UserService::ensure_admin_exists`).
- **CORS**: credentialed (cookie-carrying) requests can't use a wildcard origin — `FRONTEND_ORIGIN` must name the frontend's exact origin.
- **Deliberately not used**: no API gateway (Kong et al.) — that solves problems (routing across many services, centralizing auth for many teams) this single-binary, handful-of-users app doesn't have, and would add a second stateful service to operate and patch for no benefit here. If you outgrow this, a lightweight reverse proxy (Caddy, for automatic HTTPS) or a perimeter layer (Cloudflare Tunnel + Access, useful specifically for secure remote/mobile access without opening an inbound port) are the right next steps — not a gateway.

Required env vars (see `.env.example`): `JWT_SECRET` (generate with `openssl rand -hex 32`), `ADMIN_USERNAME`, `ADMIN_PASSWORD`, `ADMIN_EMAIL`, `FRONTEND_ORIGIN`, `COOKIE_SECURE` (set to `true` once served over HTTPS). Optional: `COOKIE_PREFIX` (default `cm`) names the auth cookies (`cm_access_token`, `cm_refresh_token`) — give each app on the same host its own prefix, since browsers share cookies across ports and identical names make the apps log each other out.

---

## Prerequisites

- [Rust](https://www.rust-lang.org/tools/install)
- [Node.js & npm](https://nodejs.org/)
- A [CoinMarketCap](https://coinmarketcap.com/api/) API key — **required**, crypto pricing is always on.
- A [brapi.dev](https://brapi.dev) API key — optional, only needed once you track a `br-equities` asset (e.g. HGRU11, XPML11).
- A [Finnhub](https://finnhub.io) API key — optional, only needed once you track a `us-indices` asset.

---

## Backend (Rust) Setup

1. **Clone the repository and enter the project directory:**

   ```sh
   git clone <your-repo-url>
   cd crypto_management
   ```

2. **Set up your environment variables:**

   Copy `.env.example` to `.env` and fill it in:

   ```sh
   cp .env.example .env
   ```

   - `API_KEY`: Your CoinMarketCap API key (required).
   - `BRAPI_API_KEY`, `FINNHUB_API_KEY`: optional — leave the placeholder values if you're not tracking `br-equities`/`us-indices` assets yet; nothing breaks, those providers just aren't called.
   - `CURRENT_MARKET`: which BARCA target profile is active (`BullMarket` or `BearMarket` — see [BARCA targets](#editable-portfolio-and-barca-targets) below). Every `barca_targets` row belongs to exactly one profile; there's no fallback between them.
   - `DATABASE_URL`: defaults to `sqlite://./data/crypto.db` if unset — no need to set this for local dev.
   - `JWT_SECRET`, `ADMIN_USERNAME`, `ADMIN_PASSWORD`, `ADMIN_EMAIL`, `FRONTEND_ORIGIN`, `COOKIE_SECURE`, `COOKIE_PREFIX`: see [Authentication & Authorization](#authentication--authorization) — all required (the three `ADMIN_*` vars must be set together, or no bootstrap admin is created and you'll have no way to log in).

3. **Prepare your wallet allocations file (optional — only needed to seed your very first assets):**

   Edit or create `wallet_allocations.csv` in the project root. This is a **one-time seed**, not a live source of truth — see [Editable portfolio & BARCA targets](#editable-portfolio-and-barca-targets) below. Example:

   ```
   symbol,group,barca,target_percent,current_quantity,asset_class
   USDT,Caixa,Caixa,30,1200,crypto
   BTC,Holding,Hodl,10,0.75,crypto
   ETH,Holding,Hodl,10,2.5,crypto
   HGRU11,FII,Renda Variavel,5,10,br-equities
   ```

   `asset_class` is optional and defaults to `crypto` if the column is omitted; it's one of `crypto` / `br-equities` / `us-indices` / `brl-manual` and controls which price provider is used for that symbol. Use `brl-manual` for anything without a market ticker (a fixed-income fund, a Tesouro bond, cash in reais): its quantity is its value in R$, priced at R$1 and converted with the PTAX rate, with no API call.
   A holding the price round can't price (e.g. a fund name under `br-equities`, which brapi doesn't know) is left out of every total, and Holdings and Rebalance show a warning listing it.

4. **Build and run the backend server:**

   ```sh
   cargo run --bin crypto_management
   ```

   (`cargo run` alone also works, since `crypto_management` is the default binary — but this repo also has extractor/importer binaries in `src/bin/`, so use `--bin crypto_management` if you want to be explicit about starting the server.)

   The backend will start at [http://127.0.0.1:3001](http://127.0.0.1:3001). On startup it:
   - connects to SQLite at `DATABASE_URL` (a fresh file is created automatically if it doesn't exist — no manual `sqlite3`/`mkdir` step needed),
   - runs every pending migration in `migrations/` automatically (`sqlx::migrate!`), and
   - seeds `wallet_allocations` from your CSV **only if the table is completely empty**, and bootstraps the Admin account from `ADMIN_USERNAME`/`ADMIN_PASSWORD`/`ADMIN_EMAIL` **only if the `users` table is completely empty** — both are safe to re-run on every boot, they're no-ops once you have real data.

   You should see `Database ready, migrations applied` and `Listening addr=127.0.0.1:3001` in the logs (change the address with `BIND_ADDR`, the log level with `RUST_LOG`). Startup stops with a clear error if a required setting is missing or a migration fails. New files under `migrations/` trigger a rebuild automatically (`build.rs`).

   To manually re-import the CSV later (quantities come from the CSV, targets of existing positions stay as in the DB, see [below](#manually-re-importing-the-csv)):
   - CLI: `cargo run --bin import_wallet_allocations -- wallet_allocations.csv`
   - UI: click **Import Wallet CSV** in the header (Manager+ only).

5. **Test the API:**

   Every route requires a login first — the bootstrap Admin from your `.env`:

   ```sh
   curl -c cookies.txt -X POST http://127.0.0.1:3001/api/auth/login \
     -H "Content-Type: application/json" \
     -d '{"username":"'"$ADMIN_USERNAME"'","password":"'"$ADMIN_PASSWORD"'"}'

   curl -b cookies.txt http://127.0.0.1:3001/api/allocations
   ```

   Visiting [http://127.0.0.1:3001/api/allocations](http://127.0.0.1:3001/api/allocations) directly in a browser tab will return `401` — there's no session cookie without going through the frontend's login page or the `curl` handshake above.

---

## Frontend (React) Setup

1. **Navigate to the frontend directory:**

   ```sh
   cd frontend
   ```

2. **Install dependencies:**

   ```sh
   npm install
   ```

3. **Start the React development server:**

   ```sh
   npm run dev
   ```

   The frontend will be available at [http://localhost:5173](http://localhost:5173) (or the port shown in your terminal).

4. **Log in.** Open the frontend URL — you'll land on the login page. Sign in with the `ADMIN_USERNAME`/`ADMIN_PASSWORD` from your `.env` (that account was bootstrapped when the backend first started, see step 4 above). There's no self-registration anywhere in the app; every other account is created from the Admin tab once you're logged in.

---

## Usage

With both the backend and frontend running and you logged in:

- Prices load as soon as you open an account and stay current by themselves; the header shows their age ("Prices from 4 min ago", amber when older than two refresh intervals). The app asks the backend every 10 seconds, but that only reads the database: the backend calls the price APIs (CoinMarketCap for the crypto you hold, brapi/Finnhub for `br-equities`/`us-indices`, the Banco Central for USD/BRL) only when its shared prices are older than `PRICE_REFRESH_MINUTES` (default 5), or when an account holds a symbol they don't cover yet. Nothing runs while the app is closed. CoinMarketCap's free plan has 10,000 credits a month and a refresh costs 1 credit per 100 symbols, so the default stays within it even with the app open all day. B3 quotes are the exception: brapi's free plan has only 1,000 requests a month, one per symbol, so each B3 quote is reused for `BRAPI_REFRESH_MINUTES` (default 60) and brapi is not called at all outside weekdays 10:00–18:30 BRT (a new symbol is still fetched at once). On a 429, brapi isn't called again until the time its `Retry-After`/`RateLimit-Reset` headers give. The header then shows the B3 quotes' own time next to the price age ("· B3 quotes from 14:30"). If a refresh fails, the previous prices stay on screen (with their age) and the APIs are retried after a minute.
- **Rebalance** opens first: pick today's market sentiment and it lists this round's steps (see [BARCA.md](BARCA.md)).
- **Holdings** shows the computed breakdown ("View by" position, asset, group or BARCA), with each row's band status and DCA step.
- **History** plots the persisted history (every price refresh appends a snapshot for each account).
- **Targets** (Manager+ with edit access to the account) has the **Asset targets** and **BARCA targets** tabs, where you actually manage your portfolio day to day — see the next section. `wallet_allocations.csv` is only a one-time seed, not something you keep editing.
- **Settings** has **Accounts** (Manager+) and **Users** (Admin only: create, change role, reset password, delete).

### Editable portfolio and BARCA targets

Once you have data, the DB — not the CSV — is authoritative:

- **Targets → Asset targets**: one editable row per asset (symbol, group, BARCA, asset class, target %). Quantity/notes are read-only here (they come from CSV import / ledger history, to avoid a whole class of double-counting bugs from mixing "edit a target" with "edit a ledger") — add a brand-new asset via **+ Add Asset** to give it a starting quantity. The BARCA/Group columns suggest existing values (to avoid typos) but accept a new one too.
- **Correcting a wrong balance** (`PUT /api/portfolios/{id}/targets/quantity`): **Corrigir** sets one source (exchange/wallet) of a position to the quantity you type, right away (not with Save All). A position held in one place is corrected on its row. A position held in several (e.g. USDT in Holding/Caixa on Binance and GateIO) expands to one line per source, each with its own **Corrigir**; the request then names the `source` ("" for the unnamed one, matched like Record trade: "binance" is your "Binance"). Only an existing source can be corrected, never a new exchange (use Record trade or Move balance for that). It appends one ledger row for that source, and logs the correction in `corrections` (migration 0018), in one transaction with the same stale-quantity check as trades (409 if the balance changed meanwhile). The response gives the source's old quantity and the position's new total.
- **Targets → Exchange balances**: everything the account holds on one exchange or wallet (picked from a list sorted by value, kept in the URL as `?source=`), to compare line by line with that exchange's own report: quantity, live price and USD value per asset, and the exchange's total. An asset held in several positions there (USDT in Holding·Caixa and DeFi·Caixa) shows their sum, with one line per position, each with its own **Corrigir** (same endpoint as above). Zero balances are hidden behind a switch; an asset with no price is flagged and left out of the total. No new endpoint: it reads `GET /api/portfolios/{id}/sources` and the live prices.
- **Targets → BARCA targets**: one editable row per BARCA bucket (e.g. "Base", "Altcoins", or a new one like "IBOVE") for the market profile selected in the dropdown (`BullMarket`/`BearMarket`, matching `CURRENT_MARKET`). A bucket only applies to the market it's saved under — add it to both if it should always be active.
- Both tabs share the same pattern: edit the table, a single **Save All** button submits the whole set atomically, and target percentages across the set must sum to exactly 100% or the save is rejected client- and server-side.
- **Removing an asset** is a soft delete, for a position that holds nothing: set its quantity to 0 with **Corrigir**, click **Remove** (the row shows "Removed on Save", with Undo), then **Save All**. It disappears from every page, but the ledger keeps its history (the flag lives in `removed_positions`, migration 0017). **Show removed (N)** lists removed rows, and **Restore** brings one back on Save. Any later write that gives it a quantity (CSV import, trade, move, Corrigir) brings it back by itself, so a removal never hides money. An asset class can't be edited: to change one, add the asset again with the new class, then empty and remove the old row.
- Re-importing the CSV (manually, or the automatic empty-DB seed) never overwrites an existing target — the CSV target is only used for brand-new positions. Quantities, on the other hand, come from the CSV (see below).

### Recording a trade (no CSV round trip)

After buying or selling on an exchange, open **Rebalance** and click **Record trade** on the step (or **Record a trade** for any asset). Pick the exchange, enter the quantity and your fill price, and optionally what paid (or took the proceeds): cash in Caixa (e.g. USDT on the same exchange, the default) or any other holding, e.g. BTC when you bought SOL on a SOL/BTC pair. The price is typed as the exchange shows it, in the pay asset (0.00105 BTC per SOL, or USDT) or in USD; the BTC or USDT moved is quantity × price, editable for fees. The server gets the USD price (pair price × the pay asset's live price) and logs the price as typed (`price_currency`, `price_in_currency`) and which BTC position paid (`cash_group_name`, `cash_barca`, migration 0016). Paying with a holding in another BARCA shows the BARCA shares before and after. The app adds a ledger row for that exchange only (old quantity ± traded quantity), plus one for the pay side, and logs the trade in `trades`, all in one transaction. An asset can't pay for itself. A sell larger than that exchange holds is refused. Needs manage access to the account.

To move a quantity without trading, e.g. 15% of BTC from Base to RendaPassiva, or 0.5 BTC from Binance to Deribit, use **Move balance** on the same panel. Pick the asset and where it is now, the quantity (or 10/15/25/50%/All of that holding), and the destination BARCA, group and exchange. If a withdrawal fee was taken, lower the quantity received. The preview shows both quantities and the BARCA shares before and after. A destination position that didn't exist starts with a 0% asset target; set it in **Targets**. Staying in the same BARCA keeps the origin's group, so changing only the exchange moves only the exchange. A group, BARCA or exchange typed in other capitals or with stray spaces is the existing one, never a new position, and the origin spelled differently is refused as the same place. Moves share Record trade's stale-quantity check and retries.

Exchange, group and BARCA names are matched with surrounding spaces ignored, and a typed exchange name matches an existing one whatever its capitals ("binance" is your "Binance"). Each save checks, inside its transaction, that the sources still hold what it read; if another save got there first (a second tab), it reads again and retries, and after three tries it answers 409 so you can check and save again. No trade is ever counted on top of a stale quantity.

Those quantities now live only in the DB. **Export Wallet CSV** before editing the CSV again. Re-importing an older file doesn't just overwrite them, it can **double-count**: every source the file lists goes back to the file's quantity, while a source it doesn't list (a buy on a new exchange) is kept. For example, a buy on a new exchange paid with USDT keeps the new coins *and* gets the USDT back. A move counts too: re-importing an older file puts the moved quantity back in the origin while the destination keeps it. A **Corrigir** counts as well: an older file puts the wrong balance back. So when the chosen file was saved before the latest recorded trade, move or correction, **Import CSV** first warns and offers **Export current CSV** (`GET /api/portfolios/{id}/recorded_activity` gives the trade, move and correction counts and the latest time).

### Manually re-importing the CSV

```bash
cargo run --bin import_wallet_allocations -- wallet_allocations.csv
```

Uses the same `WalletImportService` as the upload button: every row is validated first (a bad row aborts the whole import, with line numbers), Then, per funding source (`symbol, group, barca, asset_class` + `notes`/`comments`): a new source or a changed quantity gets a new ledger row, an unchanged one is skipped (re-importing the same file writes nothing). A brand-new position also gets its CSV target; an existing one keeps its DB target and a differing CSV target is only reported. Sources in the DB that the CSV doesn't mention are reported, never zeroed, so a partial CSV is safe. Nothing is ever deleted, and the import prints/returns a summary of all of the above. Inspect current values with:

```bash
sqlite3 ./data/crypto.db "SELECT * FROM wallet_allocations_current;"
```

---

## Troubleshooting

- **CORS / cookie errors:**  
  `FRONTEND_ORIGIN` must exactly match the origin the frontend is actually served from (protocol + host + port). Credentialed requests can't use a wildcard origin, so a mismatch here shows up as the browser silently dropping the session cookie rather than a visible CORS error.

- **401 on every request after logging in:**  
  Check `JWT_SECRET` is set and unchanged since login (changing it invalidates every existing session), and that `COOKIE_SECURE` matches how you're actually serving the app (`false` over plain HTTP, `true` over HTTPS — browsers silently drop `Secure` cookies over HTTP).

- **API key errors:**  
  Make sure `.env` has a valid CoinMarketCap `API_KEY` (required) and `CURRENT_MARKET`. `BRAPI_API_KEY`/`FINNHUB_API_KEY` only matter once you track a `br-equities`/`us-indices` asset — until then they're never called, so a placeholder value there is harmless.

- **No admin account / can't log in on first boot:**  
  The first-run admin is only created an Admin if `ADMIN_USERNAME`, `ADMIN_PASSWORD`, and `ADMIN_EMAIL` are **all three** set — check the startup logs for a warning if one's missing.

- **A migration you just added doesn't seem to have run:**  
  `build.rs` makes Cargo rebuild when `migrations/` changes, and startup aborts if a migration fails. Confirm what ran with `sqlite3 ./data/crypto.db "SELECT version FROM _sqlx_migrations ORDER BY version DESC LIMIT 1;"`.

- **Dependency issues:**  
  Run `cargo update` in the backend and `npm install` in the frontend if you encounter build errors.

---

## Customization

- The frontend uses Material UI with a dark theme.  
  You can further customize the look in `frontend/src/theme.js`.
- Your portfolio lives in the DB (`portfolio_targets` + `wallet_allocations`), edited on the **Targets** page — see [Editable portfolio and BARCA targets](#editable-portfolio-and-barca-targets). `wallet_allocations.csv` is only a one-time seed for brand-new assets.

---

## History API & Dashboard Data

Every time the shared prices refresh, the backend persists one computed snapshot per portfolio directly into SQLite:

- `history_assets` receives one row per asset (with target %, current %, deviation %, and USD value deviation computed in the database).
- `history_groups` stores the per-group view that powers both the table and the dashboard.
- `history_barca` and `history_totals` keep BARCA-level and total wallet timelines.
- The derived views `asset_variance_history`, `group_variance_history`, and `barca_variance_history` are what `/api/history` serves to the frontend.

API:
- `GET /api/allocations` — computes the latest allocation, persists the snapshot, and returns the live tables/charts.
- `GET /api/history?level={totals|assets|barca|groups}` — streams the historical rows for the requested level. Assets and BARCA entries now include `deviation` and `value_deviation` fields for the variance dashboard.

Example:

```bash
curl -sS "http://127.0.0.1:3001/api/history?level=assets" | jq .
```

The frontend dashboard tab uses these APIs (with optional period bucketing) to plot totals, BARCA groups, asset symbols, or the new per-group series.

## CSV vs. DB responsibilities

Targets: the DB is authoritative once it has data — `wallet_allocations.csv` only sets the target of brand-new `(symbol, group, barca, asset_class)` combinations. Quantities: the CSV wins — a re-import appends a ledger row for every source whose quantity changed or that is new. Ongoing edits happen in the app itself: `target_percent` lives in the mutable `portfolio_targets`/`barca_targets` tables (edited via the Portfolio Targets/BARCA Targets tabs, see [above](#editable-portfolio-and-barca-targets)), and quantity/notes live in the append-only `wallet_allocations` ledger (updated by CSV import, by **Record trade** or **Move balance** on the Rebalance page, or, for a brand-new asset, the Portfolio Targets tab's "+ Add Asset"). After recording trades, export the wallet CSV before editing it, so a re-import doesn't bring back old quantities. See [Architecture](#architecture) for how the pieces fit together.



## License

MIT

---
