//! Extension points for external market-data providers.
//!
//! This module defines the [`MarketDataProvider`] trait, an
//! [`IntegrationRegistry`] to hold providers, and a [`StreamingClient`] that
//! tracks subscriptions. sigc does not ship a live provider or broker here.
//!
//! Earlier versions exported `YahooFinance` and `AlpacaBroker` from this
//! module. They made no network calls: `YahooFinance` returned random prices
//! and `AlpacaBroker` returned made-up accounts, positions and order
//! confirmations. They were removed (#126) so nothing pretends to work.
//!
//! For real daily prices use `sigc fetch --source yahoo` (or
//! [`crate::fetch_yahoo`] / [`crate::fetch_yahoo_panel`]), which call the
//! Yahoo chart endpoint and return an error when the request fails. There is
//! no broker integration.

use polars::prelude::*;
use sig_types::Result;
use std::collections::HashMap;
use std::sync::Arc;

/// Market data provider trait
pub trait MarketDataProvider: Send + Sync {
    /// Get historical OHLCV data
    fn get_ohlcv(&self, symbol: &str, start: &str, end: &str, interval: &str) -> Result<DataFrame>;

    /// Get current quote
    fn get_quote(&self, symbol: &str) -> Result<Quote>;

    /// Get multiple quotes
    fn get_quotes(&self, symbols: &[&str]) -> Result<Vec<Quote>>;

    /// Provider name
    fn name(&self) -> &str;
}

/// Price quote
#[derive(Debug, Clone)]
pub struct Quote {
    pub symbol: String,
    pub bid: f64,
    pub ask: f64,
    pub last: f64,
    pub volume: f64,
    pub timestamp: i64,
}

/// WebSocket streaming handler
pub struct StreamingClient {
    url: String,
    subscriptions: Vec<String>,
}

impl StreamingClient {
    pub fn new(url: &str) -> Self {
        Self {
            url: url.to_string(),
            subscriptions: Vec::new(),
        }
    }

    /// Subscribe to a symbol
    pub fn subscribe(&mut self, symbol: &str) {
        self.subscriptions.push(symbol.to_string());
        tracing::info!("Subscribed to: {}", symbol);
    }

    /// Unsubscribe from a symbol
    pub fn unsubscribe(&mut self, symbol: &str) {
        self.subscriptions.retain(|s| s != symbol);
        tracing::info!("Unsubscribed from: {}", symbol);
    }

    /// Get current subscriptions
    pub fn subscriptions(&self) -> &[String] {
        &self.subscriptions
    }
}

/// Integration registry for managing multiple providers
pub struct IntegrationRegistry {
    data_providers: HashMap<String, Arc<dyn MarketDataProvider>>,
}

impl IntegrationRegistry {
    pub fn new() -> Self {
        Self {
            data_providers: HashMap::new(),
        }
    }

    /// Register a data provider
    pub fn register_provider<P: MarketDataProvider + 'static>(&mut self, provider: P) {
        let name = provider.name().to_string();
        self.data_providers.insert(name, Arc::new(provider));
    }

    /// Get a data provider by name
    pub fn get_provider(&self, name: &str) -> Option<Arc<dyn MarketDataProvider>> {
        self.data_providers.get(name).cloned()
    }

    /// List available providers
    pub fn list_providers(&self) -> Vec<String> {
        self.data_providers.keys().cloned().collect()
    }
}

impl Default for IntegrationRegistry {
    /// An empty registry. sigc ships no built-in live provider here; register
    /// your own [`MarketDataProvider`] implementation.
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sig_types::SigcError;

    struct FixedProvider;

    impl MarketDataProvider for FixedProvider {
        fn get_ohlcv(&self, _: &str, _: &str, _: &str, _: &str) -> Result<DataFrame> {
            Err(SigcError::Runtime("not used in this test".into()))
        }
        fn get_quote(&self, symbol: &str) -> Result<Quote> {
            Ok(Quote {
                symbol: symbol.to_string(),
                bid: 1.0,
                ask: 1.0,
                last: 1.0,
                volume: 0.0,
                timestamp: 0,
            })
        }
        fn get_quotes(&self, symbols: &[&str]) -> Result<Vec<Quote>> {
            symbols.iter().map(|s| self.get_quote(s)).collect()
        }
        fn name(&self) -> &str {
            "fixed"
        }
    }

    #[test]
    fn test_streaming_client() {
        let mut client = StreamingClient::new("wss://stream.example.com");
        client.subscribe("AAPL");
        client.subscribe("MSFT");
        assert_eq!(client.subscriptions().len(), 2);

        client.unsubscribe("AAPL");
        assert_eq!(client.subscriptions().len(), 1);
    }

    /// The default registry must not hand out any provider: the old built-in
    /// `yahoo_finance` entry returned random prices (#126).
    #[test]
    fn default_registry_has_no_builtin_providers() {
        let registry = IntegrationRegistry::default();
        assert!(registry.list_providers().is_empty());
        assert!(registry.get_provider("yahoo_finance").is_none());
    }

    #[test]
    fn registry_returns_registered_provider() {
        let mut registry = IntegrationRegistry::new();
        registry.register_provider(FixedProvider);
        let p = registry.get_provider("fixed").expect("registered");
        assert_eq!(p.get_quote("X").unwrap().symbol, "X");
        assert_eq!(registry.list_providers(), vec!["fixed".to_string()]);
    }

    /// Guard against the fabricated-data stubs coming back (#126): this module
    /// must not generate random prices or ship fake Yahoo/Alpaca clients, and
    /// the crate root must not export them.
    #[test]
    fn no_fabricated_market_data_stubs() {
        let module = include_str!("integrations.rs");
        let lib = include_str!("lib.rs");
        let forbidden = [
            concat!("thread", "_rng"),
            concat!("generate_sample", "_ohlcv"),
            concat!("struct Yahoo", "Finance"),
            concat!("struct Alpaca", "Broker"),
        ];
        for pat in forbidden {
            assert!(!module.contains(pat), "integrations.rs contains `{pat}`");
        }
        for pat in [concat!("Alpaca", "Broker"), concat!("Yahoo", "Finance,")] {
            assert!(!lib.contains(pat), "lib.rs exports `{pat}`");
        }
    }
}
