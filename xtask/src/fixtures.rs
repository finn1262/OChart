//! `cargo xtask fixtures`: deterministic synthetic OHLCV fixture generator command.
//!
//! Writes the small committed fixture to `fixtures/data/` and the 10k/100k/1M sets to the
//! gitignored `fixtures/generated/` directory. `--check` verifies files on disk instead of
//! writing them. All generation logic lives in `fixtures/generator/mod.rs`, shared with the
//! benchmark harness.

use std::fs::{self, File};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

use crate::fixture_gen::{
    self, ALL_FIXTURES, COMMITTED_FIXTURE, DigestWriter, FixtureSpec, SyntheticBar,
};

/// Directory (relative to the workspace root) holding committed small fixtures.
const DATA_DIR: &str = "fixtures/data";
/// Directory (relative to the workspace root, gitignored) holding generated fixtures.
const GENERATED_DIR: &str = "fixtures/generated";
/// Committed fixtures must stay below this size in bytes.
const MAX_COMMITTED_BYTES: u64 = 1_000_000;

/// Parsed `cargo xtask fixtures` options.
#[derive(Debug, Default, PartialEq, Eq)]
struct Options {
    check: bool,
    only: Option<String>,
    help: bool,
}

impl Options {
    fn parse(args: &[String]) -> Result<Self, String> {
        let mut options = Self::default();
        let mut iter = args.iter();
        while let Some(argument) = iter.next() {
            match argument.as_str() {
                "--check" => options.check = true,
                "--help" | "-h" => options.help = true,
                "--only" => {
                    let value = iter.next().ok_or(
                        "--only requires a fixture name (1k, 10k, 100k, 1m or synthetic-1m-* name)",
                    )?;
                    options.only = Some(value.clone());
                }
                other => {
                    return Err(format!(
                        "unknown fixtures option '{other}'; run 'cargo xtask fixtures --help'"
                    ));
                }
            }
        }
        Ok(options)
    }
}

/// Runs the fixtures command.
pub fn run(root: &Path, args: &[String]) -> Result<(), String> {
    let options = Options::parse(args)?;
    if options.help {
        print_help();
        return Ok(());
    }
    let specs = select_specs(options.only.as_deref())?;
    let mut failures: Vec<String> = Vec::new();

    for spec in &specs {
        let relative = relative_path(*spec);
        let path = root.join(&relative);
        let bars = fixture_gen::generate_bars(spec.bars, spec.seed);
        fixture_gen::validate_bars(&bars).map_err(|error| {
            format!(
                "fixture '{}' failed validation after generation: {error}",
                spec.name
            )
        })?;

        if options.check {
            check_spec(&path, &relative, *spec, &bars, &mut failures)?;
        } else {
            let started = Instant::now();
            let written = write_fixture(&path, &bars)?;
            println!(
                "wrote {relative} ({} bars, seed {}, {} bytes, fnv1a64={:#018x}, {:.1} ms)",
                bars.len(),
                spec.seed,
                written.bytes,
                written.digest,
                started.elapsed().as_secs_f64() * 1000.0
            );
        }
    }

    if options.check {
        if failures.is_empty() {
            println!(
                "xtask fixtures --check: {} fixture(s) verified for generator v{}",
                specs.len(),
                fixture_gen::GENERATOR_VERSION
            );
            Ok(())
        } else {
            for failure in &failures {
                eprintln!("fixture check failed: {failure}");
            }
            Err(format!("{} fixture check(s) failed", failures.len()))
        }
    } else {
        println!(
            "xtask fixtures: wrote {} fixture(s) with generator v{} (committed: {DATA_DIR}, generated: {GENERATED_DIR} is gitignored)",
            specs.len(),
            fixture_gen::GENERATOR_VERSION
        );
        Ok(())
    }
}

