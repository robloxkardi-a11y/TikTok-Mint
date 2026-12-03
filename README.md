# MINT Browser 0.7.0 — Chromium engine with an adaptive Rust memory layer

MINT keeps Chromium for the web engine and moves domain-policy compilation, AI provider transport, profile recovery and resource diagnostics into small Rust tools. This is intentionally not a rewrite of Blink or V8: those are mature components with extensive web-compatibility and security testing.

## What's new in 0.7.0

### Adaptive Memory Manager — Balanced + Low

- Default profile is `memory_policy = balanced` with `memory_target = low`, intended for systems with approximately 4–8 GB RAM.
- The extension polls the Rust Native Messaging Host every 3 minutes by default. Rust reads total and currently available physical memory using `sysinfo`; no browsing content or tab URLs are sent to the host.
- The Rust policy classifies pressure as `normal`, `moderate`, `high` or `critical`. For the low target, the moderate/high/critical thresholds are approximately 1.5 GiB / 1.125 GiB / 768 MiB available RAM, or 23% / 18% / 12% of total RAM, whichever threshold is reached first.
- Under pressure only, the extension considers old inactive tabs. Balanced mode caps a cycle at one tab for moderate pressure, two for high pressure and three for critical pressure. Minimum idle age adapts around `tab_idle_minutes` (default 20).
- Active, pinned, audible, incognito, loading, already-discarded and non-HTTPS/non-loopback-HTTP tabs are skipped. Before discarding, the extension inspects visible form controls for changed values and preserves pages with visible rich-text editors. If inspection fails, the tab is preserved.
- `chrome.tabs.discard()` unloads a tab without closing it; Chromium reloads it when the user returns. This can still lose application-only state that MINT cannot detect, such as unsaved state held solely inside a site's JavaScript application. The feature is conservative, not a guarantee of form/session preservation.
- The policy does not force renderer count, V8 heap, process-per-site or cache-size limits. This keeps Chromium's own process isolation and memory tuning intact.
- Set `memory_policy = off` to disable tab unloading, or `minimal` for more aggressive thresholds. `memory_target` supports `low` and `standard`.

### Resource Monitor improvements

- CSV now reports per-process aggregate `working_set_mib` and `private_commit_mib`, alongside process count and CPU.
- On Windows, Working Set and Private Bytes are read through `GetProcessMemoryInfo`. Private Bytes is commit usage, not Private Working Set. Summed process Working Set may count shared pages more than once, so it is not the same as unique physical RAM use.
- Default output is `mint-resource-usage-0.7.0.csv` to avoid appending the new CSV columns under the old 0.6.2 header.

## What's new in 0.6.2

### Rust AdBlock compiler + Chromium DNR

- Default mode changed to `adblock_mode = dnr`.
- The launcher compiles built-in domains and `adblock.txt` into grouped Manifest V3 Declarative Net Request rules before Chromium starts.
- Redundant child domains are removed where a parent entry already matches; common public suffixes such as `co.uk` are rejected to avoid accidental wide blocks.
- The `mint-translate` extension applies the generated `adblock-rules.json` to Chromium using `declarativeNetRequest.updateDynamicRules()`.
- `adblock-allow.txt` supports one domain per line and simple `@@||domain.example^` exceptions. A matching exception receives higher DNR priority than a block rule.
- The compiler accepts hosts-format domains and simple ABP domain-anchor rules. Cosmetic filters, regex filters, scriptlets, URL paths and option-bearing ABP rules are deliberately skipped rather than broadened into a whole-domain block.
- Rule generation is deterministic, groups up to 100 domains per rule and is capped at 4,000 rules to retain headroom on older Chromium builds.
- Modes `dns`, `proxy` and `off` remain available. Switching away from `dnr` atomically replaces the generated rules file with an empty ruleset; if that cannot be done, the launcher stops rather than silently retaining stale blocking rules.
- Downloaded domain lists are time-bounded, size-limited to 16 MiB, validated as UTF-8/non-empty, and activated through an atomic file replacement so a partial download cannot replace the last known-good list.

DNR is browser-enforced and applies before the matching network request is sent. It replaces the custom proxy for ordinary domain blocking in the default configuration, but it does not implement every EasyList feature. See `OPTIMIZATION_0.6.2.md` for the supported subset and limitations.

### AI Translate Rust Native Messaging Host

- Added `mint-native-host`, a Rust Native Messaging process for Gemini and OpenAI-compatible endpoints (including OpenRouter, Groq and Ollama when configured through the OpenAI-compatible API format).
- Provider requests, retries, URL checks and translation transport run in Rust; page DOM inspection and updates remain in the extension because they require browser scripting APIs.
- Translation batches reuse a persistent `connectNative()` port, so the host process is not restarted for every batch. Popup key-management commands use one-shot messages.
- On Windows, the Rust Native Host stores API keys encrypted with DPAPI for the current Windows user in `%LOCALAPPDATA%\MINTbrowser\Secrets`. Plaintext keys are not written to disk by MINT.
- If the Native Host is unavailable (development/unpacked mode), the extension falls back to `chrome.storage.session`; that key is cleared with the browser session.
- Remote API URLs require HTTPS. HTTP is accepted only for `localhost`, `127.0.0.1` and `[::1]`.
- The extension lets users explicitly clear both the session fallback and the DPAPI key; uninstall removes the MINT `Secrets` directory.
- Translation batches reuse one native host process and its shared HTTP agent/connection pool.
- The installer copies the Native Host, generates its manifest and registers it under the current Windows user for Chrome and Chromium.
- The extension has a fixed public manifest key so its ID matches the native host allowlist. The matching extension ID is `jjbceendgpegnfldahbbgkieeadgcfai`.
- If the Native Host is absent or not registered, the extension retains its existing HTTPS fetch fallback for development/unpacked installs.

