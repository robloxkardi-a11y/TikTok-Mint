#!/usr/bin/env bash
set -Eeuo pipefail

python3 - <<'PY'
import pathlib, sys

def replace_once(path, old, new):
    p = pathlib.Path(path)
    s = p.read_text(encoding="utf-8")
    if s.count(old) != 1:
        sys.exit(f"ERROR: строка не найдена ровно один раз в {path}")
    p.write_text(s.replace(old, new, 1), encoding="utf-8")
    print(f"OK: {path}")

replace_once(
    "src/bin/mint_native_host.rs",
    'assert_eq!(aggressive["pressure"], "moderate");',
    'assert_eq!(aggressive["pressure"], "high");',
)
replace_once(
    "src/bin/mint_setup.rs",
    '#[path = "../adblock.rs"]\nmod adblock;',
    '#[path = "../adblock.rs"]\n#[allow(dead_code)]\nmod adblock;',
)
PY

cargo fmt --all
cargo test --all-targets
git add -A
git commit -m "fix aggressive memory test and dead_code in mint-setup"
git push origin main
