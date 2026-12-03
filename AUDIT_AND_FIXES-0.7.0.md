# MINT Browser 0.7.0 — audit and implementation status

## Implemented

1. Added `memory_policy`, `memory_target`, `tab_idle_minutes` and `memory_check_minutes` to the launcher's INI parser, including bounded numeric settings and safe enum fallbacks.
2. Launcher passes the selected policy to its Chromium child process via environment variables for the Native Messaging Host. Default is Balanced + Low.
3. Added a `memory_status` Native Messaging action. Rust reads OS total/available physical memory with `sysinfo`, classifies memory pressure and returns bounded discard limits. The request contains no page or tab data.
4. Added an MV3 alarm in the extension and a conservative tab-discard loop. It excludes active, pinned, audible, incognito, loading, discarded, recently accessed and non-HTTPS/non-loopback-HTTP tabs.
5. Added a pre-discard script check for changed visible input/textarea/select controls and visible rich-text editors. Any injection/inspection error preserves the tab.
6. Reworked the Low-RAM example to keep Chromium's renderer, V8 and cache tuning automatic, and instead enable Balanced + Low pressure-based tab unloading.
7. Improved `mint-monitor` Windows counters to report Working Set separately from Private Commit (`PrivateUsage`). CSV field names make the distinction explicit.
8. Added unit tests for pressure-level classification and off/normal behavior.

## Important constraints

- This is not a lossless tab-suspension system. A web application's unsaved state can live only in its JavaScript runtime or custom controls; a discard unloads the renderer and the page reloads when revisited.
- `PrivateUsage` means private commit bytes, not Private Working Set. Aggregate Working Set can double-count shared pages.
- Environment variables are inherited from the launcher-started Chromium process. If the launcher hands the URL to an already-running Chromium instance, a pre-existing process may retain its previous environment; the Native Host then uses its documented safe defaults (Balanced + Low).
- No fixed RAM savings are guaranteed. Benchmarks are required on actual Windows systems with 4 GB and 8 GB RAM.

## Not validated in this environment

- `cargo fmt`, `cargo test --all-targets`, `cargo check` and Windows Release build: unavailable because `cargo` and `rustc` are not installed here.
- Windows Native Messaging registry and environment propagation.
- End-to-end `chrome.alarms`, `chrome.tabs.discard` and scripting permissions on the shipped Chromium revision.
- Real workload RAM savings, CPU overhead, and restore latency.

## Residual limitations inherited from 0.6.2

- Chromium installer still lacks independent publisher signature/SHA-256 manifest verification.
- DNR supports a bounded domain block/allow subset and is not a full EasyList cosmetic/scriptlet engine.
- Profile backups should be created with Chromium closed to avoid inconsistent snapshots of live SQLite/LevelDB files.
- API key DPAPI storage remains Windows-user scoped and is unavailable to extension JavaScript directly.
