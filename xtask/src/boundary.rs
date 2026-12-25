use std::fs;
use std::path::Path;

struct CrateRule {
    package: &'static str,
    allowed_internal: &'static [&'static str],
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

const CRATE_RULES: &[CrateRule] = &[
    CrateRule {
        package: "ochart-core",
        allowed_internal: &[],
    },
    CrateRule {
        package: "ochart-sdk",
        allowed_internal: &["ochart-core"],
    },
    CrateRule {
        package: "ochart-net",
        allowed_internal: &["ochart-core"],
    },
    CrateRule {
        package: "ochart-data",
        allowed_internal: &["ochart-core", "ochart-net"],
    },
    CrateRule {
        package: "ochart-adapters",
        allowed_internal: &["ochart-core", "ochart-sdk", "ochart-data", "ochart-net"],
    },
    CrateRule {
        package: "ochart-indicators",
        allowed_internal: &["ochart-core", "ochart-sdk"],
    },
    CrateRule {
        package: "ochart-engine",
        allowed_internal: &["ochart-core", "ochart-render"],
    },
    CrateRule {
        package: "ochart-gfx",
        allowed_internal: &[],
    },
    CrateRule {
        package: "ochart-gfx-d3d11",
        allowed_internal: &["ochart-gfx"],
    },
    CrateRule {
        package: "ochart-text",
        allowed_internal: &["ochart-core"],
    },
    CrateRule {
        package: "ochart-text-directwrite",
        allowed_internal: &["ochart-text"],
    },
    CrateRule {
        package: "ochart-render",
        allowed_internal: &["ochart-core", "ochart-gfx", "ochart-text"],
    },
    CrateRule {
        package: "ochart-platform",
        allowed_internal: &[],
    },
    CrateRule {
        package: "ochart-platform-windows",
        allowed_internal: &["ochart-platform"],
    },
    CrateRule {
        package: "ochart-ui",
        allowed_internal: &[
            "ochart-core",
            "ochart-render",
            "ochart-text",
            "ochart-platform",
        ],
    },
    CrateRule {
        package: "ochart-storage",
        allowed_internal: &["ochart-core"],
    },
    CrateRule {
        package: "ochart-alerts",
        allowed_internal: &["ochart-core", "ochart-net", "ochart-storage"],
    },
    CrateRule {
        package: "ochart-replay",
        allowed_internal: &["ochart-core"],
    },
    CrateRule {
        package: "ochart",
        allowed_internal: PRODUCT_CRATES,
    },
    CrateRule {
        package: "xtask",
        allowed_internal: &[],
    },
];

const ALLOWED_RUNTIME: &[&str] = &["windows", "rustls", "serde", "serde_json", "sha2", "hmac"];
const ALLOWED_DEV: &[&str] = &["proptest", "criterion", "tempfile"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DependencyKind {
    Runtime,
    Dev,
    Build,
}

pub fn check(root: &Path) -> Result<(), String> {
    let crates_dir = root.join("crates");
    if crates_dir.is_dir() {
        for entry in
            fs::read_dir(&crates_dir).map_err(|error| format!("cannot read crates dir: {error}"))?
        {
            let entry = entry.map_err(|error| format!("cannot read crates entry: {error}"))?;
            if !entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false) {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            if !CRATE_RULES.iter().any(|rule| rule.package == name) {
                return Err(format!("crate '{name}' under crates/ has no boundary rule"));
            }
        }
    }

    for rule in CRATE_RULES {
        let manifest = manifest_path(root, rule.package);
        let content = fs::read_to_string(&manifest)
            .map_err(|error| format!("missing manifest for {}: {error}", rule.package))?;
        validate_manifest(rule.package, &content)?;
    }

    println!(
        "crate boundary check passed ({} packages, runtime allowlist: {})",
        CRATE_RULES.len(),
        ALLOWED_RUNTIME.join(", ")
    );
    Ok(())
}

fn manifest_path(root: &Path, package: &str) -> std::path::PathBuf {
    if package == "ochart" {
        root.join("apps/ochart/Cargo.toml")
    } else if package == "xtask" {
        root.join("xtask/Cargo.toml")
    } else {
        root.join("crates").join(package).join("Cargo.toml")
    }
}

fn validate_manifest(package: &str, manifest: &str) -> Result<(), String> {
    let Some(rule) = CRATE_RULES.iter().find(|rule| rule.package == package) else {
        return Err(format!("no boundary rule for package '{package}'"));
    };

    for (dependency, kind) in dependencies(manifest) {
        if PRODUCT_CRATES.contains(&dependency.as_str()) {
            if !rule.allowed_internal.contains(&dependency.as_str()) {
                return Err(format!(
                    "crate boundary violation: '{package}' may not depend on internal crate '{dependency}'"
                ));
            }
        } else if (kind == DependencyKind::Dev && ALLOWED_DEV.contains(&dependency.as_str()))
            || (kind != DependencyKind::Dev && ALLOWED_RUNTIME.contains(&dependency.as_str()))
        {
            continue;
        } else {
            return Err(format!(
                "dependency '{dependency}' in '{package}' is outside the approved D8 foundation allowlist; owner approval and an ADR are required"
            ));
        }
    }
    Ok(())
}

fn dependencies(manifest: &str) -> Vec<(String, DependencyKind)> {
    let mut result = Vec::new();
    let mut section: Option<DependencyKind> = None;
    for raw_line in manifest.lines() {
        let line = raw_line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            let header = line.trim_start_matches('[').trim_end_matches(']').trim();
            section = match header {
                "dependencies" => Some(DependencyKind::Runtime),
                "dev-dependencies" => Some(DependencyKind::Dev),
                "build-dependencies" => Some(DependencyKind::Build),
                _ => None,
            };
            continue;
        }
        let Some(kind) = section else {
            continue;
        };
        if let Some((key, _value)) = line.split_once('=') {
            let name = key.trim().trim_matches('"').to_owned();
            if !name.is_empty() {
                result.push((name, kind));
            }
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_dependency_sections() {
        let manifest = "[package]\nname = \"demo\"\n\n[dependencies]\nochart-core = { path = \"../ochart-core\" }\nserde = \"1\"\n\n[dev-dependencies]\nproptest = \"1\"\n";
        let deps = dependencies(manifest);
        assert_eq!(
            deps,
            vec![
                ("ochart-core".to_owned(), DependencyKind::Runtime),
                ("serde".to_owned(), DependencyKind::Runtime),
                ("proptest".to_owned(), DependencyKind::Dev),
            ]
        );
    }

    #[test]
    fn internal_boundary_violation_is_rejected() {
        let manifest = "[dependencies]\nochart-net = { path = \"../ochart-net\" }\n";
        let error = validate_manifest("ochart-core", manifest).expect_err("must reject");
        assert!(error.contains("may not depend on internal crate 'ochart-net'"));
    }

    #[test]
    fn allowed_internal_and_foundation_dependencies_pass() {
        let manifest = "[dependencies]\nochart-core = { path = \"../ochart-core\" }\nserde = \"1\"\n[dev-dependencies]\nproptest = \"1\"\n";
        validate_manifest("ochart-sdk", manifest).expect("allowed dependencies pass");
    }

    #[test]
    fn unknown_external_dependency_is_rejected() {
        let manifest = "[dependencies]\ntokio = \"1\"\n";
        let error = validate_manifest("ochart-data", manifest).expect_err("must reject");
        assert!(error.contains("outside the approved D8 foundation allowlist"));
    }
}
