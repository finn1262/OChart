//! Integration tests for the pure helpers used by `apps/ochart/build.rs`.
//!
//! `build.rs` is a build script: Cargo compiles and runs it, but `cargo test` never compiles its
//! `#[cfg(test)]` items. This test crate includes the same helper module via `#[path]`, so the
//! resource-planning logic (`build_support.rs`, including its own three helper tests) actually
//! runs under `cargo test -p ochart --locked`.

#![forbid(unsafe_code)]

#[path = "../build_support.rs"]
mod build_support;

use std::ffi::OsStr;
use std::path::Path;

use build_support::{rc_path, require_resources_flag, spec_arg, target_uses_windres, version_quad};

#[test]
fn target_check_accepts_only_windows_gnu() {
    assert!(target_uses_windres("windows", "gnu"));
    assert!(!target_uses_windres("windows", "msvc"));
    assert!(!target_uses_windres("linux", "gnu"));
    assert!(!target_uses_windres("", ""));
}

#[test]
fn require_resources_flag_accepts_only_exactly_one() {
    assert!(require_resources_flag(Some(OsStr::new("1"))));
    assert!(!require_resources_flag(None));
    assert!(!require_resources_flag(Some(OsStr::new("0"))));
    assert!(!require_resources_flag(Some(OsStr::new("true"))));
    assert!(!require_resources_flag(Some(OsStr::new(""))));
}

#[test]
fn rc_path_uses_forward_slashes_and_drops_quotes() {
    let path = rc_path(Path::new("E:\\AI Vault\\packaging\\ochart.ico"));
    assert_eq!(path.as_deref(), Some("E:/AI Vault/packaging/ochart.ico"));
    let quoted = rc_path(Path::new("C:\\dir\\\"odd\".ico"));
    assert_eq!(quoted.as_deref(), Some("C:/dir/odd.ico"));
}

#[test]
fn spec_argument_is_one_argv_item_even_with_spaces() {
    let arg = spec_arg(Path::new(
        "E:\\AI Vault\\target\\ochart-no-default-manifest.spec",
    ));
    assert_eq!(
        arg,
        "-specs=E:\\AI Vault\\target\\ochart-no-default-manifest.spec"
    );
    assert_eq!(arg.matches("-specs=").count(), 1);
}

#[test]
fn version_quad_handles_prerelease_and_padding() {
    assert_eq!(version_quad("0.1.0-beta.1"), [0, 1, 0, 0]);
    assert_eq!(version_quad("0.2.0"), [0, 2, 0, 0]);
    assert_eq!(version_quad("10.20.30.40-rc.1"), [10, 20, 30, 40]);
}
