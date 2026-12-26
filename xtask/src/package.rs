//! Release packaging for OChart (M8, issue #27).
//!
//! `cargo xtask package [--skip-smoke]` builds the release `ochart.exe`, stages the portable
//! folder, writes `dist/ochart-<version>-windows-x64-portable.zip`, compiles the Inno Setup
//! installer (`packaging/ochart.iss`) to `dist/ochart-<version>-windows-x64-setup.exe`, writes
//! `dist/SHA256SUMS.txt` and runs the packaged-executable smoke test
//! (`ochart.exe --smoke --frames 20`, expecting exit code 0 and the marker line
//! `OCHART_SMOKE_OK` on stdout). `--skip-smoke` skips only the smoke run.
//!
//! The release build runs with `OCHART_REQUIRE_RESOURCES=1` so a missing or failing `windres`
//! fails packaging instead of shipping an executable without the icon, manifest and VERSIONINFO
//! resource (a plain `cargo build` only warns).
//!
//! The module uses the standard library only: the zip archive, SHA-256 and CRC-32 are
//! implemented here so packaging adds no dependencies.

use std::env;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// File name of the release executable.
const EXE_NAME: &str = "ochart.exe";
/// Marker that the packaged smoke run must print on stdout.
const SMOKE_MARKER: &str = "OCHART_SMOKE_OK";
/// Arguments passed to the packaged executable by the smoke test.
const SMOKE_ARGS: &[&str] = &["--smoke", "--frames", "20"];
/// Upper bound for the packaged smoke run.
const SMOKE_TIMEOUT: Duration = Duration::from_secs(120);
/// Release-gate budget for the portable zip (30 MiB; the plan says 30 MB).
const PORTABLE_ZIP_BUDGET_BYTES: u64 = 30 * 1024 * 1024;
/// Fixed DOS timestamp (2026-01-01 00:00:00) so repeated packaging produces identical archives.
const ZIP_DOS_TIME: u16 = 0;
const ZIP_DOS_DATE: u16 = 0x5C21;

/// Documentation files shipped next to the executable in the portable zip and installer.
const SHIPPED_DOCS: &[(&str, &str)] = &[
    ("README.md", "README.md"),
    ("CHANGELOG.md", "CHANGELOG.md"),
    ("LICENSE", "LICENSE"),
    ("LICENSE-APACHE", "LICENSE-APACHE"),
    ("docs/third-party-notices.md", "THIRD-PARTY-NOTICES.md"),
];

/// Runs the packaging pipeline. The only supported flag is `--skip-smoke`.
pub fn run(root: &Path, args: &[String]) -> Result<(), String> {
    let mut skip_smoke = false;
    for arg in args {
        match arg.as_str() {
            "--skip-smoke" => skip_smoke = true,
            other => {
                return Err(format!(
                    "unknown package option '{other}'; usage: cargo xtask package [--skip-smoke]"
                ));
            }
        }
    }

    let version = env!("CARGO_PKG_VERSION");
    println!("xtask package: OChart {version}");

    build_release(root)?;
    let target_dir = target_dir(root);
    let exe = target_dir.join("release").join(EXE_NAME);
    if !exe.is_file() {
        return Err(format!(
            "release executable not found after build: {}",
            exe.display()
        ));
    }

    let dist = root.join("dist");
    fs::create_dir_all(&dist)
        .map_err(|error| format!("cannot create {}: {error}", dist.display()))?;

    let portable_name = format!("ochart-{version}-windows-x64-portable.zip");
    let setup_name = format!("ochart-{version}-windows-x64-setup.exe");
    let portable_base = format!("ochart-{version}-windows-x64-portable");
    let staging = target_dir.join("package").join(&portable_base);
    let scratch = target_dir.join("package").join("smoke");

    let portable_zip = dist.join(&portable_name);
    let setup_exe = dist.join(&setup_name);
    let sums_path = dist.join("SHA256SUMS.txt");
    for stale in [&portable_zip, &setup_exe, &sums_path] {
        remove_file_if_exists(stale)?;
    }

    let staged_exe = stage_portable(root, &exe, &staging)?;
    let zip_size = write_portable_zip(&staging, &portable_zip, &portable_base)?;
    if zip_size > PORTABLE_ZIP_BUDGET_BYTES {
        return Err(format!(
            "portable zip {} is {} and exceeds the 30 MiB release budget",
            portable_zip.display(),
            format_size(zip_size)
        ));
    }

    let iscc = find_iscc()?;
    compile_installer(root, &iscc, version, &exe, &dist)?;
    if !setup_exe.is_file() {
        return Err(format!(
            "Inno Setup finished without producing the expected installer {}",
            setup_exe.display()
        ));
    }

    write_checksums(&sums_path, &[&portable_zip, &setup_exe])?;

    println!("xtask package: artifacts in {}", dist.display());
    print_artifact(&portable_zip)?;
    print_artifact(&setup_exe)?;
    print_artifact(&sums_path)?;

    if skip_smoke {
        println!(
            "xtask package: --skip-smoke given; packaged-executable smoke test skipped (default is {EXE_NAME} --smoke --frames 20 with marker {SMOKE_MARKER})"
        );
    } else {
        run_smoke(&staged_exe, &scratch)?;
    }

    println!("xtask package: done");
    Ok(())
}

