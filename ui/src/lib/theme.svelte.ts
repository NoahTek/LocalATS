import {
  DEFAULT_THEME_CONFIG,
  THEME_PRESETS,
  THEME_STORAGE_KEY,
  getPresetMeta,
  getPresetPreview,
  getVariantsForMode,
  isValidHexColor,
  parseThemeConfig,
  pickContrastForeground,
  resolveThemeMode,
  resolveVariantId,
  type ResolvedThemeMode,
  type ThemeConfig,
  type ThemeMode,
  type ThemeModePreview,
  type ThemePresetId,
} from "./theme-utils";

export { THEME_PRESETS, getPresetPreview, getVariantsForMode };
export type { ResolvedThemeMode, ThemeConfig, ThemeMode, ThemeModePreview, ThemePresetId };

export type FontSizePreset = "compact" | "default" | "comfortable" | "large";

export const FONT_SIZE_OPTIONS: { id: FontSizePreset; label: string; px: number }[] = [
  { id: "compact", label: "Compact", px: 14 },
  { id: "default", label: "Default", px: 16 },
  { id: "comfortable", label: "Comfortable", px: 18 },
  { id: "large", label: "Large", px: 20 },
];

const FONT_SIZE_STORAGE_KEY = "localats.fontSize";

function parseFontSizePreset(raw: string | null): FontSizePreset {
  if (raw === "compact" || raw === "default" || raw === "comfortable" || raw === "large") {
    return raw;
  }
  return "default";
}

class ThemeStore {
  preset = $state<ThemePresetId>(DEFAULT_THEME_CONFIG.preset);
  variant = $state<string>(DEFAULT_THEME_CONFIG.variant);
  mode = $state<ThemeMode>(DEFAULT_THEME_CONFIG.mode);
  accentOverride = $state<string | null>(DEFAULT_THEME_CONFIG.accentOverride);
  fontSize = $state<FontSizePreset>("default");
  systemPrefersLight = $state(false);

  private initialized = false;

  resolvedMode = $derived<ResolvedThemeMode>(
    resolveThemeMode(this.mode, this.systemPrefersLight)
  );

  currentPreset = $derived(getPresetMeta(this.preset));

  activePreview = $derived<ThemeModePreview>(
    getPresetPreview(this.currentPreset, this.resolvedMode, this.variant)
  );

  activeAccent = $derived<string>(
    this.accentOverride ?? this.activePreview.accent
  );

  init() {
    if (typeof window === "undefined" || this.initialized) return;
    this.initialized = true;

    let rawTheme: string | null = null;
    let rawFontSize: string | null = null;
    try {
      rawTheme = window.localStorage.getItem(THEME_STORAGE_KEY);
      rawFontSize = window.localStorage.getItem(FONT_SIZE_STORAGE_KEY);
    } catch {
      // Ignore storage access errors (e.g. privacy mode)
    }
    const stored = parseThemeConfig(rawTheme);
    this.preset = stored.preset;
    this.variant = stored.variant;
    this.mode = stored.mode;
    this.accentOverride = stored.accentOverride;
    this.fontSize = parseFontSizePreset(rawFontSize);

    const mq = window.matchMedia("(prefers-color-scheme: light)");
    this.systemPrefersLight = mq.matches;

    const onChange = (event: MediaQueryListEvent) => {
      this.systemPrefersLight = event.matches;
      if (this.mode === "system") {
        this.applyToDom();
      }
    };
    mq.addEventListener("change", onChange);

    this.applyToDom();
  }

  setPreset(preset: ThemePresetId) {
    if (this.preset !== preset) {
      this.accentOverride = null;
      this.variant = getPresetMeta(preset).defaultVariant;
    }
    this.preset = preset;
    this.persist();
    this.applyToDom();
  }

  setVariant(variant: string) {
    const resolved = resolveVariantId(this.preset, variant);
    if (this.variant !== resolved) {
      this.accentOverride = null;
    }
    this.variant = resolved;
    this.persist();
    this.applyToDom();
  }

  setMode(mode: ThemeMode) {
    const prevResolved = this.resolvedMode;
    this.mode = mode;
    if (this.resolvedMode !== prevResolved) {
      this.accentOverride = null;
    }
    this.persist();
    this.applyToDom();
  }

  setAccent(hex: string | null) {
    if (hex === null) {
      this.accentOverride = null;
    } else if (isValidHexColor(hex)) {
      this.accentOverride = hex.toLowerCase();
    } else {
      return;
    }
    this.persist();
    this.applyToDom();
  }

  setFontSize(size: FontSizePreset) {
    this.fontSize = size;
    if (typeof window !== "undefined") {
      try {
        window.localStorage.setItem(FONT_SIZE_STORAGE_KEY, size);
      } catch {
        // Ignore storage quota / privacy mode errors
      }
    }
    this.applyToDom();
  }

  resetAll() {
    this.preset = DEFAULT_THEME_CONFIG.preset;
    this.variant = DEFAULT_THEME_CONFIG.variant;
    this.mode = DEFAULT_THEME_CONFIG.mode;
    this.accentOverride = null;
    this.fontSize = "default";
    if (typeof window !== "undefined") {
      try {
        window.localStorage.setItem(FONT_SIZE_STORAGE_KEY, "default");
      } catch {
        // Ignore storage quota / privacy mode errors
      }
    }
    this.persist();
    this.applyToDom();
  }

  private persist() {
    if (typeof window === "undefined") return;
    const payload: ThemeConfig = {
      preset: this.preset,
      variant: this.variant,
      mode: this.mode,
      accentOverride: this.accentOverride,
    };
    try {
      window.localStorage.setItem(THEME_STORAGE_KEY, JSON.stringify(payload));
    } catch {
      // Ignore storage quota / privacy mode errors
    }
  }

  private applyToDom() {
    if (typeof document === "undefined") return;
    const root = document.documentElement;
    const resolved = this.resolvedMode;

    root.dataset.theme = this.preset;
    root.dataset.variant = this.variant;
    root.dataset.mode = resolved;
    root.classList.toggle("dark", resolved === "dark");

    const fontOption = FONT_SIZE_OPTIONS.find((o) => o.id === this.fontSize);
    root.style.fontSize = `${fontOption?.px ?? 16}px`;

    if (this.accentOverride) {
      root.style.setProperty("--color-blue", this.accentOverride);
      root.style.setProperty(
        "--color-on-accent",
        pickContrastForeground(this.accentOverride)
      );
    } else {
      root.style.removeProperty("--color-blue");
      root.style.removeProperty("--color-on-accent");
    }
  }
}

export const themeStore = new ThemeStore();
