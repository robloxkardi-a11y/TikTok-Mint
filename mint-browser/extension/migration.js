const exportButton = document.getElementById("export");
const importButton = document.getElementById("import");
const importFile = document.getElementById("importFile");
const exportStatus = document.getElementById("exportStatus");
const importStatus = document.getElementById("importStatus");
const PASSWORD_MANAGER_URL = "chrome://password-manager/settings";
let selectedFile = null;

function setStatus(element, message, isError = false) {
  element.textContent = message;
  element.style.color = isError ? "#ff9b9b" : "#91dbb7";
}

function isWebUrl(value) {
  try {
    const parsed = new URL(value);
    return parsed.protocol === "https:" || parsed.protocol === "http:";
  } catch {
    return false;
  }
}

async function requestMigrationPermissions() {
  const granted = await chrome.permissions.request({
    permissions: ["tabs", "bookmarks", "tabGroups"]
  });
  if (!granted) throw new Error("Для переноса нужны разрешения на чтение вкладок, закладок и их групп.");
}

function cleanBookmarkNode(node) {
  if (node.url) {
    return isWebUrl(node.url) ? { title: node.title || node.url, url: node.url } : null;
  }
  const children = (node.children || []).map(cleanBookmarkNode).filter(Boolean);
  return { title: node.title || "Папка", children };
}

async function exportChromeData() {
  await requestMigrationPermissions();
  const [tabs, bookmarkTree, groups] = await Promise.all([
    chrome.tabs.query({}),
    chrome.bookmarks.getTree(),
    chrome.tabGroups.query({})
  ]);

  const exportableTabs = tabs
    .filter((tab) => tab.id !== undefined && isWebUrl(tab.url || ""))
    .map((tab) => ({
      url: tab.url,
      title: (tab.title || tab.url || "Вкладка").slice(0, 500),
      pinned: Boolean(tab.pinned),
      active: Boolean(tab.active),
      index: Number.isInteger(tab.index) ? tab.index : 0,
      groupId: Number.isInteger(tab.groupId) && tab.groupId >= 0 ? tab.groupId : null,
      windowId: tab.windowId
    }));

  const safeTree = (bookmarkTree || []).map(cleanBookmarkNode).filter(Boolean);
  const groupData = groups.map((group) => ({
    id: group.id,
    title: group.title || "",
    color: group.color,
    collapsed: Boolean(group.collapsed)
  }));

  return {
    format: "MINT_CHROME_TRANSFER",
    version: 1,
    exportedAt: new Date().toISOString(),
    source: "Chrome / Chromium",
    tabs: exportableTabs,
    bookmarks: safeTree,
    groups: groupData
  };
}

function downloadJson(data) {
  const blob = new Blob([JSON.stringify(data, null, 2)], { type: "application/json" });
  const url = URL.createObjectURL(blob);
  const anchor = document.createElement("a");
  const date = new Date().toISOString().slice(0, 10);
  anchor.href = url;
  anchor.download = `MINT-Chrome-transfer-${date}.json`;
  document.body.appendChild(anchor);
  anchor.click();
  anchor.remove();
  window.setTimeout(() => URL.revokeObjectURL(url), 60_000);
}

async function createBookmarkNode(parentId, node) {
  if (node.url) {
    if (!isWebUrl(node.url)) return;
    await chrome.bookmarks.create({ parentId, title: node.title || node.url, url: node.url });
    return;
  }
  const folder = await chrome.bookmarks.create({ parentId, title: node.title || "Импортированная папка" });
  for (const child of node.children || []) {
    await createBookmarkNode(folder.id, child);
  }
}

async function importBookmarks(tree) {
  if (!Array.isArray(tree) || tree.length === 0) return 0;
  const currentRoot = (await chrome.bookmarks.getTree())[0];
  const roots = currentRoot.children || [];
  const bookmarkBar = roots.find((node) => node.id === "1") || roots[0] || currentRoot;
  const date = new Date().toLocaleDateString("ru-RU");
  const folder = await chrome.bookmarks.create({
    parentId: bookmarkBar.id,
    title: `Импорт из Chrome — ${date}`
  });

  let created = 0;
  const sections = tree[0]?.children || [];
  for (const section of sections) {
    await createBookmarkNode(folder.id, section);
    created += 1;
  }
  return created;
}

