# MINT Browser 0.6.2 — implementation report and Rust migration map

## Executive summary

This version implements the next architecture step around Chromium rather than replacing Chromium:

1. Rust compiles host/domain block and allow filters into Manifest V3 DNR rules; Chromium enforces those rules in its native network lifecycle.
2. AI provider HTTP transport moves to a Rust Native Messaging Host; extension JavaScript retains DOM extraction and rendering.
3. Profile backup and restore are moved into a dedicated Rust module and CLI.
4. A separate Rust Resource Monitor records Chromium memory and CPU into CSV.

## 1. Rust AdBlock compiler + Chromium DNR

**Files:** `src/adblock.rs`, `src/main.rs`, `extension/mint-translate/manifest.json`, `extension/mint-translate/background.js`, `extension/mint-translate/adblock-rules.json`.

The compiler reads built-in domains, `adblock.txt` and optional `adblock-allow.txt`. It normalizes ASCII domain names, removes duplicates, separates allow exceptions and groups up to 100 domains into each DNR rule. It writes the resulting dynamic rules file before Chromium is launched. The extension's service worker reads that file and updates the dynamic ruleset in one `updateDynamicRules()` call.

Supported syntax:
- hosts-format: `0.0.0.0 ads.example` / `127.0.0.1 ads.example`;
- one host per line;
- simple ABP domain anchors: `||ads.example^`;
- allow exception: `@@||trusted.example^`;
- plain domains in `adblock-allow.txt` are allow exceptions.

Unsupported syntax is skipped rather than approximated as a wider block:
- cosmetic rules (`##`, `#@#`), scriptlets and procedural filters;
- regular-expression rules;
- URL path and resource-type filters;
- ABP rules with `$options`, `*` or path components;
- advanced third-party/contextual matching.

DNR rule groups are capped at 4,000. Redundant child domains are removed when a parent domain already covers them, and allow exceptions suppress block rules under their allowed domain. Common multi-label public suffixes such as `co.uk` and `com.au` are rejected to reduce the risk of accidental broad blocking; this is a defensive subset, not a full Public Suffix List implementation. Block priority is 1; explicit allow priority is 2. This stays below the documented 5,000 dynamic-rule compatibility quota that predates the 30,000 safe-dynamic-rule quota available in newer Chrome versions. Actual Chrome policy and API validation still happen at runtime. The extension validates the generated rule shape and skips `updateDynamicRules()` when the rule set is unchanged. The Rust compiler writes to a unique temporary file and activates the new rule file with an atomic replacement operation.

This default replaces the hand-written proxy for the common domain-blocking case. The legacy `dns` and `proxy` modes remain available for testing/fallback. DNR rules are atomically cleared when the selected mode is not `dnr`; if the launcher cannot clear a stale ruleset, it stops instead of silently starting with rules the user turned off. Downloaded domain lists are timeout-bounded, capped at 16 MiB, validated as non-empty UTF-8 and committed via atomic replacement so a partial response cannot replace the last known-good list.

## 2. AI Translate Rust Native Messaging Host

**Files:** `src/bin/mint_native_host.rs`, `src/bin/mint_setup.rs`, `extension/mint-translate/manifest.json`, `extension/mint-translate/background.js`.

The Native Host validates the calling extension origin and accepts length-prefixed UTF-8 JSON messages in a loop. A shared `ureq::Agent` is reused across translation requests to preserve HTTP keep-alive/connection pooling instead of rebuilding the client for every batch. The page-translation path uses a persistent `connectNative()` port, keeping one Rust host process alive for successive batches. Popup key-management commands still use one-shot `sendNativeMessage()` calls. The host parses API URLs with the URL standard, supports Gemini `generateContent` and OpenAI-compatible `chat/completions`, retries HTTP 429/503 and returns bounded JSON responses. Translation text is capped below the Native Messaging 1 MiB host-to-browser limit. Diagnostics are not written to stdout because stdout is the Native Messaging transport.

The installer copies the host binary, creates `mint-native-host.json` with an exact `allowed_origins` entry and registers the host under HKCU for Google Chrome and Chromium. The extension manifest contains a public key that pins its ID to `jjbceendgpegnfldahbbgkieeadgcfai`.

On Windows, API keys are encrypted with DPAPI for the current Windows user and stored under `%LOCALAPPDATA%\MINTbrowser\Secrets`. `chrome.storage.session` is used only as a development fallback when the Native Host cannot be launched; the key is passed to Rust only for that browser session. Remote APIs require HTTPS; HTTP is accepted only for `localhost`, `127.0.0.1` and `[::1]`. The extension uses its browser-side HTTPS fallback only when Native Messaging is unavailable and a session fallback key exists.

**Security boundary:** DPAPI protects the key at rest for the current Windows account. Native Messaging restricts which extension origins may launch the host, but it is not itself an encrypted channel or a protection boundary against malicious code already running as the same user. The key exists in Rust host memory while a request is processed. MINT attempts best-effort zeroization of owned plaintext buffers; this does not guarantee removal of every transient copy created by the HTTP library or operating system.

