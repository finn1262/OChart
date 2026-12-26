//! OChart command-line entry point: default desktop GUI, smoke mode, placeholder fetch, the M0
//! spike A renderer and the app-level release benchmark.
//!
//! Release builds use the Windows GUI subsystem so launching OChart without arguments never
//! opens a console window. Command-line modes call `attach_parent_console()` before producing
//! any output so `--version`, `--help`, `--smoke`, `--bench-app`, `fetch` and `spike-a` print to
//! the invoking PowerShell/cmd console (or keep working through redirected pipes/files).
//! Debug builds stay console-subsystem executables for tests and CI.

#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
#![forbid(unsafe_code)]

use std::ffi::OsString;
use std::path::PathBuf;
use std::process::ExitCode;

use ochart::cli::{self, BenchAppArgs, Command, FetchArgs, SmokeArgs, SpikeAArgs};
use ochart::fetch::{fetch_placeholder, render_csv};
use ochart::gfx_loop::{SmokeOptions, run_gui, run_smoke};
use ochart::spike_a::run_spike_a;
use ochart::state::APP_VERSION;

fn main() -> ExitCode {
    // Cold-start measurement reference for `--bench-app` (first statement of the process).
    ochart::bench_app::mark_process_start();
    let raw_args: Vec<OsString> = std::env::args_os().skip(1).collect();
    // GUI-subsystem release builds have no console by default: attach to the parent console for
    // every non-empty argument list before any output. No-argument launches stay detached.
    if !raw_args.is_empty() {
        ochart_platform_windows::attach_parent_console();
    }
    // Local-only crash logs under %LOCALAPPDATA%\OChart\logs (never uploaded).
    ochart::crashlog::install_default_panic_hook();
    match run_os(raw_args) {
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
        Command::BenchApp(args) => run_bench_app_command(&args),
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

fn run_bench_app_command(args: &BenchAppArgs) -> Result<(), String> {
    let report = ochart::bench_app::run_bench_app(args)?;
    for line in report.lines() {
        println!("{line}");
    }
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