async function importTabs(sourceTabs, sourceGroups) {
  const validTabs = sourceTabs.filter((tab) => tab && isWebUrl(tab.url));
  if (!validTabs.length) return { opened: 0, grouped: 0, discarded: 0 };
  if (validTabs.length > 300) {
    throw new Error(`В файле ${validTabs.length} вкладок. Чтобы не перегружать браузер, за один импорт разрешено не больше 300.`);
  }

  const currentWindow = await chrome.windows.getLastFocused({ windowTypes: ["normal"] });
  const windowId = currentWindow?.id;
  if (!windowId) throw new Error("Не найдено обычное окно MINT для восстановления вкладок.");

  const groupInfo = new Map((sourceGroups || []).map((group) => [group.id, group]));
  const groupTabs = new Map();
  let activeTabId = null;
  let opened = 0;
  let discarded = 0;

  // Pinned tabs are restored first because Chromium keeps pinned tabs at the left.
  const orderedTabs = [...validTabs].sort((a, b) => {
    const pinnedOrder = Number(Boolean(b.pinned)) - Number(Boolean(a.pinned));
    if (pinnedOrder !== 0) return pinnedOrder;
    if (a.windowId !== b.windowId) return a.windowId - b.windowId;
    return (a.index || 0) - (b.index || 0);
  });
  for (const sourceTab of orderedTabs) {
    const created = await chrome.tabs.create({
      windowId,
      url: sourceTab.url,
      active: false,
      pinned: Boolean(sourceTab.pinned)
    });
    opened += 1;
    if (sourceTab.active) activeTabId = created.id;

    if (Number.isInteger(sourceTab.groupId)) {
      const entries = groupTabs.get(sourceTab.groupId) || [];
      entries.push(created.id);
      groupTabs.set(sourceTab.groupId, entries);
    }

    // Make restored background tabs eligible for Chromium's native Memory Saver.
    try {
      await chrome.tabs.update(created.id, { autoDiscardable: true });
      const discardedTab = await chrome.tabs.discard(created.id);
      if (discardedTab?.discarded) discarded += 1;
    } catch {
      // Chromium may refuse to discard a tab before its first navigation completes.
      // It remains eligible for the normal Memory Saver policy.
    }
  }

  let grouped = 0;
  for (const [sourceGroupId, tabIds] of groupTabs.entries()) {
    if (tabIds.length < 1) continue;
    try {
      const newGroupId = await chrome.tabs.group({ tabIds, createProperties: { windowId } });
      const sourceGroup = groupInfo.get(sourceGroupId);
      if (sourceGroup && chrome.tabGroups) {
        const allowedColors = new Set(["grey", "blue", "red", "yellow", "green", "pink", "purple", "cyan", "orange"]);
        const update = {
          title: sourceGroup.title || "",
          collapsed: Boolean(sourceGroup.collapsed)
        };
        if (allowedColors.has(sourceGroup.color)) update.color = sourceGroup.color;
        await chrome.tabGroups.update(newGroupId, update);
      }
      grouped += 1;
    } catch {
      // Tab grouping is optional; the tabs themselves have already been restored.
    }
  }

  if (activeTabId) {
    try { await chrome.tabs.update(activeTabId, { active: true }); } catch { /* the tab may have closed */ }
  }
  return { opened, grouped, discarded };
}

exportButton.addEventListener("click", async () => {
  exportButton.disabled = true;
  setStatus(exportStatus, "Считываю вкладки и закладки локально…");
  try {
    const data = await exportChromeData();
    downloadJson(data);
    setStatus(exportStatus, `Файл создан. Вкладок: ${data.tabs.length}; папок/разделов закладок: ${data.bookmarks.length}. Перенеси JSON в MINT и выбери его ниже.`);
  } catch (error) {
    setStatus(exportStatus, error instanceof Error ? error.message : "Не удалось создать файл переноса.", true);
  } finally {
    exportButton.disabled = false;
  }
});

importFile.addEventListener("change", () => {
  selectedFile = importFile.files?.[0] || null;
  importButton.disabled = !selectedFile;
  setStatus(importStatus, selectedFile ? `Выбран файл: ${selectedFile.name}` : "Файл не выбран.");
});

importButton.addEventListener("click", async () => {
  if (!selectedFile) return;
  importButton.disabled = true;
  setStatus(importStatus, "Проверяю файл и разрешения…");
  try {
    const raw = await selectedFile.text();
    const data = JSON.parse(raw);
    if (data?.format !== "MINT_CHROME_TRANSFER" || data?.version !== 1) {
      throw new Error("Формат файла не распознан. Выбери JSON, созданный MINT Tools в Chrome.");
    }
    if (!Array.isArray(data.tabs) || !Array.isArray(data.bookmarks)) {
      throw new Error("Файл повреждён или содержит неполный набор данных.");
    }
    if (data.tabs.length > 300 && !window.confirm(`Файл содержит ${data.tabs.length} вкладок. Импорт ограничен 300 вкладками, продолжить с первыми 300?`)) {
      return;
    }
    await requestMigrationPermissions();
    const bookmarkSections = await importBookmarks(data.bookmarks);
    const tabResult = await importTabs(data.tabs.slice(0, 300), data.groups || []);
    setStatus(importStatus, `Готово: открыто вкладок — ${tabResult.opened}; восстановлено групп — ${tabResult.grouped}; создана папка с закладками (разделов: ${bookmarkSections}). Повторный вход на сайты потребуется.`, false);
  } catch (error) {
    setStatus(importStatus, error instanceof Error ? error.message : "Импорт не удался.", true);
  } finally {
    importButton.disabled = !selectedFile;
  }
});

document.getElementById("openPasswords").addEventListener("click", async () => {
  try {
    await chrome.tabs.create({ url: PASSWORD_MANAGER_URL });
  } catch (error) {
    setStatus(importStatus, `Не удалось открыть менеджер паролей: ${error.message}`, true);
  }
});
