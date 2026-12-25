//! Shared test support: a tiny std-only JSON parser for the committed golden fixtures, fixture
//! loaders, a deterministic PRNG and numeric comparison helpers. Test-only code; no external crates.

#![allow(dead_code)]

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use ochart_core::ClosedBar;
use ochart_sdk::{IndicatorDescriptor, IndicatorError, IndicatorOutput, InputValue, StudySettings};

// --- tiny JSON parser -----------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Array(Vec<Json>),
    Object(BTreeMap<String, Json>),
}

impl Json {
    pub fn as_object(&self) -> Option<&BTreeMap<String, Json>> {
        match self {
            Self::Object(map) => Some(map),
            _ => None,
        }
    }

    pub fn as_array(&self) -> Option<&[Json]> {
        match self {
            Self::Array(values) => Some(values),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(value) => Some(value),
            _ => None,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Number(value) => Some(*value),
            _ => None,
        }
    }

    pub fn is_null(&self) -> bool {
        matches!(self, Self::Null)
    }

    pub fn get(&self, key: &str) -> Option<&Json> {
        self.as_object().and_then(|map| map.get(key))
    }
}

struct Parser<'a> {
    bytes: &'a [u8],
    position: usize,
}

impl<'a> Parser<'a> {
    fn new(text: &'a str) -> Self {
        Self {
            bytes: text.as_bytes(),
            position: 0,
        }
    }

    fn skip_whitespace(&mut self) {
        while let Some(byte) = self.bytes.get(self.position) {
            if byte.is_ascii_whitespace() {
                self.position += 1;
            } else {
                break;
            }
        }
    }

    fn peek(&mut self) -> Option<u8> {
        self.skip_whitespace();
        self.bytes.get(self.position).copied()
    }

    fn expect(&mut self, expected: u8) -> Result<(), String> {
        match self.peek() {
            Some(byte) if byte == expected => {
                self.position += 1;
                Ok(())
            }
            other => Err(format!(
                "expected '{}' at byte {}, found {:?}",
                expected as char, self.position, other
            )),
        }
    }

    fn parse_value(&mut self) -> Result<Json, String> {
        match self.peek() {
            Some(b'{') => self.parse_object(),
            Some(b'[') => self.parse_array(),
            Some(b'"') => self.parse_string().map(Json::String),
            Some(b't') => self.parse_literal("true", Json::Bool(true)),
            Some(b'f') => self.parse_literal("false", Json::Bool(false)),
            Some(b'n') => self.parse_literal("null", Json::Null),
            Some(byte) if byte == b'-' || byte.is_ascii_digit() => self.parse_number(),
            other => Err(format!(
                "unexpected token {:?} at byte {}",
                other.map(char::from),
                self.position
            )),
        }
    }

    fn parse_literal(&mut self, literal: &str, value: Json) -> Result<Json, String> {
        if self.bytes.get(self.position..self.position + literal.len()) == Some(literal.as_bytes())
        {
            self.position += literal.len();
            Ok(value)
        } else {
            Err(format!("invalid literal at byte {}", self.position))
        }
    }

    fn parse_number(&mut self) -> Result<Json, String> {
        let start = self.position;
        while let Some(byte) = self.bytes.get(self.position) {
            if byte.is_ascii_digit() || matches!(byte, b'-' | b'+' | b'.' | b'e' | b'E') {
                self.position += 1;
            } else {
                break;
            }
        }
        let text = std::str::from_utf8(&self.bytes[start..self.position])
            .map_err(|error| error.to_string())?;
        text.parse::<f64>()
            .map(Json::Number)
            .map_err(|error| format!("invalid number '{text}': {error}"))
    }

