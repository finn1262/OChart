//! Repository automation and quality gates for OChart.
//!
//! Run through the cargo alias: cargo xtask <command>.

#![forbid(unsafe_code)]

use std::env;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

mod bench;
mod boundary;
#[path = "../../fixtures/generator/mod.rs"]
mod fixture_gen;
mod fixtures;
mod package;

fn main() -> ExitCode {
    let mut args = env::args().skip(1);
    let command = args.next().unwrap_or_else(|| "help".to_owned());
    let rest: Vec<String> = args.collect();
    let root = workspace_root();
    match run(&command, &rest, &root) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("xtask error: {error}");
            ExitCode::FAILURE
        }
    }
}

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."))
}

fn run(command: &str, args: &[String], root: &Path) -> Result<(), String> {
    match command {
        "check" => check(root),
        "build" => run_tool(
            root,
            "cargo",
            &["build", "--workspace", "--release", "--locked"],
        ),
        "test-ui" => {
            println!("xtask test-ui: placeholder - headless UI tests arrive in M1");
            Ok(())
        }
        "fixtures" => fixtures::run(root, args),
        "bench" => bench::run(root, args),
        "package" => package::run(root, args),
        "verify" => {
            check(root)?;
            run("build", &[], root)?;
            run("test-ui", &[], root)?;
            run("package", &[], root)
        }
        "help" | "-h" | "--help" => {
            print_help();
            Ok(())
        }
        other => Err(format!("unknown command '{other}'; run 'cargo xtask help'")),
    }
}

fn check(root: &Path) -> Result<(), String> {
    run_tool(root, "cargo", &["fmt", "--all", "--", "--check"])?;
    run_tool(
        root,
        "cargo",
        &[
            "clippy",
            "--workspace",
            "--all-targets",
            "--locked",
            "--",
            "-D",
            "warnings",
        ],
    )?;
    run_tool(root, "cargo", &["test", "--workspace", "--locked"])?;
    boundary::check(root)?;
    run_tool(root, "cargo", &["deny", "check"])?;
    run_tool(
        root,
        "gitleaks",
        &[
            "detect",
            "--no-git",
            "--source",
            ".",
            "--config",
            ".gitleaks.toml",
            "--redact",
            "--no-banner",
            "--exit-code",
            "1",
        ],
    )?;
    println!("xtask check: all gates passed");
    Ok(())
}

fn run_tool(root: &Path, program: &str, args: &[&str]) -> Result<(), String> {
    println!("==> {program} {}", args.join(" "));
    let status = Command::new(program)
        .args(args)
        .current_dir(root)
        .status()
        .map_err(|error| {
            format!("failed to start '{program}': {error} (is it installed and on PATH?)")
        })?;
    if status.success() {
        Ok(())
    } else {
        Err(format!(
            "command failed with {status}: {program} {}",
            args.join(" ")
        ))
    }
}

fn print_help() {
    println!(
        "Usage: cargo xtask <command>

Commands:
  check     fmt, clippy -D warnings, tests, cargo metadata + source boundary check, cargo deny, gitleaks
  build     release build of the workspace
  test-ui   app-level headless UI/engine snapshot tests (placeholder until the app shell merges; ochart-ui headless tests run under cargo test)
  fixtures  write deterministic synthetic fixtures (committed 1k; gitignored 10k/100k/1M) or verify with --check
  bench     build and run the release benchmark harness on deterministic fixtures (bench/out/report.md, .json)
  package   release build, portable zip, Inno Setup installer, SHA-256 sums and packaged-exe smoke test (--skip-smoke skips only the smoke run)
  verify    check + build + test-ui + package
  help      show this help"
    );
}