## 3. Rust Profile Manager

**Files:** `src/profile.rs`, `src/bin/mint_profile.rs`, `src/main.rs`.

The backup routine copies the selected profile and `Local State`, while skipping volatile cache/crash directories and symlinks. Restore stages the profile, moves the existing profile aside, activates the staged directory and uses a temporary-file swap for `Local State`. The previous profile remains as a safety copy if the restore succeeds. Launcher runs sequential schema migrations using `.mint-profile-v1` markers. Migration v1 only seeds missing `Preferences`/`Local State`; an existing unversioned profile is backed up first and existing files are never overwritten.

CLI:

```powershell
mint-profile.exe backup <user-data-dir> <profile-name> <backup-root>
mint-profile.exe restore <backup-dir> <user-data-dir> <profile-name>
```

Close Chromium first. A file-level copy of an actively changing SQLite/profile database is not guaranteed to be consistent; live snapshot support would require VSS or Chromium shutdown coordination. Backups are plain files and may contain cookies, history and active login sessions; they are not encrypted by MINT.

## 4. Rust Resource Monitor

**Files:** `src/bin/mint_monitor.rs`, `Cargo.toml`.

A standalone monitor aggregates MINT Chromium process memory and CPU using `sysinfo`, filtered by `--user-data-dir`. The optional Rayon/multithread feature is disabled for this low-frequency tool to reduce dependency and runtime overhead. It writes a CSV series for later comparison. The first CPU sample is warmed up because `sysinfo` computes per-process usage from two samples. Keeping it as a separate executable avoids permanent polling, timers or extra process overhead during normal browsing.

```powershell
mint-monitor.exe <user-data-dir> [output.csv] [interval-ms]
```

Default interval is 2,000 ms; minimum is clamped to 500 ms. Memory is reported as aggregated resident-set memory (RSS) in MiB; CPU is the sum of per-process percentages and may exceed 100% across multiple cores. RSS can include shared pages and should not be equated with Task Manager's Private Working Set. CPU may exceed 100% because sysinfo sums process usage across cores.

## 8. Installer download and archive handling

The installer accepts only HTTPS URLs on `storage.googleapis.com` under the Chromium `Win_x64` snapshot path and disables redirects. The `LAST_CHANGE` response is limited to 64 bytes and its revision must be numeric. Archive download is capped at 1.5 GiB; extraction is capped at 4 GiB and 100,000 entries. ZIP entries with unsafe paths or symlink metadata are rejected, and `runtime/chrome-win/chrome.exe` must exist before the folder is activated. Extension/package copy skips symlinks. Existing `mint.ini` is preserved on reinstall/update.

`--update` now uses a staging directory. The old engine stays in place through download and extraction; only a validated candidate is swapped into `runtime/chrome-win64`. If activation fails, the old folder is restored. This prevents a failed download or corrupt ZIP from leaving the installation without Chromium.

This hardening does **not** replace cryptographic publisher verification. The installer still needs a trusted SHA-256 checksum or signed build manifest for the selected Chromium revision before being treated as production-secure.

## 5. What must remain in Chromium

Do not rewrite Blink, V8, DOM/CSS, GPU/compositor, network service, TLS, HTTP/2/3, codec/media stack, accessibility or PDF viewer as a RAM optimization. Those components are the browser engine. A Rust replacement would be an engine project and would likely increase maintenance and web-compatibility risk.

## 6. Presets

Balanced defaults: renderer limit 0, V8 heap 0, cache overrides 0, process-per-site off, ultra-low-RAM off, DNR on.

Low-RAM is an explicit experiment: renderer limit 2, process-per-site on, V8 heap 192 MiB, small disk/media caches and `ultra_low_ram=true`. It may reduce retained memory in some workloads but can also increase GC, process sharing, reloads and navigation latency. No RAM reduction is claimed without measured before/after runs.

## 7. Validation status

- JavaScript syntax checks: available via `node --check`.
- Manifest and Native Messaging host manifest JSON: JSON parsing checks.
- DNR rules: Rust unit test added for domain block, plain allowlist, ABP exception and option-bearing rule rejection.
- Profile manager: Rust unit test added for backup exclusion and restore.
- **Not run:** `cargo test`, `cargo check`, Windows Release build, Chrome runtime DNR, Native Messaging registry integration, API provider integration, live profile backup, and measured RAM/CPU tests. This environment has no `cargo` or `rustc`.

## External API references

- Chrome Declarative Net Request reference and current rule quotas: https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest
- Chrome Native Messaging protocol, message framing and host lifetime: https://developer.chrome.com/docs/extensions/develop/concepts/native-messaging
- `sysinfo` 0.30.13 crate documentation: https://docs.rs/crate/sysinfo/0.30.13
