// The light and dark themes: the system's choice until the visitor picks one.
"use strict";
(() => {
  const root = document.documentElement;
  const saved = localStorage.getItem("irq-ai-theme");
  if (saved === "light" || saved === "dark") root.dataset.theme = saved;
  const button = document.getElementById("theme");
  if (!button) return;
  button.addEventListener("click", () => {
    const dark = root.dataset.theme
      ? root.dataset.theme === "dark"
      : matchMedia("(prefers-color-scheme: dark)").matches;
    root.dataset.theme = dark ? "light" : "dark";
    localStorage.setItem("irq-ai-theme", root.dataset.theme);
  });
})();
