//! Build script for the OChart executable.
//!
//! Embeds the Windows icon, application manifest (per-monitor DPI v2, Windows 10/11
//! compatibility, UTF-8 active code page) and a VERSIONINFO resource into `ochart.exe`.
//! The resources are compiled with the GNU resource compiler (`windres`) and linked into the
//! binary. No build dependencies are used.
//!
//! When `windres` is missing or fails, or the target is not the Windows GNU toolchain, a plain
//! `cargo build` skips resource embedding with a cargo warning so the executable still builds and
//! runs. `cargo xtask package` sets `OCHART_REQUIRE_RESOURCES=1` for its release build so the
//! same conditions fail the build instead of silently producing a resource-less executable.
//!
//! # Why `-specs=` is passed to the linker
//!
//! The MinGW-w64 gcc driver normally links a `default-manifest.o` (a long-path manifest with
//! language 0x409) into every executable through its `*endfile:` spec. Linking our own manifest
//! as a second RT_MANIFEST resource makes GNU `ld`'s `.rsrc` merge fail with "multiple
//! non-default manifests" and leaves duplicate manifest entries in the resource tree. The build
//! script therefore writes a minimal gcc spec file that repeats the toolchain's `*endfile:`
//! section without the `default-manifest.o` term and passes it as `-specs=<file>`, so our
//! manifest is the only one linked. The spec file path is passed as a single argv item, so it
//! works even when the checkout path contains spaces.
//!
//! The pure planning helpers (`version_quad`, `replace_assembly_version`, `rc_path`,
//! `rc_script`, the gcc spec section, target/flag checks) live in `build_support.rs` and are
//! tested by `tests/build_support.rs` under `cargo test -p ochart --locked`.

#![forbid(unsafe_code)]

#[path = "build_support.rs"]
mod build_support;

use std::env;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use build_support::{
    ENDFILE_SPEC, rc_path, rc_script, replace_assembly_version, require_resources_flag, spec_arg,
    target_uses_windres, version_quad,
};

fn main() {
    // Cargo-provided variables (target, package version, OUT_DIR) are tracked automatically;
    // the environment variables this script reads are declared here so changing WINDRES (or PATH,
    // which locates windres) re-runs the script instead of replaying a stale resource-less build.
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=Cargo.toml");
    println!("cargo:rerun-if-env-changed=WINDRES");
    println!("cargo:rerun-if-env-changed=PATH");
    println!("cargo:rerun-if-env-changed=OCHART_REQUIRE_RESOURCES");

    let require_resources =
        require_resources_flag(env::var_os("OCHART_REQUIRE_RESOURCES").as_deref());
    if let Err(message) = run() {
        if require_resources {
            eprintln!(
                "error: OChart resource embedding failed (OCHART_REQUIRE_RESOURCES=1): {message}"
            );
            std::process::exit(1);
        }
        println!("cargo:warning=OChart resources skipped: {message}");
    }
}

fn run() -> Result<(), String> {
    let manifest_dir = env::var_os("CARGO_MANIFEST_DIR")
        .map(PathBuf::from)
        .ok_or_else(|| "CARGO_MANIFEST_DIR is not set".to_owned())?;
    let packaging = manifest_dir.join("..").join("..").join("packaging");
    let icon = packaging.join("ochart.ico");
    let manifest = packaging.join("ochart.manifest");
    println!("cargo:rerun-if-changed={}", icon.display());
    println!("cargo:rerun-if-changed={}", manifest.display());

    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if !target_uses_windres(&target_os, &target_env) {
        return Err(format!(
            "embedded icon/manifest/version are built for the Windows GNU toolchain (windres); current target is {target_os}/{target_env}"
        ));
    }

    let version = env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.0.0".to_owned());
    let quad = version_quad(&version);
    let out_dir = env::var_os("OUT_DIR")
        .map(PathBuf::from)
        .ok_or_else(|| "OUT_DIR is not set".to_owned())?;
    fs::create_dir_all(&out_dir)
        .map_err(|error| format!("cannot create OUT_DIR {}: {error}", out_dir.display()))?;

    let manifest_text = fs::read_to_string(&manifest).map_err(|error| {
        format!(
            "cannot read application manifest {}: {error}",
            manifest.display()
        )
    })?;
    let manifest_out = out_dir.join("ochart.manifest");
    fs::write(
        &manifest_out,
        replace_assembly_version(&manifest_text, &quad),
    )
    .map_err(|error| format!("cannot write manifest {}: {error}", manifest_out.display()))?;

    let icon_path = rc_path(&icon)
        .ok_or_else(|| format!("icon path is not valid Unicode: {}", icon.display()))?;
    let manifest_path = rc_path(&manifest_out)
        .ok_or_else(|| "generated manifest path is not valid Unicode".to_owned())?;

    let rc_out = out_dir.join("ochart_resources.rc");
    fs::write(
        &rc_out,
        rc_script(&icon_path, &manifest_path, &quad, &version),
    )
    .map_err(|error| format!("cannot write resource script {}: {error}", rc_out.display()))?;

    let object = out_dir.join("ochart_resources.o");
    let compiler: OsString = env::var_os("WINDRES").unwrap_or_else(|| "windres".into());
    compile_rc(&compiler, &rc_out, &object)?;

    let spec_out = out_dir.join("ochart-no-default-manifest.spec");
    fs::write(&spec_out, ENDFILE_SPEC)
        .map_err(|error| format!("cannot write gcc spec file {}: {error}", spec_out.display()))?;

    println!("cargo:rustc-link-arg-bins={}", object.display());
    println!("cargo:rustc-link-arg-bins={}", spec_arg(&spec_out));
    Ok(())
}

fn compile_rc(compiler: &OsString, rc_file: &Path, object: &Path) -> Result<(), String> {
    let output = Command::new(compiler)
        .arg("-O")
        .arg("coff")
        .arg("-i")
        .arg(rc_file)
        .arg("-o")
        .arg(object)
        .output()
        .map_err(|error| {
            format!(
                "could not run windres ({error}); install the GNU binutils windres or set WINDRES to embed the icon, manifest and version resource"
            )
        })?;
    if output.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    let preview: String = stderr.trim().chars().take(400).collect();
    Err(format!("windres failed with {}: {preview}", output.status))
}
