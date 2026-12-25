//! Pure helpers shared by the OChart build script (`build.rs`) and its integration tests.
//!
//! This module performs no IO and reads no environment variables, so every decision the build
//! script makes about the generated Windows resources can be unit-tested under
//! `cargo test -p ochart --locked` (see `tests/build_support.rs`). `build.rs` files are compiled
//! and run by Cargo but never by `cargo test`, which is why the helpers live in this separate
//! module included via `#[path]` from both sides.

use std::path::Path;

/// GCC `*endfile:` section matching the pinned MinGW-w64 toolchain, with the
/// `%:if-exists(default-manifest.o%s)` term removed so only our resource manifest is linked.
///
/// The MinGW-w64 gcc driver normally links a `default-manifest.o` (a long-path manifest with
/// language 0x409) into every executable through this spec. Linking our own manifest as a second
/// RT_MANIFEST resource makes GNU `ld`'s `.rsrc` merge fail with "multiple non-default
/// manifests" and leaves duplicate manifest entries in the resource tree. Passing this section
/// through `-specs=<file>` suppresses the driver's default manifest, so `ochart.exe` carries
/// exactly one RT_MANIFEST resource (ours).
pub const ENDFILE_SPEC: &str = "*endfile:
%{mdaz-ftz:crtfastmath.o%s;Ofast|ffast-math|funsafe-math-optimizations:%{!shared:%{!mno-daz-ftz:crtfastmath.o%s}}}   %{fvtable-verify=none:%s;     fvtable-verify=preinit:vtv_end.o%s;     fvtable-verify=std:vtv_end.o%s}   crtend.o%s
";

/// Whether the target toolchain embeds resources with the GNU `windres` compiler.
///
/// Only Windows GNU targets are supported; other targets skip resource embedding (with a
/// warning in a normal build, or an error when `OCHART_REQUIRE_RESOURCES=1`).
pub fn target_uses_windres(target_os: &str, target_env: &str) -> bool {
    target_os == "windows" && target_env == "gnu"
}

/// Interprets the `OCHART_REQUIRE_RESOURCES` build-script variable.
///
/// `cargo xtask package` sets it to `1` so a missing or failing `windres` fails the build
/// instead of silently producing a resource-less executable; plain `cargo build` leaves it unset
/// and only warns.
pub fn require_resources_flag(value: Option<&std::ffi::OsStr>) -> bool {
    value.and_then(std::ffi::OsStr::to_str) == Some("1")
}

/// Converts a Cargo version such as `0.1.0-beta.1` into the four numeric fields of
/// `FILEVERSION`/`PRODUCTVERSION` (non-numeric prerelease parts and missing fields become 0).
pub fn version_quad(version: &str) -> [u16; 4] {
    let mut quad = [0u16; 4];
    let numeric = version.split(['-', '+']).next().unwrap_or(version);
    for (slot, part) in quad.iter_mut().zip(numeric.split('.')) {
        *slot = part.parse::<u16>().unwrap_or(0);
    }
    quad
}

/// Rewrites the `version` attribute of the manifest's `assemblyIdentity` element.
pub fn replace_assembly_version(manifest: &str, quad: &[u16; 4]) -> String {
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

/// Formats an absolute path for an RC resource statement using forward slashes and no quotes.
pub fn rc_path(path: &Path) -> Option<String> {
    let text = path.to_str()?;
    Some(text.replace('\\', "/").replace('"', ""))
}

/// Builds the windres resource script: icon, manifest and VERSIONINFO.
pub fn rc_script(icon: &str, manifest: &str, quad: &[u16; 4], version: &str) -> String {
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

/// The gcc argument that applies the manifest override spec file.
///
/// Returned as one argv item (`-specs=<path>`), so checkout paths containing spaces work.
pub fn spec_arg(spec: &Path) -> String {
    format!("-specs={}", spec.display())
}

#[cfg(test)]
mod tests {
    //! Tests for the helpers when this module is compiled as part of the integration test
    //! crate (`tests/build_support.rs`). `build.rs` itself never compiles this block.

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
