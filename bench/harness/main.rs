//! OChart benchmark harness (M0 skeleton).
//!
//! Compiled and run by `cargo xtask bench` with `rustc --edition 2024 -C opt-level=3 ...`.
//! Standard library only: the synthetic fixture generator is shared with xtask through a `#[path]`
//! module include so fixture bytes and benchmark inputs come from one implementation.

#![forbid(unsafe_code)]

#[path = "../../fixtures/generator/mod.rs"]
mod generator;

mod hardware;
mod report;
mod stats;
mod workload;

use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;

const USAGE: &str = "Usage: cargo xtask bench [--quick] [--iterations <n>] [--out-dir <dir>]

Options:
  --quick            only the 10k and 100k fixtures with fewer iterations
  --iterations <n>   override measured iterations (1..=100)
  --out-dir <dir>    report and scratch CSV directory (default: bench/out)
  -h, --help         show this help";

const DEFAULT_OUT_DIR: &str = "bench/out";
const MAX_OVERRIDE_ITERATIONS: usize = 100;

#[derive(Debug)]
struct Options {
    quick: bool,
    iterations: Option<usize>,
    out_dir: PathBuf,
    help: bool,
}

fn parse_args(args: &[String]) -> Result<Options, String> {
    let mut options = Options {
        quick: false,
        iterations: None,
        out_dir: PathBuf::from(DEFAULT_OUT_DIR),
        help: false,
    };
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--quick" => options.quick = true,
            "--help" | "-h" => options.help = true,
            "--iterations" => {
                let value = iter
                    .next()
                    .ok_or("--iterations requires a number (1..=100)")?;
                let parsed: usize = value
                    .parse()
                    .map_err(|_| format!("--iterations expects an integer, got '{value}'"))?;
                if !(1..=MAX_OVERRIDE_ITERATIONS).contains(&parsed) {
                    return Err(format!(
                        "--iterations must be between 1 and {MAX_OVERRIDE_ITERATIONS}, got {parsed}"
                    ));
                }
                options.iterations = Some(parsed);
            }
            "--out-dir" => {
                let value = iter.next().ok_or("--out-dir requires a directory path")?;
                options.out_dir = PathBuf::from(value);
            }
            other => {
                return Err(format!("unknown bench option '{other}' (run with --help)"));
            }
        }
    }
    Ok(options)
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("bench error: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), String> {
    let args: Vec<String> = env::args().skip(1).collect();
    let options = parse_args(&args)?;
    if options.help {
        println!("{USAGE}");
        return Ok(());
    }
    check_specs()?;

    fs::create_dir_all(&options.out_dir)
        .map_err(|error| format!("cannot create {}: {error}", options.out_dir.display()))?;
    let hardware = hardware::detect();
    let measurements = workload::run_all(options.quick, options.iterations, &options.out_dir)?;
    let run_info = report::RunInfo {
        timestamp_utc: report::format_utc_now(),
        hardware,
        rustc_version: env::var("OCHART_RUSTC_VERSION")
            .unwrap_or_else(|_| "unknown (run via cargo xtask bench)".to_owned()),
        build_mode: env::var("OCHART_BENCH_BUILD_MODE").unwrap_or_else(|_| default_build_mode()),
        quick: options.quick,
    };
    let markdown = report::render_markdown(&run_info, &measurements);
    let json = report::render_json(&run_info, &measurements);
    let markdown_path = options.out_dir.join("report.md");
    let json_path = options.out_dir.join("report.json");
    fs::write(&markdown_path, &markdown)
        .map_err(|error| format!("cannot write {}: {error}", markdown_path.display()))?;
    fs::write(&json_path, &json)
        .map_err(|error| format!("cannot write {}: {error}", json_path.display()))?;
    print!("{markdown}");
    println!();
    println!(
        "reports written to {} and {}",
        markdown_path.display(),
        json_path.display()
    );
    Ok(())
}

fn default_build_mode() -> String {
    if cfg!(debug_assertions) {
        "unoptimized harness (debug assertions on; build with cargo xtask bench for release flags)"
            .to_owned()
    } else {
        "optimized harness (debug assertions off; build flags not recorded, run via cargo xtask bench for full metadata)"
            .to_owned()
    }
}

/// Validates the built-in fixture specs and benchmark assumptions at startup.
fn check_specs() -> Result<(), String> {
    let mut names = BTreeSet::new();
    for spec in generator::ALL_FIXTURES {
        if spec.name.is_empty() || spec.file_name.is_empty() || spec.bars == 0 {
            return Err(format!("invalid fixture spec '{}'", spec.name));
        }
        if !names.insert(spec.name) {
            return Err(format!("duplicate fixture name '{}'", spec.name));
        }
        if spec.seed != spec.bars as u64 {
            return Err(format!(
                "fixture '{}' seed {} does not equal bar count {}",
                spec.name, spec.seed, spec.bars
            ));
        }
    }
    let generated: Vec<usize> = generator::GENERATED_FIXTURES
        .iter()
        .map(|spec| spec.bars)
        .collect();
    if generated != [10_000, 100_000, 1_000_000] {
        return Err(format!("unexpected generated fixture sizes: {generated:?}"));
    }
    // The 5m aggregation workload assumes fixtures start on a 5m epoch boundary and contain
    // complete 5m buckets; keep that assumption explicit.
    if generator::START_TIME_MS.rem_euclid(5 * generator::STEP_MS) != 0 {
        return Err("fixture start time is not aligned to a 5m boundary".to_owned());
    }
    for spec in generator::GENERATED_FIXTURES {
        if spec.bars % 5 != 0 {
            return Err(format!(
                "fixture '{}' bar count is not a multiple of 5",
                spec.name
            ));
        }
    }
    if generator::COMMITTED_FIXTURE.bars < 1 {
        return Err("committed fixture must contain at least one bar".to_owned());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|value| (*value).to_owned()).collect()
    }

    #[test]
    fn parse_args_defaults_and_flags() {
        let defaults = parse_args(&[]).expect("defaults");
        assert!(!defaults.quick);
        assert_eq!(defaults.iterations, None);
        assert_eq!(defaults.out_dir, PathBuf::from("bench/out"));
        assert!(!defaults.help);

        let custom = parse_args(&args(&[
            "--quick",
            "--iterations",
            "3",
            "--out-dir",
            "tmp-out",
        ]))
        .expect("custom options");
        assert!(custom.quick);
        assert_eq!(custom.iterations, Some(3));
        assert_eq!(custom.out_dir, PathBuf::from("tmp-out"));
        assert!(parse_args(&args(&["--help"])).expect("help").help);
    }

    #[test]
    fn parse_args_rejects_invalid_input() {
        assert!(parse_args(&args(&["--iterations"])).is_err());
        assert!(parse_args(&args(&["--iterations", "0"])).is_err());
        assert!(parse_args(&args(&["--iterations", "101"])).is_err());
        assert!(parse_args(&args(&["--iterations", "abc"])).is_err());
        assert!(parse_args(&args(&["--out-dir"])).is_err());
        assert!(parse_args(&args(&["--nope"])).is_err());
    }

    #[test]
    fn built_in_specs_pass_startup_checks() {
        check_specs().expect("specs are consistent");
    }
}
