<script lang="ts">
  import { Check, Monitor, Moon, Palette, RotateCcw, Sun } from "@lucide/svelte";
  import {
    THEME_PRESETS,
    getPresetPreview,
    getVariantsForMode,
    themeStore,
    type ThemeMode,
  } from "../lib/theme.svelte";

  interface Props {
    placement?: "header" | "sidebar" | "sidebar-collapsed";
  }

  let { placement = "header" }: Props = $props();

  let open = $state(false);
  let containerEl = $state<HTMLDivElement | null>(null);
  let triggerEl = $state<HTMLButtonElement | null>(null);
  const uid = $props.id();
  const dialogId = `${uid}-dialog`;

  const popoverPositionClass = $derived(
    placement === "sidebar"
      ? "left-0 bottom-full mb-1.5"
      : placement === "sidebar-collapsed"
        ? "left-full bottom-0 ml-2"
        : "right-0 top-full mt-1.5"
  );

  const activePreview = $derived(themeStore.activePreview);

  const modeOptions: { id: ThemeMode; label: string }[] = [
    { id: "dark", label: "Dark" },
    { id: "light", label: "Light" },
    { id: "system", label: "System" },
  ];

  $effect(() => {
    if (!open) return;

    const onPointerDown = (e: PointerEvent) => {
      if (containerEl && !containerEl.contains(e.target as Node)) {
        open = false;
      }
    };

    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        open = false;
        triggerEl?.focus();
      }
    };

    window.addEventListener("pointerdown", onPointerDown);
    window.addEventListener("keydown", onKeyDown);

    return () => {
      window.removeEventListener("pointerdown", onPointerDown);
      window.removeEventListener("keydown", onKeyDown);
    };
  });
</script>

