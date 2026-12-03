#requires -Version 5.1
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$ProjectRoot = Split-Path -Parent (Split-Path -Parent $MyInvocation.MyCommand.Path)
$ExtensionPath = Join-Path $ProjectRoot 'extension'
if (-not (Test-Path (Join-Path $ExtensionPath 'manifest.json'))) {
    throw "Папка расширения MINT не найдена: $ExtensionPath"
}

$ChromeCandidates = @()
foreach ($Base in @($env:ProgramFiles, ${env:ProgramFiles(x86)}, $env:LOCALAPPDATA)) {
    if (-not [string]::IsNullOrWhiteSpace($Base)) {
        $ChromeCandidates += Join-Path $Base 'Google\Chrome\Application\chrome.exe'
    }
}
$Chrome = $ChromeCandidates | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $Chrome) {
    throw 'Google Chrome Stable не найден. Установи Chrome или открой chrome://extensions вручную.'
}

Write-Host 'Открываю страницу расширений Google Chrome.' -ForegroundColor Cyan
Start-Process -FilePath $Chrome -ArgumentList 'chrome://extensions/'
Write-Host ''
Write-Host 'В Chrome выполни:' -ForegroundColor Green
Write-Host '1. Включи «Режим разработчика».'
Write-Host '2. Нажми «Загрузить распакованное расширение».'
Write-Host "3. Выбери папку: $ExtensionPath"
Write-Host '4. Открой новую вкладку → «Перенос из Chrome» → создай JSON-файл.'
Write-Host '5. Открой MINT Browser → «Перенос из Chrome» → выбери созданный файл.'
Write-Host ''
Write-Host 'Скрипт не читает пароли, cookies или профиль Chrome. Данные экспортирует расширение по явному нажатию пользователя.' -ForegroundColor Yellow
