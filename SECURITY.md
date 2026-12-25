# Security Policy

OChart is local-first desktop software. It has no server, no account system and no telemetry or automatic crash uploads.

## Supported versions

OChart is in pre-release development (M0). No version has been released yet; security fixes target `main` and, once they exist, the latest pre-release.

## Reporting a vulnerability

Do not report vulnerabilities in public issues, discussions or pull requests.

Use GitHub private vulnerability reporting: open the repository Security tab and choose **Report a vulnerability** (https://github.com/finn1262/OChart/security/advisories/new). Include:

- affected commit or version;
- a clear description of the issue and its impact;
- reproduction steps or a proof of concept;
- any suggested remediation.

Do not include real secrets, API keys, personal data or third-party confidential data in the report. We aim to acknowledge reports on a best-effort basis, investigate and coordinate disclosure after a fix is available. Please give us reasonable time to remediate before public disclosure.

## In scope

- Application and library code in this repository, including parsers for untrusted input (network frames, CSV/JSON imports, workspace and data files).
- TLS certificate verification and outbound HTTP/WebSocket behavior.
- Webhook URL validation, signing and secret handling.
- Local storage, crash recovery and data-file integrity.

## Out of scope

- Vulnerabilities in the operating system, GPU driver or other third-party components outside this repository.
- Social engineering and physical access attacks.
- Reports derived only from automated scanners without a concrete, reproducible impact.
