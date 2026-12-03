$ErrorActionPreference = 'Stop'

Write-Host '== MINT Browser 0.7.0: test and release build =='
cargo fmt --all
cargo test --all-targets
cargo build --release --bins

$root = Split-Path -Parent $MyInvocation.MyCommand.Path
$dist = Join-Path $root 'dist'
if (Test-Path $dist) { Remove-Item $dist -Recurse -Force }
New-Item -ItemType Directory -Path $dist | Out-Null

$bins = @(
    'mint-browser.exe',
    'mint-setup.exe',
    'mint-native-host.exe',
    'mint-profile.exe',
    'mint-monitor.exe'
)
foreach ($bin in $bins) {
    $source = Join-Path $root (Join-Path 'target\release' $bin)
    if (-not (Test-Path $source)) { throw "Missing release binary: $source" }
    Copy-Item $source $dist
}

Copy-Item (Join-Path $root 'mint.ini.example') (Join-Path $dist 'mint.ini')
Copy-Item (Join-Path $root 'mint-low-ram.ini.example') $dist
Copy-Item (Join-Path $root 'adblock-allow.txt.example') $dist
Copy-Item (Join-Path $root 'README.md') $dist
Copy-Item (Join-Path $root 'OPTIMIZATION_0.7.0.md') $dist
Copy-Item (Join-Path $root 'AUDIT_AND_FIXES-0.7.0.md') $dist

Write-Host "Release package created: $dist"
Write-Host 'Run mint-setup.exe from this folder to install MINT Browser.'
