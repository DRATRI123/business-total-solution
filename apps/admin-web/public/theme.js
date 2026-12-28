// Runs before first paint so that dark mode does not flash. A file, not inline, to allow a strict CSP.
(function () {
  var t = null;
  try {
    t = localStorage.getItem("bos-theme");
  } catch {
    // Storage is off: follow the system.
  }
  if (t !== "light" && t !== "dark") t = matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light";
  document.documentElement.dataset.theme = t;
})();
