# MINT Browser 0.6.2 — audit and implementation status

## Scope

This version implements the four requested architecture steps: Rust AdBlock compilation to Chromium DNR, Rust AI API transport through Native Messaging, profile backup/restore and a Rust resource monitor. Chromium remains the browser engine.

## Implemented in source

### 1. AdBlock Engine (Rust compiler + Chromium DNR)

- Added `adblock::compile_dnr_rules()`.
- Compiles built-in core domains, hosts-format entries, plain domains and simple ABP domain anchors.
- Supports explicit allow exceptions (`@@||domain^`) and `adblock-allow.txt` plain-domain entries.
- Groups up to 100 domains into one DNR rule and caps the total at 4,000 rules.
- Block rules use priority 1; allow exceptions use priority 2.
- Skips unsupported ABP options, regex, cosmetic, scriptlet and URL-path filters rather than broadening their meaning.
- Launcher writes `extension/mint-translate/adblock-rules.json` before Chromium starts.
- Extension worker applies dynamic rules through `chrome.declarativeNetRequest.updateDynamicRules()`.
- Default mode changed from `dns` to `dnr`; `dns`, `proxy` and `off` remain selectable.
- On non-DNR modes, launcher atomically writes an empty rules file so the extension removes its prior dynamic rules at startup. If that write fails, launch is aborted to avoid silently retaining rules the user turned off.

**Not claimed:** complete EasyList/EasyPrivacy compatibility. This compiler only handles the documented subset above. A full ABP parser requires a separate parser and a mapping for each supported option to DNR condition semantics.

### 2. AI Translate Native Messaging Host

- Added `mint-native-host` Rust binary.
- Implements Chrome's 32-bit native-endian length-prefixed UTF-8 JSON protocol.
- Requires the exact MINT extension origin; no wildcard origin is accepted.
- Supports Gemini and OpenAI-compatible chat-completions endpoints.
- Handles 429/503 retry, request timeouts, bounded response reads and no redirect forwarding.
- API URLs are parsed with the URL standard, reject embedded credentials/query/fragment, and remote URLs must use HTTPS; HTTP is allowed only for `localhost`, `127.0.0.1` and `[::1]`.
- On Windows, API keys are encrypted with the current user's DPAPI and stored under `%LOCALAPPDATA%\MINTbrowser\Secrets`; plaintext keys are not written to disk.
- Extension session storage is a development fallback used only when the Native Host cannot be launched. Page-translation batches reuse a persistent `connectNative()` port; popup key-management commands use one-shot `sendNativeMessage()` calls. The host caps translation output below Chrome's 1 MiB host-to-browser message limit.
- The Native Host ignores saved provider keys for loopback services, preventing an accidental key send to local inference endpoints.
- Extension attempts Native Messaging first and uses direct HTTPS fallback only when the host cannot be launched and a session fallback key exists.
- Installer copies the host, creates the host manifest and registers the host for Chrome/Chromium in HKCU. Uninstall removes the MINT `Secrets` directory.
- Extension manifest includes a fixed public key; the computed ID is `jjbceendgpegnfldahbbgkieeadgcfai`.

**Security limits:** DPAPI protects the key at rest for the current Windows account, but Native Messaging is not itself a secure channel. During use the key exists in host memory and in the local IPC message when supplied by the session fallback. `allowed_origins` constrains browser-mediated access; it does not defend against another local process already running as the same user.

### 3. Profile Manager

- Added `src/profile.rs` and `mint-profile` CLI.
- Backup stores the selected profile plus `User Data/Local State`. Backups are plain local files, not encrypted archives; they can contain cookies, browsing history and active session data.
- Volatile cache/crash directories and symlink entries are skipped.
- Restore stages files, moves the existing profile aside, swaps the profile directory and replaces Local State through a temporary file.
- Existing profile and prior Local State are retained as safety copies after successful restoration.
- Launcher uses sequential profile schema markers (`.mint-profile-v1` in this release). Before running the first migration on an existing unversioned profile, it creates a backup. The current v1 migration only creates missing files and does not replace existing settings.

**Not claimed:** consistent snapshots of a profile while Chromium is running. Close all MINT/Chromium processes before manual backup or restore, and before the first launch that migrates an existing profile. If the automatic pre-migration backup fails, migration returns an error and the launcher stops before changing the profile; it does not continue without the safety copy.

