use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

struct CrateRule {
    package: &'static str,
    allowed_internal: &'static [&'static str],
    allowed_foundation: &'static [&'static str],
}

const PRODUCT_CRATES: &[&str] = &[
    "ochart-core",
    "ochart-sdk",
    "ochart-net",
    "ochart-data",
    "ochart-adapters",
    "ochart-indicators",
    "ochart-engine",
    "ochart-gfx",
    "ochart-gfx-d3d11",
    "ochart-text",
    "ochart-text-directwrite",
    "ochart-render",
    "ochart-platform",
    "ochart-platform-windows",
    "ochart-ui",
    "ochart-storage",
    "ochart-alerts",
    "ochart-replay",
];

const FOUNDATION_DEV: &[&str] = &["proptest", "criterion", "tempfile"];
const BACKEND_CRATES: &[&str] = &[
    "ochart-gfx-d3d11",
    "ochart-text-directwrite",
    "ochart-platform-windows",
    "ochart-net",
];
const PLATFORM_SOURCE_TOKENS: &[&str] = &[
    "windows::",
    "windows_sys::",
    "DirectWrite::",
    "D3D11CreateDevice",
    "CreateWindowExW",
];

const CRATE_RULES: &[CrateRule] = &[
    CrateRule {
        package: "ochart-core",
        allowed_internal: &[],
        allowed_foundation: &[],
    },
    CrateRule {
        package: "ochart-sdk",
        allowed_internal: &["ochart-core"],
        allowed_foundation: &[],
    },
    CrateRule {
        package: "ochart-net",
        allowed_internal: &["ochart-core"],
        allowed_foundation: &["rustls", "windows"],
    },
    CrateRule {
        package: "ochart-data",
        allowed_internal: &["ochart-core", "ochart-net"],
        allowed_foundation: &["serde", "serde_json", "sha2", "hmac"],
    },
    CrateRule {
        package: "ochart-adapters",
        allowed_internal: &["ochart-core", "ochart-sdk", "ochart-data", "ochart-net"],
        allowed_foundation: &["serde", "serde_json"],
    },
    CrateRule {
        package: "ochart-indicators",
        allowed_internal: &["ochart-core", "ochart-sdk"],
        allowed_foundation: &[],
    },
    CrateRule {
        package: "ochart-engine",
        allowed_internal: &["ochart-core", "ochart-render"],
        allowed_foundation: &[],
    },
    CrateRule {
        package: "ochart-gfx",
        allowed_internal: &[],
        allowed_foundation: &[],
    },
    CrateRule {
        package: "ochart-gfx-d3d11",
        allowed_internal: &["ochart-gfx"],
        allowed_foundation: &["windows"],
    },
    CrateRule {
        package: "ochart-text",
        allowed_internal: &["ochart-core"],
        allowed_foundation: &[],
    },
    CrateRule {
        package: "ochart-text-directwrite",
        allowed_internal: &["ochart-text"],
        allowed_foundation: &["windows"],
    },
    CrateRule {
        package: "ochart-render",
        allowed_internal: &["ochart-core", "ochart-gfx", "ochart-text"],
        allowed_foundation: &[],
    },
    CrateRule {
        package: "ochart-platform",
        allowed_internal: &[],
        allowed_foundation: &[],
    },
    CrateRule {
        package: "ochart-platform-windows",
        allowed_internal: &["ochart-platform"],
        allowed_foundation: &["windows"],
    },
    CrateRule {
        package: "ochart-ui",
        allowed_internal: &[
            "ochart-core",
            "ochart-render",
            "ochart-text",
            "ochart-platform",
        ],
        allowed_foundation: &[],
    },
    CrateRule {
        package: "ochart-storage",
        allowed_internal: &["ochart-core"],
        allowed_foundation: &["serde", "serde_json", "sha2"],
    },
    CrateRule {
        package: "ochart-alerts",
        allowed_internal: &["ochart-core", "ochart-net", "ochart-storage"],
        allowed_foundation: &["serde", "serde_json", "sha2", "hmac"],
    },
    CrateRule {
        package: "ochart-replay",
        allowed_internal: &["ochart-core"],
        allowed_foundation: &[],
    },
    CrateRule {
        package: "example-adapter",
        allowed_internal: &["ochart-core", "ochart-sdk"],
        allowed_foundation: &[],
    },
    CrateRule {
        package: "example-indicator",
        allowed_internal: &["ochart-core", "ochart-sdk"],
        allowed_foundation: &[],
    },
    CrateRule {
        package: "ochart",
        allowed_internal: PRODUCT_CRATES,
        allowed_foundation: &[],
    },
    CrateRule {
        package: "xtask",
        allowed_internal: &[],
        allowed_foundation: &["serde_json"],
    },
];

