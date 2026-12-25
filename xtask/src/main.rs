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
        "test-ui" => test_ui(root),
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

fn test_ui(root: &Path) -> Result<(), String> {
    println!(
        "==> headless UI/engine/app snapshot and interaction tests on the CPU reference rasterizer"
    );
    run_tool(
        root,
        "cargo",
        &[
            "test",
            "--locked",
            "-p",
            "ochart-render",
            "-p",
            "ochart-ui",
            "-p",
            "ochart-engine",
            "-p",
            "ochart",
        ],
    )?;
    if env::var("OCHART_GPU_TESTS").ok().as_deref() == Some("1") {
        println!("==> opt-in GPU snapshot/smoke test (OCHART_GPU_TESTS=1)");
        run_tool(
            root,
            "cargo",
            &[
                "test",
                "--release",
                "--locked",
                "-p",
                "ochart-gfx-d3d11",
                "--test",
                "gpu_smoke",
                "--",
                "--ignored",
                "--nocapture",
            ],
        )?;
    } else {
        println!(
            "xtask test-ui: GPU snapshot test is opt-in; set OCHART_GPU_TESTS=1 to also run the ochart-gfx-d3d11 gpu_smoke test"
        );
    }
    println!("xtask test-ui: headless suites passed");
    Ok(())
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
  test-ui   headless UI/renderer/engine/app snapshot + interaction tests on the CPU rasterizer (opt-in GPU smoke with OCHART_GPU_TESTS=1)
  fixtures  write deterministic synthetic fixtures (committed 1k; gitignored 10k/100k/1M) or verify with --check
  bench     build and run the release benchmark harness on deterministic fixtures (bench/out/report.md, .json)
  package   release build, portable zip, Inno Setup installer, SHA-256 sums and packaged-exe smoke test (--skip-smoke skips only the smoke run)
  verify    check + build + test-ui + package
  help      show this help"
    );
}
