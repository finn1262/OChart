# ADR 0003 - License split and contribution sign-off

- **Status:** Accepted (owner-approved 2026-12-25 as part of D3)
- **Deciders:** OChart owner

## Context

OChart is an open-source local-first charting workstation with a Rust SDK for compile-in extensions. The owner approved the license split in decision D3: the application as a whole must remain open under AGPL-3.0-only, while reusable library crates use Apache-2.0 to keep them easy to embed. Contributions use the Developer Certificate of Origin (DCO) with no CLA.

## Decision

1. **AGPL-3.0-only** for the application as a whole and crates that are part of the product rather than reusable libraries:
   - `apps/ochart` (the `ochart` binary)
   - `ochart-net`, `ochart-adapters`, `ochart-storage`, `ochart-alerts`, `ochart-replay`
   - `ochart-gfx-d3d11`, `ochart-text-directwrite`, `ochart-platform-windows`
   - `xtask` (repository tooling, not shipped)
   - Full text: `LICENSE`.
2. **Apache-2.0** for the reusable library crates named in D3:
   - `ochart-core`, `ochart-sdk`, `ochart-engine`, `ochart-indicators`, `ochart-data`, `ochart-render`, `ochart-gfx`, `ochart-text`, `ochart-platform`, `ochart-ui`
   - Full text: `LICENSE-APACHE`.
3. Each package declares its SPDX identifier in its `Cargo.toml` (`license = "Apache-2.0"` or `"AGPL-3.0-only"`).
4. **DCO, no CLA:** every commit must be signed off (`git commit -s`, `Signed-off-by` trailer). There is no copyright assignment or contributor license agreement.
5. Third-party crates must use permissive licenses allowed by D8 (MIT, Apache-2.0, BSD, ISC, MPL-2.0) and are enforced by `cargo deny`. Copyleft runtime dependencies are not allowed; AGPL-3.0-only appears in the allowlist only for the workspace's own packages.

## Consequences

- Redistributing a modified OChart application or non-reusable crate requires AGPL-3.0-only compliance, including source availability to network users.
- Reusable library crates under `crates/` remain Apache-2.0 for SDK and ecosystem use.
- Contributions without a DCO sign-off must not be merged.
- Changing this split needs owner approval and a new or superseding ADR.
