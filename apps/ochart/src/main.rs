//! OChart command-line entry point: default desktop GUI, smoke mode, placeholder fetch and the
//! M0 spike A renderer.

#![forbid(unsafe_code)]

use std::ffi::OsString;
use std::path::PathBuf;
use std::process::ExitCode;

use ochart::cli::{self, Command, FetchArgs, SmokeArgs, SpikeAArgs};
use ochart::fetch::{fetch_placeholder, render_csv};
use ochart::gfx_loop::{SmokeOptions, run_gui, run_smoke};
use ochart::spike_a::run_spike_a;
use ochart::state::APP_VERSION;

fn main() -> ExitCode {
    // Local-only crash logs under %LOCALAPPDATA%\OChart\logs (never uploaded).
    ochart::crashlog::install_default_panic_hook();
    match run_os(std::env::args_os().skip(1)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            ochart::crashlog::record_error_default("startup", &message);
            eprintln!("ochart: {message}");
            ExitCode::FAILURE
        }
    }
}

fn run_os(args: impl IntoIterator<Item = OsString>) -> Result<(), String> {
    let mut strings = Vec::new();
    for arg in args {
        match arg.into_string() {
            Ok(value) => strings.push(value),
            Err(_) => return Err("command-line arguments must be valid Unicode".to_owned()),
        }
    }
    run(strings)
}

fn run(args: impl IntoIterator<Item = String>) -> Result<(), String> {
    match cli::parse_args(args).map_err(|error| error.to_string())? {
        Command::Help => {
            print!("{}", cli::help_text());
            Ok(())
        }
        Command::Version => {
            println!("OChart {APP_VERSION}");
            Ok(())
        }
        Command::Gui => run_gui(),
        Command::Smoke(args) => run_smoke_command(&args),
        Command::Fetch(args) => run_fetch(&args),
        Command::SpikeA(args) => run_spike(&args),
    }
}

fn run_smoke_command(args: &SmokeArgs) -> Result<(), String> {
    let options = SmokeOptions {
        frames: args.frames(),
        screenshot: args.screenshot().map(PathBuf::from),
        size: (args.width(), args.height()),
    };
    let report = run_smoke(&options)?;
    println!("{}", report.marker_line());
    Ok(())
}

fn run_fetch(args: &FetchArgs) -> Result<(), String> {
    if args.source() != "placeholder" {
        return Err(format!(
            "unsupported source '{}'; only 'placeholder' is available in M0",
            args.source()
        ));
    }
    let outcome = fetch_placeholder(args.series().clone(), args.bars(), args.end_time())
        .map_err(|error| format!("fetch failed: {error}"))?;
    print!("{}", render_csv(&outcome));
    Ok(())
}

fn run_spike(args: &SpikeAArgs) -> Result<(), String> {
    run_spike_a(args).map_err(|error| format!("spike-a failed: {error}"))
}
