# MINT Browser 1.4.0 — Windows 11 x64

MINT Browser — Rust launcher/profile manager поверх Google Chrome Stable (если он установлен) или Chrome for Testing fallback. Браузерный движок, окно, вкладки, DevTools, PDF, Chrome Extensions и менеджер паролей предоставляет настоящий Chrome/Chromium. Rust отвечает за запуск и выбор профиля, а MINT Tools — за стартовую страницу, перевод, тему, миграцию и закрепление вкладок.

## Перенос полного профиля Chrome

Добавлен `scripts/migrate-chrome-profile.ps1`. Он клонирует локальную папку Google Chrome `User Data` в `%LOCALAPPDATA%\MINT Browser\User Data`, включая `Local State` и все пользовательские профили. Это самый полный способ перенести локальные данные, не экспортируя пароли и cookies в открытом виде.

Скрипт копирует профиль как набор файлов: не расшифровывает и не отображает секреты, не обращается к сайтам и не отправляет данные в сеть. Исходный профиль Chrome остаётся нетронутым. Перенос рассчитан на тот же компьютер и ту же учётную запись Windows. Для сохранения доступа к зашифрованным cookies и сохранённым паролям MINT запускает тот же установленный Google Chrome Stable (`chrome.exe`), который создал профиль; точный путь к runtime фиксируется. Скрипт откажется работать, если установленного Chrome Stable нет; Chrome for Testing fallback не подходит для гарантии расшифровки данных App-Bound Encryption.

Перенос включает:

- все профили Chrome (`Default`, `Profile 1` и т. д.); MINT открывает профиль, отмеченный Chrome как последний использованный;
- закладки, папки, историю, загрузки, настройки, расширения и их локальные настройки;
- сохранённые пароли и cookies в исходном зашифрованном виде;
- локальные данные сайтов: Local Storage, IndexedDB, Service Worker storage и другие пользовательские базы;
- открытые окна/вкладки и закрепления, если Chrome сохранил предыдущую сессию в `Sessions`.

Для ускорения копирования исключаются только временные кэши и crash-данные (`Cache`, `Code Cache`, `GPUCache`, shader caches, `Crashpad`, `BrowserMetrics`). Хранилища сайтов и данные авторизации не исключаются.

### Как перенести полный профиль

1. Установи MINT Browser 1.4.0.
2. Полностью закрой Google Chrome и MINT Browser. В Диспетчере задач не должно оставаться процессов `chrome.exe`.
3. В меню «Пуск» запусти **Перенос профиля Chrome в MINT**.
4. Проверь пути и выбранный Chrome-профиль. Для подтверждения введи `CLONE CHROME`.
5. Скрипт сохранит старый профиль MINT в папке `User Data.backup-YYYYMMDD-HHMMSS`, затем скопирует Chrome. При ошибке копирования прежний профиль MINT будет восстановлен.
6. Запусти MINT обычным ярлыком. На первом старте MINT запросит восстановление последней сессии Chrome.

Можно запустить напрямую из установленной папки:

```powershell
powershell.exe -NoProfile -ExecutionPolicy Bypass -File "$env:LOCALAPPDATA\Programs\MINT Browser\tools\migrate-chrome-profile.ps1"
```

Параметры для продвинутого использования:

```powershell
# Явно выбрать профиль Chrome, например Profile 2
.\scripts\migrate-chrome-profile.ps1 -ProfileDirectory 'Profile 2'

# Указать альтернативную папку исходного User Data (для профилей Chromium).
# Для зашифрованных данных совместимость не гарантируется, если источник
# создан другой установкой/исполняемым файлом Chromium.
.\scripts\migrate-chrome-profile.ps1 -SourceUserDataDir 'D:\BrowserData\User Data'
```

**Что может не перенестись автоматически:** регистрации и данные аккаунтов на самих сайтах не являются данными браузера; они остаются на серверах этих сайтов. Сессии с привязкой к устройству, часть passkeys, корпоративные политики и проверки безопасности могут потребовать повторного входа. Миграция не обещает 100% сохранение каждого входа на каждом сайте.

**Не запускай MINT с `--bundled` после полного переноса.** Зашифрованные данные рассчитаны на тот же Google Chrome Stable. MINT по умолчанию выбирает системный Chrome раньше fallback, а после миграции дополнительно фиксирует путь исходного `chrome.exe` и отказывается переключаться на другой runtime.

## Иконка приложения 1.4.0

Используется присланный рисунок M на оранжевом фоне. Из одного исходника подготовлены многослойный Windows ICO (16–256 px), PNG 512 px, а также иконки расширения и favicon. Ресурс встраивается в `MINTBrowser.exe` через Windows SDK `rc.exe`; Inno Setup использует тот же ICO для самого установщика и ярлыков меню «Пуск»/рабочего стола.

Файлы брендинга: `assets/mint-browser.ico`, `assets/mint-browser-icon-512.png`, `extension/icons/`.

## MINT Shield — встроенная блокировка рекламы (1.4.0)