fn check_spec(
    path: &Path,
    relative: &str,
    spec: FixtureSpec,
    bars: &[SyntheticBar],
    failures: &mut Vec<String>,
) -> Result<(), String> {
    let committed = spec == COMMITTED_FIXTURE;
    let actual = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            if committed {
                failures.push(format!(
                    "committed fixture {relative} is missing; run 'cargo xtask fixtures'"
                ));
            } else {
                println!("missing {relative} (not generated yet; run 'cargo xtask fixtures')");
            }
            return Ok(());
        }
        Err(error) => return Err(format!("cannot read {relative}: {error}")),
    };
    let actual_digest = fixture_gen::fnv1a64(&actual);

    if committed {
        let mut expected = Vec::new();
        fixture_gen::write_csv(bars, &mut expected)
            .map_err(|error| format!("cannot encode {relative}: {error}"))?;
        if actual == expected {
            // Independently parse and validate the committed file on disk, not only the generated
            // bytes it was compared with.
            let parsed = fixture_gen::parse_csv(&actual)
                .map_err(|error| format!("{relative}: committed file does not parse: {error}"))?;
            fixture_gen::validate_bars(&parsed).map_err(|error| {
                format!("{relative}: committed file failed validation: {error}")
            })?;
            println!(
                "ok {relative} ({} bars parsed and validated, {} bytes, fnv1a64={actual_digest:#018x}, byte-identical to generator output)",
                parsed.len(),
                actual.len()
            );
        } else {
            let expected_digest = fixture_gen::fnv1a64(&expected);
            failures.push(format!(
                "{relative} differs from generator v{} output (on disk: {} bytes, {actual_digest:#018x}; expected: {} bytes, {expected_digest:#018x}); run 'cargo xtask fixtures' and review the diff",
                fixture_gen::GENERATOR_VERSION,
                actual.len(),
                expected.len()
            ));
        }
    } else {
        let (expected_digest, expected_bytes) = digest_fixture(bars)?;
        if actual_digest == expected_digest && actual.len() as u64 == expected_bytes {
            println!(
                "ok {relative} ({} bars, {} bytes, fnv1a64={actual_digest:#018x})",
                bars.len(),
                actual.len()
            );
        } else {
            failures.push(format!(
                "{relative} differs from generator v{} output (on disk: {} bytes, {actual_digest:#018x}; expected: {expected_bytes} bytes, {expected_digest:#018x}); run 'cargo xtask fixtures'",
                fixture_gen::GENERATOR_VERSION,
                actual.len()
            ));
        }
    }
    Ok(())
}

/// Digests the CSV encoding of `bars` without touching the filesystem.
fn digest_fixture(bars: &[SyntheticBar]) -> Result<(u64, u64), String> {
    let mut writer = DigestWriter::new(io::sink());
    fixture_gen::write_csv(bars, &mut writer)
        .map_err(|error| format!("cannot encode fixture: {error}"))?;
    writer
        .flush()
        .map_err(|error| format!("cannot flush fixture encoder: {error}"))?;
    Ok((writer.digest(), writer.bytes_written()))
}

/// Result of writing one fixture file.
struct Written {
    bytes: u64,
    digest: u64,
}

/// Writes `bars` to `path` atomically (temp file in the same directory, flush, rename).
fn write_fixture(path: &Path, bars: &[SyntheticBar]) -> Result<Written, String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("cannot create {}: {error}", parent.display()))?;
    }
    let temp = temp_path(path);
    let result = write_fixture_temp(&temp, bars);
    match result {
        Ok(written) => {
            fs::rename(&temp, path).map_err(|error| {
                let _ = fs::remove_file(&temp);
                format!("cannot move {} into place: {error}", temp.display())
            })?;
            Ok(written)
        }
        Err(error) => {
            let _ = fs::remove_file(&temp);
            Err(error)
        }
    }
}