### 4. Resource Monitor

- Added `mint-monitor` binary using `sysinfo 0.30.13` with the optional Rayon/multithread feature disabled to reduce dependencies for the low-frequency standalone monitor.
- Aggregates process count, memory and CPU for Chromium processes whose command line contains the supplied MINT `user-data-dir`.
- Writes CSV with Unix timestamp in milliseconds, process count, aggregate resident-set memory (RSS, MiB) and CPU percentage. RSS can include shared pages; CPU is summed across processes and can exceed 100%.
- Runs standalone so normal browsing has no extra polling process.

**Not claimed:** exact equivalence with Task Manager's Private Working Set. Memory should be compared using the same measurement type and workload.

## Performance presets

- Balanced preset (`mint.ini.example`): Chromium auto-manages renderer/V8/cache limits; DNR is the default adblock path.
- Low RAM preset (`mint-low-ram.ini.example`): renderer limit 2, `process_per_site=true`, V8 old-space 192 MB, small caches and `ultra_low_ram=true`. This is experimental and may cause more garbage collection, slower navigation, shared renderer contention or reloads.
- No RAM improvement is claimed until both builds are measured on the same Chromium version, machine, page set and wait interval.

## Source and runtime validation

- `manifest.json` and all generated/configuration JSON files are validated with Python's JSON parser.
- `background.js` and `popup.js` are checked with `node --check`.
- Extension public key is checked against the documented Chrome extension ID derivation.
- Rust unit tests were added for DNR compilation/compaction and atomic clearing, API URL validation/response parsing, profile backup/restore, installer URL validation and staging/rollback of Chromium updates.
- Additional checks executed in this workspace: extension JavaScript syntax, DNR validator behavior, manifest/DNR JSON parsing, Cargo TOML targets, embedded installer resources, extension ID derivation and release-packaging input consistency.
- Package script `build-release.ps1` runs `cargo fmt`, `cargo test --all-targets` and `cargo build --release --bins` before assembling the release folder.

**Not executed in this environment:** Rust compilation/tests, Windows registry installation, Native Messaging launch, Chrome DNR runtime application, real API requests and Windows performance measurements. `rustc`/`cargo` are not installed here. The archive is therefore a source package, not a QA-certified Windows release.

## Remaining production-readiness items

- **Chromium download authenticity:** URL/path pinning, HTTPS-only transport, redirect disabling, size limits and ZIP path/symlink checks are now implemented. The current source still does not verify a trusted SHA-256 digest or signed release metadata before extraction. Add a verified checksum/manifest step before distributing a production installer.
- **API key handling:** Windows DPAPI protects keys at rest, but the local Native Messaging interface is not an authenticated/encrypted channel against other processes running as the same user. Do not describe Native Messaging itself as secure storage.
- **Filter compatibility:** this is a safe domain-rule compiler, not a complete ABP/EasyList engine. Unsupported filters are skipped; common public suffixes are rejected, but the code does not bundle the full Public Suffix List.
- **Build reproducibility:** no `Cargo.lock` was generated in this environment because the Rust toolchain is unavailable. Generate and commit a lockfile on the Windows build host before signing a production release.
- **Windows integration:** native host registration, installer behavior, restore rollback and process monitoring still need hands-on tests on supported Windows versions.

## External API references

- Chrome Declarative Net Request: https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest
- Chrome Native Messaging protocol: https://developer.chrome.com/docs/extensions/develop/concepts/native-messaging
- `sysinfo` 0.30.13: https://docs.rs/crate/sysinfo/0.30.13


## Additional hardening in 0.6.2

- Chromium update now preserves the current engine until the new archive has been downloaded, extracted to a staging directory and validated. Engine activation is a directory swap with rollback to the prior version on failure.
- AdBlock list retrieval now has explicit timeouts and a 16 MiB body limit. The list must be non-empty UTF-8 and is committed through a temporary file/atomic replacement.
- DNR rules are cleared atomically when the selected mode is not DNR. If stale rules cannot be cleared, the launcher stops instead of silently running with a ruleset the user disabled.
- Recursive extension copy skips symlinks.

These changes have source-level tests added where practical, but the Rust tests and Windows update/rollback path still require execution on Windows with the Rust toolchain.