/// Resolves the Cargo build output directory the same way Cargo does for the inherited
/// environment: `CARGO_TARGET_DIR` when set and non-empty (an absolute path is used as-is, a
/// relative path is resolved against `root`, the directory Cargo runs from), otherwise
/// `root/target`. `xtask package` uses it for the release executable, the portable staging
/// folder and the smoke scratch folder so packaging works with a custom target dir.
fn resolve_target_dir(root: &Path, cargo_target_dir: Option<&OsStr>) -> PathBuf {
    match cargo_target_dir
        .map(Path::new)
        .filter(|path| !path.as_os_str().is_empty())
    {
        Some(path) if path.is_absolute() => path.to_path_buf(),
        Some(path) => root.join(path),
        None => root.join("target"),
    }
}

/// Cargo target directory for the current process environment.
fn target_dir(root: &Path) -> PathBuf {
    resolve_target_dir(root, env::var_os("CARGO_TARGET_DIR").as_deref())
}

fn build_release(root: &Path) -> Result<(), String> {
    // Require the Windows resources: packaging must never ship an executable without the icon,
    // manifest and VERSIONINFO block. A plain cargo build degrades gracefully instead.
    let status = Command::new("cargo")
        .args(["build", "--release", "--locked", "-p", "ochart"])
        .env("OCHART_REQUIRE_RESOURCES", "1")
        .current_dir(root)
        .status()
        .map_err(|error| format!("failed to start cargo build: {error}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!(
            "release build failed with {status}: cargo build --release --locked -p ochart (with OCHART_REQUIRE_RESOURCES=1, so the icon, manifest and VERSIONINFO resource must be embedded; install the GNU windres on PATH or set the WINDRES environment variable)"
        ))
    }
}

fn stage_portable(root: &Path, exe: &Path, staging: &Path) -> Result<PathBuf, String> {
    if staging.exists() {
        fs::remove_dir_all(staging)
            .map_err(|error| format!("cannot clear {}: {error}", staging.display()))?;
    }
    fs::create_dir_all(staging)
        .map_err(|error| format!("cannot create {}: {error}", staging.display()))?;

    let staged_exe = staging.join(EXE_NAME);
    fs::copy(exe, &staged_exe).map_err(|error| {
        format!(
            "cannot copy {} to {}: {error}",
            exe.display(),
            staged_exe.display()
        )
    })?;
    for (source, name) in SHIPPED_DOCS {
        let from = root.join(source);
        let to = staging.join(name);
        fs::copy(&from, &to).map_err(|error| {
            format!(
                "cannot stage {} as {}: {error}",
                from.display(),
                to.display()
            )
        })?;
    }
    Ok(staged_exe)
}

