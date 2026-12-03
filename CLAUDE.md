# crypto_management

A portfolio dashboard for a manager tracking several separate accounts (their own and relatives') against BARCA and per-asset targets. Rust (Axum + SQLite) backend, React frontend.

The global `developer` and `ux-designer` skills apply here. This file holds this repo's specifics, and it wins where the two differ.

## Architecture (ground truth)

Clean architecture (ports and adapters), with dependencies pointing inwards:

- `src/domain/`: plain data in `models.rs`. Examples: `LedgerEntry` (a ledger write), `WalletPosition` (a row of the `wallet_allocations_current` view), `AllocationReport`, `User`, `Role`. It also holds the ports:
  - `repository.rs`: `PortfolioRepo`, `BarcaTargetRepo`, `SnapshotRepo`, `UserRepo`, `RefreshTokenRepo`.
  - `market_data.rs`: `CryptoProvider`, `EquityProvider`, and the `FakeProvider` test double.

  No business logic and no I/O. Keep `models.rs` to `Serialize`/`Deserialize`/`FromRow` structs.
- `src/usecases/`:
  - One service per feature: `AllocationsService`, `HistoryService`, `TargetsService`, `WalletImportService`, `AuthService`, `UserService`.
  - The pure `compute_allocations`, which is the model for new logic.
  - Shared input checks in `validation.rs`.

  Services take `Arc<dyn Trait>` in `new()` and return a typed error enum.
- `src/infra/`:
  - `sqlite/`: `SqliteRepo` implements every repo trait. `connect()` configures the pool and runs migrations, and `test_repo()` gives tests a migrated in-memory DB.
  - The price providers: `coinmarketcap.rs`, `brapi.rs` and `finnhub.rs`, plus BCB PTAX for USD/BRL. They share `http.rs` for timeouts and status checks.
- `src/api/`:
  - `build_router()`, used by `main` and by `src/tests/integration.rs`.
  - `AppState`, which builds the services once.
  - Thin handlers.
  - `error.rs`: the `From<ServiceError>` impls decide status codes, so handlers just use `?`.
- `src/config.rs` and `src/main.rs`: the composition root. They read `AppConfig` once, wire the adapters, seed first-run data and serve.
- `src/bin/`: CLI tools built on the library and reusing its services, e.g. `import_wallet_allocations`. New scripts go here.
- `frontend/`: React 19, MUI, Recharts and dayjs, built with Vite and tested with Vitest.
  - `App.jsx` only composes pages: the `SideNav` side menu, with the page chosen from the URL hash.
  - Pages live in `components/tabs/`, shared widgets in `components/`, data fetching in `hooks/`, and pure logic with its tests in `utils/`.
  - Tabs are mounted only while visible and fetch on mount.

## Guard rails

- Handlers never touch a repo directly; they call one service. New persistence goes through a trait method in `domain/repository.rs`, implemented in `infra/sqlite/repo.rs`.
- `main.rs` and `App.jsx` stay composition-only.
- Multi-row or multi-table writes are one transaction (see `PortfolioRepo::replace_targets`).
- Validate in the use case before writing anything: quantities >= 0, percents 0..100, sums to 100, no duplicate keys.
- `wallet_allocations` is an append-only ledger. `wallet_allocations_current` sums the latest row of each source. Never resubmit a SUM'd or GROUP_CONCAT'd view field through a ledger write: it silently doubles data.
- New migrations go in `migrations/`. `build.rs` reruns when they change, so the binary doesn't embed stale migrations.

## Data and CSV conventions

- `wallet_allocations.csv` (repo root) is the editable source of truth for wallet definitions. The DB is an audit/history log fed by `import_wallet_allocations`. Never derive the CSV from the DB.
- `history_assets.csv`, `history_barca.csv`, `history_totals.csv` and any `*.bkp` file are generated audit artifacts. Never hand-edit or "clean up" them.
- CSV import logic lives in `usecases/wallet_import.rs`.
- Keep real holdings, quantities, values and account names out of tests, commits, PR bodies, prototypes and anything pushed. Use invented names and figures.

## Checks before calling work done

- Backend: `cargo fmt`, `cargo clippy`, `cargo test`. The integration tests are in `src/tests/integration.rs`.
- Frontend (`frontend/`): `npm run lint` and `npx vitest run`. Under heavy machine load, some dialog tests can exceed the 5 s default; use `--testTimeout=30000` and say so.
- Observability: use `tracing` with structured fields, following `usecases/history_service.rs`. Handlers use `#[tracing::instrument(skip(state))]`.
- Render mermaid diagrams (`.mmd`) to PNG and embed the PNG in docs.

## UX in this repo

- Two jobs, one person:
  - The manager wants density and speed when rebalancing.
  - The same person also looks after someone else's money and must never mistake one account for another or act on a wrong number.
- Use the theme in `frontend/src/theme.js`:
  - Dark surfaces, with `primary`/`secondary`.
  - `success`/`warning`/`error` are reserved for state.
  - Fixed-order categorical palette via `colorForSeries`.
- Follow `frontend/README.md` → "Design system". Don't introduce Tailwind or a second component library.
- Reuse the existing widgets: `SortableTableHead`, `SubTabs`, `GlobalSearch`, `PricesAge`, `StatTiles`, `EmptyState`, `DeviationBadge`, `StatusLine`, `PortfolioSwitcher`.
- Actions that write name the account ("Import into Spouse"). Terms like BARCA, deviation and target % get a tooltip.
- Every plan states its UI/UX impact. UI/UX material belongs in `frontend/README.md` or the PR, not the backend docs.
