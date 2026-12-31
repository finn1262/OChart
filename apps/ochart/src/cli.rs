//! Command-line parsing: default desktop GUI, `--smoke`, `fetch`, `spike-a`, help and version.

use std::fmt;

use ochart_adapters::PLACEHOLDER_MAX_BARS;
use ochart_core::{SeriesKey, Timeframe};

const MAX_BENCHMARK_FRAMES: usize = 1_000_000;
const MIN_WINDOW_WIDTH: u32 = 320;
const MIN_WINDOW_HEIGHT: u32 = 240;
const MAX_WINDOW_SIDE: u32 = 8192;
const DEFAULT_SMOKE_FRAMES: usize = 30;

/// Parsed command-line action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    /// Print usage help.
    Help,
    /// Print the application version.
    Version,
    /// Launch the native desktop GUI (default when no arguments are given).
    Gui,
    /// Open the real window, render demo frames, optionally save a screenshot and exit.
    Smoke(SmokeArgs),
    /// Fetch bars from a data source and print CSV.
    Fetch(FetchArgs),
    /// Run the M0 spike A Direct3D 11 candle renderer.
    SpikeA(SpikeAArgs),
    /// Run the app-level release benchmark (real window + Direct3D 11 + full App).
    BenchApp(BenchAppArgs),
}

/// Arguments for `ochart --smoke`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SmokeArgs {
    frames: usize,
    screenshot: Option<String>,
    width: u32,
    height: u32,
}

impl SmokeArgs {
    /// Number of frames rendered after demo data is ready.
    pub const fn frames(&self) -> usize {
        self.frames
    }

    /// Optional PNG output path for the last rendered frame.
    pub fn screenshot(&self) -> Option<&str> {
        self.screenshot.as_deref()
    }

    /// Requested client width in physical pixels.
    pub const fn width(&self) -> u32 {
        self.width
    }

    /// Requested client height in physical pixels.
    pub const fn height(&self) -> u32 {
        self.height
    }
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

/// Arguments for the `spike-a` Direct3D 11 100k-candle feasibility spike.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpikeAArgs {
    benchmark: bool,
    frames: usize,
    width: u32,
    height: u32,
    vsync: bool,
    simulate_device_loss_at: Option<usize>,
}

impl SpikeAArgs {
    /// Whether to run the fixed-length automatic pan/zoom benchmark and exit.
    pub const fn benchmark(&self) -> bool {
        self.benchmark
    }

    /// Number of frames for benchmark mode.
    pub const fn frames(&self) -> usize {
        self.frames
    }

    /// Client width in physical pixels.
    pub const fn width(&self) -> u32 {
        self.width
    }

    /// Client height in physical pixels.
    pub const fn height(&self) -> u32 {
        self.height
    }

    /// Whether benchmark mode presents with vsync (sync interval 1) instead of uncapped.
    pub const fn vsync(&self) -> bool {
        self.vsync
    }

    /// Zero-based frame index at which to simulate device loss by rebuilding the renderer.
    pub const fn simulate_device_loss_at(&self) -> Option<usize> {
        self.simulate_device_loss_at
    }
}

/// Arguments for `ochart --bench-app`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BenchAppArgs {
    bars: usize,
    panes: usize,
    frames: usize,
    width: u32,
    height: u32,
    vsync: bool,
    screenshot: Option<String>,
}

impl BenchAppArgs {
    /// Closed demo bars loaded per visible pane (default 100000 for one pane, 10000 for four).
    pub const fn bars(&self) -> usize {
        self.bars
    }

    /// Number of visible panes: `1` (single chart) or `4` (four-pane grid).
    pub const fn panes(&self) -> usize {
        self.panes
    }

    /// Measured frame count (warm-up frames are additional).
    pub const fn frames(&self) -> usize {
        self.frames
    }

    /// Window client width in physical pixels.
    pub const fn width(&self) -> u32 {
        self.width
    }

    /// Window client height in physical pixels.
    pub const fn height(&self) -> u32 {
        self.height
    }

    /// Whether frames present with vsync (sync interval 1) instead of uncapped (0).
    pub const fn vsync(&self) -> bool {
        self.vsync
    }

