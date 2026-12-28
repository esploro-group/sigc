# Alpaca (not supported)

!!! warning "sigc has no Alpaca or other broker integration"
    sigc does not connect to Alpaca. It cannot read an Alpaca account or
    positions, and it cannot place, cancel or track orders. There is no
    `sigc alpaca` command and no `output: type: alpaca` setting.

## What changed

Earlier versions of this page described an Alpaca integration with a
`sigc alpaca` command and a YAML `output` section. Neither existed. The Rust
crate `sig_runtime` did export an `AlpacaBroker` type, but it made no network
calls: it returned a made-up account, a made-up position and an "order
submitted" response for every order. A fake order confirmation is the most
dangerous way a broker client can fail, so the type was removed (issue #126).
Code that used `AlpacaBroker`, `AlpacaOrder` or the related types no longer
compiles.

## What to do instead

sigc produces signals, portfolio weights and backtests. Sending those weights
to a broker is outside sigc today. If you build that step yourself:

- keep API keys in environment variables or a secrets file, never in code;
- run against the broker's paper-trading endpoint first;
- add pre-trade checks (position and order-size limits) and a way to stop
  trading quickly;
- log every order and fill.

For real daily prices, see [Yahoo Finance](yahoo-finance.md) and
`sigc fetch --source yahoo`.
