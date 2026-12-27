(() => {
  try {
    const fontSizeMap = { compact: 14, default: 16, comfortable: 18, large: 20 };
    const savedFontSize = localStorage.getItem("localats.fontSize");
    if (savedFontSize && Object.prototype.hasOwnProperty.call(fontSizeMap, savedFontSize)) {
      document.documentElement.style.fontSize = `${fontSizeMap[savedFontSize]}px`;
    }
  } catch {
    // Ignore malformed fontSize storage
  }
  try {
    const raw = localStorage.getItem("localats-theme");
    if (!raw) return;
    const cfg = JSON.parse(raw);
    const presets = ["everforest", "gruvbox", "catppuccin", "rose-pine", "tokyo-night", "nord", "dracula", "zenwritten"];
    const preset = presets.includes(cfg?.preset) ? cfg.preset : "catppuccin";
    const variants = {
      everforest: ["medium", "hard", "soft"],
      gruvbox: ["medium", "hard", "soft"],
      catppuccin: ["mocha", "macchiato", "frappe"],
      "rose-pine": ["main", "moon"],
      "tokyo-night": ["night", "storm"],
      nord: ["polar", "aurora"],
      dracula: ["classic", "soft"],
      zenwritten: ["zero", "soft"],
    };
    const presetVariants = variants[preset];
    const variant = presetVariants.includes(cfg?.variant) ? cfg.variant : presetVariants[0];
    const mode = cfg?.mode === "light" || cfg?.mode === "dark" || cfg?.mode === "system" ? cfg.mode : "dark";
    const resolved =
      mode === "system"
        ? window.matchMedia && window.matchMedia("(prefers-color-scheme: light)").matches
          ? "light"
          : "dark"
        : mode;
    const root = document.documentElement;
    root.dataset.theme = preset;
    root.dataset.variant = variant;
    root.dataset.mode = resolved;
    root.classList.toggle("dark", resolved === "dark");
    if (typeof cfg?.accentOverride === "string" && /^#[0-9a-fA-F]{6}$/.test(cfg.accentOverride)) {
      const hex = cfg.accentOverride;
      root.style.setProperty("--color-blue", hex);
      const r = parseInt(hex.slice(1, 3), 16) / 255;
      const g = parseInt(hex.slice(3, 5), 16) / 255;
      const b = parseInt(hex.slice(5, 7), 16) / 255;
      const lin = (c) => (c <= 0.03928 ? c / 12.92 : Math.pow((c + 0.055) / 1.055, 2.4));
      const lum = 0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b);
      root.style.setProperty("--color-on-accent", lum > 0.38 ? "#1a1d1f" : "#faf8f5");
    }
  } catch {
    // Ignore malformed theme storage and keep default Catppuccin Dark
  }
})();