fn write_fixture_temp(temp: &Path, bars: &[SyntheticBar]) -> Result<Written, String> {
    let file =
        File::create(temp).map_err(|error| format!("cannot create {}: {error}", temp.display()))?;
    let buffered = BufWriter::with_capacity(1024 * 1024, file);
    let mut writer = DigestWriter::new(buffered);
    fixture_gen::write_csv(bars, &mut writer)
        .map_err(|error| format!("cannot write {}: {error}", temp.display()))?;
    writer
        .flush()
        .map_err(|error| format!("cannot flush {}: {error}", temp.display()))?;
    let written = Written {
        bytes: writer.bytes_written(),
        digest: writer.digest(),
    };
    drop(writer);
    Ok(written)
}

fn temp_path(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(".tmp");
    PathBuf::from(name)
}

/// Resolves `--only` against fixture names and short size aliases (1k, 10k, 100k, 1m).
fn select_specs(only: Option<&str>) -> Result<Vec<FixtureSpec>, String> {
    let Some(query) = only else {
        return Ok(ALL_FIXTURES.to_vec());
    };
    let normalized = query.to_ascii_lowercase();
    for spec in ALL_FIXTURES {
        if spec.name == normalized || size_alias(spec) == normalized {
            return Ok(vec![spec]);
        }
    }
    Err(format!(
        "unknown fixture '{query}'; expected one of: 1k, 10k, 100k, 1m, synthetic-1m-1k, synthetic-1m-10k, synthetic-1m-100k, synthetic-1m-1m"
    ))
}

fn size_alias(spec: FixtureSpec) -> &'static str {
    match spec.bars {
        1_000 => "1k",
        10_000 => "10k",
        100_000 => "100k",
        1_000_000 => "1m",
        _ => "",
    }
}

/// Path of a fixture relative to the workspace root, using forward slashes.
fn relative_path(spec: FixtureSpec) -> String {
    let directory = if spec == COMMITTED_FIXTURE {
        DATA_DIR
    } else {
        GENERATED_DIR
    };
    format!("{directory}/{}", spec.file_name)
}

