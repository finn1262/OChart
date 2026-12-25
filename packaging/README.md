# Packaging resources

Build inputs for the OChart Windows release artifacts (issue #27). Everything here is tracked; generated artifacts go to `dist/` (gitignored) and are never committed.

| File | Purpose |
|---|---|
| `ochart.ico` | Original OChart application icon (own design: three ascending candles on a dark rounded tile; sizes 16, 24, 32, 48, 64, 128 and 256 px). No third-party assets. Embedded into `ochart.exe` and used by the installer. |
| `ochart.manifest` | Windows application manifest: per-monitor DPI v2, Windows 10/11 compatibility, `asInvoker`, long path awareness, UTF-8 active code page and Common Controls v6. Embedded into `ochart.exe` by `apps/ochart/build.rs`. |
| `ochart.iss` | Inno Setup 6 script for the per-user installer: installs to `{localappdata}\Programs\OChart`, Start Menu shortcut, optional desktop icon, registered uninstaller, no admin rights. |

## How the pieces fit

- `apps/ochart/build.rs` writes an RC script into `OUT_DIR` with the icon (`1 ICON`), manifest (`1 24`) and a `VERSIONINFO` block, compiles it with the GNU `windres` and links the object into `ochart.exe`. The manifest's `assemblyIdentity` version and both `FILEVERSION`/`PRODUCTVERSION` fields follow the package version (prerelease suffixes map to a numeric quad, e.g. `0.1.0-beta.1` -> `0.1.0.0`, while the string fields keep `0.1.0-beta.1`). Set `WINDRES` to override the compiler path; the build script declares `cargo:rerun-if-env-changed` for `WINDRES`, `PATH` and `OCHART_REQUIRE_RESOURCES` (plus the icon and manifest files), so changing the compiler or installing `windres` re-runs the script instead of replaying a stale resource-less build. The pure planning helpers and their tests live in `apps/ochart/build_support.rs` and run under `cargo test -p ochart --locked`.
- **Graceful build vs strict packaging:** a plain `cargo build` skips resource embedding with a cargo warning when `windres` is missing/failing or the target is not Windows GNU, so the executable still builds. `cargo xtask package` runs the release build with `OCHART_REQUIRE_RESOURCES=1`, which turns the same conditions into a build error (packaging never ships an executable without the icon, manifest and version resource).
- **One manifest only:** the MinGW-w64 gcc driver normally links its own `default-manifest.o` (language 0x409). Linking our manifest next to it makes GNU `ld` report `.rsrc merge failure: multiple non-default manifests` and leaves duplicate manifest entries. `build.rs` therefore writes a small gcc spec file that repeats the toolchain's `*endfile:` section without the `default-manifest.o` term and passes it via `-specs=<OUT_DIR>/ochart-no-default-manifest.spec`, so `ochart.exe` carries exactly one RT_MANIFEST resource (ours) plus the icon group and VERSIONINFO. `-specs=` takes the path as one argument and works with spaces in the checkout path.
- `cargo xtask package [--skip-smoke]` builds the release executable, stages the portable folder, writes `dist/ochart-<version>-windows-x64-portable.zip`, compiles this installer script with Inno Setup 6 (`ISCC`), writes `dist/SHA256SUMS.txt` and runs the packaged-exe smoke test unless `--skip-smoke` is given.
- The smoke test launches the staged portable `ochart.exe` with `--smoke --frames 20` and requires exit code 0 and a stdout line containing `OCHART_SMOKE_OK`. The app implements `--smoke` since Phase A (#44): it opens the real Win32 window with the Direct3D 11 backend, waits for the demo data, renders the frames and prints `OCHART_SMOKE_OK frames=20 size=... bars=... text=... elapsed_ms=...`, so the smoke run needs a desktop session with a working Direct3D 11 device. See [docs/testing.md](../docs/testing.md).
- `ISCC` is resolved from the `ISCC` environment variable, the standard Inno Setup 6 install folders (`%ProgramFiles(x86)%\Inno Setup 6`, `%ProgramFiles%\Inno Setup 6`, `%LOCALAPPDATA%\Programs\Inno Setup 6`), or `PATH`.

## Uninstall behaviour

The installer never touches user data. Workspaces, imported datasets, settings, alerts state and local crash logs live in `%LOCALAPPDATA%\OChart` (not in the install folder). On an interactive uninstall Inno asks whether to also delete that folder; the default is **No** (keep data). Silent uninstall (`unins000.exe /SILENT`) never deletes user data. Upgrade installs reuse the same `AppId` and replace the previous install in place.