<div class="relative" bind:this={containerEl}>
  <button
    bind:this={triggerEl}
    type="button"
    onclick={() => (open = !open)}
    class={`inline-flex cursor-pointer items-center gap-2 rounded-md border text-xs font-medium transition ${
      placement === "sidebar"
        ? "w-full justify-between px-2.5 py-1.5"
        : placement === "sidebar-collapsed"
          ? "justify-center p-2"
          : "px-2.5 py-1.5"
    } ${
      open
        ? "border-blue bg-surface-0 text-blue"
        : "border-surface-1 bg-base text-subtext-0 hover:border-blue hover:text-blue"
    }`}
    title={`Theme: ${themeStore.currentPreset.name} (${themeStore.resolvedMode})`}
    aria-haspopup="dialog"
    aria-expanded={open}
    aria-controls={open ? dialogId : undefined}
    aria-label="Customize theme"
  >
    <span class="inline-flex min-w-0 items-center gap-2">
      <Palette class="size-3.5 shrink-0" />
      {#if placement === "sidebar"}
        <span class="truncate">{themeStore.currentPreset.name}</span>
      {:else if placement === "header"}
        <span class="hidden xl:inline">{themeStore.currentPreset.name}</span>
      {/if}
    </span>
    {#if placement === "sidebar"}
      <span class="shrink-0 text-[0.625rem] text-overlay-0 capitalize">
        {themeStore.resolvedMode}
      </span>
    {/if}
  </button>

  {#if open}
    <div
      id={dialogId}
      role="dialog"
      aria-label="Theme settings"
      class={`absolute z-50 w-72 rounded-xl border border-surface-1 bg-mantle p-3 shadow-2xl ${popoverPositionClass}`}
    >
      <!-- Mode Selector -->
      <div class="mb-3">
        <div class="mb-1.5 flex items-center justify-between">
          <span class="text-[0.6875rem] font-semibold tracking-wider text-overlay-0 uppercase">
            Appearance
          </span>
          {#if themeStore.mode === "system"}
            <span class="text-[0.625rem] text-subtext-0 capitalize">
              Using {themeStore.resolvedMode}
            </span>
          {/if}
        </div>
        <div class="grid grid-cols-3 gap-1 rounded-lg border border-surface-0 bg-base p-1">
          {#each modeOptions as opt (opt.id)}
            {@const active = themeStore.mode === opt.id}
            <button
              type="button"
              aria-pressed={active}
              onclick={() => themeStore.setMode(opt.id)}
              class={`inline-flex cursor-pointer items-center justify-center gap-1 rounded-md px-2 py-1 text-[0.6875rem] font-medium transition ${
                active
                  ? "bg-surface-1 font-semibold text-rosewater"
                  : "text-subtext-0 hover:text-text"
              }`}
            >
              {#if opt.id === "dark"}
                <Moon class="size-3" />
              {:else if opt.id === "light"}
                <Sun class="size-3" />
              {:else}
                <Monitor class="size-3" />
              {/if}
              <span>{opt.label}</span>
            </button>
          {/each}
        </div>
      </div>

      <!-- Preset Themes -->
      <div class="mb-3">
        <div class="mb-1.5 text-[0.6875rem] font-semibold tracking-wider text-overlay-0 uppercase">
          Theme
        </div>
        <div class="space-y-1">
          {#each THEME_PRESETS as preset (preset.id)}
            {@const active = themeStore.preset === preset.id}
            {@const modeVariants = getVariantsForMode(preset, themeStore.resolvedMode)}
            {@const preview = getPresetPreview(
              preset,
              themeStore.resolvedMode,
              active ? themeStore.variant : preset.defaultVariant
            )}
            <div>
              <button
                type="button"
                onclick={() => themeStore.setPreset(preset.id)}
                class={`flex w-full cursor-pointer items-center justify-between rounded-lg border px-2.5 py-2 text-left transition ${
                  active
                    ? "border-blue bg-blue/10"
                    : "border-surface-0 bg-base hover:border-surface-1"
                }`}
              >
                <div class="flex min-w-0 items-center gap-2.5">
                  <div
                    class="flex shrink-0 items-center gap-0.5 rounded-md border p-1"
                    style={`background-color: ${preview.crust}; border-color: ${preview.base};`}
                  >
                    <span
                      class="size-2.5 rounded-full"
                      style={`background-color: ${preview.accent};`}
                    ></span>
                    <span
                      class="size-2.5 rounded-full"
                      style={`background-color: ${preview.swatches[1]};`}
                    ></span>
                    <span
                      class="size-2.5 rounded-full"
                      style={`background-color: ${preview.text};`}
                    ></span>
                  </div>
                  <div class="min-w-0">
                    <div class="flex items-center gap-1.5">
                      <span class="truncate text-xs font-semibold text-text">
                        {preset.name}
                      </span>
                      {#if preset.isDefault}
                        <span class="rounded bg-surface-1 px-1 py-0.25 text-[0.5625rem] font-medium text-subtext-0">
                          Default
                        </span>
                      {/if}
                    </div>
                    <div class="truncate text-[0.625rem] text-overlay-0">{preset.tagline}</div>
                  </div>
                </div>
                {#if active}
                  <Check class="size-3.5 shrink-0 text-blue" />
                {/if}
              </button>
              {#if active && modeVariants.length > 1}
                <div class="mt-1 flex flex-wrap gap-1 pl-2">
                  {#each modeVariants as variant (variant.id)}
                    {@const vActive = themeStore.variant === variant.id}
                    <button
                      type="button"
                      aria-pressed={vActive}
                      onclick={() => themeStore.setVariant(variant.id)}
                      class={`cursor-pointer rounded-md border px-2 py-0.5 text-[0.625rem] font-medium transition ${
                        vActive
                          ? "border-blue bg-blue/15 text-blue"
                          : "border-surface-0 bg-base text-subtext-0 hover:border-surface-1 hover:text-text"
                      }`}
                    >
                      {variant.name}
                    </button>
                  {/each}
                </div>
              {/if}
            </div>
          {/each}
        </div>
      </div>

      <!-- Accent Override -->
      <div class="border-t border-surface-0 pt-2.5">
        <div class="mb-2 flex items-center justify-between">
          <span class="text-[0.6875rem] font-semibold tracking-wider text-overlay-0 uppercase">
            Accent Color
          </span>
          {#if themeStore.accentOverride !== null}
            <button
              type="button"
              onclick={() => themeStore.setAccent(null)}
              class="inline-flex cursor-pointer items-center gap-1 text-[0.625rem] font-medium text-blue hover:underline"
            >
              <RotateCcw class="size-2.5" />
              <span>Reset</span>
            </button>
          {/if}
        </div>

        <div class="flex items-center justify-between gap-1.5">
          <button
            type="button"
            aria-pressed={themeStore.accentOverride === null}
            onclick={() => themeStore.setAccent(null)}
            class={`relative flex size-6 cursor-pointer items-center justify-center rounded-full border transition ${
              themeStore.accentOverride === null
                ? "border-text ring-2 ring-blue/40"
                : "border-surface-1 hover:scale-105"
            }`}
            style={`background-color: ${activePreview.accent};`}
            title="Preset default accent"
            aria-label="Use preset default accent"
          >
            {#if themeStore.accentOverride === null}
              <span class="size-1.5 rounded-full bg-on-accent"></span>
            {/if}
          </button>

          {#each activePreview.swatches.slice(1) as swatch}
            {@const selected = themeStore.accentOverride?.toLowerCase() === swatch.toLowerCase()}
            <button
              type="button"
              aria-pressed={selected}
              onclick={() => themeStore.setAccent(swatch)}
              class={`relative flex size-6 cursor-pointer items-center justify-center rounded-full border transition ${
                selected
                  ? "border-text ring-2 ring-blue/40"
                  : "border-surface-1 hover:scale-105"
              }`}
              style={`background-color: ${swatch};`}
              title={`Use accent ${swatch}`}
              aria-label={`Use accent ${swatch}`}
            >
              {#if selected}
                <span class="size-1.5 rounded-full bg-on-accent"></span>
              {/if}
            </button>
          {/each}

          <label
            class="relative flex size-6 cursor-pointer items-center justify-center overflow-hidden rounded-full border border-surface-1 bg-base text-[0.625rem] font-bold text-subtext-0 transition hover:border-blue hover:text-text has-[:focus-visible]:ring-2 has-[:focus-visible]:ring-blue"
            title="Pick custom accent color"
          >
            <input
              type="color"
              value={themeStore.activeAccent}
              oninput={(e) => themeStore.setAccent((e.currentTarget as HTMLInputElement).value)}
              class="absolute inset-0 cursor-pointer opacity-0"
              aria-label="Custom accent color"
            />
            <span>+</span>
          </label>
        </div>
      </div>
    </div>
  {/if}
</div>
