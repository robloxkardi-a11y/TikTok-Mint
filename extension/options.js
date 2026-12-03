const translationForm = document.getElementById("settings");
const translationStatus = document.getElementById("status");
const appearanceForm = document.getElementById("appearance");
const appearanceStatus = document.getElementById("appearanceStatus");
const accentInput = document.getElementById("accent");
const accentPreview = document.getElementById("accentPreview");
const translationFields = ["provider", "endpoint", "model", "apiKey", "targetLang"];

function isValidAccent(value) {
  return typeof value === "string" && /^#[0-9a-f]{6}$/i.test(value);
}

function updateAccentPreview(value) {
  if (!isValidAccent(value)) return;
  accentPreview.querySelector("span").style.background = value;
  accentPreview.querySelector("span").style.boxShadow = `0 0 18px ${value}66`;
}

async function loadSettings() {
  const stored = await chrome.storage.local.get(["leanTranslateSettings", "mintUiSettings"]);
  const translate = stored.leanTranslateSettings || {};
  document.getElementById("provider").value = translate.provider || "openai";
  document.getElementById("endpoint").value = translate.endpoint || "https://api.openai.com/v1/chat/completions";
  document.getElementById("model").value = translate.model || "";
  document.getElementById("apiKey").value = translate.apiKey || "";
  document.getElementById("targetLang").value = translate.targetLang || "ru";

  const accent = isValidAccent(stored.mintUiSettings?.accent) ? stored.mintUiSettings.accent : "#55d6a5";
  accentInput.value = accent;
  updateAccentPreview(accent);
}

accentInput.addEventListener("input", () => updateAccentPreview(accentInput.value));

document.querySelectorAll(".swatch[data-color]").forEach((button) => {
  button.addEventListener("click", () => {
    accentInput.value = button.dataset.color;
    updateAccentPreview(accentInput.value);
  });
});

appearanceForm.addEventListener("submit", async (event) => {
  event.preventDefault();
  const accent = accentInput.value;
  if (!isValidAccent(accent)) {
    appearanceStatus.textContent = "Выбери корректный цвет.";
    return;
  }
  try {
    await chrome.storage.local.set({ mintUiSettings: { accent } });
    updateAccentPreview(accent);
    appearanceStatus.textContent = "Акцент сохранён. Открой новую вкладку, чтобы увидеть цвет.";
  } catch (error) {
    appearanceStatus.textContent = error instanceof Error ? error.message : "Не удалось сохранить цвет.";
  }
});

translationForm.addEventListener("submit", async (event) => {
  event.preventDefault();
  translationStatus.textContent = "Проверяю адрес API и разрешения…";

  try {
    const settings = Object.fromEntries(translationFields.map((id) => [id, document.getElementById(id).value.trim()]));
    const endpointUrl = new URL(settings.endpoint);
    if (!["https:", "http:"].includes(endpointUrl.protocol)) {
      throw new Error("API должен использовать HTTPS. HTTP допустим только для локального сервера.");
    }
    if (endpointUrl.protocol === "http:" && !["localhost", "127.0.0.1"].includes(endpointUrl.hostname)) {
      throw new Error("Обычный HTTP запрещён: используй HTTPS или localhost.");
    }
    if (!settings.targetLang) throw new Error("Укажи код языка, например ru или en.");
    if (settings.provider === "openai" && !settings.model) throw new Error("Для ИИ API укажи название модели.");

    const granted = await chrome.permissions.request({ origins: [`${endpointUrl.origin}/*`] });
    if (!granted) throw new Error("Разрешение для API-сервера не выдано.");

    await chrome.storage.local.set({ leanTranslateSettings: settings });
    translationStatus.textContent = "Настройки перевода сохранены.";
  } catch (error) {
    translationStatus.textContent = error instanceof Error ? error.message : "Не удалось сохранить настройки перевода.";
  }
});

loadSettings().catch((error) => {
  translationStatus.textContent = `Не удалось загрузить настройки: ${error.message}`;
  appearanceStatus.textContent = "Не удалось загрузить настройки внешнего вида.";
});
