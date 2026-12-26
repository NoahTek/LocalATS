import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { resolve, dirname } from "node:path";
import { fileURLToPath } from "node:url";
import {
  DEFAULT_THEME_CONFIG,
  THEME_PRESETS,
  getPresetMeta,
  getPresetPreview,
  getVariantsForMode,
  isValidHexColor,
  parseThemeConfig,
  pickContrastForeground,
  resolveThemeMode,
  resolveVariantId,
} from "../src/lib/theme-utils.ts";

const __dirname = dirname(fileURLToPath(import.meta.url));

test("defaults to Catppuccin Dark with no accent override", () => {
  assert.deepEqual(DEFAULT_THEME_CONFIG, {
    preset: "catppuccin",
    variant: "mocha",
    mode: "dark",
    accentOverride: null,
  });
  assert.equal(getPresetMeta("catppuccin").isDefault, true);
});

test("exposes all 8 presets with valid dark and light preview palettes", () => {
  const ids = THEME_PRESETS.map((p) => p.id);
  assert.deepEqual(ids, [
    "everforest",
    "gruvbox",
    "catppuccin",
    "rose-pine",
    "tokyo-night",
    "nord",
    "dracula",
    "zenwritten",
  ]);

  for (const preset of THEME_PRESETS) {
    assert.ok(preset.variants.length >= 2, `${preset.id} should define variants`);
    assert.equal(resolveVariantId(preset.id, "invalid-variant"), preset.defaultVariant);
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
      for (const variant of preset.variants) {
        const vPreview = getPresetPreview(preset, mode, variant.id);
        assert.ok(isValidHexColor(vPreview.crust), `${preset.id}.${variant.id}.${mode}.crust`);
      }
    }
  }
});

test("themes.css defines all preset and mode CSS blocks", () => {
  const css = readFileSync(resolve(__dirname, "../src/themes.css"), "utf8");
  for (const preset of THEME_PRESETS) {
    for (const mode of ["dark", "light"] as const) {
      const selector = `:root[data-theme="${preset.id}"][data-mode="${mode}"]`;
      assert.ok(css.includes(selector), `Missing selector ${selector}`);
      for (const variant of preset.variants) {
        if (variant.id === preset.defaultVariant) continue;
        if (variant[mode]) {
          const vSelector = `:root[data-theme="${preset.id}"][data-variant="${variant.id}"][data-mode="${mode}"]`;
          assert.ok(css.includes(vSelector), `Missing variant selector ${vSelector}`);
        }
      }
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
      variant: "medium",
      mode: "system",
      accentOverride: "#fe8019",
    }
  );
  assert.deepEqual(
    parseThemeConfig(
      JSON.stringify({
        preset: "catppuccin",
        variant: "macchiato",
        mode: "dark",
      })
    ),
    {
      preset: "catppuccin",
      variant: "macchiato",
      mode: "dark",
      accentOverride: null,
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

test("getVariantsForMode only returns variants that differ in the active mode", () => {
  assert.deepEqual(
    getVariantsForMode(getPresetMeta("catppuccin"), "dark").map((v) => v.id),
    ["mocha", "macchiato", "frappe"]
  );
  assert.deepEqual(
    getVariantsForMode(getPresetMeta("catppuccin"), "light").map((v) => v.id),
    ["mocha"]
  );
  assert.deepEqual(
    getVariantsForMode(getPresetMeta("everforest"), "light").map((v) => v.id),
    ["medium", "hard", "soft"]
  );
  assert.deepEqual(
    getVariantsForMode(getPresetMeta("rose-pine"), "light").map((v) => v.id),
    ["main"]
  );
  assert.deepEqual(
    getVariantsForMode(getPresetMeta("zenwritten"), "dark").map((v) => v.id),
    ["zero", "soft"]
  );
  assert.deepEqual(
    getVariantsForMode(getPresetMeta("zenwritten"), "light").map((v) => v.id),
    ["zero", "soft"]
  );
});

test("pickContrastForeground selects readable foreground ink", () => {
  assert.equal(pickContrastForeground("#f9e2af"), "#1a1d1f");
  assert.equal(pickContrastForeground("#ffffff"), "#1a1d1f");
  assert.equal(pickContrastForeground("#1e66f5"), "#faf8f5");
  assert.equal(pickContrastForeground("#076678"), "#faf8f5");
  assert.equal(pickContrastForeground("#000000"), "#faf8f5");
  assert.equal(pickContrastForeground("invalid"), "#1a1d1f");
});
