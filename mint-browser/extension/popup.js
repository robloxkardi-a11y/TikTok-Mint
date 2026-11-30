const pinButton = document.getElementById("pin");
const translateButton = document.getElementById("translate");
const status = document.getElementById("status");

async function refreshPinButton() {
  try {
    const [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
    pinButton.textContent = tab?.pinned ? "Открепить вкладку" : "Закрепить вкладку";
  } catch {
    pinButton.textContent = "Закрепить вкладку";
  }
}

pinButton.addEventListener("click", async () => {
  pinButton.disabled = true;
  try {
    const [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
    if (!tab?.id) throw new Error("Не удалось определить активную вкладку.");
    const pinned = !Boolean(tab.pinned);
    await chrome.tabs.update(tab.id, { pinned });
    status.textContent = pinned ? "Вкладка закреплена слева." : "Вкладка откреплена.";
    await refreshPinButton();
  } catch (error) {
    status.textContent = error instanceof Error ? error.message : "Не удалось изменить закрепление.";
  } finally {
    pinButton.disabled = false;
  }
});

translateButton.addEventListener("click", async () => {
  translateButton.disabled = true;
  status.textContent = "Получаю выделенный текст…";
  try {
    const [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
    if (!tab?.id) throw new Error("Не удалось определить активную вкладку.");
    const results = await chrome.scripting.executeScript({
      target: { tabId: tab.id },
      func: () => window.getSelection()?.toString() || ""
    });
    const text = String(results?.[0]?.result || "").trim();
    if (!text) throw new Error("Сначала выдели текст на странице.");
    await chrome.storage.local.set({ pendingTranslation: { text: text.slice(0, 12000), createdAt: Date.now() } });
    await chrome.tabs.create({ url: chrome.runtime.getURL("translator.html") });
    window.close();
  } catch (error) {
    status.textContent = error instanceof Error ? error.message : "Не удалось получить текст.";
    translateButton.disabled = false;
  }
});

refreshPinButton();


const manageBlockerButton = document.getElementById("manage-blocker");
manageBlockerButton?.addEventListener("click", async () => {
  try {
    await chrome.tabs.create({ url: "chrome://extensions/" });
    window.close();
  } catch (error) {
    status.textContent = error instanceof Error ? error.message : "Не удалось открыть управление расширениями.";
  }
});
