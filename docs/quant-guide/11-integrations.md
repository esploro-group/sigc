# Chapter 11: External Integrations

This chapter covers what sigc can and cannot connect to today, and how to plug in your own market-data provider.

## What is supported

| Need | Status | How |
|------|--------|-----|
| Daily prices from Yahoo Finance | Supported | `sigc fetch --source yahoo` (CLI) or `sig_runtime::fetch_yahoo` / `fetch_yahoo_panel` (Rust) |
| Daily prices from Stooq | Supported (needs an API key) | `sigc fetch --source stooq --apikey ...` or `STOOQ_APIKEY` |
| Intraday or real-time quotes | Not supported | No built-in provider; write your own (below) |
| Broker connectivity (Alpaca or any other) | **Not supported** | sigc does not place, cancel or track orders |

Earlier versions of this chapter documented `YahooFinance` and `AlpacaBroker` types in `sig_runtime`. Those types made no network calls: `YahooFinance` returned random prices and `AlpacaBroker` returned made-up accounts, positions and "order submitted" responses. They have been removed (issue #126) so that nothing silently pretends to work. Code that used them will no longer compile.

## Fetching daily prices

From the command line:

```bash
sigc fetch --source yahoo --symbols "AAPL,MSFT,GOOGL" \
  --start 20200101 --end 20241231 --out data/prices.parquet
```

From Rust:

```rust
use sig_runtime::{fetch_yahoo, fetch_yahoo_panel};

// One symbol: daily bars
let bars = fetch_yahoo("AAPL", "20230101", "20231231")?;

// Several symbols: a wide price panel (one column per symbol)
let symbols = vec!["AAPL".to_string(), "MSFT".to_string()];
let panel = fetch_yahoo_panel(&symbols, "20230101", "20231231")?;
```

These call Yahoo's public chart endpoint and return an error if the request fails or the response cannot be parsed. They never fall back to generated data.

## Writing your own provider

`sig_runtime` exposes a `MarketDataProvider` trait and an `IntegrationRegistry` so you can wire in a data source of your own. The registry starts empty: sigc registers no provider for you.

```rust
use polars::prelude::*;
use sig_runtime::{IntegrationRegistry, MarketDataProvider, Quote};
use sig_types::{Result, SigcError};

struct MyDataProvider {
    api_key: String,
}

impl MarketDataProvider for MyDataProvider {
    fn get_ohlcv(&self, symbol: &str, start: &str, end: &str, interval: &str) -> Result<DataFrame> {
        // Call your vendor here and return columns: date, open, high, low, close, volume.
        // If the call fails, return an error. Do not return placeholder data.
        Err(SigcError::Runtime(format!("{symbol}: not implemented")))
    }

    fn get_quote(&self, symbol: &str) -> Result<Quote> {
        Err(SigcError::Runtime(format!("{symbol}: not implemented")))
    }

    fn get_quotes(&self, symbols: &[&str]) -> Result<Vec<Quote>> {
        symbols.iter().map(|s| self.get_quote(s)).collect()
    }

    fn name(&self) -> &str {
        "my_provider"
    }
}

let mut registry = IntegrationRegistry::new();
registry.register_provider(MyDataProvider { api_key: std::env::var("MY_VENDOR_KEY").expect("MY_VENDOR_KEY not set") });

let provider = registry.get_provider("my_provider").expect("registered above");
let df = provider.get_ohlcv("AAPL", "2023-01-01", "2023-12-31", "1d")?;
```

`StreamingClient` is only a subscription list (`subscribe`, `unsubscribe`, `subscriptions`). It does not open a socket or receive data.

## Brokers

sigc has no broker integration. It produces signals, weights and backtests; turning weights into orders is up to you. If you build that step yourself:

- keep API keys in environment variables or a secrets file, never in code (sigc's own secrets accept `<NAME>_FILE`);
- run against the broker's paper-trading endpoint first;
- add pre-trade checks (position and order-size limits) and a way to stop trading quickly;
- log every order and fill.

## Key Takeaways

1. **Daily prices**: `sigc fetch` (Yahoo or Stooq) is the supported way to get real data.
2. **No broker**: sigc does not trade; there is no Alpaca integration.
3. **Custom providers**: implement `MarketDataProvider` and return errors, never placeholder data, when a call fails.

## Resources

- [Safety Systems](09-deployment-safety.md)
- [Production Guide](07-production.md)