fn write_portable_zip(staging: &Path, zip_path: &Path, top_level: &str) -> Result<u64, String> {
    let mut entries: Vec<(String, Vec<u8>)> = Vec::new();
    let mut names: Vec<String> = vec![EXE_NAME.to_owned()];
    names.extend(SHIPPED_DOCS.iter().map(|(_, name)| (*name).to_owned()));
    for name in names {
        let bytes = fs::read(staging.join(&name))
            .map_err(|error| format!("cannot read staged file '{name}': {error}"))?;
        entries.push((format!("{top_level}/{name}"), bytes));
    }
    let archive = build_zip(&entries);
    fs::write(zip_path, &archive)
        .map_err(|error| format!("cannot write {}: {error}", zip_path.display()))?;
    Ok(archive.len() as u64)
}

fn compile_installer(
    root: &Path,
    iscc: &Path,
    version: &str,
    exe: &Path,
    dist: &Path,
) -> Result<(), String> {
    let script = root.join("packaging").join("ochart.iss");
    if !script.is_file() {
        return Err(format!("installer script not found: {}", script.display()));
    }
    let defines = [
        format!("/DAppVersion={version}"),
        format!("/DAppVersionQuad={}", version_quad_dotted(version)),
        format!("/DAppExe={}", forward_path(exe)),
        format!("/DOutputDir={}", forward_path(dist)),
        format!("/DLicenseFile={}", forward_path(&root.join("LICENSE"))),
        format!(
            "/DApacheLicenseFile={}",
            forward_path(&root.join("LICENSE-APACHE"))
        ),
        format!("/DReadmeFile={}", forward_path(&root.join("README.md"))),
        format!(
            "/DChangeLogFile={}",
            forward_path(&root.join("CHANGELOG.md"))
        ),
        format!(
            "/DThirdPartyFile={}",
            forward_path(&root.join("docs").join("third-party-notices.md"))
        ),
    ];
    let mut command = Command::new(iscc);
    for define in &defines {
        command.arg(define);
    }
    command.arg(&script);
    println!("==> {} (packaging/ochart.iss)", iscc.display());
    let output = command.current_dir(root).output().map_err(|error| {
        format!(
            "failed to start Inno Setup compiler '{}': {error}",
            iscc.display()
        )
    })?;
    if output.status.success() {
        return Ok(());
    }
    let combined = format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let tail: Vec<&str> = combined.lines().rev().take(25).collect();
    let tail: Vec<&str> = tail.into_iter().rev().collect();
    Err(format!(
        "Inno Setup compilation failed with {}:\n{}",
        output.status,
        tail.join("\n")
    ))
}

fn write_checksums(path: &Path, artifacts: &[&Path]) -> Result<(), String> {
    let mut text = String::new();
    for artifact in artifacts {
        let name = artifact
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| format!("artifact path has no file name: {}", artifact.display()))?;
        let bytes = fs::read(artifact)
            .map_err(|error| format!("cannot read {} for hashing: {error}", artifact.display()))?;
        text.push_str(&format!("{}  {}\n", sha256_hex(&bytes), name));
    }
    fs::write(path, text).map_err(|error| format!("cannot write {}: {error}", path.display()))
}

fn print_artifact(path: &Path) -> Result<(), String> {
    let metadata =
        fs::metadata(path).map_err(|error| format!("cannot stat {}: {error}", path.display()))?;
    println!("  {} ({})", path.display(), format_size(metadata.len()));
    Ok(())
}

