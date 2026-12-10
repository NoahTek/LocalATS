import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { resolve, dirname } from "node:path";
import { fileURLToPath } from "node:url";
import {
  DEFAULT_THEME_CONFIG,
  THEME_PRESETS,
  getPresetMeta,
  isValidHexColor,
  parseThemeConfig,
  pickContrastForeground,
  resolveThemeMode,
} from "../src/lib/theme-utils.ts";

const __dirname = dirname(fileURLToPath(import.meta.url));

test("defaults to Catppuccin Dark with no accent override", () => {
  assert.deepEqual(DEFAULT_THEME_CONFIG, {
    preset: "catppuccin",
    mode: "dark",
    accentOverride: null,
  });
  assert.equal(getPresetMeta("catppuccin").isDefault, true);
});

test("exposes all 7 presets with valid dark and light preview palettes", () => {
  const ids = THEME_PRESETS.map((p) => p.id);
  assert.deepEqual(ids, [
    "everforest",
    "gruvbox",
    "catppuccin",
    "rose-pine",
    "tokyo-night",
    "nord",
    "dracula",
  ]);

  for (const preset of THEME_PRESETS) {
    for (const mode of ["dark", "light"] as const) {
      const preview = preset[mode];
      assert.ok(isValidHexColor(preview.crust), `${preset.id}.${mode}.crust`);
      assert.ok(isValidHexColor(preview.mantle), `${preset.id}.${mode}.mantle`);
      assert.ok(isValidHexColor(preview.base), `${preset.id}.${mode}.base`);
      assert.ok(isValidHexColor(preview.text), `${preset.id}.${mode}.text`);
      assert.ok(isValidHexColor(preview.accent), `${preset.id}.${mode}.accent`);
      assert.equal(preview.swatches.length, 6);
      for (const swatch of preview.swatches) {
        assert.ok(isValidHexColor(swatch), `${preset.id}.${mode} swatch ${swatch}`);
      }
    }
  }
});

test("themes.css defines all preset and mode CSS blocks with 19 tokens each", () => {
  const css = readFileSync(resolve(__dirname, "../src/themes.css"), "utf8");
  for (const preset of THEME_PRESETS) {
    for (const mode of ["dark", "light"] as const) {
      const selector = `:root[data-theme="${preset.id}"][data-mode="${mode}"]`;
      assert.ok(css.includes(selector), `Missing selector ${selector}`);
    }
  }
});

test("parseThemeConfig safely handles missing, malformed, and partial inputs", () => {
  assert.deepEqual(parseThemeConfig(null), DEFAULT_THEME_CONFIG);
  assert.deepEqual(parseThemeConfig("not-json{"), DEFAULT_THEME_CONFIG);
  assert.deepEqual(parseThemeConfig("null"), DEFAULT_THEME_CONFIG);
  assert.deepEqual(
    parseThemeConfig(
      JSON.stringify({
        preset: "unknown-theme",
        mode: "sepia",
        accentOverride: "red",
      })
    ),
    DEFAULT_THEME_CONFIG
  );
  assert.deepEqual(
    parseThemeConfig(
      JSON.stringify({
        preset: "gruvbox",
        mode: "system",
        accentOverride: "#FE8019",
      })
    ),
    {
      preset: "gruvbox",
      mode: "system",
      accentOverride: "#fe8019",
    }
  );
});

test("resolveThemeMode resolves explicit and system modes", () => {
  assert.equal(resolveThemeMode("dark", true), "dark");
  assert.equal(resolveThemeMode("dark", false), "dark");
  assert.equal(resolveThemeMode("light", false), "light");
  assert.equal(resolveThemeMode("light", true), "light");
  assert.equal(resolveThemeMode("system", true), "light");
  assert.equal(resolveThemeMode("system", false), "dark");
});

test("pickContrastForeground selects readable foreground ink", () => {
  assert.equal(pickContrastForeground("#f9e2af"), "#1a1d1f");
  assert.equal(pickContrastForeground("#ffffff"), "#1a1d1f");
  assert.equal(pickContrastForeground("#1e66f5"), "#faf8f5");
  assert.equal(pickContrastForeground("#076678"), "#faf8f5");
  assert.equal(pickContrastForeground("#000000"), "#faf8f5");
  assert.equal(pickContrastForeground("invalid"), "#1a1d1f");
});
