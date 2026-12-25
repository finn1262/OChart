//! Build script for the OChart executable.
//!
//! Embeds the Windows icon, application manifest (per-monitor DPI v2, Windows 10/11
//! compatibility, UTF-8 active code page) and a VERSIONINFO resource into `ochart.exe`.
//! The resources are compiled with the GNU resource compiler (`windres`) and linked into the
//! binary. No build dependencies are used. When `windres` is missing or the target is not a
//! Windows GNU toolchain, the resource step is skipped with a cargo warning so the executable
//! still builds and runs (without an embedded icon/version resource).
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

#![forbid(unsafe_code)]

use std::env;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// GCC `*endfile:` section matching the pinned MinGW-w64 toolchain, with the
/// `%:if-exists(default-manifest.o%s)` term removed so only our resource manifest is linked.
const ENDFILE_SPEC: &str = "*endfile:
%{mdaz-ftz:crtfastmath.o%s;Ofast|ffast-math|funsafe-math-optimizations:%{!shared:%{!mno-daz-ftz:crtfastmath.o%s}}}   %{fvtable-verify=none:%s;     fvtable-verify=preinit:vtv_end.o%s;     fvtable-verify=std:vtv_end.o%s}   crtend.o%s
";

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=Cargo.toml");

    let manifest_dir = match env::var_os("CARGO_MANIFEST_DIR") {
        Some(value) => PathBuf::from(value),
        None => {
            println!("cargo:warning=OChart resources skipped: CARGO_MANIFEST_DIR is not set");
            return;
        }
    };
    let packaging = manifest_dir.join("..").join("..").join("packaging");
    let icon = packaging.join("ochart.ico");
    let manifest = packaging.join("ochart.manifest");
    println!("cargo:rerun-if-changed={}", icon.display());
    println!("cargo:rerun-if-changed={}", manifest.display());

    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if target_os != "windows" || target_env != "gnu" {
        println!(
            "cargo:warning=OChart resources skipped: embedded icon/manifest/version are built for the Windows GNU toolchain (windres), current target is {target_os}/{target_env}"
        );
        return;
    }

    let version = env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.0.0".to_owned());
    let quad = version_quad(&version);

    let out_dir = match env::var_os("OUT_DIR") {
        Some(value) => PathBuf::from(value),
        None => {
            println!("cargo:warning=OChart resources skipped: OUT_DIR is not set");
            return;
        }
    };
    if let Err(error) = fs::create_dir_all(&out_dir) {
        println!("cargo:warning=OChart resources skipped: cannot create OUT_DIR: {error}");
        return;
    }

    let manifest_text = match fs::read_to_string(&manifest) {
        Ok(text) => text,
        Err(error) => {
            println!(
                "cargo:warning=OChart resources skipped: cannot read {}: {error}",
                manifest.display()
            );
            return;
        }
    };
    let manifest_out = out_dir.join("ochart.manifest");
    if let Err(error) = fs::write(
        &manifest_out,
        replace_assembly_version(&manifest_text, &quad),
    ) {
        println!("cargo:warning=OChart resources skipped: cannot write manifest: {error}");
        return;
    }

    let Some(icon_path) = rc_path(&icon) else {
        println!(
            "cargo:warning=OChart resources skipped: icon path is not valid Unicode: {}",
            icon.display()
        );
        return;
    };
    let Some(manifest_path) = rc_path(&manifest_out) else {
        println!("cargo:warning=OChart resources skipped: manifest path is not valid Unicode");
        return;
    };

    let rc_out = out_dir.join("ochart_resources.rc");
    if let Err(error) = fs::write(
        &rc_out,
        rc_script(&icon_path, &manifest_path, &quad, &version),
    ) {
        println!("cargo:warning=OChart resources skipped: cannot write resource script: {error}");
        return;
    }

    let object = out_dir.join("ochart_resources.o");
    let compiler: OsString = env::var_os("WINDRES").unwrap_or_else(|| "windres".into());
    let output = Command::new(&compiler)
        .arg("-O")
        .arg("coff")
        .arg("-i")
        .arg(&rc_out)
        .arg("-o")
        .arg(&object)
        .output();
    let output = match output {
        Ok(output) => output,
        Err(error) => {
            println!(
                "cargo:warning=OChart resources skipped: could not run windres ({error}); install the GNU binutils windres or set WINDRES to embed the icon, manifest and version resource"
            );
            return;
        }
    };
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let preview: String = stderr.trim().chars().take(400).collect();
        println!(
            "cargo:warning=OChart resources skipped: windres failed with {}: {preview}",
            output.status
        );
        return;
    }

    let spec_out = out_dir.join("ochart-no-default-manifest.spec");
    if let Err(error) = fs::write(&spec_out, ENDFILE_SPEC) {
        println!("cargo:warning=OChart resources skipped: cannot write gcc spec file: {error}");
        return;
    }

    println!("cargo:rustc-link-arg-bins={}", object.display());
    println!("cargo:rustc-link-arg-bins=-specs={}", spec_out.display());
}

