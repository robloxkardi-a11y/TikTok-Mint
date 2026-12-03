$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$ProjectRoot = Split-Path -Parent $MyInvocation.MyCommand.Path
$DistRoot = Join-Path $ProjectRoot 'dist'
$PayloadRoot = Join-Path $DistRoot 'payload'
$CacheRoot = Join-Path $ProjectRoot '.cache'
$Target = 'x86_64-pc-windows-msvc'
$SnapshotLastChangeUrl = 'https://storage.googleapis.com/chromium-browser-snapshots/Win_x64/LAST_CHANGE'
$SnapshotBaseUrl = 'https://storage.googleapis.com/chromium-browser-snapshots/Win_x64'

Write-Host 'MINT Browser 1.4.0 — Windows 11 x64 build' -ForegroundColor Cyan

function Remove-NonessentialLocales {
    param([Parameter(Mandatory = $true)][string]$RuntimeRoot)

    $LocalesPath = Join-Path $RuntimeRoot 'locales'
    if (-not (Test-Path -LiteralPath $LocalesPath -PathType Container)) {
        throw "В runtime Chromium отсутствует папка локализаций: $LocalesPath"
    }

    $RequiredLocales = @('ru.pak', 'en-US.pak')
    foreach ($Locale in $RequiredLocales) {
        if (-not (Test-Path -LiteralPath (Join-Path $LocalesPath $Locale) -PathType Leaf)) {
            throw "В Chromium runtime отсутствует обязательный языковой пакет: $Locale"
        }
    }

    $FilesToRemove = @(Get-ChildItem -LiteralPath $LocalesPath -File -Filter '*.pak' |
        Where-Object { $_.Name -notin $RequiredLocales })
    foreach ($LocaleFile in $FilesToRemove) {
        Remove-Item -LiteralPath $LocaleFile.FullName -Force
    }
    Write-Host "Оставлены локали RU + EN; удалено пакетов: $($FilesToRemove.Count)"
}

if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
    throw 'Rust/Cargo не найдены. Установи Rust через https://rustup.rs/.'
}
if (-not (Get-Command rustup -ErrorAction SilentlyContinue)) {
    throw 'rustup не найден. Установи официальный Rust toolchain через https://rustup.rs/.'
}

$Compiler = Get-Command cl.exe -ErrorAction SilentlyContinue
if (-not $Compiler) {
    throw 'MSVC linker не найден. Запусти скрипт из x64 Native Tools PowerShell for VS 2022 (Desktop development with C++ + Windows SDK).'
}
$ResourceCompiler = Get-Command rc.exe -ErrorAction SilentlyContinue
if (-not $ResourceCompiler) {
    throw 'Windows Resource Compiler (rc.exe) не найден. Установи Windows 10/11 SDK и запусти x64 Native Tools PowerShell for VS 2022.'
}

$ProgramFilesX86 = [Environment]::GetEnvironmentVariable('ProgramFiles(x86)')
$IsccCandidates = @()
if ($ProgramFilesX86) { $IsccCandidates += Join-Path $ProgramFilesX86 'Inno Setup 6\ISCC.exe' }
if ($env:ProgramFiles) { $IsccCandidates += Join-Path $env:ProgramFiles 'Inno Setup 6\ISCC.exe' }
$Iscc = $IsccCandidates | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $Iscc) {
    $IsccCommand = Get-Command ISCC.exe -ErrorAction SilentlyContinue
    if ($IsccCommand) { $Iscc = $IsccCommand.Source }
}
if (-not $Iscc) {
    throw 'Inno Setup 6 не найден. Установи Inno Setup 6 и повтори сборку.'
}

New-Item -ItemType Directory -Force -Path $DistRoot, $CacheRoot | Out-Null
if (Test-Path $PayloadRoot) { Remove-Item -LiteralPath $PayloadRoot -Recurse -Force }
New-Item -ItemType Directory -Force -Path $PayloadRoot | Out-Null

Write-Host 'Устанавливаю Rust target...' -ForegroundColor Yellow
& rustup target add $Target
if ($LASTEXITCODE -ne 0) { throw 'Не удалось установить Rust target x86_64-pc-windows-msvc.' }

Write-Host 'Проверяю форматирование и тесты Rust...' -ForegroundColor Yellow
& cargo fmt -- --check
if ($LASTEXITCODE -ne 0) { throw 'cargo fmt обнаружил неотформатированный Rust-код.' }
& cargo test --target $Target
if ($LASTEXITCODE -ne 0) { throw 'Rust tests завершились с ошибкой.' }
& cargo clippy --target $Target --all-targets -- -D warnings
if ($LASTEXITCODE -ne 0) { throw 'Clippy обнаружил предупреждения или ошибки.' }

Write-Host 'Собираю Rust launcher...' -ForegroundColor Yellow
& cargo build --release --target $Target
if ($LASTEXITCODE -ne 0) { throw 'cargo build завершился с ошибкой.' }
Copy-Item (Join-Path $ProjectRoot "target\$Target\release\mint-browser.exe") (Join-Path $PayloadRoot 'MINTBrowser.exe') -Force

