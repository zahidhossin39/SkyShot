// Apply the saved theme before first paint (no flash). Same key as settings.ts / history.ts.
try {
  var t = localStorage.getItem("shutter-theme");
  if (t === "light" || t === "dark") document.documentElement.dataset.theme = t;
} catch (e) {}