fn print_help() {
    println!(
        "Usage: cargo xtask fixtures [--check] [--only <fixture>]

Generates deterministic synthetic 1m OHLCV fixtures (generator v{}, seed = bar count):
  {:<18} {:>9}  {:>6}  -> {DATA_DIR}/ (committed, must stay under {} bytes)
  {:<18} {:>9}  {:>6}  -> {GENERATED_DIR}/ (gitignored)
  {:<18} {:>9}  {:>6}  -> {GENERATED_DIR}/ (gitignored)
  {:<18} {:>9}  {:>6}  -> {GENERATED_DIR}/ (gitignored)

Options:
  --check         verify files on disk instead of writing (committed file must match byte-for-byte)
  --only <name>   limit to one fixture: 1k, 10k, 100k, 1m or a synthetic-1m-* name
  -h, --help      show this help

CSV format: {CSV_HEADER} (LF line endings, 4 price decimals, 2 volume decimals)",
        fixture_gen::GENERATOR_VERSION,
        ALL_FIXTURES[0].name,
        ALL_FIXTURES[0].bars,
        ALL_FIXTURES[0].seed,
        MAX_COMMITTED_BYTES,
        ALL_FIXTURES[1].name,
        ALL_FIXTURES[1].bars,
        ALL_FIXTURES[1].seed,
        ALL_FIXTURES[2].name,
        ALL_FIXTURES[2].bars,
        ALL_FIXTURES[2].seed,
        ALL_FIXTURES[3].name,
        ALL_FIXTURES[3].bars,
        ALL_FIXTURES[3].seed,
        CSV_HEADER = fixture_gen::CSV_HEADER,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn workspace_root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."))
    }

    #[test]
    fn committed_fixture_matches_generator_output() {
        let relative = relative_path(COMMITTED_FIXTURE);
        assert_eq!(relative, "fixtures/data/synthetic-1m-1k.csv");
        let path = workspace_root().join(&relative);
        let actual = fs::read(&path).expect("committed fixture exists under fixtures/data");
        assert!(
            actual.len() as u64 <= MAX_COMMITTED_BYTES,
            "committed fixture is {} bytes, limit {MAX_COMMITTED_BYTES}",
            actual.len()
        );

        let bars = fixture_gen::generate_bars(COMMITTED_FIXTURE.bars, COMMITTED_FIXTURE.seed);
        fixture_gen::validate_bars(&bars).expect("generated bars are valid");
        let mut expected = Vec::new();
        fixture_gen::write_csv(&bars, &mut expected).expect("encode committed fixture");
        assert_eq!(
            actual,
            expected,
            "fixtures/data/synthetic-1m-1k.csv drifted from generator v{}; run cargo xtask fixtures",
            fixture_gen::GENERATOR_VERSION
        );

        let parsed = fixture_gen::parse_csv(&actual).expect("committed fixture parses");
        assert_eq!(parsed, bars);
        fixture_gen::validate_bars(&parsed).expect("committed fixture bars are valid");
        assert_eq!(
            fixture_gen::fnv1a64(&actual),
            fixture_gen::fnv1a64(&expected)
        );
    }

    #[test]
    fn relative_paths_split_committed_and_generated() {
        assert_eq!(
            relative_path(COMMITTED_FIXTURE),
            "fixtures/data/synthetic-1m-1k.csv"
        );
        let generated: Vec<String> = fixture_gen::GENERATED_FIXTURES
            .iter()
            .map(|spec| relative_path(*spec))
            .collect();
        assert_eq!(
            generated,
            [
                "fixtures/generated/synthetic-1m-10k.csv",
                "fixtures/generated/synthetic-1m-100k.csv",
                "fixtures/generated/synthetic-1m-1m.csv",
            ]
        );
    }

    #[test]
    fn select_specs_accepts_names_and_size_aliases() {
        assert_eq!(select_specs(None).expect("all").len(), 4);
        for (query, bars) in [
            ("1k", 1_000),
            ("10k", 10_000),
            ("100k", 100_000),
            ("1M", 1_000_000),
            ("synthetic-1m-1k", 1_000),
            ("SYNTHETIC-1M-100K", 100_000),
        ] {
            let specs = select_specs(Some(query)).expect("known fixture");
            assert_eq!(specs.len(), 1);
            assert_eq!(specs[0].bars, bars, "query {query}");
        }
        let error = select_specs(Some("2m")).expect_err("unknown fixture");
        assert!(error.contains("unknown fixture '2m'"));
    }

    #[test]
    fn options_parse_check_only_and_help() {
        let args = ["--check", "--only", "10k"].map(str::to_owned);
        let options = Options::parse(&args).expect("valid options");
        assert!(options.check);
        assert_eq!(options.only.as_deref(), Some("10k"));
        assert!(!options.help);

        let error = Options::parse(&["--only".to_owned()]).expect_err("missing value");
        assert!(error.contains("--only requires"));
        let error = Options::parse(&["--bogus".to_owned()]).expect_err("unknown option");
        assert!(error.contains("unknown fixtures option '--bogus'"));
        assert!(Options::parse(&["--help".to_owned()]).expect("help").help);
    }

    #[test]
    fn write_fixture_is_atomic_and_deterministic() {
        let dir = std::env::temp_dir().join(format!("ochart-fixtures-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("nested").join("sample.csv");
        let bars = fixture_gen::generate_bars(250, 250);

        let first = write_fixture(&path, &bars).expect("write fixture");
        let bytes = fs::read(&path).expect("read fixture");
        assert_eq!(first.bytes, bytes.len() as u64);
        assert_eq!(first.digest, fixture_gen::fnv1a64(&bytes));
        assert!(!temp_path(&path).exists(), "temp file is renamed away");

        let second = write_fixture(&path, &bars).expect("rewrite fixture");
        assert_eq!(first.bytes, second.bytes);
        assert_eq!(first.digest, second.digest);
        assert_eq!(fs::read(&path).expect("read fixture"), bytes);
        assert_eq!(fixture_gen::parse_csv(&bytes).expect("parse"), bars);

        let _ = fs::remove_dir_all(&dir);
    }
}
