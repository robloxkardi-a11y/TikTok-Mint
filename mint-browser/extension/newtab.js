const DEFAULT_ACCENT = "#55d6a5";
const input = document.getElementById("q");
input?.focus();

function hexToRgb(hex) {
  const match = /^#?([a-f\d]{2})([a-f\d]{2})([a-f\d]{2})$/i.exec(hex);
  return match ? match.slice(1).map((part) => Number.parseInt(part, 16)).join(", ") : "85, 214, 165";
}

chrome.storage.local.get("mintUiSettings").then(({ mintUiSettings = {} }) => {
  const accent = typeof mintUiSettings.accent === "string" && /^#[0-9a-f]{6}$/i.test(mintUiSettings.accent)
    ? mintUiSettings.accent
    : DEFAULT_ACCENT;
  document.documentElement.style.setProperty("--accent", accent);
  document.documentElement.style.setProperty("--accent-rgb", hexToRgb(accent));
}).catch(() => {
  document.documentElement.style.setProperty("--accent", DEFAULT_ACCENT);
});
