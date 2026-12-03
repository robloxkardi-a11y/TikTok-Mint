# MINT Browser 0.7.0 — Balanced + Low memory policy

## Scope

0.7.0 adds a Rust-based system-memory policy endpoint and a conservative MV3 tab lifecycle manager. Chromium remains responsible for rendering, site isolation, JavaScript execution, cache internals, GPU composition and network services. No Blink/V8 or Chromium source is replaced.

Selected profile:

- Operating policy: `balanced`
- Target class: `low` (approximately 4–8 GB RAM)
- Base idle age: 20 minutes
- Memory sampling interval: 3 minutes
- Renderer/V8/cache overrides: disabled (all zero/false)

## Runtime path

1. `mint-browser` reads `memory_policy`, `memory_target`, `tab_idle_minutes` and `memory_check_minutes` from `mint.ini`.
2. The launcher passes these settings to the Chromium process as `MINT_*` environment variables. The registered Native Messaging Host inherits them from Chromium.
3. The extension alarm sends `{ action: "memory_status" }` to `com.mint.browser`.
4. `mint-native-host` uses `sysinfo` to read total and available physical memory and returns a small JSON policy decision.
5. Only under moderate/high/critical pressure does the extension query tabs, select old inactive candidates, inject a read-only form-state check, then call `chrome.tabs.discard()` for eligible tabs.

The native host receives no page text, URLs, tab titles or form values. The extension does not send tab metadata to Rust.

## Balanced / Low thresholds

Low-target thresholds use the first condition reached: an available-memory ceiling or a percentage of total physical memory.

- Critical: <= 768 MiB available or <= 12% available.
- High: <= 1,152 MiB available or <= 18% available.
- Moderate: <= 1,536 MiB available or <= 23% available.
- Normal: above all three levels; no tab is discarded.

Default Balanced policy limits per cycle:

- Critical: up to 3 tabs; default idle age approximately 6 minutes.
- High: up to 2 tabs; default idle age 15 minutes.
- Moderate: up to 1 tab; default idle age 30 minutes.

These are policy thresholds, not promised RAM savings. Actual reclaimed memory varies by site, renderer sharing, Chromium version and operating-system behavior. With the default profile, tabs may stay loaded indefinitely while memory pressure is normal.

`tab_idle_minutes` is clamped to 5–180. The threshold is derived from that base: one third for critical (minimum 5), three quarters for high (minimum 8), and 1.5x for moderate. `memory_check_minutes` is clamped to 1–15.

## Candidate protection

Never consider tabs that are active, pinned, audible, incognito, loading, already discarded, recently accessed or not HTTPS or explicitly permitted loopback HTTP. Prior to discard, an isolated-world inspection checks visible standard inputs, textareas and selects for values changed from their defaults, and protects visible `contenteditable` editors. A page is preserved if inspection is blocked or fails.

This cannot reliably detect every application's unsaved state. In particular, state held only in a site's JavaScript model, custom widgets, editor frameworks, or a beforeunload handler may not be visible to the check. A discarded tab remains in the tab strip but will reload on revisit; the user may lose transient page state. Do not describe this feature as lossless suspension.

## Resource Monitor

The 0.7.0 monitor reports `working_set_mib` and `private_commit_mib` independently. Windows values are obtained with `GetProcessMemoryInfo` (`WorkingSetSize` and `PrivateUsage`). `PrivateUsage` is private commit usage, not Private Working Set. Aggregate Working Set can count shared pages in multiple processes; use it as a per-process diagnostic, not as unique system RAM consumption. If Windows denies a process query, the monitor falls back to `sysinfo` Working Set for that process and records zero for its Private Commit value.

## Configuration

```ini
memory_policy = balanced   # off | balanced | minimal
memory_target = low         # low | standard
tab_idle_minutes = 20
memory_check_minutes = 3
```

`minimal` is intentionally more aggressive and is not selected by the Balanced + Low profile. `off` disables tab unloading. For maximum conservatism, use `off` or increase `tab_idle_minutes`.

## Limitations and validation still required

- Rust compilation and Windows release builds must be run with the pinned project toolchain/dependencies.
- Test Native Messaging registration and inherited environment variables on a clean Windows install.
- Test tab suspension on pages with ordinary forms, React/Vue forms, rich-text editors, downloads, media, pinned tabs, multiple windows and incognito windows.
- Measure actual RAM/CPU and restore latency on representative 4 GB and 8 GB machines, using identical pages and profiles across repeated runs.
- `chrome.tabs.discard()` behavior and memory reclaim vary by Chromium build; no fixed percentage of memory savings is claimed.
- The project still uses Chromium's built-in process/memory management; the manager only chooses inactive tabs to discard under measured pressure.
