#requires -Version 5.1
[CmdletBinding()]
param(
    [string]$SourceUserDataDir = (Join-Path $env:LOCALAPPDATA 'Google\Chrome\User Data'),
    # Папка УСТАНОВКИ MINT (где лежит MINTBrowser.exe) — сюда лаунчер читает
    # profile-directory.txt и другие маркеры (main.rs: load_config(exe_dir)).
    # Должна совпадать с DefaultDirName из build\MINTBrowser.iss.
    [string]$MintInstallDir = (Join-Path $env:LOCALAPPDATA 'Programs\MINT Browser'),
    # Папка ДАННЫХ MINT — сюда лаунчер реально пишет профиль браузера
    # (main.rs: resolve_user_data_dir). Имя подряд, без пробела и без
    # вложенности "Programs": раньше здесь по ошибке стояло 'MINT Browser',
    # и перенос тихо писал профиль туда, куда браузер никогда не заглядывает.
    [string]$MintUserDataRoot = (Join-Path $env:LOCALAPPDATA 'MINTbrowser'),
    [string]$ProfileDirectory = ''
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

function Get-NormalizedPath {
    param([Parameter(Mandatory)][string]$Path)
    $fullPath = [System.IO.Path]::GetFullPath($Path)
    $rootPath = [System.IO.Path]::GetPathRoot($fullPath)
    if ($fullPath.Length -gt $rootPath.Length) {
        $trimChars = [char[]]@(
            [System.IO.Path]::DirectorySeparatorChar,
            [System.IO.Path]::AltDirectorySeparatorChar
        )
        $fullPath = $fullPath.TrimEnd($trimChars)
    }
    return $fullPath
}

function Test-ChromeProfileName {
    param([string]$Name)
    return ($Name -eq 'Default' -or $Name -match '^Profile [0-9]+$')
}

function Find-StableChrome {
    $registryPaths = @(
        'HKCU:\Software\Microsoft\Windows\CurrentVersion\App Paths\chrome.exe',
        'HKLM:\Software\Microsoft\Windows\CurrentVersion\App Paths\chrome.exe',
        'HKLM:\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\App Paths\chrome.exe'
    )
    foreach ($registryPath in $registryPaths) {
        $registryKey = Get-Item -LiteralPath $registryPath -ErrorAction SilentlyContinue
        if ($registryKey) {
            $registeredPath = ([string]$registryKey.GetValue('')).Trim([char]34)
            if (-not [string]::IsNullOrWhiteSpace($registeredPath) -and
                (Test-Path -LiteralPath $registeredPath -PathType Leaf)) {
                return $registeredPath
            }
        }
    }

    $candidates = @()
    foreach ($base in @($env:ProgramFiles, ${env:ProgramFiles(x86)}, $env:LOCALAPPDATA)) {
        if (-not [string]::IsNullOrWhiteSpace($base)) {
            $candidates += Join-Path $base 'Google\Chrome\Application\chrome.exe'
        }
    }
    return $candidates | Where-Object { Test-Path -LiteralPath $_ -PathType Leaf } | Select-Object -First 1
}

$SourceUserDataDir = Get-NormalizedPath $SourceUserDataDir
$MintInstallDir = Get-NormalizedPath $MintInstallDir
$MintUserDataRoot = Get-NormalizedPath $MintUserDataRoot
$MintUserDataDir = Join-Path $MintUserDataRoot 'User Data'
if (-not (Test-Path -LiteralPath (Join-Path $MintInstallDir 'MINTBrowser.exe') -PathType Leaf)) {
    Write-Host "Внимание: MINTBrowser.exe не найден в $MintInstallDir. Если MINT установлен в другое место, укажи его параметром -MintInstallDir." -ForegroundColor Yellow
}
$LocalStatePath = Join-Path $SourceUserDataDir 'Local State'

if (-not (Test-Path -LiteralPath $SourceUserDataDir -PathType Container)) {
    throw "Профиль Google Chrome не найден: $SourceUserDataDir"
}
if (-not (Test-Path -LiteralPath $LocalStatePath -PathType Leaf)) {
    throw "В папке Chrome отсутствует Local State: $LocalStatePath"
}
$normalizedMintUserDataDir = Get-NormalizedPath $MintUserDataDir
if ($SourceUserDataDir -ieq $normalizedMintUserDataDir) {
    throw 'Исходная папка Chrome совпадает с папкой MINT. Перенос отменён.'
}
$sourcePrefix = $SourceUserDataDir.TrimEnd('\', '/') + [System.IO.Path]::DirectorySeparatorChar
$destinationPrefix = $normalizedMintUserDataDir.TrimEnd('\', '/') + [System.IO.Path]::DirectorySeparatorChar
if ($normalizedMintUserDataDir.StartsWith($sourcePrefix, [System.StringComparison]::OrdinalIgnoreCase) -or
    $SourceUserDataDir.StartsWith($destinationPrefix, [System.StringComparison]::OrdinalIgnoreCase)) {
    throw 'Исходная папка и папка MINT не должны находиться одна внутри другой. Перенос отменён.'
}

$ChromeExe = Find-StableChrome
if (-not $ChromeExe) {
    throw 'Не найден установленный Google Chrome Stable. Полный перенос зашифрованных паролей и cookies рассчитан на запуск того же chrome.exe; Chrome for Testing fallback для этого не подходит.'
}

# Chrome's user data directory contains the browser's profile data and Local State.
# Copy it as opaque data; this script never decrypts, displays, or transmits secrets.
try {
    $localState = Get-Content -LiteralPath $LocalStatePath -Raw -Encoding UTF8 | ConvertFrom-Json
} catch {
    throw "Не удалось прочитать Local State Chrome как JSON: $($_.Exception.Message)"
}

if ([string]::IsNullOrWhiteSpace($ProfileDirectory)) {
    $lastUsedProfile = ''
    $profileProperty = $localState.PSObject.Properties['profile']
    if ($profileProperty -and $profileProperty.Value) {
        $lastUsedProperty = $profileProperty.Value.PSObject.Properties['last_used']
        if ($lastUsedProperty) { $lastUsedProfile = [string]$lastUsedProperty.Value }
    }
    $ProfileDirectory = $lastUsedProfile
    if ([string]::IsNullOrWhiteSpace($ProfileDirectory)) { $ProfileDirectory = 'Default' }
}
if (-not (Test-ChromeProfileName -Name $ProfileDirectory)) {
    throw "Недопустимое имя профиля '$ProfileDirectory'. Ожидается Default или Profile N, например Profile 1."
}
$SourceProfilePath = Join-Path $SourceUserDataDir $ProfileDirectory
if (-not (Test-Path -LiteralPath $SourceProfilePath -PathType Container)) {
    throw "Профиль '$ProfileDirectory' не найден в $SourceUserDataDir. Укажи существующий профиль параметром -ProfileDirectory."
}

$runningChrome = @(Get-Process -Name 'chrome' -ErrorAction SilentlyContinue)
if ($runningChrome.Count -gt 0) {
    $processIds = ($runningChrome | ForEach-Object { $_.Id }) -join ', '
    throw "Перед переносом полностью закрой Google Chrome и MINT Browser. Найдены процессы chrome.exe (PID: $processIds). Не завершаю их принудительно, чтобы не потерять несохранённые данные."
}

Write-Host ''
Write-Host 'ПОЛНОЕ КЛОНИРОВАНИЕ ПРОФИЛЯ CHROME В MINT' -ForegroundColor Cyan
Write-Host "Источник:       $SourceUserDataDir"
Write-Host "Профиль:        $ProfileDirectory"
Write-Host "MINT:           $MintUserDataDir"
Write-Host "Chrome runtime: $ChromeExe"
Write-Host ''
Write-Host 'Будут скопированы локальные данные профиля: пароли/cookies в зашифрованном виде, история, закладки, расширения, настройки, автозаполнение, локальное хранилище сайтов и сохранённая сессия.' -ForegroundColor Green
Write-Host 'Скрипт не расшифровывает секреты и не отправляет их в сеть. Исходный профиль Chrome не изменяется.' -ForegroundColor Green
Write-Host 'MINT будет запускать тот же установленный chrome.exe. Не запускай MINT с параметром --bundled после такого переноса.' -ForegroundColor Yellow
Write-Host ''
$confirmation = Read-Host 'Чтобы продолжить, введи CLONE CHROME'
if ($confirmation -cne 'CLONE CHROME') {
    Write-Host 'Перенос отменён. Никакие файлы не изменены.' -ForegroundColor Yellow
    exit 0
}

New-Item -ItemType Directory -Force -Path $MintInstallDir | Out-Null
$metadataNames = @(
    'profile-directory.txt',
    'restore-last-session.once',
    'full-chrome-profile-cloned.flag',
    'chrome-executable.txt'
)
$metadataBackup = @{}
foreach ($name in $metadataNames) {
    $metadataPath = Join-Path $MintInstallDir $name
    if (Test-Path -LiteralPath $metadataPath -PathType Leaf) {
        $metadataBackup[$name] = [System.IO.File]::ReadAllBytes($metadataPath)
    } else {
        $metadataBackup[$name] = $null
    }
}

$backupPath = $null
if (Test-Path -LiteralPath $MintUserDataDir) {
    $stamp = Get-Date -Format 'yyyyMMdd-HHmmss'
    $backupPath = Join-Path $MintUserDataRoot "User Data.backup-$stamp"
    Move-Item -LiteralPath $MintUserDataDir -Destination $backupPath
    Write-Host "Старая папка MINT сохранена: $backupPath" -ForegroundColor Yellow
}

$copySucceeded = $false
try {
    New-Item -ItemType Directory -Force -Path $MintUserDataDir | Out-Null

    # Exclude only disposable caches/crash telemetry. Keep site storage such as
    # IndexedDB, Local Storage, Service Worker data, Cookies and Login Data.
    $excludedDirectories = @(
        'Cache', 'Code Cache', 'GPUCache', 'GrShaderCache', 'ShaderCache',
        'DawnCache', 'GraphiteDawnCache', 'Crashpad', 'BrowserMetrics'
    )
    $robocopyArgs = @(
        $SourceUserDataDir,
        $MintUserDataDir,
        '/E', '/COPY:DAT', '/DCOPY:DAT', '/R:2', '/W:2', '/MT:8', '/XJ',
        '/NFL', '/NDL', '/NP', '/NJH', '/NJS', '/XD'
    ) + $excludedDirectories

    Write-Host 'Копирую профиль. Время зависит от объёма данных Chrome...' -ForegroundColor Cyan
    & robocopy.exe @robocopyArgs
    $robocopyCode = $LASTEXITCODE
    if ($robocopyCode -ge 8) {
        throw "Robocopy завершился с кодом $robocopyCode. Профиль не скопирован полностью."
    }

    if (-not (Test-Path -LiteralPath (Join-Path $MintUserDataDir 'Local State') -PathType Leaf)) {
        throw 'После копирования не найден Local State.'
    }
    if (-not (Test-Path -LiteralPath (Join-Path $MintUserDataDir $ProfileDirectory) -PathType Container)) {
        throw "После копирования не найден выбранный профиль '$ProfileDirectory'."
    }

    $criticalRelativeFiles = @(
        'Local State',
        (Join-Path $ProfileDirectory 'Preferences'),
        (Join-Path $ProfileDirectory 'Bookmarks'),
        (Join-Path $ProfileDirectory 'History'),
        (Join-Path $ProfileDirectory 'Login Data'),
        (Join-Path $ProfileDirectory 'Web Data'),
        (Join-Path $ProfileDirectory 'Cookies'),
        (Join-Path (Join-Path $ProfileDirectory 'Network') 'Cookies')
    )
    foreach ($relativeFile in $criticalRelativeFiles) {
        $sourceFile = Join-Path $SourceUserDataDir $relativeFile
        $destinationFile = Join-Path $MintUserDataDir $relativeFile
        if (Test-Path -LiteralPath $sourceFile -PathType Leaf) {
            if (-not (Test-Path -LiteralPath $destinationFile -PathType Leaf)) {
                throw "Не скопирован важный файл профиля: $relativeFile"
            }
            $sourceLength = (Get-Item -LiteralPath $sourceFile).Length
            $destinationLength = (Get-Item -LiteralPath $destinationFile).Length
            if ($sourceLength -ne $destinationLength) {
                throw "Размер файла после копирования отличается: $relativeFile"
            }
        }
    }

    $profileConfig = Join-Path $MintInstallDir 'profile-directory.txt'
    [System.IO.File]::WriteAllText($profileConfig, $ProfileDirectory, [System.Text.UTF8Encoding]::new($false))

    # Record the exact Chrome executable that created the encrypted profile.
    [System.IO.File]::WriteAllText(
        (Join-Path $MintInstallDir 'chrome-executable.txt'),
        [System.IO.Path]::GetFullPath($ChromeExe),
        [System.Text.UTF8Encoding]::new($false)
    )
    [System.IO.File]::WriteAllText(
        (Join-Path $MintInstallDir 'full-chrome-profile-cloned.flag'),
        'same-runtime-required',
        [System.Text.UTF8Encoding]::new($false)
    )

    # Restore the last Chrome session on the first MINT launch only.
    $sessionPaths = @(
        (Join-Path $SourceProfilePath 'Sessions'),
        (Join-Path $SourceProfilePath 'Last Session'),
        (Join-Path $SourceProfilePath 'Last Tabs'),
        (Join-Path $SourceProfilePath 'Current Session'),
        (Join-Path $SourceProfilePath 'Current Tabs')
    )
    $hasSavedSession = $false
    foreach ($sessionPath in $sessionPaths) {
        if (Test-Path -LiteralPath $sessionPath) { $hasSavedSession = $true; break }
    }
    $restoreMarker = Join-Path $MintInstallDir 'restore-last-session.once'
    if ($hasSavedSession) {
        [System.IO.File]::WriteAllText($restoreMarker, 'restore', [System.Text.UTF8Encoding]::new($false))
    } elseif (Test-Path -LiteralPath $restoreMarker) {
        Remove-Item -LiteralPath $restoreMarker -Force
    }

    $copySucceeded = $true
} catch {
    Write-Host "Ошибка переноса: $($_.Exception.Message)" -ForegroundColor Red
    if (Test-Path -LiteralPath $MintUserDataDir) {
        Remove-Item -LiteralPath $MintUserDataDir -Recurse -Force
    }
    if ($backupPath -and (Test-Path -LiteralPath $backupPath)) {
        Move-Item -LiteralPath $backupPath -Destination $MintUserDataDir
        Write-Host 'Предыдущий профиль MINT восстановлен из резервной копии.' -ForegroundColor Yellow
    }
    foreach ($name in $metadataNames) {
        $metadataPath = Join-Path $MintInstallDir $name
        $previousValue = $metadataBackup[$name]
        if ($null -eq $previousValue) {
            if (Test-Path -LiteralPath $metadataPath) { Remove-Item -LiteralPath $metadataPath -Force }
        } else {
            [System.IO.File]::WriteAllBytes($metadataPath, [byte[]]$previousValue)
        }
    }
    throw
}

if ($copySucceeded) {
    Write-Host ''
    Write-Host 'ПЕРЕНОС ЗАВЕРШЁН' -ForegroundColor Green
    Write-Host "MINT будет использовать профиль: $ProfileDirectory"
    Write-Host 'Запусти MINT Browser обычным ярлыком. На первом запуске MINT попробует автоматически восстановить последнюю сессию Chrome.'
    if ($backupPath) {
        Write-Host "Резервная копия прежнего профиля MINT: $backupPath"
        Write-Host 'Удаляй её только после того, как убедишься, что все нужные данные перенеслись.' -ForegroundColor Yellow
    }
    Write-Host ''
    Write-Host 'Важно: сайты с привязкой сессии к устройству, отдельные passkeys, корпоративные политики или Google Sync могут потребовать повторного входа. Регистрации и данные самих аккаунтов остаются на серверах сайтов.' -ForegroundColor Yellow
}