В MINT встроен официальный Chromium MV3 package **uBlock Origin Lite (uBOL)**. Он собирается из исходников upstream-проекта, загружается лаунчером вместе с MINT Tools и не требует ручной установки из Chrome Web Store.

В стандартный набор фильтров uBOL входят встроенные списки uBlock Origin, EasyList, EasyPrivacy и Peter Lowe’s Ad and tracking server list. Фильтрация выполняется декларативно силами сетевого движка Chromium; постоянно работающий фоновый процесс для проверки каждого запроса не нужен. Реклама, встроенная непосредственно в контент сайта или загружаемая с того же домена, может обходить сетевые правила — поэтому абсолютную блокировку любой рекламы обещать нельзя.

Значок uBlock Origin Lite находится в меню расширений Chromium. В popup MINT Tools есть кнопка «Управление блокировщиком», которая открывает `chrome://extensions/`; там можно закрепить его значок, открыть собственные настройки uBOL или отключить его для диагностики сломанного сайта.

Версия блокировщика зафиксирована в `third_party/ubol-version.txt`. Скрипт `scripts/build-ubol.sh` клонирует официальный тег uBOL вместе с git submodules, собирает Chromium extension и складывает его в `.cache/ubol-package`. В установщик включаются сам пакет, GPL-3.0 notices и соответствующий архив исходного кода `uBOL-source.tar.gz`.

### Сборка uBlock Origin Lite вручную

В Linux/Codespaces нужны Git, GNU Make, Node.js 22+ и tar:

```bash
./scripts/build-ubol.sh
```

GitHub Actions выполняет эту задачу в отдельном Ubuntu job, передаёт готовый extension package в Windows job и уже там собирает единый установщик. uBOL обновляется изменением версии в `third_party/ubol-version.txt` после проверки upstream release.

## Удалённые/отключённые необязательные компоненты Chromium

MINT 1.4.0 использует готовый Chrome/Chromium runtime, поэтому это **не удаление скомпилированного C++ кода**. Встроенные в движок Blink, V8, Network Service и системные API остаются. В рамках текущей архитектуры сделано следующее:

| Компонент | Изменение | Последствие |
|---|---|---|
| Фоновый режим после закрытия окна | Отключён | Браузер не должен оставаться запущенным только ради background apps |
| Стандартные Chrome apps | Отключены | Не создаются предустановленные приложения Chrome |
| Media Router / Chromecast | Отключён через feature flag | Трансляция на Chromecast не работает |
| Domain Reliability reporting | Отключён | Отключена соответствующая телеметрия надёжности доменов |
| Неиспользуемые локали bundled runtime | Удалены из пакета | Оставлены только `ru.pak` и `en-US.pak` |
| Рекомендации и лента | Не используются | MINT New Tab остаётся пустой и минималистичной |

Сжатие локалей применяется только к упакованному Chrome for Testing runtime MINT. Если лаунчер выберет уже установленный Google Chrome Stable (например, после переноса зашифрованного профиля), его файлы на диске не изменяются. Мы не отключаем GPU, Site Isolation, sandbox, Safe Browsing, расширения, сетевой стек, PDF, DevTools, WebRTC или Widevine: эти части важны для совместимости и безопасности.

## Возможности MINT Tools

- MINT New Tab без новостей, ленты и рекомендаций.
- Выбор HEX-акцентного цвета для страниц MINT.
- Закрепление/открепление текущей вкладки через popup и контекстное меню.
- Перевод выделенного текста через настраиваемый API или LibreTranslate.
- Страница миграции: полный локальный перенос профиля или резервный JSON-экспорт вкладок/закладок.
- Chrome Extensions Manifest V3 и Chrome Web Store через полноценный Chrome/Chromium runtime.
- Отдельная браузерная тема Deep Mint.

## Резервный JSON-перенос

Если не нужно клонировать весь профиль, MINT Tools умеет экспортировать вкладки, pinned status, Tab Groups и структуру закладок в JSON. Он использует `tabs`, `bookmarks` и `tabGroups` APIs с разрешениями по запросу. JSON может содержать чувствительные URL и query-параметры — не публикуй его.

Этот упрощённый режим **не** переносит пароли, cookies, установленные расширения, историю, автозаполнение или активные входы. Для полного переноса используй `migrate-chrome-profile.ps1`.

## Профиль и совместимость

- MINT использует `%LOCALAPPDATA%\MINT Browser\User Data`.
- Без файла `profile-directory.txt` используется профиль `Default`. Мастер полного переноса записывает имя последнего использованного Chrome-профиля в этот файл.
- Если установлен Google Chrome Stable, launcher запускает именно его. Это важно для совместимости скопированных зашифрованных данных Chrome.
- Если Chrome Stable не установлен, launcher использует упакованный Chrome for Testing. Это отдельный runtime и он не гарантирует Google Sync, DRM/Widevine или расшифровку секретов из другого Chrome app identity.
- При обновлении Chrome профили могут автоматически мигрировать на новую версию. Не открывай один и тот же User Data одновременно в двух процессах Chrome.

