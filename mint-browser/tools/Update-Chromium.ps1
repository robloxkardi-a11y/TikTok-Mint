#requires -Version 5.1
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$InstallRoot = Split-Path -Parent (Split-Path -Parent $MyInvocation.MyCommand.Path)
$ProfilePath = Join-Path $env:LOCALAPPDATA 'MINT Browser\User Data'
$MetadataUrl = 'https://googlechromelabs.github.io/chrome-for-testing/last-known-good-versions-with-downloads.json'

function Remove-NonessentialLocales {
    param([Parameter(Mandatory = $true)][string]$RuntimeRoot)

    $LocalesPath = Join-Path $RuntimeRoot 'locales'
    $RequiredLocales = @('ru.pak', 'en-US.pak')
    foreach ($Locale in $RequiredLocales) {
        if (-not (Test-Path -LiteralPath (Join-Path $LocalesPath $Locale) -PathType Leaf)) {
            throw "В новой версии Chromium отсутствует обязательный языковой пакет: $Locale"
        }
    }

    $FilesToRemove = @(Get-ChildItem -LiteralPath $LocalesPath -File -Filter '*.pak' |
        Where-Object { $_.Name -notin $RequiredLocales })
    foreach ($LocaleFile in $FilesToRemove) {
        Remove-Item -LiteralPath $LocaleFile.FullName -Force
    }
    Write-Host "Оставлены локали RU + EN; удалено пакетов: $($FilesToRemove.Count)"
}

$ActiveBrowser = Get-CimInstance Win32_Process -Filter "Name = 'chrome.exe'" |
    Where-Object { $_.CommandLine -and $_.CommandLine.IndexOf($ProfilePath, [StringComparison]::OrdinalIgnoreCase) -ge 0 }
if ($ActiveBrowser) {
    throw 'Сначала полностью закрой MINT Browser, затем повтори обновление.'
}

Write-Host 'Получаю последнюю стабильную сборку Chrome for Testing...' -ForegroundColor Cyan
$Metadata = Invoke-RestMethod -Uri $MetadataUrl -TimeoutSec 60
$Stable = $Metadata.channels.Stable
$Download = $Stable.downloads.chrome | Where-Object { $_.platform -eq 'win64' } | Select-Object -First 1
if (-not $Download -or -not $Download.url) { throw 'В официальном JSON не найдена загрузка win64.' }

$TempRoot = Join-Path $env:TEMP ("MINT Browser-Update-" + [guid]::NewGuid().ToString('N'))
$Archive = Join-Path $TempRoot 'chrome.zip'
$Extract = Join-Path $TempRoot 'extract'
$Stage = Join-Path $InstallRoot 'chrome.new'
$Current = Join-Path $InstallRoot 'chrome'
$Backup = Join-Path $InstallRoot 'chrome.previous'

try {
    New-Item -ItemType Directory -Force -Path $TempRoot, $Extract | Out-Null
    Invoke-WebRequest -Uri $Download.url -OutFile $Archive -TimeoutSec 1800
    Expand-Archive -LiteralPath $Archive -DestinationPath $Extract -Force
    $Source = Get-ChildItem -LiteralPath $Extract -Directory | Where-Object { Test-Path (Join-Path $_.FullName 'chrome.exe') } | Select-Object -First 1
    if (-not $Source) { throw 'В архиве не найден chrome.exe.' }

    if (Test-Path $Stage) { Remove-Item -LiteralPath $Stage -Recurse -Force }
    New-Item -ItemType Directory -Force -Path $Stage | Out-Null
    Copy-Item -Path (Join-Path $Source.FullName '*') -Destination $Stage -Recurse -Force
    Remove-NonessentialLocales -RuntimeRoot $Stage
    if (-not (Test-Path (Join-Path $Stage 'chrome.exe'))) { throw 'Новая сборка не содержит chrome.exe.' }

    if (Test-Path $Backup) { Remove-Item -LiteralPath $Backup -Recurse -Force }
    if (Test-Path $Current) { Move-Item -LiteralPath $Current -Destination $Backup }
    try {
        Move-Item -LiteralPath $Stage -Destination $Current
    } catch {
        if (Test-Path $Backup) { Move-Item -LiteralPath $Backup -Destination $Current }
        throw
    }

    if (Test-Path $Backup) { Remove-Item -LiteralPath $Backup -Recurse -Force }
    Set-Content -LiteralPath (Join-Path $InstallRoot 'tools\chromium-version.txt') -Value ([string]$Stable.version) -Encoding ascii
    Write-Host "Chromium fallback обновлён до $($Stable.version)." -ForegroundColor Green
} finally {
    if (Test-Path $TempRoot) { Remove-Item -LiteralPath $TempRoot -Recurse -Force }
    if (Test-Path $Stage) { Remove-Item -LiteralPath $Stage -Recurse -Force }
}