pub fn check(root: &Path) -> Result<(), String> {
    let metadata = load_metadata(root)?;
    validate_workspace(&metadata, CRATE_RULES)?;
    scan_sources(root)?;
    println!(
        "crate boundary check passed ({} packages via cargo metadata + source scan)",
        CRATE_RULES.len()
    );
    Ok(())
}

fn load_metadata(root: &Path) -> Result<Value, String> {
    let output = Command::new("cargo")
        .args(["metadata", "--format-version", "1", "--no-deps"])
        .current_dir(root)
        .output()
        .map_err(|error| format!("failed to run cargo metadata: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "cargo metadata failed: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    serde_json::from_slice(&output.stdout)
        .map_err(|error| format!("invalid cargo metadata JSON: {error}"))
}

fn validate_workspace(metadata: &Value, rules: &[CrateRule]) -> Result<(), String> {
    let member_ids: BTreeSet<&str> = metadata["workspace_members"]
        .as_array()
        .ok_or("cargo metadata missing workspace_members")?
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let packages = metadata["packages"]
        .as_array()
        .ok_or("cargo metadata missing packages")?;

    let mut workspace_names = BTreeSet::new();
    let mut workspace_packages = Vec::new();
    for package in packages {
        let id = package["id"].as_str().ok_or("package missing id")?;
        if !member_ids.contains(id) {
            continue;
        }
        let name = package["name"]
            .as_str()
            .ok_or("package missing name")?
            .to_owned();
        workspace_names.insert(name.clone());
        workspace_packages.push((name, package));
    }

    for rule in rules {
        if !workspace_names.contains(rule.package) {
            return Err(format!(
                "expected workspace package '{}' not found",
                rule.package
            ));
        }
    }

    for (name, package) in &workspace_packages {
        let Some(rule) = rules.iter().find(|rule| rule.package == name) else {
            return Err(format!("workspace package '{name}' has no boundary rule"));
        };
        let dependencies = package["dependencies"]
            .as_array()
            .ok_or_else(|| format!("package '{name}' missing dependencies array"))?;
        validate_dependencies(rule, dependencies, &workspace_names)?;
    }
    Ok(())
}

fn validate_dependencies(
    rule: &CrateRule,
    dependencies: &[Value],
    workspace_names: &BTreeSet<String>,
) -> Result<(), String> {
    for dependency in dependencies {
        let actual = dependency["name"]
            .as_str()
            .ok_or("dependency missing name")?;
        let declared = dependency["rename"].as_str().unwrap_or(actual);
        let kind = dependency["kind"].as_str();
        let kind_label = match kind {
            None => "normal",
            Some("dev") => "dev",
            Some("build") => "build",
            Some(other) => other,
        };
        let target_note = dependency["target"]
            .as_str()
            .map(|target| format!(" for target {target}"))
            .unwrap_or_default();

        if workspace_names.contains(actual) {
            if !rule.allowed_internal.contains(&actual) {
                return Err(format!(
                    "crate boundary violation: '{}' must not depend on internal crate '{}' ({kind_label} dependency{target_note})",
                    rule.package, declared
                ));
            }
            continue;
        }

        let allowed = match kind {
            Some("dev") => FOUNDATION_DEV.contains(&actual),
            _ => rule.allowed_foundation.contains(&actual),
        };
        if !allowed {
            return Err(format!(
                "dependency '{}' in '{}' ({kind_label} dependency{target_note}) is outside the approved D8 foundation allowlist for this crate; owner approval and an ADR are required",
                declared, rule.package
            ));
        }
    }
    Ok(())
}

fn scan_sources(root: &Path) -> Result<(), String> {
    for rule in CRATE_RULES {
        let src_dir = source_dir(root, rule.package);
        if !src_dir.is_dir() {
            return Err(format!(
                "missing source directory for '{}': {}",
                rule.package,
                src_dir.display()
            ));
        }
        let files = rust_files(&src_dir)?;
        if files.is_empty() {
            return Err(format!(
                "package '{}' has no Rust source files",
                rule.package
            ));
        }

        for root_file in ["lib.rs", "main.rs"] {
            let path = src_dir.join(root_file);
            if !path.exists() {
                continue;
            }
            let text = fs::read_to_string(&path)
                .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
            if !BACKEND_CRATES.contains(&rule.package) && !text.contains("#![forbid(unsafe_code)]")
            {
                return Err(format!(
                    "package '{}' must start {} with #![forbid(unsafe_code)]",
                    rule.package,
                    path.display()
                ));
            }
        }

        let allows_windows = rule.allowed_foundation.contains(&"windows");
        let is_backend = BACKEND_CRATES.contains(&rule.package);
        for file in &files {
            let text = fs::read_to_string(file)
                .map_err(|error| format!("cannot read {}: {error}", file.display()))?;
            if is_backend && contains_unsafe_code(&text) && !text.contains("// SAFETY:") {
                return Err(format!(
                    "backend crate '{}' uses unsafe code without a // SAFETY: comment in {}",
                    rule.package,
                    file.display()
                ));
            }
            for (index, line) in text.lines().enumerate() {
                let code = code_without_comments_and_strings(line);
                if !is_backend && is_unsafe_code_line(&code) {
                    return Err(format!(
                        "unsafe code in non-backend crate '{}' at {}:{}",
                        rule.package,
                        file.display(),
                        index + 1
                    ));
                }
                if !allows_windows && rule.package != "xtask" {
                    for token in PLATFORM_SOURCE_TOKENS {
                        if contains_platform_token(&code, token) {
                            return Err(format!(
                                "platform API token '{token}' in '{}' at {}:{} is not allowed for this crate",
                                rule.package,
                                file.display(),
                                index + 1
                            ));
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

fn source_dir(root: &Path, package: &str) -> PathBuf {
    if package == "ochart" {
        root.join("apps/ochart/src")
    } else if package == "xtask" {
        root.join("xtask/src")
    } else if package.starts_with("example-") {
        root.join("examples").join(package).join("src")
    } else {
        root.join("crates").join(package).join("src")
    }
}

fn rust_files(dir: &Path) -> Result<Vec<PathBuf>, String> {
    let mut files = Vec::new();
    collect_rust_files(dir, &mut files)?;
    files.sort();
    Ok(files)
}

fn collect_rust_files(dir: &Path, files: &mut Vec<PathBuf>) -> Result<(), String> {
    let entries = fs::read_dir(dir)
        .map_err(|error| format!("cannot read directory {}: {error}", dir.display()))?;
    for entry in entries {
        let entry =
            entry.map_err(|error| format!("cannot read entry in {}: {error}", dir.display()))?;
        let path = entry.path();
        if path.is_dir() {
            collect_rust_files(&path, files)?;
        } else if path.extension().and_then(|extension| extension.to_str()) == Some("rs") {
            files.push(path);
        }
    }
    Ok(())
}

fn contains_platform_token(code: &str, token: &str) -> bool {
    let bytes = code.as_bytes();
    let mut search_from = 0usize;
    while let Some(offset) = code[search_from..].find(token) {
        let start = search_from + offset;
        let preceded_by_identifier =
            start > 0 && (bytes[start - 1].is_ascii_alphanumeric() || bytes[start - 1] == b'_');
        if !preceded_by_identifier {
            return true;
        }
        search_from = start + token.len();
    }
    false
}

fn contains_unsafe_code(text: &str) -> bool {
    text.lines()
        .map(code_without_comments_and_strings)
        .any(|code| is_unsafe_code_line(&code))
}

fn is_unsafe_code_line(code: &str) -> bool {
    code.contains("unsafe ") || code.contains("unsafe{")
}

fn code_without_comments_and_strings(line: &str) -> String {
    let without_comment = line.split("//").next().unwrap_or("");
    let mut result = String::new();
    let mut in_string = false;
    let mut escaped = false;
    for character in without_comment.chars() {
        if in_string {
            if escaped {
                escaped = false;
            } else if character == '\\' {
                escaped = true;
            } else if character == '"' {
                in_string = false;
                result.push(' ');
            }
            continue;
        }
        if character == '"' {
            in_string = true;
            result.push(' ');
            continue;
        }
        result.push(character);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_workspace(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ochart-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn platform_tokens_do_not_match_approved_internal_crate_names() {
        assert!(!contains_platform_token(
            "use ochart_platform_windows::NativeWindow;",
            "windows::"
        ));
        assert!(!contains_platform_token(
            "let name = \"ochart_platform_windows::NativeWindow\";",
            "windows::"
        ));
        assert!(contains_platform_token(
            "use windows::Win32::Foundation::HWND;",
            "windows::"
        ));
        assert!(contains_platform_token(
            "let x = (windows::Win32::foo());",
            "windows::"
        ));
    }

    #[test]
    fn foundation_allowlist_and_boundaries_follow_metadata() {
        let workspace = ["ochart-core", "ochart-adapters"]
            .into_iter()
            .map(str::to_owned)
            .collect::<BTreeSet<_>>();
        let core = CRATE_RULES
            .iter()
            .find(|rule| rule.package == "ochart-core")
            .expect("core rule exists");

        let windows = [serde_json::json!({
            "name": "windows",
            "kind": null,
            "rename": null,
            "target": null
        })];
        let error = validate_dependencies(core, &windows, &workspace)
            .expect_err("ochart-core must not depend on windows");
        assert!(error.contains("'windows'") && error.contains("ochart-core"));

        let targeted = [serde_json::json!({
            "name": "ochart-adapters",
            "kind": null,
            "rename": null,
            "target": "cfg(windows)"
        })];
        let error = validate_dependencies(core, &targeted, &workspace)
            .expect_err("core must not depend on adapters");
        assert!(error.contains("ochart-adapters") && error.contains("cfg(windows)"));

        let dev = [serde_json::json!({
            "name": "proptest",
            "kind": "dev",
            "rename": null,
            "target": null
        })];
        validate_dependencies(core, &dev, &workspace).expect("approved dev crate is allowed");
    }

    #[test]
    fn cargo_metadata_rejects_subtable_and_target_dependencies() {
        let dir = temp_workspace("boundary-metadata");
        for package in ["a", "b", "c"] {
            fs::create_dir_all(dir.join(package).join("src")).expect("create fixture package");
            fs::write(
                dir.join(package).join("src/lib.rs"),
                format!("//! Fixture package {package}.\n"),
            )
            .expect("write fixture lib");
        }
        fs::write(
            dir.join("Cargo.toml"),
            "[workspace]\nresolver = \"3\"\nmembers = [\"a\", \"b\", \"c\"]\n\n[workspace.dependencies]\nb = { path = \"b\" }\nc = { path = \"c\" }\n",
        )
        .expect("write workspace manifest");
        for package in ["b", "c"] {
            fs::write(
                dir.join(package).join("Cargo.toml"),
                format!(
                    "[package]\nname = \"{package}\"\nversion = \"0.0.0\"\nedition = \"2024\"\n"
                ),
            )
            .expect("write fixture package manifest");
        }
        fs::write(
            dir.join("a/Cargo.toml"),
            "[package]\nname = \"a\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[dependencies.b]\nworkspace = true\n\n[target.'cfg(windows)'.dependencies]\nc = { workspace = true }\n",
        )
        .expect("write a manifest");

        let metadata = load_metadata(&dir).expect("metadata loads for fixture workspace");
        let rules = [
            CrateRule {
                package: "a",
                allowed_internal: &["b"],
                allowed_foundation: &[],
            },
            CrateRule {
                package: "b",
                allowed_internal: &[],
                allowed_foundation: &[],
            },
            CrateRule {
                package: "c",
                allowed_internal: &[],
                allowed_foundation: &[],
            },
        ];
        let error = validate_workspace(&metadata, &rules)
            .expect_err("target-specific workspace dependency must be rejected");
        assert!(error.contains("'c'"), "unexpected error: {error}");
        assert!(error.contains("cfg(windows)"), "unexpected error: {error}");
        assert!(
            !error.contains("'b'"),
            "allowed dependency must not be reported"
        );

        let _ = fs::remove_dir_all(&dir);
    }
}
