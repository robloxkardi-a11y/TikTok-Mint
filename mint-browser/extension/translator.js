const sourceElement = document.getElementById("source");
const resultElement = document.getElementById("result");
const statusElement = document.getElementById("status");
const copyButton = document.getElementById("copy");

let translatedText = "";

function showError(message) {
  resultElement.textContent = message;
  statusElement.textContent = "";
  copyButton.disabled = true;
}

async function requestTranslation(text, settings) {
  const controller = new AbortController();
  const timeout = setTimeout(() => controller.abort(), 45000);
  try {
    if (settings.provider === "libretranslate") {
      const payload = {
        q: text,
        source: "auto",
        target: settings.targetLang,
        format: "text"
      };
      if (settings.apiKey) payload.api_key = settings.apiKey;

      const response = await fetch(settings.endpoint, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(payload),
        signal: controller.signal
      });
      const bodyText = await response.text();
      if (!response.ok) throw new Error(`LibreTranslate вернул HTTP ${response.status}: ${bodyText.slice(0, 500)}`);
      const data = JSON.parse(bodyText);
      if (typeof data.translatedText !== "string") throw new Error("Ответ LibreTranslate не содержит translatedText.");
      return data.translatedText;
    }

    const response = await fetch(settings.endpoint, {
      method: "POST",
      headers: {
        "Content-Type": "application/json",
        ...(settings.apiKey ? { "Authorization": `Bearer ${settings.apiKey}` } : {})
      },
      body: JSON.stringify({
        model: settings.model,
        temperature: 0.1,
        messages: [
          {
            role: "system",
            content: `Translate the user's text into ${settings.targetLang}. Preserve meaning, names, formatting and line breaks. Return only the translation, without commentary.`
          },
          { role: "user", content: text }
        ]
      }),
      signal: controller.signal
    });

    const bodyText = await response.text();
    if (!response.ok) throw new Error(`ИИ API вернул HTTP ${response.status}: ${bodyText.slice(0, 500)}`);
    const data = JSON.parse(bodyText);
    const output = data.choices?.[0]?.message?.content;
    if (typeof output !== "string" || !output.trim()) throw new Error("ИИ API вернул пустой перевод или неизвестный формат ответа.");
    return output.trim();
  } finally {
    clearTimeout(timeout);
  }
}

async function start() {
  try {
    const { pendingTranslation, leanTranslateSettings } = await chrome.storage.local.get([
      "pendingTranslation",
      "leanTranslateSettings"
    ]);

    const text = String(pendingTranslation?.text || "").trim();
    sourceElement.textContent = text || "Нет текста для перевода. Выдели фрагмент на странице и выбери перевод.";
    if (!text) return;
    if (text.length > 12000) throw new Error("Слишком большой фрагмент. Выдели текст до 12 000 символов.");

    if (!leanTranslateSettings?.endpoint) {
      throw new Error("Сначала открой «Настройки API» и укажи провайдера перевода. Для перевода всей страницы можно использовать встроенную функцию Chromium.");
    }

    const endpoint = new URL(leanTranslateSettings.endpoint);
    const pattern = `${endpoint.origin}/*`;
    const granted = await chrome.permissions.contains({ origins: [pattern] });
    if (!granted) throw new Error("Нет разрешения на подключение к API. Открой настройки и сохрани адрес сервера, подтвердив разрешение.");

    statusElement.textContent = "Перевожу…";
    translatedText = await requestTranslation(text, leanTranslateSettings);
    resultElement.textContent = translatedText;
    statusElement.textContent = "Готово.";
    copyButton.disabled = false;
    await chrome.storage.local.set({ pendingTranslation: null });
  } catch (error) {
    const message = error?.name === "AbortError"
      ? "Сервер перевода не ответил за 45 секунд. Проверь соединение и повтори."
      : (error instanceof Error ? error.message : "Неизвестная ошибка перевода.");
    showError(message);
  }
}

copyButton.addEventListener("click", async () => {
  try {
    await navigator.clipboard.writeText(translatedText);
    statusElement.textContent = "Скопировано.";
  } catch {
    statusElement.textContent = "Не удалось скопировать. Выдели перевод вручную.";
  }
});

start();
