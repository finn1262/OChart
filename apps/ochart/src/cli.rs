//! Command-line parsing for the M0 placeholder fetch command.

use std::fmt;

use ochart_adapters::PLACEHOLDER_MAX_BARS;
use ochart_core::{SeriesKey, Timeframe};

/// Parsed command-line action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    /// Print usage help.
    Help,
    /// Fetch bars from a data source and print CSV.
    Fetch(FetchArgs),
}

/// Arguments for the `fetch` command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchArgs {
    source: String,
    series: SeriesKey,
    bars: usize,
    end_time: Option<i64>,
}

impl FetchArgs {
    /// Requested data source identifier.
    pub fn source(&self) -> &str {
        &self.source
    }

    /// Requested series key.
    pub const fn series(&self) -> &SeriesKey {
        &self.series
    }

    /// Number of closed bars to request.
    pub const fn bars(&self) -> usize {
        self.bars
    }

    /// Optional as-of cutoff instant in UTC epoch milliseconds.
    pub const fn end_time(&self) -> Option<i64> {
        self.end_time
    }
}

/// Error returned when command-line arguments are invalid.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliError {
    message: String,
}

impl CliError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }

    /// The human-readable error message.
    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for CliError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for CliError {}

/// Returns the command-line help text.
pub const fn help_text() -> &'static str {
    "ochart - native charting workstation for Windows (M0 CLI placeholder)

USAGE:
    ochart fetch [OPTIONS]
    ochart --help

FETCH OPTIONS:
    --source <id>        Data source identifier (only: placeholder) [default: placeholder]
    --venue <name>       Venue identifier [default: DEMO]
    --symbol <name>      Symbol identifier [default: BTCUSD]
    --timeframe <tf>     One of: 1m, 5m, 15m, 30m, 1h, 4h, 1d, 1w [default: 1m]
    --bars <count>       Closed history bars, 0..=100000 [default: 120]
    --end-time-ms <ms>   As-of cutoff in UTC epoch milliseconds [default: 2026-01-01T00:00:00Z]
    -h, --help           Show this help

OUTPUT:
    CSV to stdout: time,open,high,low,close,volume,state
    Closed history rows are followed by one provisional forming row.
"
}

/// Parses command-line arguments (without the executable name).
pub fn parse_args(args: impl IntoIterator<Item = String>) -> Result<Command, CliError> {
    let args: Vec<String> = args.into_iter().collect();
    let Some(first) = args.first() else {
        return Err(CliError::new("missing command; run 'ochart --help'"));
    };
    if first == "-h" || first == "--help" || first == "help" {
        return Ok(Command::Help);
    }
    if first != "fetch" {
        return Err(CliError::new(format!(
            "unknown command '{first}'; expected 'fetch' (run 'ochart --help')"
        )));
    }

    let mut source = String::from("placeholder");
    let mut venue = String::from("DEMO");
    let mut symbol = String::from("BTCUSD");
    let mut timeframe = Timeframe::M1;
    let mut bars = 120usize;
    let mut end_time = None;

    let mut index = 1usize;
    while index < args.len() {
        let flag = args[index].as_str();
        if flag == "-h" || flag == "--help" {
            return Ok(Command::Help);
        }
        let value = args
            .get(index + 1)
            .ok_or_else(|| CliError::new(format!("option '{flag}' requires a value")))?;
        match flag {
            "--source" => source = value.clone(),
            "--venue" => venue = value.clone(),
            "--symbol" => symbol = value.clone(),
            "--timeframe" => {
                timeframe = value
                    .parse::<Timeframe>()
                    .map_err(|error| CliError::new(error.to_string()))?;
            }
            "--bars" => {
                let parsed = value.parse::<usize>().map_err(|_| {
                    CliError::new(format!(
                        "invalid value '{value}' for --bars: expected a non-negative integer"
                    ))
                })?;
                if parsed > PLACEHOLDER_MAX_BARS {
                    return Err(CliError::new(format!(
                        "--bars must be between 0 and {PLACEHOLDER_MAX_BARS}, got {parsed}"
                    )));
                }
                bars = parsed;
            }
            "--end-time-ms" => {
                end_time = Some(value.parse::<i64>().map_err(|_| {
                    CliError::new(format!("invalid value '{value}' for --end-time-ms: expected a UTC epoch-millisecond integer"))
                })?);
            }
            other => {
                return Err(CliError::new(format!(
                    "unknown option '{other}'; run 'ochart fetch --help'"
                )));
            }
        }
        index += 2;
    }

    let series = SeriesKey::new(venue, symbol, timeframe)
        .map_err(|error| CliError::new(error.to_string()))?;
    Ok(Command::Fetch(FetchArgs {
        source,
        series,
        bars,
        end_time,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Command, CliError> {
        parse_args(args.iter().map(|value| (*value).to_owned()))
    }

    #[test]
    fn fetch_defaults_match_documentation() {
        let Command::Fetch(args) = parse(&["fetch"]).expect("defaults parse") else {
            panic!("expected fetch command");
        };
        assert_eq!(args.source(), "placeholder");
        assert_eq!(args.series().venue(), "DEMO");
        assert_eq!(args.series().symbol(), "BTCUSD");
        assert_eq!(args.series().timeframe(), Timeframe::M1);
        assert_eq!(args.bars(), 120);
        assert_eq!(args.end_time(), None);
    }

    #[test]
    fn fetch_options_are_applied() {
        let Command::Fetch(args) = parse(&[
            "fetch",
            "--source",
            "placeholder",
            "--venue",
            "BINANCE",
            "--symbol",
            "ETHUSDT",
            "--timeframe",
            "4h",
            "--bars",
            "42",
            "--end-time-ms",
            "1767225600000",
        ])
        .expect("options parse") else {
            panic!("expected fetch command");
        };
        assert_eq!(args.series().venue(), "BINANCE");
        assert_eq!(args.series().symbol(), "ETHUSDT");
        assert_eq!(args.series().timeframe(), Timeframe::H4);
        assert_eq!(args.bars(), 42);
        assert_eq!(args.end_time(), Some(1_767_225_600_000));
    }

    #[test]
    fn help_is_available_at_top_level_and_subcommand() {
        assert_eq!(parse(&["--help"]), Ok(Command::Help));
        assert_eq!(parse(&["fetch", "--help"]), Ok(Command::Help));
        assert!(help_text().contains("ochart fetch [OPTIONS]"));
    }

    #[test]
    fn invalid_commands_and_options_are_rejected() {
        assert!(parse(&[]).is_err());
        assert!(parse(&["serve"]).is_err());
        assert!(parse(&["fetch", "--bogus", "1"]).is_err());
        assert!(parse(&["fetch", "--bars"]).is_err());
        assert!(parse(&["fetch", "--bars", "-1"]).is_err());
        assert!(parse(&["fetch", "--bars", "100001"]).is_err());
        assert!(parse(&["fetch", "--bars", "100000"]).is_ok());
        assert!(parse(&["fetch", "--timeframe", "2h"]).is_err());
        assert!(parse(&["fetch", "--symbol", "BAD SYMBOL"]).is_err());
        assert!(parse(&["fetch", "--end-time-ms", "soon"]).is_err());
    }
}
