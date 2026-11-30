#!/usr/bin/env bash
set -Eeuo pipefail

WORKFLOW="build-windows.yml"
ARTIFACT_NAME="MINTBrowser-Windows-11-x64-Setup"
OUTPUT_DIR="dist/codespaces-artifact"

fail() {
  printf 'ERROR: %s\n' "$1" >&2
  exit 1
}

command -v gh >/dev/null 2>&1 || fail "GitHub CLI (gh) не найден в Codespace. Пересоздай Codespace с .devcontainer/devcontainer.json."
command -v git >/dev/null 2>&1 || fail "Git не найден."
gh auth status >/dev/null 2>&1 || fail "Сначала авторизуй GitHub CLI: gh auth login."

ROOT="$(git rev-parse --show-toplevel 2>/dev/null)" || fail "Открой терминал в Git-репозитории MINT Browser."
cd "$ROOT"

BRANCH="$(git branch --show-current)"
[[ -n "$BRANCH" ]] || fail "Сейчас detached HEAD. Переключись на обычную ветку перед сборкой."

if [[ -n "$(git status --porcelain)" ]]; then
  fail "Есть незакоммиченные изменения. Сначала выполни git add, git commit и git push: Windows runner собирает только отправленный в GitHub commit."
fi

REMOTE_URL="$(git remote get-url origin 2>/dev/null)" || fail "У репозитория не настроен remote origin."
[[ -n "$REMOTE_URL" ]] || fail "Remote origin пуст."

printf 'Проверяю, что ветка %s опубликована на GitHub...\n' "$BRANCH"
LOCAL_SHA="$(git rev-parse HEAD)"
REMOTE_SHA="$(git ls-remote --heads origin "refs/heads/$BRANCH" | awk 'NR == 1 { print $1 }')"
[[ -n "$REMOTE_SHA" ]] || fail "Ветка origin/$BRANCH не найдена. Выполни git push -u origin $BRANCH."
[[ "$LOCAL_SHA" == "$REMOTE_SHA" ]] || fail "Локальная ветка отличается от origin/$BRANCH. Выполни git push и повтори запуск."

STARTED_AT="$(date -u '+%Y-%m-%dT%H:%M:%SZ')"
printf 'Запускаю Windows x64 build workflow для commit %s...\n' "${LOCAL_SHA:0:12}"
gh workflow run "$WORKFLOW" --ref "$BRANCH"

RUN_ID=""
for _ in $(seq 1 30); do
  RUN_ID="$(gh run list --workflow "$WORKFLOW" --branch "$BRANCH" --event workflow_dispatch --limit 10 --json databaseId,createdAt,headSha --jq "[.[] | select(.createdAt >= \"$STARTED_AT\" and .headSha == \"$LOCAL_SHA\")] | .[0].databaseId // empty")"
  [[ -n "$RUN_ID" ]] && break
  sleep 2
done

[[ -n "$RUN_ID" ]] || fail "Workflow запущен, но его ID не удалось получить. Проверь GitHub → Actions → Build MINT Browser for Windows 11."
printf 'Ожидаю завершения GitHub Actions run #%s...\n' "$RUN_ID"
gh run watch "$RUN_ID" --exit-status

mkdir -p "$OUTPUT_DIR"
gh run download "$RUN_ID" --name "$ARTIFACT_NAME" --dir "$OUTPUT_DIR"

INSTALLER="$OUTPUT_DIR/MINTBrowser-Setup-x64.exe"
[[ -s "$INSTALLER" ]] || fail "Артефакт скачан, но $INSTALLER не найден. Проверь содержимое Actions artifact."

printf '\nСборка готова:\n%s\n' "$INSTALLER"
sha256sum "$INSTALLER"
