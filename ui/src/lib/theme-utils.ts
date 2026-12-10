export type ThemePresetId =
  | "everforest"
  | "gruvbox"
  | "catppuccin"
  | "rose-pine"
  | "tokyo-night"
  | "nord"
  | "dracula";

export type ThemeMode = "dark" | "light" | "system";
export type ResolvedThemeMode = "dark" | "light";

export interface ThemeConfig {
  preset: ThemePresetId;
  mode: ThemeMode;
  accentOverride: string | null;
}

export interface ThemeModePreview {
  crust: string;
  mantle: string;
  base: string;
  text: string;
  accent: string;
  swatches: readonly [string, string, string, string, string, string];
}

export interface ThemePresetMeta {
  id: ThemePresetId;
  name: string;
  tagline: string;
  isDefault?: boolean;
  dark: ThemeModePreview;
  light: ThemeModePreview;
}

export const THEME_STORAGE_KEY = "localats-theme";

export const DEFAULT_THEME_CONFIG: ThemeConfig = {
  preset: "catppuccin",
  mode: "dark",
  accentOverride: null,
};

export const THEME_PRESETS: readonly ThemePresetMeta[] = [
  {
    id: "everforest",
    name: "Everforest",
    tagline: "Warm forest greens",
    dark: {
      crust: "#232a2e",
      mantle: "#2d353b",
      base: "#343f44",
      text: "#d3c6aa",
      accent: "#7fbbb3",
      swatches: ["#7fbbb3", "#a7c080", "#83c092", "#dbbc7f", "#e69875", "#d699b6"],
    },
    light: {
      crust: "#efebd4",
      mantle: "#f4f0d9",
      base: "#fdf6e3",
      text: "#3a464c",
      accent: "#1d6891",
      swatches: ["#1d6891", "#728500", "#35a77c", "#b87f00", "#d45b12", "#b84a94"],
    },
  },
  {
    id: "gruvbox",
    name: "Gruvbox",
    tagline: "Retro warm contrast",
    dark: {
      crust: "#1d2021",
      mantle: "#282828",
      base: "#32302f",
      text: "#ebdbb2",
      accent: "#83a598",
      swatches: ["#83a598", "#b8bb26", "#8ec07c", "#fabd2f", "#fe8019", "#d3869b"],
    },
    light: {
      crust: "#ebdbb2",
      mantle: "#f2e5bc",
      base: "#fbf1c7",
      text: "#3c3836",
      accent: "#065766",
      swatches: ["#065766", "#79740e", "#427b58", "#b57614", "#af3a03", "#8f3f71"],
    },
  },
  {
    id: "catppuccin",
    name: "Catppuccin",
    tagline: "Mocha & Latte pastels",
    isDefault: true,
    dark: {
      crust: "#11111b",
      mantle: "#181825",
      base: "#1e1e2e",
      text: "#cdd6f4",
      accent: "#89b4fa",
      swatches: ["#89b4fa", "#a6e3a1", "#89dceb", "#f9e2af", "#fab387", "#cba6f7"],
    },
    light: {
      crust: "#dce0e8",
      mantle: "#e6e9ef",
      base: "#eff1f5",
      text: "#3b3e54",
      accent: "#1450c9",
      swatches: ["#1450c9", "#388e25", "#0486bd", "#c47a0e", "#dc5205", "#8839ef"],
    },
  },
  {
    id: "rose-pine",
    name: "Rosé Pine",
    tagline: "Muted rose & dawn",
    dark: {
      crust: "#191724",
      mantle: "#1f1d2e",
      base: "#26233a",
      text: "#e0def4",
      accent: "#9ccfd8",
      swatches: ["#9ccfd8", "#6db5a0", "#c4a7e7", "#f6c177", "#ea9a97", "#eb6f92"],
    },
    light: {
      crust: "#ede4dc",
      mantle: "#f4ece4",
      base: "#faf4ed",
      text: "#393552",
      accent: "#1f5970",
      swatches: ["#1f5970", "#387a68", "#836ba0", "#c87f19", "#c25c57", "#b44b68"],
    },
  },
  {
    id: "tokyo-night",
    name: "Tokyo Night",
    tagline: "Crisp indigo & day",
    dark: {
      crust: "#16161e",
      mantle: "#1a1b26",
      base: "#24283b",
      text: "#c0caf5",
      accent: "#7aa2f7",
      swatches: ["#7aa2f7", "#9ece6a", "#7dcfff", "#e0af68", "#ff9e64", "#bb9af7"],
    },
    light: {
      crust: "#d5d6db",
      mantle: "#e1e2e7",
      base: "#eef0f5",
      text: "#2e334a",
      accent: "#1554bd",
      swatches: ["#1554bd", "#4d702a", "#007197", "#8c6626", "#b15c00", "#7847bd"],
    },
  },
  {
    id: "nord",
    name: "Nord",
    tagline: "Arctic frost & snow",
    dark: {
      crust: "#242933",
      mantle: "#2e3440",
      base: "#3b4252",
      text: "#eceff4",
      accent: "#88c0d0",
      swatches: ["#88c0d0", "#a3be8c", "#8fbcbb", "#ebcb8b", "#d08770", "#b48ead"],
    },
    light: {
      crust: "#d8dee9",
      mantle: "#e5e9f0",
      base: "#eceff4",
      text: "#2e3440",
      accent: "#2e6b9e",
      swatches: ["#2e6b9e", "#4d7c43", "#2b7a78", "#9a6b16", "#b55132", "#7d5478"],
    },
  },
  {
    id: "dracula",
    name: "Dracula",
    tagline: "High-contrast gothic",
    dark: {
      crust: "#191a21",
      mantle: "#21222c",
      base: "#282a36",
      text: "#f8f8f2",
      accent: "#bd93f9",
      swatches: ["#bd93f9", "#50fa7b", "#8be9fd", "#f1fa8c", "#ffb86c", "#ff79c6"],
    },
    light: {
      crust: "#e6e5ee",
      mantle: "#efeff5",
      base: "#f8f8f2",
      text: "#282a36",
      accent: "#6d3fc0",
      swatches: ["#6d3fc0", "#1b8a44", "#0e7490", "#9c6d0a", "#c25115", "#b8297a"],
    },
  },
];

