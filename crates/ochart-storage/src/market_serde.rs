//! Serde adapters for the `ochart-core` market identity types used in persisted records.
//!
//! `ochart-core` is serde-free by design; storage encodes `MarketType` as its stable lowercase
//! id (`spot`, `perp`, `future`) and `Expiry` as a strict `YYYY-MM-DD` UTC calendar day.
//! Missing or null fields default to `MarketType::Spot` and `None` so workspaces, drawings,
//! alerts and exports written before multi-market identity keep loading as spot data.

use ochart_core::{Expiry, MarketType};
use serde::{Deserialize, Deserializer, Serializer};

/// Serializes a market type as its stable lowercase identifier.
pub(crate) fn serialize_market_type<S: Serializer>(
    value: &MarketType,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(value.id())
}

/// Deserializes a market type identifier; missing/null/empty means `MarketType::Spot`.
pub(crate) fn deserialize_market_type<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<MarketType, D::Error> {
    let text = Option::<String>::deserialize(deserializer)?;
    match text.as_deref() {
        None | Some("") => Ok(MarketType::Spot),
        Some(id) => MarketType::from_id(id)
            .ok_or_else(|| serde::de::Error::custom(format!("unknown market type '{id}'"))),
    }
}

/// Serializes an optional expiry as a strict `YYYY-MM-DD` string or null.
pub(crate) fn serialize_expiry<S: Serializer>(
    value: &Option<Expiry>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    match value {
        Some(expiry) => serializer.serialize_some(&expiry.to_string()),
        None => serializer.serialize_none(),
    }
}

/// Deserializes an optional expiry; missing/null/empty means `None`.
pub(crate) fn deserialize_expiry<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Expiry>, D::Error> {
    let text = Option::<String>::deserialize(deserializer)?;
    match text.as_deref() {
        None | Some("") => Ok(None),
        Some(raw) => Expiry::parse(raw)
            .map(Some)
            .map_err(|error| serde::de::Error::custom(format!("{error}: '{raw}'"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::{Deserialize, Serialize};

    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    #[serde(default)]
    struct Sample {
        #[serde(
            default,
            serialize_with = "serialize_market_type",
            deserialize_with = "deserialize_market_type"
        )]
        market_type: MarketType,
        #[serde(
            default,
            serialize_with = "serialize_expiry",
            deserialize_with = "deserialize_expiry"
        )]
        expiry: Option<Expiry>,
    }

    impl Default for Sample {
        fn default() -> Self {
            Self {
                market_type: MarketType::Spot,
                expiry: None,
            }
        }
    }

    #[test]
    fn legacy_records_default_to_spot_without_expiry() {
        let decoded: Sample = serde_json::from_str("{}").expect("empty object");
        assert_eq!(decoded, Sample::default());
        let nulls: Sample =
            serde_json::from_str(r#"{"market_type":null,"expiry":null}"#).expect("nulls");
        assert_eq!(nulls, Sample::default());
        let spot: Sample =
            serde_json::from_str(r#"{"market_type":"spot","expiry":""}"#).expect("spot");
        assert_eq!(spot, Sample::default());
    }

    #[test]
    fn explicit_market_identity_round_trips() {
        let expiry = Expiry::parse("2026-03-27").expect("expiry");
        let sample = Sample {
            market_type: MarketType::Future,
            expiry: Some(expiry),
        };
        let json = serde_json::to_string(&sample).expect("serialize");
        assert_eq!(json, r#"{"market_type":"future","expiry":"2026-03-27"}"#);
        assert_eq!(
            serde_json::from_str::<Sample>(&json).expect("deserialize"),
            sample
        );
    }

    #[test]
    fn invalid_market_identity_is_rejected() {
        assert!(serde_json::from_str::<Sample>(r#"{"market_type":"option"}"#).is_err());
        assert!(serde_json::from_str::<Sample>(r#"{"expiry":"2026-02-30"}"#).is_err());
    }
}