    fn parse_string(&mut self) -> Result<String, String> {
        self.expect(b'"')?;
        let mut output = String::new();
        loop {
            let Some(byte) = self.bytes.get(self.position).copied() else {
                return Err("unterminated string".to_owned());
            };
            self.position += 1;
            match byte {
                b'"' => return Ok(output),
                b'\\' => {
                    let Some(escape) = self.bytes.get(self.position).copied() else {
                        return Err("unterminated escape".to_owned());
                    };
                    self.position += 1;
                    match escape {
                        b'"' => output.push('"'),
                        b'\\' => output.push('\\'),
                        b'/' => output.push('/'),
                        b'n' => output.push('\n'),
                        b'r' => output.push('\r'),
                        b't' => output.push('\t'),
                        b'b' => output.push('\u{0008}'),
                        b'f' => output.push('\u{000c}'),
                        b'u' => {
                            let code = self.parse_hex4()?;
                            let character = char::from_u32(u32::from(code))
                                .ok_or_else(|| "invalid unicode escape".to_owned())?;
                            output.push(character);
                        }
                        other => return Err(format!("invalid escape '{}'", other as char)),
                    }
                }
                other => output.push(char::from(other)),
            }
        }
    }

    fn parse_hex4(&mut self) -> Result<u16, String> {
        let Some(slice) = self.bytes.get(self.position..self.position + 4) else {
            return Err("short unicode escape".to_owned());
        };
        self.position += 4;
        let text = std::str::from_utf8(slice).map_err(|error| error.to_string())?;
        u16::from_str_radix(text, 16).map_err(|error| format!("bad unicode escape: {error}"))
    }

    fn parse_array(&mut self) -> Result<Json, String> {
        self.expect(b'[')?;
        let mut values = Vec::new();
        if self.peek() == Some(b']') {
            self.position += 1;
            return Ok(Json::Array(values));
        }
        loop {
            values.push(self.parse_value()?);
            match self.peek() {
                Some(b',') => self.position += 1,
                Some(b']') => {
                    self.position += 1;
                    return Ok(Json::Array(values));
                }
                other => {
                    return Err(format!(
                        "expected ',' or ']' at byte {}, found {:?}",
                        self.position,
                        other.map(char::from)
                    ));
                }
            }
        }
    }

    fn parse_object(&mut self) -> Result<Json, String> {
        self.expect(b'{')?;
        let mut map = BTreeMap::new();
        if self.peek() == Some(b'}') {
            self.position += 1;
            return Ok(Json::Object(map));
        }
        loop {
            let key = self.parse_string()?;
            self.expect(b':')?;
            let value = self.parse_value()?;
            map.insert(key, value);
            match self.peek() {
                Some(b',') => self.position += 1,
                Some(b'}') => {
                    self.position += 1;
                    return Ok(Json::Object(map));
                }
                other => {
                    return Err(format!(
                        "expected ',' or '}}' at byte {}, found {:?}",
                        self.position,
                        other.map(char::from)
                    ));
                }
            }
        }
    }
}

pub fn parse_json(text: &str) -> Result<Json, String> {
    let mut parser = Parser::new(text);
    let value = parser.parse_value()?;
    parser.skip_whitespace();
    if parser.position != parser.bytes.len() {
        return Err(format!("trailing data at byte {}", parser.position));
    }
    Ok(value)
}

// --- fixture model --------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub enum Scalar {
    Number(f64),
    Bool(bool),
    Text(String),
}

#[derive(Debug, Clone)]
pub struct FixtureStudy {
    pub indicator: String,
    pub settings: BTreeMap<String, Scalar>,
    pub plots: BTreeMap<String, Vec<f64>>,
}

#[derive(Debug, Clone)]
pub struct FixtureCase {
    pub name: String,
    pub bars: Vec<ClosedBar>,
    pub studies: Vec<FixtureStudy>,
}

#[derive(Debug, Clone)]
pub struct Fixture {
    pub format_version: i64,
    pub cases: Vec<FixtureCase>,
}

fn parse_scalar(value: &Json) -> Result<Scalar, String> {
    match value {
        Json::Number(number) => Ok(Scalar::Number(*number)),
        Json::Bool(flag) => Ok(Scalar::Bool(*flag)),
        Json::String(text) => Ok(Scalar::Text(text.clone())),
        other => Err(format!("unsupported setting scalar {other:?}")),
    }
}