const VALID_PRESET_IDS = new Set<string>(THEME_PRESETS.map((p) => p.id));
const HEX_COLOR_RE = /^#[0-9a-fA-F]{6}$/;

export function isValidHexColor(value: unknown): value is string {
  return typeof value === "string" && HEX_COLOR_RE.test(value);
}

/**
 * Picks a high-contrast dark or light ink foreground for solid accent buttons/badges.
 */
export function pickContrastForeground(hex: string): string {
  if (!isValidHexColor(hex)) return "#1a1d1f";
  const r = parseInt(hex.slice(1, 3), 16) / 255;
  const g = parseInt(hex.slice(3, 5), 16) / 255;
  const b = parseInt(hex.slice(5, 7), 16) / 255;
  const linearize = (c: number) =>
    c <= 0.03928 ? c / 12.92 : Math.pow((c + 0.055) / 1.055, 2.4);
  const lum = 0.2126 * linearize(r) + 0.7152 * linearize(g) + 0.0722 * linearize(b);
  return lum > 0.38 ? "#1a1d1f" : "#faf8f5";
}

export function resolveThemeMode(
  mode: ThemeMode,
  systemPrefersLight: boolean
): ResolvedThemeMode {
  if (mode === "system") {
    return systemPrefersLight ? "light" : "dark";
  }
  return mode;
}

export function parseThemeConfig(raw: string | null): ThemeConfig {
  if (!raw) return { ...DEFAULT_THEME_CONFIG };
  try {
    const parsed = JSON.parse(raw) as Partial<ThemeConfig> | null;
    if (!parsed || typeof parsed !== "object") {
      return { ...DEFAULT_THEME_CONFIG };
    }
    const preset: ThemePresetId =
      typeof parsed.preset === "string" && VALID_PRESET_IDS.has(parsed.preset)
        ? (parsed.preset as ThemePresetId)
        : DEFAULT_THEME_CONFIG.preset;
    const mode: ThemeMode =
      parsed.mode === "dark" || parsed.mode === "light" || parsed.mode === "system"
        ? parsed.mode
        : DEFAULT_THEME_CONFIG.mode;
    const accentOverride = isValidHexColor(parsed.accentOverride)
      ? parsed.accentOverride.toLowerCase()
      : null;
    return { preset, mode, accentOverride };
  } catch {
    return { ...DEFAULT_THEME_CONFIG };
  }
}

export function getPresetMeta(id: ThemePresetId): ThemePresetMeta {
  return THEME_PRESETS.find((p) => p.id === id) ?? THEME_PRESETS[0];
}
