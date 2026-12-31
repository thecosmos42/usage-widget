# Claude Usage Widget

A small always-on-top Windows desktop widget (Tauri 2) that shows your Claude Platform
(API) usage and costs from the Anthropic Admin API, plus a monthly budget tracker.

## Features

- Frameless, transparent, always-on-top widget (~320x500, resizable, draggable by the header)
- Month-to-date cost (USD) and token usage, daily cost bar chart, per-model breakdown
- Month navigation (back through history, forward only up to the current month)
- Monthly budget card with −/+ buttons ($10 steps, persisted immediately) and a
  spend-vs-budget progress bar (orange → amber at 80% → red over 100%)
- Auto-refresh every 5 minutes (usage data lags ~30 min; the current UTC day only
  appears after it ends, so the current month is labeled "month to date")
- The X button hides the widget to the background instead of quitting

## Setup

### 1. Rust toolchain (Windows)

```powershell
# Install Rust via rustup: https://rustup.rs/
# Then install the MSVC build tools so Tauri can compile:
winget install Microsoft.VisualStudio.2022.BuildTools
# During setup, select the "Desktop development with C++" workload.
```

Verify with `rustc --version` and `cargo --version`.

### 2. Admin API key

The widget reads an Anthropic **Admin API key** (`sk-ant-admin01-...`) from either:

- the `ANTHROPIC_ADMIN_KEY` environment variable, or
- `%USERPROFILE%\.claude-usage-widget\config.json`:

  ```json
  {
    "admin_key": "sk-ant-admin01-...",
    "monthly_budget_usd": 100
  }
  ```

  The file and folder are created automatically when you change the budget.
  Other keys in the file are preserved.

> **Note:** the Admin API requires a Claude Console organization. It does not work
> with claude.ai Team/Enterprise workspaces. Also note that Priority Tier costs
> do not appear in the cost report endpoint.

Get your key from the Anthropic Console (Admin API / API Keys section).

### 3. Run

```powershell
cd src-tauri
cargo run
```

## Configuration

| Key | Default | Description |
| --- | --- | --- |
| `admin_key` | – | Admin API key (or use `ANTHROPIC_ADMIN_KEY`) |
| `monthly_budget_usd` | `100` | Monthly budget in USD, editable in the widget |

Config location: `%USERPROFILE%\.claude-usage-widget\config.json`
(on Linux/macOS: `~/.claude-usage-widget/config.json`).

## API notes

- Base URL: `https://api.anthropic.com`, version header `anthropic-version: 2026-10-21`.
- Tokens: `GET /v1/organizations/usage_report/messages` (`bucket_width=1d`,
  `group_by[]=model`, daily buckets, paginated via `has_more`/`next_page`).
- Cost: `GET /v1/organizations/cost_report` (`group_by[]=description`, paginated).
  `amount` is a decimal string in **US cents** — the widget divides by 100 for USD.
- Both endpoints are polled at most every 5 minutes.

## Project structure

```
src-tauri/
├── Cargo.toml
├── build.rs
├── tauri.conf.json
├── capabilities/default.json
├── icons/icon.png
└── src/main.rs            # API client, config, Tauri commands
ui/
└── index.html             # entire frontend (inline CSS/JS)
```

Tauri commands: `get_usage(month?)`, `get_budget()`, `set_budget(amount)`.
The frontend uses the global Tauri API (`window.__TAURI__`, enabled via
`app.withGlobalTauri`); no Node.js frontend tooling is required.