pub fn parse_fixture(text: &str) -> Result<Fixture, String> {
    let root = parse_json(text)?;
    let format_version = root
        .get("format_version")
        .and_then(Json::as_f64)
        .ok_or("fixture missing format_version")? as i64;
    let cases_json = root
        .get("cases")
        .and_then(Json::as_array)
        .ok_or("fixture missing cases array")?;
    let mut cases = Vec::new();
    for case_json in cases_json {
        let name = case_json
            .get("name")
            .and_then(Json::as_str)
            .ok_or("case missing name")?
            .to_owned();
        let bars_json = case_json
            .get("bars")
            .and_then(Json::as_array)
            .ok_or("case missing bars")?;
        let mut bars = Vec::with_capacity(bars_json.len());
        for row in bars_json {
            let values = row.as_array().ok_or("bar row must be an array")?;
            if values.len() != 6 {
                return Err(format!("bar row in {name} must have 6 values"));
            }
            let numbers: Vec<f64> = values
                .iter()
                .map(|value| value.as_f64().ok_or("bar value must be a number"))
                .collect::<Result<_, _>>()?;
            let time = numbers[0] as i64;
            let bar = ClosedBar::new(
                time, numbers[1], numbers[2], numbers[3], numbers[4], numbers[5],
            )
            .map_err(|error| format!("bar error in {name}: {error}"))?;
            bars.push(bar);
        }
        let studies_json = case_json
            .get("studies")
            .and_then(Json::as_array)
            .ok_or("case missing studies")?;
        let mut studies = Vec::new();
        for study_json in studies_json {
            let indicator = study_json
                .get("indicator")
                .and_then(Json::as_str)
                .ok_or("study missing indicator")?
                .to_owned();
            let settings_json = study_json
                .get("settings")
                .and_then(Json::as_object)
                .ok_or("study missing settings")?;
            let mut settings = BTreeMap::new();
            for (key, value) in settings_json {
                settings.insert(key.clone(), parse_scalar(value)?);
            }
            let plots_json = study_json
                .get("plots")
                .and_then(Json::as_object)
                .ok_or("study missing plots")?;
            let mut plots = BTreeMap::new();
            for (plot_id, values) in plots_json {
                let values_json = values.as_array().ok_or("plot values must be an array")?;
                let mut series = Vec::with_capacity(values_json.len());
                for value in values_json {
                    if value.is_null() {
                        series.push(f64::NAN);
                    } else {
                        series.push(value.as_f64().ok_or("plot value must be number or null")?);
                    }
                }
                plots.insert(plot_id.clone(), series);
            }
            studies.push(FixtureStudy {
                indicator,
                settings,
                plots,
            });
        }
        cases.push(FixtureCase {
            name,
            bars,
            studies,
        });
    }
    Ok(Fixture {
        format_version,
        cases,
    })
}

pub fn fixture_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("fixtures")
        .join("indicators")
        .join(name)
}

pub fn load_fixture(name: &str) -> Fixture {
    let path = fixture_path(name);
    let text = fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("cannot read fixture {}: {error}", path.display()));
    parse_fixture(&text)
        .unwrap_or_else(|error| panic!("cannot parse fixture {}: {error}", path.display()))
}

pub fn settings_from_fixture(
    descriptor: IndicatorDescriptor,
    overrides: &BTreeMap<String, Scalar>,
) -> Result<StudySettings, String> {
    let mut settings = StudySettings::from_defaults(&descriptor);
    for (key, scalar) in overrides {
        let input = descriptor
            .input(key)
            .ok_or_else(|| format!("fixture references unknown input '{key}'"))?;
        let value = match (input.default_value(), scalar) {
            (InputValue::Float(_), Scalar::Number(number)) => InputValue::Float(*number),
            (InputValue::Int(_), Scalar::Number(number)) => InputValue::Int(*number as i64),
            (InputValue::Bool(_), Scalar::Bool(flag)) => InputValue::Bool(*flag),
            (InputValue::Choice(_), Scalar::Text(text)) => InputValue::Choice(text.clone()),
            _ => {
                return Err(format!(
                    "fixture setting '{key}' has wrong kind for input schema"
                ));
            }
        };
        settings = settings.with_value(key, value);
    }
    settings
        .validate(&descriptor)
        .map_err(|error: IndicatorError| error.to_string())?;
    Ok(settings)
}