fn run_smoke(exe: &Path, scratch: &Path) -> Result<(), String> {
    if scratch.exists() {
        fs::remove_dir_all(scratch)
            .map_err(|error| format!("cannot clear {}: {error}", scratch.display()))?;
    }
    fs::create_dir_all(scratch)
        .map_err(|error| format!("cannot create {}: {error}", scratch.display()))?;
    let stdout_path = scratch.join("smoke.stdout.txt");
    let stderr_path = scratch.join("smoke.stderr.txt");
    let stdout_file = fs::File::create(&stdout_path)
        .map_err(|error| format!("cannot create smoke stdout file: {error}"))?;
    let stderr_file = fs::File::create(&stderr_path)
        .map_err(|error| format!("cannot create smoke stderr file: {error}"))?;

    println!("==> smoke: {} {}", exe.display(), SMOKE_ARGS.join(" "));
    let mut child = Command::new(exe)
        .args(SMOKE_ARGS)
        .current_dir(scratch)
        .stdin(Stdio::null())
        .stdout(Stdio::from(stdout_file))
        .stderr(Stdio::from(stderr_file))
        .spawn()
        .map_err(|error| {
            format!(
                "failed to launch packaged executable '{}': {error}",
                exe.display()
            )
        })?;

    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if started.elapsed() > SMOKE_TIMEOUT {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!(
                        "packaged smoke test timed out after {} s: {} {}",
                        SMOKE_TIMEOUT.as_secs(),
                        exe.display(),
                        SMOKE_ARGS.join(" ")
                    ));
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(error) => {
                return Err(format!(
                    "failed to poll the packaged smoke process: {error}"
                ));
            }
        }
    };

    let stdout = read_lossy(&stdout_path);
    let stderr = read_lossy(&stderr_path);
    for line in stdout.lines().take(20) {
        println!("    smoke stdout: {line}");
    }
    let marker_seen = stdout.lines().any(|line| line.contains(SMOKE_MARKER));
    let _ = fs::remove_file(&stdout_path);
    let _ = fs::remove_file(&stderr_path);

    if status.success() && marker_seen {
        println!("xtask package: packaged smoke test passed (exit 0, marker {SMOKE_MARKER})");
        return Ok(());
    }

    let stdout_preview = preview(&stdout, 500);
    let stderr_preview = preview(&stderr, 500);
    let stdout_preview = if stdout_preview.is_empty() {
        "<empty>".to_owned()
    } else {
        stdout_preview
    };
    let stderr_preview = if stderr_preview.is_empty() {
        "<empty>".to_owned()
    } else {
        stderr_preview
    };
    Err(format!(
        "packaged smoke test failed: '{}' with --smoke --frames 20 exited with {status}; marker {SMOKE_MARKER} on stdout: {}.\n  stdout: {}\n  stderr: {}\n  --smoke is provided by the native app shell (issue #23). On branches before it merges the executable rejects --smoke; run 'cargo xtask package --skip-smoke' to verify the build, portable zip and installer only. The default smoke run must pass before any release.",
        exe.display(),
        if marker_seen { "yes" } else { "no" },
        stdout_preview,
        stderr_preview
    ))
}

fn read_lossy(path: &Path) -> String {
    fs::read(path)
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
        .unwrap_or_default()
}

fn preview(text: &str, max_chars: usize) -> String {
    let trimmed = text.trim();
    let mut result: String = trimmed.chars().take(max_chars).collect();
    if trimmed.chars().count() > max_chars {
        result.push_str("...");
    }
    result.replace('\n', " | ")
}

fn find_iscc() -> Result<PathBuf, String> {
    if let Some(explicit) = env::var_os("ISCC").filter(|value| !value.is_empty()) {
        let path = PathBuf::from(explicit);
        if path.is_file() {
            return Ok(path);
        }
        return Err(format!(
            "ISCC environment variable points to '{}' which does not exist",
            path.display()
        ));
    }
    let mut candidates = Vec::new();
    if let Some(base) = env::var_os("ProgramFiles(x86)") {
        candidates.push(PathBuf::from(base).join("Inno Setup 6").join("ISCC.exe"));
    }
    if let Some(base) = env::var_os("ProgramFiles") {
        candidates.push(PathBuf::from(base).join("Inno Setup 6").join("ISCC.exe"));
    }
    if let Some(base) = env::var_os("LOCALAPPDATA") {
        candidates.push(
            PathBuf::from(base)
                .join("Programs")
                .join("Inno Setup 6")
                .join("ISCC.exe"),
        );
    }
    for candidate in &candidates {
        if candidate.is_file() {
            return Ok(candidate.clone());
        }
    }
    if let Some(path_var) = env::var_os("PATH") {
        for directory in env::split_paths(&path_var) {
            let candidate = directory.join("ISCC.exe");
            if candidate.is_file() {
                return Ok(candidate);
            }
        }
    }
    Err(
        "Inno Setup 6 compiler (ISCC.exe) was not found. Install Inno Setup 6 in a standard location, add it to PATH, or set the ISCC environment variable to the full path of ISCC.exe; then re-run 'cargo xtask package'."
            .to_owned(),
    )
}