    /// Optional PNG path for the final frame (captured before the GPU-completion readback).
    pub fn screenshot(&self) -> Option<&str> {
        self.screenshot.as_deref()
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
    "ochart - native charting workstation for Windows

USAGE:
    ochart                       Launch the desktop app (GUI shell with demo chart)
    ochart --smoke [OPTIONS]     Open the real window, render N frames and exit 0
    ochart fetch [OPTIONS]       Fetch bars and print CSV (placeholder fetcher)
    ochart spike-a [OPTIONS]     M0 Direct3D 11 100k-candle renderer spike
    ochart --bench-app [OPTIONS] App-level release benchmark (App + D3D11 + demo data)
    ochart --version             Print the version
    ochart --help                Show this help

SMOKE OPTIONS:
    --frames <count>       Frames to render after demo data is loaded [default: 30]
    --screenshot <path>    Save the last rendered frame as PNG
    --size <WxH>           Client size in pixels [default: 1440x900]
    -h, --help             Show this help

FETCH OPTIONS:
    --source <id>        Data source identifier (only: placeholder) [default: placeholder]
    --venue <name>       Venue identifier [default: DEMO]
    --symbol <name>      Symbol identifier [default: BTCUSD]
    --timeframe <tf>     Any supported Timeframe code, e.g. 1s, 5m, 2h, 1d, 3M [default: 1m]
                         (tick <N>T and range <N>R bars need a live venue trade feed and are not fetchable here)
    --bars <count>       Closed history bars, 0..=100000 [default: 120]
    --end-time-ms <ms>   As-of cutoff in UTC epoch milliseconds [default: 2026-01-01T00:00:00Z]
    -h, --help           Show this help

SPIKE-A OPTIONS (Direct3D 11 100k-candle renderer):
    --benchmark          Run auto pan/zoom frames, print timings and exit
                         [defaults: 1920x1080, uncapped Present with GPU event sync]
    --frames <count>     Benchmark frame count, 1..=1000000 [default: 300]
    --size <WxH>         Window client size in pixels, 320x240..=8192x8192
                         [default: 1440x900 interactive, 1920x1080 benchmark]
    --vsync              Use Present sync interval 1 (vsync) in benchmark mode
    --simulate-device-loss-at <frame>
                         Rebuild device, swap chain and pipelines at zero-based frame index
    -h, --help           Show this help

BENCH-APP OPTIONS (app-level release benchmark):
    --bars <count>       Demo closed bars per pane, 1..=1000000
                         [default: 100000 with 1 pane, 10000 with 4 panes]
    --panes <1|4>        Single chart or four-pane grid [default: 1]
    --frames <count>     Measured pan/zoom frames after warm-up, 1..=1000000 [default: 240]
    --size <WxH>         Window client size in pixels [default: 1920x1080]
    --vsync              Present with sync interval 1 (default: uncapped sync interval 0)
    --screenshot <path>  Save the final frame before the GPU-completion readback
    -h, --help           Show this help

OUTPUT:
    --smoke: prints `OCHART_SMOKE_OK frames=N size=WxH ...` after rendering; exit code 0.
    --bench-app: prints `OCHART_BENCH_APP_OK ...` with p50/p95/p99/max timings, working set
           and cold-start milliseconds.
    Command-line modes print to the parent console in release builds; no-argument launches
    open the desktop GUI without a console window.
    fetch: CSV to stdout: time,open,high,low,close,volume,state
           Closed history rows are followed by one provisional forming row.
    spike-a: interactive window until Esc/close, or benchmark timing report on stdout.
"
}

/// Parses command-line arguments (without the executable name).
pub fn parse_args(args: impl IntoIterator<Item = String>) -> Result<Command, CliError> {
    let args: Vec<String> = args.into_iter().collect();
    let Some(first) = args.first() else {
        return Ok(Command::Gui);
    };
    match first.as_str() {
        "-h" | "--help" | "help" => Ok(Command::Help),
        "-V" | "--version" | "version" => Ok(Command::Version),
        "--smoke" => parse_smoke(&args),
        "gui" => Ok(Command::Gui),
        "fetch" => parse_fetch(&args),
        "spike-a" => parse_spike_a(&args),
        "--bench-app" => parse_bench_app(&args),
        other if other.starts_with('-') => Err(CliError::new(format!(
            "unknown option '{other}'; run 'ochart --help'"
        ))),
        other => Err(CliError::new(format!(
            "unknown command '{other}'; run 'ochart --help'"
        ))),
    }
}

fn parse_smoke(args: &[String]) -> Result<Command, CliError> {
    let mut frames = DEFAULT_SMOKE_FRAMES;
    let mut screenshot = None;
    let mut size = (1440u32, 900u32);
    let mut index = 1usize;
    while index < args.len() {
        let flag = args[index].as_str();
        match flag {
            "-h" | "--help" => return Ok(Command::Help),
            "--frames" => {
                let value = option_value(args, index, flag)?;
                let parsed = value.parse::<usize>().map_err(|_| {
                    CliError::new(format!(
                        "invalid value '{value}' for --frames: expected a positive integer"
                    ))
                })?;
                if parsed == 0 || parsed > MAX_BENCHMARK_FRAMES {
                    return Err(CliError::new(format!(
                        "--frames must be between 1 and {MAX_BENCHMARK_FRAMES}, got {parsed}"
                    )));
                }
                frames = parsed;
                index += 2;
            }
            "--screenshot" => {
                let value = option_value(args, index, flag)?;
                if value.trim().is_empty() {
                    return Err(CliError::new("--screenshot path must not be empty"));
                }
                screenshot = Some(value.to_owned());
                index += 2;
            }
            "--size" => {
                let value = option_value(args, index, flag)?;
                size = parse_size(value)?;
                index += 2;
            }
            other => {
                return Err(CliError::new(format!(
                    "unknown option '{other}' for --smoke; run 'ochart --help'"
                )));
            }
        }
    }
    Ok(Command::Smoke(SmokeArgs {
        frames,
        screenshot,
        width: size.0,
        height: size.1,
    }))
}

fn parse_fetch(args: &[String]) -> Result<Command, CliError> {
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
                let parsed = value
                    .parse::<Timeframe>()
                    .map_err(|error| CliError::new(error.to_string()))?;
                if parsed.is_trade_defined() {
                    return Err(CliError::new(format!(
                        "timeframe '{value}': tick and range bars need a live venue trade feed; the offline fetch command only supports time timeframes"
                    )));
                }
                timeframe = parsed;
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

fn parse_spike_a(args: &[String]) -> Result<Command, CliError> {
    let mut benchmark = false;
    let mut frames: Option<usize> = None;
    let mut size: Option<(u32, u32)> = None;
    let mut vsync = false;
    let mut simulate_device_loss_at = None;

    let mut index = 1usize;
    while index < args.len() {
        let flag = args[index].as_str();
        match flag {
            "-h" | "--help" => return Ok(Command::Help),
            "--benchmark" => {
                benchmark = true;
                index += 1;
            }
            "--vsync" => {
                vsync = true;
                index += 1;
            }
            "--frames" => {
                let value = option_value(args, index, flag)?;
                let parsed = value.parse::<usize>().map_err(|_| {
                    CliError::new(format!(
                        "invalid value '{value}' for --frames: expected a positive integer"
                    ))
                })?;
                if parsed == 0 || parsed > MAX_BENCHMARK_FRAMES {
                    return Err(CliError::new(format!(
                        "--frames must be between 1 and {MAX_BENCHMARK_FRAMES}, got {parsed}"
                    )));
                }
                frames = Some(parsed);
                index += 2;
            }
            "--size" => {
                let value = option_value(args, index, flag)?;
                size = Some(parse_size(value)?);
                index += 2;
            }
            "--simulate-device-loss-at" => {
                let value = option_value(args, index, flag)?;
                let parsed = value.parse::<usize>().map_err(|_| {
                    CliError::new(format!(
                        "invalid value '{value}' for --simulate-device-loss-at: expected a non-negative integer"
                    ))
                })?;
                if parsed > MAX_BENCHMARK_FRAMES {
                    return Err(CliError::new(format!(
                        "--simulate-device-loss-at must be at most {MAX_BENCHMARK_FRAMES}"
                    )));
                }
                simulate_device_loss_at = Some(parsed);
                index += 2;
            }
            other => {
                return Err(CliError::new(format!(
                    "unknown option '{other}' for spike-a; run 'ochart --help'"
                )));
            }
        }
    }

    let frames = frames.unwrap_or(300);
    if let Some(at) = simulate_device_loss_at
        && benchmark
        && at >= frames
    {
        return Err(CliError::new(format!(
            "--simulate-device-loss-at must be less than --frames ({frames}), got {at}"
        )));
    }
    let (width, height) = match size {
        Some(size) => size,
        None if benchmark => (1920, 1080),
        None => (1440, 900),
    };
    Ok(Command::SpikeA(SpikeAArgs {
        benchmark,
        frames,
        width,
        height,
        vsync,
        simulate_device_loss_at,
    }))
}

fn parse_bench_app(args: &[String]) -> Result<Command, CliError> {
    let mut bars: Option<usize> = None;
    let mut panes = 1usize;
    let mut frames = 240usize;
    let mut size = (1920u32, 1080u32);
    let mut vsync = false;
    let mut screenshot = None;
    let mut index = 1usize;
    while index < args.len() {
        let flag = args[index].as_str();
        match flag {
            "-h" | "--help" => return Ok(Command::Help),
            "--vsync" => {
                vsync = true;
                index += 1;
            }
            "--bars" => {
                let value = option_value(args, index, flag)?;
                let parsed = value.parse::<usize>().map_err(|_| {
                    CliError::new(format!(
                        "invalid value '{value}' for --bars: expected a positive integer"
                    ))
                })?;
                if parsed == 0 || parsed > MAX_BENCHMARK_FRAMES {
                    return Err(CliError::new(format!(
                        "--bars must be between 1 and {MAX_BENCHMARK_FRAMES}, got {parsed}"
                    )));
                }
                bars = Some(parsed);
                index += 2;
            }
            "--panes" => {
                let value = option_value(args, index, flag)?;
                panes = match value {
                    "1" => 1,
                    "4" => 4,
                    other => {
                        return Err(CliError::new(format!(
                            "invalid value '{other}' for --panes: expected 1 or 4"
                        )));
                    }
                };
                index += 2;
            }
            "--frames" => {
                let value = option_value(args, index, flag)?;
                let parsed = value.parse::<usize>().map_err(|_| {
                    CliError::new(format!(
                        "invalid value '{value}' for --frames: expected a positive integer"
                    ))
                })?;
                if parsed == 0 || parsed > MAX_BENCHMARK_FRAMES {
                    return Err(CliError::new(format!(
                        "--frames must be between 1 and {MAX_BENCHMARK_FRAMES}, got {parsed}"
                    )));
                }
                frames = parsed;
                index += 2;
            }
            "--size" => {
                let value = option_value(args, index, flag)?;
                size = parse_size(value)?;
                index += 2;
            }
            "--screenshot" => {
                let value = option_value(args, index, flag)?;
                if value.trim().is_empty() {
                    return Err(CliError::new("--screenshot path must not be empty"));
                }
                screenshot = Some(value.to_owned());
                index += 2;
            }
            other => {
                return Err(CliError::new(format!(
                    "unknown option '{other}' for --bench-app; run 'ochart --help'"
                )));
            }
        }
    }
    let bars = bars.unwrap_or(if panes == 4 { 10_000 } else { 100_000 });
    Ok(Command::BenchApp(BenchAppArgs {
        bars,
        panes,
        frames,
        width: size.0,
        height: size.1,
        vsync,
        screenshot,
    }))
}

fn option_value<'a>(args: &'a [String], index: usize, flag: &str) -> Result<&'a str, CliError> {
    args.get(index + 1)
        .map(String::as_str)
        .ok_or_else(|| CliError::new(format!("option '{flag}' requires a value")))
}