// --- deterministic PRNG and synthetic bars --------------------------------------------------

/// Deterministic 64-bit LCG (same constants as the Python generator, independent of the reference).
#[derive(Debug, Clone)]
pub struct Lcg {
    state: u64,
}

impl Lcg {
    pub fn new(seed: u64) -> Self {
        Self {
            state: if seed == 0 {
                0x9E37_79B9_7F4A_7C15
            } else {
                seed
            },
        }
    }

    pub fn next_u64(&mut self) -> u64 {
        self.state = self
            .state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.state
    }

    pub fn next_f64(&mut self) -> f64 {
        ((self.next_u64() >> 11) as f64) / ((1u64 << 53) as f64)
    }

    pub fn range_usize(&mut self, bound: usize) -> usize {
        if bound <= 1 {
            return 0;
        }
        (self.next_u64() % bound as u64) as usize
    }
}

pub fn random_bar(
    rng: &mut Lcg,
    time: i64,
    previous_close: f64,
    force_zero_volume: bool,
) -> ClosedBar {
    let open = previous_close;
    let change = (rng.next_f64() - 0.5) * 0.02 * previous_close;
    let close = (open + change).max(1.0);
    let spread = 0.004 * previous_close;
    let high = open.max(close) + rng.next_f64() * spread;
    let low = (open.min(close) - rng.next_f64() * spread).max(0.5);
    let high = high.max(close).max(open);
    let low = low.min(close).min(open);
    let volume = if force_zero_volume || rng.range_usize(17) == 0 {
        0.0
    } else {
        (rng.next_f64() * 1000.0 * 10_000.0).round() / 10_000.0
    };
    ClosedBar::new(time, open, high, low, close, volume).expect("generated bar must be valid")
}

// --- numeric comparison helpers -------------------------------------------------------------

pub fn assert_close(
    expected: f64,
    actual: f64,
    relative_tolerance: f64,
    context: &str,
) -> Result<(), String> {
    if expected.is_nan() || actual.is_nan() {
        if expected.is_nan() != actual.is_nan() {
            return Err(format!(
                "{context}: NaN mismatch (expected {expected}, got {actual})"
            ));
        }
        return Ok(());
    }
    if !actual.is_finite() || !expected.is_finite() {
        return Err(format!(
            "{context}: non-finite value (expected {expected}, got {actual})"
        ));
    }
    let difference = (actual - expected).abs();
    let scale = expected.abs().max(actual.abs()).max(1.0);
    if difference > relative_tolerance * scale {
        return Err(format!(
            "{context}: expected {expected}, got {actual} (difference {difference}, tolerance {relative_tolerance})"
        ));
    }
    Ok(())
}

pub fn assert_series_close(
    expected: &[f64],
    actual: &[f64],
    relative_tolerance: f64,
    context: &str,
) -> Result<(), String> {
    if expected.len() != actual.len() {
        return Err(format!(
            "{context}: length mismatch (expected {}, got {})",
            expected.len(),
            actual.len()
        ));
    }
    for (index, (expected_value, actual_value)) in expected.iter().zip(actual).enumerate() {
        assert_close(
            *expected_value,
            *actual_value,
            relative_tolerance,
            &format!("{context}[{index}]"),
        )?;
    }
    Ok(())
}

pub fn assert_outputs_close(
    expected: &IndicatorOutput,
    actual: &IndicatorOutput,
    relative_tolerance: f64,
    context: &str,
) -> Result<(), String> {
    if expected.plots().len() != actual.plots().len() {
        return Err(format!("{context}: plot count mismatch"));
    }
    for (expected_plot, actual_plot) in expected.plots().iter().zip(actual.plots()) {
        if expected_plot.plot_id() != actual_plot.plot_id() {
            return Err(format!(
                "{context}: plot id mismatch ({} vs {})",
                expected_plot.plot_id(),
                actual_plot.plot_id()
            ));
        }
        assert_series_close(
            expected_plot.values(),
            actual_plot.values(),
            relative_tolerance,
            &format!("{context}.{}", expected_plot.plot_id()),
        )?;
    }
    Ok(())
}
