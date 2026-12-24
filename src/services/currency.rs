//! Keyless public currency rates (`USD/BRL`, `EUR/BRL`, `GBP/BRL`) fetched from
//! `open.er-api.com` with 30-minute caching and graceful offline fallback.

use std::sync::{OnceLock, RwLock};

use serde_json::Value;

use crate::events::{AppEvent, EventSender};
use crate::log;
use crate::net::{self, Net};

static LATEST: OnceLock<RwLock<Option<Rates>>> = OnceLock::new();

fn slot() -> &'static RwLock<Option<Rates>> {
    LATEST.get_or_init(|| RwLock::new(None))
}

/// Stores the latest fetched exchange rates for instant inline conversions in Search.
pub fn set_latest(rates: Rates) {
    if let Ok(mut g) = slot().write() {
        *g = Some(rates);
    }
}

/// Returns the most recently cached exchange rates, if any.
pub fn latest() -> Option<Rates> {
    slot().read().ok().and_then(|g| g.clone())
}

/// Cached exchange rates relative to Brazilian Real (`BRL`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rates {
    /// 1 USD in BRL (e.g. `5.78`).
    pub usd_brl: f64,
    /// 1 EUR in BRL (e.g. `6.24`).
    pub eur_brl: f64,
    /// 1 GBP in BRL (e.g. `7.35`).
    pub gbp_brl: f64,
    /// 1 USD in EUR.
    pub usd_eur: f64,
    /// Short timestamp of last update (`"10:15"`).
    pub updated: String,
}

/// Parses `open.er-api.com/v6/latest/USD` JSON into BRL cross-rates.
pub fn parse_rates(v: &Value, updated: String) -> Option<Rates> {
    let r = v.get("rates")?;
    let brl = r.get("BRL")?.as_f64()?;
    let eur = r.get("EUR")?.as_f64()?;
    let gbp = r.get("GBP")?.as_f64()?;
    if brl <= 0.0 || eur <= 0.0 || gbp <= 0.0 {
        return None;
    }
    Some(Rates {
        usd_brl: brl,
        eur_brl: brl / eur,
        gbp_brl: brl / gbp,
        usd_eur: eur,
        updated,
    })
}

/// Fetches fresh exchange rates off the UI thread and delivers `AppEvent::Currency`.
pub fn fetch(tx: EventSender) {
    net::spawn("currency", move || {
        let now = chrono::Local::now().format("%H:%M").to_string();
        let res = (|| -> Option<Rates> {
            let net = Net::new().ok()?;
            let json = net.json("https://open.er-api.com/v6/latest/USD").ok()??;
            parse_rates(&json, now)
        })();
        match res {
            Some(rates) => {
                set_latest(rates.clone());
                tx.send(AppEvent::Currency(rates));
            }
            None => log::debug("currency: fetch failed"),
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_open_er_api_usd_base_into_brl_pairs() {
        let json: Value = serde_json::json!({
            "result": "success",
            "rates": { "USD": 1.0, "BRL": 5.80, "EUR": 0.92, "GBP": 0.78 }
        });
        let r = parse_rates(&json, "10:30".into()).unwrap();
        assert!((r.usd_brl - 5.80).abs() < 1e-6);
        assert!((r.eur_brl - 5.80 / 0.92).abs() < 1e-4);
        assert!((r.gbp_brl - 5.80 / 0.78).abs() < 1e-4);
        assert_eq!(r.updated, "10:30");
    }

    #[test]
    fn rejects_missing_or_zero_rates() {
        assert!(parse_rates(&serde_json::json!({ "rates": { "BRL": 0.0, "EUR": 1.0, "GBP": 1.0 } }), String::new()).is_none());
        assert!(parse_rates(&serde_json::json!({}), String::new()).is_none());
    }
}