fn remove_file_if_exists(path: &Path) -> Result<(), String> {
    if path.exists() {
        fs::remove_file(path)
            .map_err(|error| format!("cannot remove {}: {error}", path.display()))?;
    }
    Ok(())
}

fn forward_path(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn format_size(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!(
            "{:.2} MiB ({} bytes)",
            bytes as f64 / (1024.0 * 1024.0),
            bytes
        )
    } else if bytes >= 1024 {
        format!("{:.1} KiB ({} bytes)", bytes as f64 / 1024.0, bytes)
    } else {
        format!("{bytes} bytes")
    }
}

/// Formats a Cargo version as the dotted numeric quad Inno Setup expects for
/// `VersionInfoVersion`.
pub fn version_quad_dotted(version: &str) -> String {
    let mut quad = [0u16; 4];
    let numeric = version.split(['-', '+']).next().unwrap_or(version);
    for (slot, part) in quad.iter_mut().zip(numeric.split('.')) {
        *slot = part.parse::<u16>().unwrap_or(0);
    }
    format!("{}.{}.{}.{}", quad[0], quad[1], quad[2], quad[3])
}

/// Builds a stored (uncompressed) zip archive with a fixed timestamp.
pub fn build_zip(entries: &[(String, Vec<u8>)]) -> Vec<u8> {
    let mut archive: Vec<u8> = Vec::new();
    let mut central: Vec<u8> = Vec::new();
    for (name, data) in entries {
        let offset = archive.len() as u32;
        let crc = crc32(data);
        let size = data.len() as u32;
        let name_bytes = name.as_bytes();
        let name_len = name_bytes.len() as u16;

        push_u32(&mut archive, 0x0403_4b50);
        push_u16(&mut archive, 20);
        push_u16(&mut archive, 0x0800);
        push_u16(&mut archive, 0);
        push_u16(&mut archive, ZIP_DOS_TIME);
        push_u16(&mut archive, ZIP_DOS_DATE);
        push_u32(&mut archive, crc);
        push_u32(&mut archive, size);
        push_u32(&mut archive, size);
        push_u16(&mut archive, name_len);
        push_u16(&mut archive, 0);
        archive.extend_from_slice(name_bytes);
        archive.extend_from_slice(data);

        push_u32(&mut central, 0x0201_4b50);
        push_u16(&mut central, 20);
        push_u16(&mut central, 20);
        push_u16(&mut central, 0x0800);
        push_u16(&mut central, 0);
        push_u16(&mut central, ZIP_DOS_TIME);
        push_u16(&mut central, ZIP_DOS_DATE);
        push_u32(&mut central, crc);
        push_u32(&mut central, size);
        push_u32(&mut central, size);
        push_u16(&mut central, name_len);
        push_u16(&mut central, 0);
        push_u16(&mut central, 0);
        push_u16(&mut central, 0);
        push_u16(&mut central, 0);
        push_u32(&mut central, 0);
        push_u32(&mut central, offset);
        central.extend_from_slice(name_bytes);
    }
    let central_offset = archive.len() as u32;
    let central_size = central.len() as u32;
    let count = entries.len() as u16;
    archive.extend_from_slice(&central);
    push_u32(&mut archive, 0x0605_4b50);
    push_u16(&mut archive, 0);
    push_u16(&mut archive, 0);
    push_u16(&mut archive, count);
    push_u16(&mut archive, count);
    push_u32(&mut archive, central_size);
    push_u32(&mut archive, central_offset);
    push_u16(&mut archive, 0);
    archive
}

fn push_u16(buffer: &mut Vec<u8>, value: u16) {
    buffer.extend_from_slice(&value.to_le_bytes());
}

fn push_u32(buffer: &mut Vec<u8>, value: u32) {
    buffer.extend_from_slice(&value.to_le_bytes());
}