fn parse_size(value: &str) -> Result<(u32, u32), CliError> {
    let (width_text, height_text) = value.split_once(['x', 'X']).ok_or_else(|| {
        CliError::new(format!(
            "invalid value '{value}' for --size: expected WIDTHxHEIGHT"
        ))
    })?;
    let width = width_text.parse::<u32>().map_err(|_| {
        CliError::new(format!(
            "invalid width in '{value}' for --size: expected WIDTHxHEIGHT"
        ))
    })?;
    let height = height_text.parse::<u32>().map_err(|_| {
        CliError::new(format!(
            "invalid height in '{value}' for --size: expected WIDTHxHEIGHT"
        ))
    })?;
    if !(MIN_WINDOW_WIDTH..=MAX_WINDOW_SIDE).contains(&width)
        || !(MIN_WINDOW_HEIGHT..=MAX_WINDOW_SIDE).contains(&height)
    {
        return Err(CliError::new(format!(
            "--size must be between {MIN_WINDOW_WIDTH}x{MIN_WINDOW_HEIGHT} and {MAX_WINDOW_SIDE}x{MAX_WINDOW_SIDE}, got {value}"
        )));
    }
    Ok((width, height))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Command, CliError> {
        parse_args(args.iter().map(|value| (*value).to_owned()))
    }

    #[test]
    fn no_args_launches_gui_and_version_prints_version() {
        assert_eq!(parse(&[]), Ok(Command::Gui));
        assert_eq!(parse(&["gui"]), Ok(Command::Gui));
        assert_eq!(parse(&["--version"]), Ok(Command::Version));
        assert_eq!(parse(&["-V"]), Ok(Command::Version));
    }

    #[test]
    fn smoke_defaults_and_options_parse() {
        let Command::Smoke(defaults) = parse(&["--smoke"]).expect("smoke parses") else {
            panic!("expected smoke");
        };
        assert_eq!(defaults.frames(), 30);
        assert_eq!(defaults.screenshot(), None);
        assert_eq!((defaults.width(), defaults.height()), (1440, 900));

        let Command::Smoke(args) = parse(&[
            "--smoke",
            "--frames",
            "12",
            "--screenshot",
            "C:\\temp\\shot.png",
            "--size",
            "1280x720",
        ])
        .expect("smoke options") else {
            panic!("expected smoke");
        };
        assert_eq!(args.frames(), 12);
        assert_eq!(args.screenshot(), Some("C:\\temp\\shot.png"));
        assert_eq!((args.width(), args.height()), (1280, 720));

        assert!(parse(&["--smoke", "--frames", "0"]).is_err());
        assert!(parse(&["--smoke", "--frames"]).is_err());
        assert!(parse(&["--smoke", "--screenshot"]).is_err());
        assert!(parse(&["--smoke", "--bogus"]).is_err());
        assert!(parse(&["--smoke", "--help"]).is_ok());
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
        assert_eq!(parse(&["spike-a", "--help"]), Ok(Command::Help));
        assert!(help_text().contains("ochart --smoke [OPTIONS]"));
        assert!(help_text().contains("ochart fetch [OPTIONS]"));
        assert!(help_text().contains("ochart spike-a [OPTIONS]"));
    }

    #[test]
    fn invalid_commands_and_options_are_rejected() {
        assert!(parse(&["serve"]).is_err());
        assert!(parse(&["--bogus"]).is_err());
        assert!(parse(&["fetch", "--bogus", "1"]).is_err());
        assert!(parse(&["fetch", "--bars"]).is_err());
        assert!(parse(&["fetch", "--bars", "-1"]).is_err());
        assert!(parse(&["fetch", "--bars", "100001"]).is_err());
        assert!(parse(&["fetch", "--bars", "100000"]).is_ok());
        assert!(parse(&["fetch", "--timeframe", "2h"]).is_ok());
        assert!(parse(&["fetch", "--timeframe", "2x"]).is_err());
        let range_error =
            parse(&["fetch", "--timeframe", "10R"]).expect_err("offline fetch rejects range");
        assert!(range_error.message().contains("live venue trade feed"));
        let tick_error =
            parse(&["fetch", "--timeframe", "10T"]).expect_err("offline fetch rejects tick");
        assert!(
            tick_error.message().contains("live venue trade feed"),
            "{}",
            tick_error.message()
        );
        assert!(parse(&["fetch", "--symbol", "BAD SYMBOL"]).is_err());
        assert!(parse(&["fetch", "--end-time-ms", "soon"]).is_err());
    }

    #[test]
    fn spike_a_defaults_are_interactive_and_1080p_in_benchmark() {
        let Command::SpikeA(interactive) = parse(&["spike-a"]).expect("interactive parses") else {
            panic!("expected spike-a");
        };
        assert!(!interactive.benchmark());
        assert_eq!((interactive.width(), interactive.height()), (1440, 900));
        assert_eq!(interactive.frames(), 300);
        assert!(!interactive.vsync());
        assert_eq!(interactive.simulate_device_loss_at(), None);

        let Command::SpikeA(benchmark) =
            parse(&["spike-a", "--benchmark"]).expect("benchmark parses")
        else {
            panic!("expected spike-a");
        };
        assert!(benchmark.benchmark());
        assert_eq!((benchmark.width(), benchmark.height()), (1920, 1080));
    }

    #[test]
    fn spike_a_options_are_applied_and_validated() {
        let Command::SpikeA(args) = parse(&[
            "spike-a",
            "--benchmark",
            "--frames",
            "90",
            "--size",
            "1600x900",
            "--vsync",
            "--simulate-device-loss-at",
            "30",
        ])
        .expect("options parse") else {
            panic!("expected spike-a");
        };
        assert!(args.benchmark());
        assert_eq!(args.frames(), 90);
        assert_eq!((args.width(), args.height()), (1600, 900));
        assert!(args.vsync());
        assert_eq!(args.simulate_device_loss_at(), Some(30));

        assert!(parse(&["spike-a", "--frames", "0"]).is_err());
        assert!(parse(&["spike-a", "--frames"]).is_err());
        assert!(parse(&["spike-a", "--size", "100x100"]).is_err());
        assert!(parse(&["spike-a", "--size", "wide"]).is_err());
        assert!(parse(&["spike-a", "--size", "1920x"]).is_err());
        assert!(
            parse(&[
                "spike-a",
                "--benchmark",
                "--frames",
                "10",
                "--simulate-device-loss-at",
                "10"
            ])
            .is_err()
        );
        assert!(parse(&["spike-a", "--bogus"]).is_err());
    }

    #[test]
    fn bench_app_defaults_and_options_parse() {
        let Command::BenchApp(one) = parse(&["--bench-app"]).expect("defaults parse") else {
            panic!("expected bench-app");
        };
        assert_eq!(one.panes(), 1);
        assert_eq!(one.bars(), 100_000);
        assert_eq!(one.frames(), 240);
        assert_eq!((one.width(), one.height()), (1920, 1080));
        assert!(!one.vsync());
        assert_eq!(one.screenshot(), None);

        let Command::BenchApp(four) =
            parse(&["--bench-app", "--panes", "4"]).expect("four panes parse")
        else {
            panic!("expected bench-app");
        };
        assert_eq!(four.panes(), 4);
        assert_eq!(four.bars(), 10_000);

        let Command::BenchApp(args) = parse(&[
            "--bench-app",
            "--bars",
            "2500",
            "--panes",
            "4",
            "--frames",
            "120",
            "--size",
            "1600x900",
            "--vsync",
            "--screenshot",
            "bench.png",
        ])
        .expect("options parse") else {
            panic!("expected bench-app");
        };
        assert_eq!(args.bars(), 2500);
        assert_eq!(args.panes(), 4);
        assert_eq!(args.frames(), 120);
        assert_eq!((args.width(), args.height()), (1600, 900));
        assert!(args.vsync());
        assert_eq!(args.screenshot(), Some("bench.png"));

        assert!(parse(&["--bench-app", "--panes", "2"]).is_err());
        assert!(parse(&["--bench-app", "--bars", "0"]).is_err());
        assert!(parse(&["--bench-app", "--frames", "0"]).is_err());
        assert!(parse(&["--bench-app", "--size", "10x10"]).is_err());
        assert!(parse(&["--bench-app", "--bogus"]).is_err());
        assert_eq!(parse(&["--bench-app", "--help"]), Ok(Command::Help));
        assert!(help_text().contains("ochart --bench-app [OPTIONS]"));
    }
}