/// Converts a Cargo version such as `0.1.0-beta.1` into the four numeric fields of
/// `FILEVERSION`/`PRODUCTVERSION` (non-numeric prerelease parts and missing fields become 0).
fn version_quad(version: &str) -> [u16; 4] {
    let mut quad = [0u16; 4];
    let numeric = version.split(['-', '+']).next().unwrap_or(version);
    for (slot, part) in quad.iter_mut().zip(numeric.split('.')) {
        *slot = part.parse::<u16>().unwrap_or(0);
    }
    quad
}

/// Rewrites the `version` attribute of the manifest's `assemblyIdentity` element.
fn replace_assembly_version(manifest: &str, quad: &[u16; 4]) -> String {
    let formatted = format!("{}.{}.{}.{}", quad[0], quad[1], quad[2], quad[3]);
    let Some(identity_start) = manifest.find("<assemblyIdentity") else {
        return manifest.to_owned();
    };
    let Some(tag_len) = manifest[identity_start..].find('>') else {
        return manifest.to_owned();
    };
    let tag = &manifest[identity_start..identity_start + tag_len];
    let Some(version_at) = tag.find("version=\"") else {
        return manifest.to_owned();
    };
    let value_start = identity_start + version_at + "version=\"".len();
    let Some(value_end_rel) = manifest[value_start..].find('"') else {
        return manifest.to_owned();
    };
    let value_end = value_start + value_end_rel;
    let mut replaced = String::with_capacity(manifest.len() + formatted.len());
    replaced.push_str(&manifest[..value_start]);
    replaced.push_str(&formatted);
    replaced.push_str(&manifest[value_end..]);
    replaced
}

/// Formats an absolute path for an RC resource statement using forward slashes.
fn rc_path(path: &Path) -> Option<String> {
    let text = path.to_str()?;
    Some(text.replace('\\', "/").replace('"', ""))
}

/// Builds the windres resource script: icon, manifest and VERSIONINFO.
fn rc_script(icon: &str, manifest: &str, quad: &[u16; 4], version: &str) -> String {
    let quad_text = format!("{},{},{},{}", quad[0], quad[1], quad[2], quad[3]);
    let version = version.replace('\0', "");
    format!(
        "1 ICON \"{icon}\"\n\
         1 24 \"{manifest}\"\n\
         1 VERSIONINFO\n\
         FILEVERSION {quad_text}\n\
         PRODUCTVERSION {quad_text}\n\
         FILEFLAGSMASK 0x3fL\n\
         FILEFLAGS 0x0L\n\
         FILEOS 0x40004L\n\
         FILETYPE 0x1L\n\
         FILESUBTYPE 0x0L\n\
         BEGIN\n\
           BLOCK \"StringFileInfo\"\n\
           BEGIN\n\
             BLOCK \"040904b0\"\n\
             BEGIN\n\
               VALUE \"CompanyName\", \"OChart contributors\"\n\
               VALUE \"FileDescription\", \"OChart - native local-first charting workstation for Windows\"\n\
               VALUE \"FileVersion\", \"{version}\"\n\
               VALUE \"InternalName\", \"ochart\"\n\
               VALUE \"LegalCopyright\", \"Copyright (c) OChart contributors. Licensed AGPL-3.0-only.\"\n\
               VALUE \"OriginalFilename\", \"ochart.exe\"\n\
               VALUE \"ProductName\", \"OChart\"\n\
               VALUE \"ProductVersion\", \"{version}\"\n\
             END\n\
           END\n\
           BLOCK \"VarFileInfo\"\n\
           BEGIN\n\
             VALUE \"Translation\", 0x409, 1200\n\
           END\n\
         END\n"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prerelease_versions_map_to_numeric_quads() {
        assert_eq!(version_quad("0.1.0-beta.1"), [0, 1, 0, 0]);
        assert_eq!(version_quad("1.2.3"), [1, 2, 3, 0]);
        assert_eq!(version_quad("2.4.6-rc.1+build.7"), [2, 4, 6, 0]);
        assert_eq!(version_quad("garbage"), [0, 0, 0, 0]);
    }

    #[test]
    fn manifest_version_is_replaced_and_rc_escapes_paths() {
        let manifest = "<assembly><assemblyIdentity type=\"win32\" version=\"9.9.9.9\" name=\"x\"/></assembly>";
        let replaced = replace_assembly_version(manifest, &[0, 1, 0, 0]);
        assert!(replaced.contains("version=\"0.1.0.0\""));
        assert!(!replaced.contains("9.9.9.9"));
        let script = rc_script(
            "E:/icon.ico",
            "E:/ochart.manifest",
            &[0, 1, 0, 0],
            "0.1.0-beta.1",
        );
        assert!(script.contains("1 ICON \"E:/icon.ico\""));
        assert!(script.contains("1 24 \"E:/ochart.manifest\""));
        assert!(script.contains("FILEVERSION 0,1,0,0"));
        assert!(script.contains("VALUE \"ProductVersion\", \"0.1.0-beta.1\""));
    }

    #[test]
    fn spec_override_drops_only_the_default_manifest_term() {
        assert!(ENDFILE_SPEC.starts_with("*endfile:\n"));
        assert!(!ENDFILE_SPEC.contains("default-manifest"));
        assert!(ENDFILE_SPEC.contains("crtend.o%s"));
    }
}