## Производительность и безопасность

- Rust release: `opt-level=3`, LTO, `codegen-units=1`, stripped symbols.
- Chromium Memory Saver включается при первом старте свежего профиля; импортированный профиль сохраняет собственные настройки.
- Фоновый режим выключен.
- GPU, Site Isolation, renderer sandbox, Safe Browsing, расширения и сетевые механизмы не отключаются.
- Не используется `--single-process` и не ослабляется sandbox.

## Сборка Windows 11 из GitHub Codespaces

Codespaces — Linux-контейнер. Он выполняет Rust/JavaScript-проверки, а финальный Windows x64 установщик собирает `windows-latest` runner GitHub Actions с MSVC и Inno Setup.

1. Помести проект в GitHub-репозиторий и отправь ветку в GitHub.
2. Открой Code → Codespaces → Create codespace.
3. Авторизуй `gh` при необходимости: `gh auth login`.
4. Выполни проверки и запусти сборку:

```bash
cargo fmt --all -- --check
cargo test --all-targets
cargo clippy --all-targets -- -D warnings
python3 -m json.tool extension/manifest.json > /dev/null
python3 -m json.tool theme-mint/manifest.json > /dev/null
for file in extension/*.js; do node --check "$file"; done
bash -n scripts/build-windows-from-codespaces.sh
bash -n scripts/build-ubol.sh
./scripts/build-windows-from-codespaces.sh
```

Отдельный Ubuntu job GitHub Actions автоматически собирает uBlock Origin Lite из закреплённого upstream-тега и передаёт пакет Windows runner. Вручную `./scripts/build-ubol.sh` запускать не нужно; он нужен только для локальной проверки сборки блокировщика в Codespaces. Workflow `.github/workflows/build-windows.yml` должен быть в default branch для `workflow_dispatch`. Готовый `MINTBrowser-Setup-x64.exe` и `SHA256SUMS.txt` появятся в GitHub Actions Artifacts и скачиваются helper-скриптом в `dist/codespaces-artifact/`.

## Локальная сборка Windows 11

Нужны Rust stable, Visual Studio 2022 Build Tools (Desktop development with C++ + Windows SDK), Inno Setup 6 и интернет. До запуска PowerShell-сборки в Linux/Codespaces сначала сформируй `.cache/ubol-package` командой `./scripts/build-ubol.sh`, затем перенеси эту папку в корень проекта на Windows. Обычная сборка Codespaces проще: workflow сам создаёт uBOL пакет в Ubuntu job и передаёт его Windows runner.

```powershell
Set-ExecutionPolicy -Scope Process Bypass
.\build-windows.ps1
```

Результат: `dist\MINTBrowser-Setup-x64.exe`.

## Честные ограничения

MINT — это Rust launcher + инструменты/тема поверх полноценного Chrome/Chromium, а не самостоятельный форк Chromium. Сам браузерный UI, вкладки и omnibox остаются родными для Chromium. Полный перенос профиля требует закрыть браузеры и зависит от того, что Chrome успел записать на диск. Отдельные сайты могут завершить сессию или запросить повторную проверку.

Код, workflow и конфигурации подготовлены; сборку uBOL через upstream, Windows installer, запуск браузера и реальный перенос на Windows в этой среде выполнить нельзя. Первая Windows GitHub Actions run должна подтвердить компиляцию MSVC и Inno Setup. Установщик не подписан сертификатом издателя, поэтому SmartScreen может показать предупреждение неизвестного издателя.

## Ссылки

- Chromium User Data Directory: https://chromium.googlesource.com/chromium/src/+/HEAD/docs/user_data_dir.md
- Chromium `--restore-last-session`: https://github.com/chromium/chromium/blob/main/chrome/common/chrome_switches.h
- Chrome Tabs API: https://developer.chrome.com/docs/extensions/reference/api/tabs
- Chrome Bookmarks API: https://developer.chrome.com/docs/extensions/reference/api/bookmarks
- Chrome Tab Groups API: https://developer.chrome.com/docs/extensions/reference/api/tabGroups
- Chrome Memory Saver: https://support.google.com/chrome/answer/12929150
- uBlock Origin Lite source / GPL-3.0: https://github.com/uBlockOrigin/uBOL-home
- uBlock Origin Lite release: https://github.com/uBlockOrigin/uBOL-home/releases
- Chrome declarativeNetRequest API: https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest
- Chrome for Testing: https://github.com/GoogleChromeLabs/chrome-for-testing
- GitHub Codespaces: https://docs.github.com/en/codespaces

## License

MINT Rust launcher and MINT Tools source are MIT licensed. Chrome/Chromium is distributed under its own licenses and notices, which are included in the downloaded runtime archive. uBlock Origin Lite is a separate GPL-3.0 component; its notices and corresponding source archive are shipped under `licenses/`. Do not remove these notices or source files when redistributing the installer.
