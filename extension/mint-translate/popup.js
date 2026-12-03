const $ = (id) => document.getElementById(id);
let nativeKeyStored = false;

function sendNativeHost(message) {
  return new Promise((resolve, reject) => {
    chrome.runtime.sendNativeMessage("com.mint.browser", message, (response) => {
      const runtimeError = chrome.runtime.lastError;
      if (runtimeError) {
        reject(new Error(runtimeError.message));
        return;
      }
      if (!response?.ok) {
        reject(new Error(response?.error || "Rust Native Host вернул ошибку"));
        return;
      }
      resolve(response);
    });
  });
}

const PRESETS = {
  gemini:     { format: "gemini", base: "https://generativelanguage.googleapis.com/v1beta", model: "gemini-3.6-flash" },
  openrouter: { format: "openai", base: "https://openrouter.ai/api/v1", model: "openai/gpt-4o-mini" },
  groq:       { format: "openai", base: "https://api.groq.com/openai/v1", model: "llama-3.1-8b-instant" },
  openai:     { format: "openai", base: "https://api.openai.com/v1", model: "gpt-4o-mini" },
  ollama:     { format: "openai", base: "http://localhost:11434/v1", model: "llama3.1" },
  custom:     { format: "openai", base: "", model: "" }
};

function detectPreset(format, base) {
  for (const [name, p] of Object.entries(PRESETS)) {
    if (name !== "custom" && p.format === format && p.base === base) return name;
  }
  return "custom";
}

async function loadSettings() {
  const defaults = {
    apiType: "gemini", apiBase: "", apiKey: "", geminiKey: "", apiModel: "", geminiModel: "", targetLang: "Русский"
  };
  const [settings, session] = await Promise.all([
    chrome.storage.local.get(defaults),
    chrome.storage.session.get({ apiKey: "" })
  ]);
  let apiKey = (session.apiKey || "").trim();
  const legacyKey = (settings.apiKey || settings.geminiKey || "").trim();

  // Migrate old persistent extension keys straight into Windows DPAPI when the
  // native host exists; otherwise keep them in session storage only.
  if (!apiKey && legacyKey) {
    try {
      await sendNativeHost({ action: "store_key", apiKey: legacyKey });
      nativeKeyStored = true;
    } catch {
      apiKey = legacyKey;
      await chrome.storage.session.set({ apiKey });
    }
  }
  if (legacyKey) {
    await chrome.storage.local.remove(["apiKey", "geminiKey"]);
  }

  // Upgrade a session-only fallback to DPAPI automatically once Native Host is available.
  if (apiKey) {
    try {
      await sendNativeHost({ action: "store_key", apiKey });
      await chrome.storage.session.remove("apiKey");
      apiKey = "";
      nativeKeyStored = true;
    } catch {
      // Keep the session fallback only for this browser session.
    }
  }

  if (!nativeKeyStored) {
    try {
      const status = await sendNativeHost({ action: "key_status" });
      nativeKeyStored = Boolean(status.hasStoredKey);
    } catch {
      nativeKeyStored = false;
    }
  }

  const format = settings.apiType || "gemini";
  const base = settings.apiBase || PRESETS.gemini.base;
  $("format").value = format;
  $("base").value = base;
  $("preset").value = detectPreset(format, base);
  $("key").value = apiKey;
  $("key").placeholder = nativeKeyStored
    ? "Ключ сохранён в Windows DPAPI; пустое поле — без изменений"
    : "Оставьте пустым для Ollama или введите API-ключ";
  $("model").value = settings.apiModel || settings.geminiModel || PRESETS.gemini.model;
  $("lang").value = settings.targetLang || "Русский";
}
loadSettings().catch((error) => {
  $("status").textContent = `Не удалось загрузить настройки: ${error.message || error}`;
});

$("preset").onchange = () => {
  const name = $("preset").value;
  if (name === "custom") return;
  const p = PRESETS[name];
  $("format").value = p.format;
  $("base").value = p.base;
  $("model").value = p.model;
};

async function save() {
  const apiKey = $("key").value.trim();
  let keyStorage = nativeKeyStored ? "Windows DPAPI" : "session storage";
  if (apiKey) {
    try {
      await sendNativeHost({ action: "store_key", apiKey });
      await chrome.storage.session.remove("apiKey");
      nativeKeyStored = true;
      keyStorage = "Windows DPAPI";
    } catch {
      // Development/unpacked fallback when the native host is not installed.
      await chrome.storage.session.set({ apiKey });
      nativeKeyStored = false;
      keyStorage = "session storage (fallback)";
    }
  }
  await chrome.storage.local.set({
    apiType: $("format").value,
    apiBase: $("base").value.trim().replace(/\/+$/, ""),
    apiModel: $("model").value.trim(),
    targetLang: $("lang").value
  });
  await chrome.storage.local.remove(["apiKey", "geminiKey"]);
  return keyStorage;
}

$("clearKey").onclick = async () => {
  await chrome.storage.session.remove("apiKey");
  await chrome.storage.local.remove(["apiKey", "geminiKey"]);
  $("key").value = "";
  try {
    await sendNativeHost({ action: "clear_key" });
    nativeKeyStored = false;
    $("status").textContent = "API-ключ удалён из сессии и Windows DPAPI.";
  } catch {
    nativeKeyStored = false;
    $("status").textContent = "Ключ сессии удалён. Native Host недоступен: защищённый ключ Windows не удалось проверить или удалить.";
  }
  $("key").placeholder = "Оставьте пустым для Ollama или введите API-ключ";
};
$("save").onclick = async () => {
  try {
    const keyStorage = await save();
    $("status").textContent = `Настройки сохранены. Хранилище ключа: ${keyStorage}.`;
  } catch (error) {
    $("status").textContent = `Ошибка сохранения: ${error.message || error}`;
  }
};

$("page").onclick = async () => {
  try {
    await save();
    $("status").textContent = "Переводим...";
    const [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
    if (!tab?.id) throw new Error("Не удалось определить активную вкладку.");
    const response = await chrome.runtime.sendMessage({ action: "translate_page", tabId: tab.id });
    $("status").textContent = response?.ok ? "Готово!" : (response?.error || "Ошибка перевода");
  } catch (error) {
    $("status").textContent = `Ошибка: ${error.message || error}`;
  }
};

$("restore").onclick = async () => {
  try {
    const [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
    if (!tab?.id) throw new Error("Не удалось определить активную вкладку.");
    const response = await chrome.runtime.sendMessage({ action: "restore_page", tabId: tab.id });
    $("status").textContent = response?.ok ? `Восстановлено фрагментов: ${response.restored}` : (response?.error || "Ошибка восстановления");
  } catch (error) {
    $("status").textContent = `Ошибка: ${error.message || error}`;
  }
};