Write-Host 'Получаю номер последней снапшот-сборки Chromium (не Chrome for Testing)...' -ForegroundColor Yellow
# Снапшоты chromium-browser-snapshots — это обычные сборки открытого Chromium,
# без баннера "Chrome for Testing" (он зашит только в официальные CfT-билды
# Google и не снимается флагами командной строки на уже собранном бинарнике).
$Version = (Invoke-WebRequest -Uri $SnapshotLastChangeUrl -TimeoutSec 60 -UseBasicParsing).Content.Trim()
if ([string]::IsNullOrWhiteSpace($Version)) { throw 'Не удалось получить номер снапшота Chromium.' }
$ChromeDownloadUrl = "$SnapshotBaseUrl/$Version/chrome-win.zip"
$ArchivePath = Join-Path $CacheRoot "chrome-win-$Version.zip"
$ExtractRoot = Join-Path $CacheRoot "chrome-win-$Version"

if ((Test-Path $ArchivePath) -and (Get-Item -LiteralPath $ArchivePath).Length -lt 10MB) {
    Remove-Item -LiteralPath $ArchivePath -Force
}
if (-not (Test-Path $ArchivePath)) {
    Write-Host "Загружаю Chromium $Version. Архив большой; требуется стабильное соединение..."
    Invoke-WebRequest -Uri $ChromeDownloadUrl -OutFile $ArchivePath -TimeoutSec 1800
}
if ((Get-Item -LiteralPath $ArchivePath).Length -lt 10MB) {
    throw 'Архив Chromium слишком мал; загрузка, вероятно, повреждена.'
}

if (Test-Path $ExtractRoot) { Remove-Item -LiteralPath $ExtractRoot -Recurse -Force }
New-Item -ItemType Directory -Force -Path $ExtractRoot | Out-Null
Expand-Archive -LiteralPath $ArchivePath -DestinationPath $ExtractRoot -Force
$RuntimeSource = Get-ChildItem -LiteralPath $ExtractRoot -Directory | Where-Object { Test-Path (Join-Path $_.FullName 'chrome.exe') } | Select-Object -First 1
if (-not $RuntimeSource) { throw 'В архиве не найден chrome.exe.' }

$RuntimeDestination = Join-Path $PayloadRoot 'chrome'
New-Item -ItemType Directory -Force -Path $RuntimeDestination | Out-Null
Copy-Item (Join-Path $RuntimeSource.FullName '*') $RuntimeDestination -Recurse -Force
Remove-NonessentialLocales -RuntimeRoot $RuntimeDestination
Copy-Item (Join-Path $ProjectRoot 'extension') (Join-Path $PayloadRoot 'extension') -Recurse -Force
Copy-Item (Join-Path $ProjectRoot 'theme-mint') (Join-Path $PayloadRoot 'theme-mint') -Recurse -Force

$UbolPackageRoot = Join-Path $ProjectRoot '.cache\ubol-package'
$UbolExtension = Join-Path $UbolPackageRoot 'ubol-extension'
if (-not (Test-Path -LiteralPath (Join-Path $UbolExtension 'manifest.json') -PathType Leaf)) {
    throw 'Не найден встроенный uBlock Origin Lite. В Codespaces запусти scripts/build-ubol.sh либо используй GitHub Actions workflow, который собирает блокировщик автоматически.'
}
$UbolDestination = Join-Path $PayloadRoot 'ubol'
Copy-Item -LiteralPath $UbolExtension -Destination $UbolDestination -Recurse -Force
$LicenseDestination = Join-Path $PayloadRoot 'licenses'
New-Item -ItemType Directory -Force -Path $LicenseDestination | Out-Null
foreach ($LicenseFile in @('uBOL-LICENSE.txt', 'uBlock-LICENSE.txt', 'uBOL-README.md', 'uBOL-version.txt', 'uBOL-source.tar.gz')) {
    $SourceFile = Join-Path $UbolPackageRoot $LicenseFile
    if (-not (Test-Path -LiteralPath $SourceFile -PathType Leaf)) {
        throw "Не найден обязательный компонент лицензии/source для uBOL: $SourceFile"
    }
    Copy-Item -LiteralPath $SourceFile -Destination $LicenseDestination -Force
}
Copy-Item (Join-Path $ProjectRoot 'tools\Update-Chromium.ps1') (Join-Path $PayloadRoot 'Update-Chromium.ps1') -Force
Copy-Item (Join-Path $ProjectRoot 'scripts\open-chrome-migration.ps1') (Join-Path $PayloadRoot 'open-chrome-migration.ps1') -Force
Copy-Item (Join-Path $ProjectRoot 'scripts\migrate-chrome-profile.ps1') (Join-Path $PayloadRoot 'migrate-chrome-profile.ps1') -Force
Set-Content -LiteralPath (Join-Path $PayloadRoot 'chromium-version.txt') -Value $Version -Encoding ascii

Write-Host 'Создаю единый установочный EXE через Inno Setup...' -ForegroundColor Yellow
& $Iscc (Join-Path $ProjectRoot 'build\MINTBrowser.iss')
if ($LASTEXITCODE -ne 0) { throw 'ISCC завершился с ошибкой.' }

$Installer = Join-Path $DistRoot 'MINTBrowser-Setup-x64.exe'
if (-not (Test-Path $Installer)) { throw "Установщик не найден: $Installer" }
Write-Host "Готово: $Installer" -ForegroundColor Green
Write-Host ('Размер: {0:N1} MB' -f ((Get-Item $Installer).Length / 1MB))
Write-Host "Chromium fallback: $Version"