/// Standard CRC-32 (IEEE 802.3, polynomial 0xEDB88320).
pub fn crc32(data: &[u8]) -> u32 {
    let mut table = [0u32; 256];
    for (index, slot) in table.iter_mut().enumerate() {
        let mut value = index as u32;
        for _ in 0..8 {
            value = if value & 1 == 1 {
                0xEDB8_8320 ^ (value >> 1)
            } else {
                value >> 1
            };
        }
        *slot = value;
    }
    let mut crc = 0xFFFF_FFFFu32;
    for byte in data {
        let index = ((crc ^ u32::from(*byte)) & 0xFF) as usize;
        crc = table[index] ^ (crc >> 8);
    }
    crc ^ 0xFFFF_FFFF
}

/// SHA-256 as specified by FIPS 180-4.
pub fn sha256(data: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a_2f98,
        0x7137_4491,
        0xb5c0_fbcf,
        0xe9b5_dba5,
        0x3956_c25b,
        0x59f1_11f1,
        0x923f_82a4,
        0xab1c_5ed5,
        0xd807_aa98,
        0x1283_5b01,
        0x2431_85be,
        0x550c_7dc3,
        0x72be_5d74,
        0x80de_b1fe,
        0x9bdc_06a7,
        0xc19b_f174,
        0xe49b_69c1,
        0xefbe_4786,
        0x0fc1_9dc6,
        0x240c_a1cc,
        0x2de9_2c6f,
        0x4a74_84aa,
        0x5cb0_a9dc,
        0x76f9_88da,
        0x983e_5152,
        0xa831_c66d,
        0xb003_27c8,
        0xbf59_7fc7,
        0xc6e0_0bf3,
        0xd5a7_9147,
        0x06ca_6351,
        0x1429_2967,
        0x27b7_0a85,
        0x2e1b_2138,
        0x4d2c_6dfc,
        0x5338_0d13,
        0x650a_7354,
        0x766a_0abb,
        0x81c2_c92e,
        0x9272_2c85,
        0xa2bf_e8a1,
        0xa81a_664b,
        0xc24b_8b70,
        0xc76c_51a3,
        0xd192_e819,
        0xd699_0624,
        0xf40e_3585,
        0x106a_a070,
        0x19a4_c116,
        0x1e37_6c08,
        0x2748_774c,
        0x34b0_bcb5,
        0x391c_0cb3,
        0x4ed8_aa4a,
        0x5b9c_ca4f,
        0x682e_6ff3,
        0x748f_82ee,
        0x78a5_636f,
        0x84c8_7814,
        0x8cc7_0208,
        0x90be_fffa,
        0xa450_6ceb,
        0xbef9_a3f7,
        0xc671_78f2,
    ];
    let mut state: [u32; 8] = [
        0x6a09_e667,
        0xbb67_ae85,
        0x3c6e_f372,
        0xa54f_f53a,
        0x510e_527f,
        0x9b05_688c,
        0x1f83_d9ab,
        0x5be0_cd19,
    ];

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut padded = Vec::with_capacity(data.len() + 72);
    padded.extend_from_slice(data);
    padded.push(0x80);
    while padded.len() % 64 != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    let (blocks, _) = padded.as_chunks::<64>();
    for block in blocks {
        let mut w = [0u32; 64];
        for (index, word) in w.iter_mut().take(16).enumerate() {
            let start = index * 4;
            *word = u32::from_be_bytes([
                block[start],
                block[start + 1],
                block[start + 2],
                block[start + 3],
            ]);
        }
        for index in 16..64 {
            let s0 = w[index - 15].rotate_right(7)
                ^ w[index - 15].rotate_right(18)
                ^ (w[index - 15] >> 3);
            let s1 = w[index - 2].rotate_right(17)
                ^ w[index - 2].rotate_right(19)
                ^ (w[index - 2] >> 10);
            w[index] = w[index - 16]
                .wrapping_add(s0)
                .wrapping_add(w[index - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = state;
        for index in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[index])
                .wrapping_add(w[index]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);
            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        state[0] = state[0].wrapping_add(a);
        state[1] = state[1].wrapping_add(b);
        state[2] = state[2].wrapping_add(c);
        state[3] = state[3].wrapping_add(d);
        state[4] = state[4].wrapping_add(e);
        state[5] = state[5].wrapping_add(f);
        state[6] = state[6].wrapping_add(g);
        state[7] = state[7].wrapping_add(h);
    }

    let mut digest = [0u8; 32];
    for (index, word) in state.iter().enumerate() {
        digest[index * 4..index * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    digest
}

/// Lowercase hexadecimal SHA-256 digest.
pub fn sha256_hex(data: &[u8]) -> String {
    let digest = sha256(data);
    let mut text = String::with_capacity(64);
    for byte in digest {
        text.push_str(&format!("{byte:02x}"));
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_matches_fips_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            sha256_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
        let million_a = vec![b'a'; 1_000_000];
        assert_eq!(
            sha256_hex(&million_a),
            "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"
        );
    }

    #[test]
    fn crc32_matches_standard_vector() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(crc32(b""), 0);
        assert_eq!(crc32(&[0u8; 32]), 0x190A_55AD);
    }

    #[test]
    fn zip_archive_has_expected_structure() {
        let archive = build_zip(&[
            ("folder/a.txt".to_owned(), b"hello".to_vec()),
            ("folder/b.bin".to_owned(), vec![1, 2, 3, 4]),
        ]);
        assert_eq!(&archive[0..4], &[0x50, 0x4b, 0x03, 0x04]);
        let eocd = archive.len() - 22;
        assert_eq!(&archive[eocd..eocd + 4], &[0x50, 0x4b, 0x05, 0x06]);
        assert_eq!(
            u16::from_le_bytes([archive[eocd + 10], archive[eocd + 11]]),
            2
        );
        let central_size = u32::from_le_bytes([
            archive[eocd + 12],
            archive[eocd + 13],
            archive[eocd + 14],
            archive[eocd + 15],
        ]) as usize;
        let central_offset = u32::from_le_bytes([
            archive[eocd + 16],
            archive[eocd + 17],
            archive[eocd + 18],
            archive[eocd + 19],
        ]) as usize;
        assert_eq!(central_offset + central_size, eocd);
        assert_eq!(
            &archive[central_offset..central_offset + 4],
            &[0x50, 0x4b, 0x01, 0x02]
        );
        let name = b"folder/a.txt";
        assert!(archive.windows(name.len()).any(|window| window == name));
        // Local header of the first entry stores the CRC and the stored size.
        let crc = u32::from_le_bytes([archive[14], archive[15], archive[16], archive[17]]);
        assert_eq!(crc, crc32(b"hello"));
        let size = u32::from_le_bytes([archive[18], archive[19], archive[20], archive[21]]);
        assert_eq!(size, 5);
    }

    #[test]
    fn target_dir_resolution_honors_cargo_target_dir_else_root_target() {
        let root = Path::new("work").join("repo");
        assert_eq!(
            resolve_target_dir(&root, None),
            root.join("target"),
            "unset CARGO_TARGET_DIR falls back to root/target"
        );
        assert_eq!(
            resolve_target_dir(&root, Some(OsStr::new(""))),
            root.join("target"),
            "empty CARGO_TARGET_DIR falls back to root/target"
        );
        assert_eq!(
            resolve_target_dir(&root, Some(OsStr::new("custom-target"))),
            root.join("custom-target"),
            "relative CARGO_TARGET_DIR resolves against the repository root"
        );
        let absolute = env::temp_dir().join("ochart-custom-target");
        assert_eq!(
            resolve_target_dir(&root, Some(absolute.as_os_str())),
            absolute,
            "absolute CARGO_TARGET_DIR is used as-is"
        );
    }

    #[test]
    fn version_quad_is_numeric_for_prereleases() {
        assert_eq!(version_quad_dotted("0.1.0-beta.1"), "0.1.0.0");
        assert_eq!(version_quad_dotted("1.2.3"), "1.2.3.0");
        assert_eq!(version_quad_dotted("2.4.6-rc.1+meta"), "2.4.6.0");
    }

    #[test]
    fn size_formatting_is_readable() {
        assert_eq!(format_size(512), "512 bytes");
        assert_eq!(format_size(2048), "2.0 KiB (2048 bytes)");
        assert_eq!(format_size(3 * 1024 * 1024), "3.00 MiB (3145728 bytes)");
    }
}