### Profile Manager

- Added `mint-profile backup` and `mint-profile restore` commands.
- Backups contain the selected profile and `User Data/Local State`, while omitting volatile cache and crash folders.
- Restore stages the backup, renames the current profile aside, and keeps a pre-restore safety copy for rollback.
- Launcher runs sequential profile schema migrations (`.mint-profile-v1`, with room for later v2/v3 steps). Before migrating an existing profile without a schema marker, it creates a backup. Migration v1 only seeds missing files and never overwrites existing Preferences or Local State.

Examples:

```powershell
mint-profile.exe backup "$env:LOCALAPPDATA\MINTbrowser\User Data" Default "$env:LOCALAPPDATA\MINTbrowser\Backups"
mint-profile.exe restore "C:\path\to\mint-profile-<timestamp>" "$env:LOCALAPPDATA\MINTbrowser\User Data" Default
```

Close all MINT/Chromium processes before manual backup or restore, and before the first launch that migrates an existing profile. The helper does not try to copy a live SQLite database consistently while Chromium is using it. If the automatic pre-migration backup fails, the launcher stops before changing the profile. Backups are not encrypted and may contain cookies, history and signed-in sessions; keep the backup directory private.

### Resource Monitor

- Added `mint-monitor`, a standalone Rust process monitor using `sysinfo`.
- It aggregates Chromium `chrome.exe` processes whose command line contains the supplied MINT `user-data-dir`.
- The 0.6.2 monitor output contained Unix timestamp in milliseconds, process count, aggregate resident-set memory (RSS, MiB) and aggregate CPU percentage. Version 0.7.0 adds Windows Working Set and Private Commit columns; see the section above for interpretation.

Example:

```powershell
mint-monitor.exe "$env:LOCALAPPDATA\MINTbrowser\User Data" mint-resource-usage-0.7.0.csv 2000
```

Stop it with Ctrl+C or by closing its console window. The monitor is standalone to avoid adding permanent polling overhead to normal browsing.

### Chromium installer hardening

- `--update` no longer deletes the installed Chromium before downloading a replacement. A candidate is downloaded and extracted into a staging directory, checked for `chrome-win/chrome.exe`, trimmed, and only then swapped into place. If activation fails, the previous engine is restored.
- Existing extension/package copies skip symlinks instead of following them into the installation directory.
- The installer pins the download URL to HTTPS `storage.googleapis.com` and the Chromium `Win_x64` snapshot path; redirects are disabled.
- The revision response is bounded and must contain only digits. Download size is limited to 1.5 GiB and unpacked data to 4 GiB / 100,000 ZIP entries. ZIP path traversal and symlink entries are rejected, and the expected `chrome-win/chrome.exe` is checked before activation.
- **Still outstanding:** the installer does not yet verify a trusted SHA-256 checksum or signed build manifest. HTTPS and ZIP CRC checks help with transport/corruption, but do not constitute an independent publisher-signature verification.

## Performance profiles

### Balanced + Low — selected 0.7.0 configuration

Use `mint.ini.example` or copy `mint-low-ram.ini.example` to `mint.ini`. Both preserve Chromium's renderer/V8/cache auto-tuning and enable pressure-based tab unloading for the low-RAM target.

```ini
renderer_limit = 0
process_per_site = false
v8_heap_mb = 0
disk_cache_mb = 0
media_cache_mb = 0
ultra_low_ram = false
memory_policy = balanced
memory_target = low
tab_idle_minutes = 20
memory_check_minutes = 3
```

`memory_policy = off` disables unloading. `minimal` is more aggressive and is not the selected default. The `low` target is a policy threshold profile, not a change to Chromium's rendering engine.

## What stays in Chromium

Keep Blink/DOM/CSS layout, V8/JavaScript/WebAssembly, GPU/compositor, network stack, TLS, HTTP/2/HTTP/3, certificates, media pipelines, accessibility tree and PDF viewer in Chromium. Rewriting them in Rust would amount to maintaining another browser engine and would not provide a practical near-term memory reduction.

## Build and package

**This ZIP contains source code and build scripts, not prebuilt EXE files.** The Rust toolchain is required to produce the Windows binaries.

With Rust installed on Windows:

```powershell
cargo test
cargo build --release
```

Package these executables side by side before running `mint-setup.exe`:

- `mint-browser.exe`
- `mint-setup.exe`
- `mint-native-host.exe`
- `mint-profile.exe`
- `mint-monitor.exe`

The setup program installs optional helper binaries when present. It preserves an existing `mint.ini` during reinstall/update and copies the balanced default only on first install. Without `mint-native-host.exe`, AI Translate can use browser-side HTTPS only when a session fallback key is present; DPAPI-only keys are intentionally not exposed to extension JavaScript. Without the profile and monitor helpers, those features can still be built separately from their Cargo targets.

## Validation status

- JavaScript syntax and extension manifest JSON are checked in this workspace.
- Rust unit tests include the memory-pressure classification and Balanced/Low thresholds; execution still requires the Rust toolchain.
- DNR output is covered by Rust unit tests, including allow exceptions and unsupported option-bearing rules.
- Profile backup/restore is covered by a Rust unit test.
- **Rust tests and Windows Release builds were not executed here** because this environment has no `rustc`/`cargo` toolchain.
- Chrome DNR runtime behavior, Native Messaging registration, provider calls, Windows registry behavior, live-profile behavior and RAM/CPU results still require testing on Windows.
