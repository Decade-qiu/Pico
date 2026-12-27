(function () {
  try {
    var raw = localStorage.getItem("pico.appearance");
    var prefs = raw ? JSON.parse(raw) : {};
    var mode = prefs.mode === "light" || prefs.mode === "dark" ? prefs.mode : "system";
    var dark =
      mode === "dark" ||
      (mode !== "light" && window.matchMedia("(prefers-color-scheme: dark)").matches);
    var appearance = dark ? "dark" : "light";
    var themeId = prefs.themeId || "native";
    if (themeId === "oled" && appearance !== "dark") themeId = "native";
    if (themeId === "paper" && appearance !== "light") themeId = "native";
    var isMac =
      typeof navigator !== "undefined" && /mac/i.test(navigator.platform || navigator.userAgent);
    var vibrancy = prefs.vibrancy || "auto";
    var vibrancyOn = isMac && (vibrancy === "on" || (vibrancy !== "off" && themeId !== "oled"));
    var root = document.documentElement;
    root.dataset.appearance = appearance;
    root.dataset.theme = themeId;
    root.dataset.accent = prefs.accentId || "blue";
    root.dataset.chart = prefs.chartPaletteId || "classic";
    root.dataset.vibrancy = vibrancyOn ? "on" : "off";
    root.style.colorScheme = appearance;
  } catch (e) {}
})();
