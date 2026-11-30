const MENU_ID = "mint-toggle-pinned-tab";

chrome.runtime.onInstalled.addListener(() => {
  chrome.contextMenus.removeAll(() => {
    chrome.contextMenus.create({
      id: MENU_ID,
      title: "Закрепить / открепить вкладку MINT",
      contexts: ["page"]
    });
    chrome.contextMenus.create({
      id: "mint-translate-selection",
      title: "Перевести выделенный текст через MINT Translate",
      contexts: ["selection"]
    });
  });
});

chrome.contextMenus.onClicked.addListener(async (info, tab) => {
  if (info.menuItemId === MENU_ID && tab?.id !== undefined) {
    try {
      await chrome.tabs.update(tab.id, { pinned: !Boolean(tab.pinned) });
    } catch (error) {
      console.warn("MINT: не удалось изменить закрепление вкладки", error);
    }
    return;
  }

  if (info.menuItemId !== "mint-translate-selection" || !info.selectionText) return;
  await chrome.storage.local.set({
    pendingTranslation: {
      text: info.selectionText.slice(0, 12000),
      createdAt: Date.now()
    }
  });
  await chrome.tabs.create({ url: chrome.runtime.getURL("translator.html") });
});
