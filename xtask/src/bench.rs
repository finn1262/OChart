//! `cargo xtask bench`: builds and runs the benchmark harness under `bench/harness`.
//!
//! The harness is a standalone standard-library Rust binary compiled directly with `rustc` in
//! release mode (`-C opt-level=3`), so it adds no Cargo workspace member and no dependency. It
//! includes the shared fixture generator from `fixtures/generator/mod.rs`, measures generation,
//! core bar operations and CSV read/write on the 10k/100k/1M fixtures, and writes
//! `bench/out/report.md` plus `bench/out/report.json`.

use std::fs;
use std::path::Path;
use std::process::Command;

/// Compiler flags for the bench harness; also reported in the report header.
const RUSTC_FLAGS: [&str; 10] = [
    "--edition",
    "2024",
    "-C",
    "opt-level=3",
    "-C",
    "codegen-units=1",
    "-C",
    "debuginfo=0",
    "-D",
    "warnings",
];

/// Build-mode line recorded in the bench report.
const BUILD_MODE: &str = "release harness (rustc --edition 2024 -C opt-level=3 -C codegen-units=1 -C debuginfo=0 -D warnings; debug assertions off)";

const HARNESS_SOURCE: &str = "bench/harness/main.rs";
const HARNESS_BINARY: &str = "bench/out/ochart-bench.exe";

/// Runs the bench command. Extra arguments are passed through to the harness.
pub fn run(root: &Path, args: &[String]) -> Result<(), String> {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        print_help();
        return Ok(());
    }
    let out_dir = root.join("bench").join("out");
    fs::create_dir_all(&out_dir)
        .map_err(|error| format!("cannot create {}: {error}", out_dir.display()))?;
    if !root.join(HARNESS_SOURCE).is_file() {
        return Err(format!(
            "missing bench harness source at {}",
            root.join(HARNESS_SOURCE).display()
        ));
    }

    let rustc_version = program_version(root, "rustc", &["--version"])?;
    println!(
        "==> rustc {} {HARNESS_SOURCE} -o {HARNESS_BINARY}",
        RUSTC_FLAGS.join(" ")
    );
    run_tool(
        root,
        "rustc",
        &RUSTC_FLAGS,
        &[HARNESS_SOURCE, "-o", HARNESS_BINARY],
    )?;

    let mut command = Command::new(root.join("bench").join("out").join("ochart-bench.exe"));
    command
        .args(args)
        .current_dir(root)
        .env("OCHART_BENCH_BUILD_MODE", BUILD_MODE)
        .env("OCHART_RUSTC_VERSION", rustc_version.trim());
    println!("==> {HARNESS_BINARY} {}", args.join(" "));
    let status = command
        .status()
        .map_err(|error| format!("failed to start the bench harness: {error}"))?;
    if !status.success() {
        return Err(format!("bench harness failed with {status}"));
    }
    Ok(())
}

fn run_tool(root: &Path, program: &str, flags: &[&str], args: &[&str]) -> Result<(), String> {
    let status = Command::new(program)
        .args(flags)
        .args(args)
        .current_dir(root)
        .status()
        .map_err(|error| {
            format!("failed to start '{program}': {error} (is the pinned Rust toolchain on PATH?)")
        })?;
    if status.success() {
        Ok(())
    } else {
        Err(format!(
            "command failed with {status}: {program} {} {}",
            flags.join(" "),
            args.join(" ")
        ))
    }
}

fn program_version(root: &Path, program: &str, args: &[&str]) -> Result<String, String> {
    let output = Command::new(program)
        .args(args)
        .current_dir(root)
        .output()
        .map_err(|error| format!("failed to run '{program}': {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "'{program} {}' failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

fn print_help() {
    println!(
        "Usage: cargo xtask bench [--quick] [--iterations <n>] [--out-dir <dir>]

Compiles bench/harness/main.rs with rustc ({}) and runs it on the deterministic
10k/100k/1M synthetic fixtures. The harness writes bench/out/report.md and
bench/out/report.json and prints the report to stdout.

Options (forwarded to the harness):
  --quick            only 10k and 100k fixtures with fewer iterations
  --iterations <n>   override the measured iteration count (1..=100)
  --out-dir <dir>    report and scratch CSV directory (default: bench/out)
  -h, --help         show this help

The harness is std-only and release-optimized: {BUILD_MODE}.",
        RUSTC_FLAGS.join(" ")
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rustc_flags_request_release_optimization_and_deny_warnings() {
        let joined = RUSTC_FLAGS.join(" ");
        assert!(joined.contains("--edition 2024"));
        assert!(joined.contains("-C opt-level=3"));
        assert!(joined.contains("-C codegen-units=1"));
        assert!(joined.contains("-D warnings"));
        assert!(BUILD_MODE.contains("opt-level=3"));
    }

    #[test]
    fn harness_source_and_binary_paths_live_under_bench() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("xtask sits inside the workspace root");
        assert!(
            root.join(HARNESS_SOURCE).is_file(),
            "missing {}",
            root.join(HARNESS_SOURCE).display()
        );
        assert!(HARNESS_SOURCE.starts_with("bench/harness/"));
        assert!(HARNESS_BINARY.starts_with("bench/out/"));
    }
}
