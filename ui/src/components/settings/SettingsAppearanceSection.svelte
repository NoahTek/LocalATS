<script lang="ts">
  import { Palette } from "@lucide/svelte";
  import { ats } from "../../lib/state.svelte";
  import { FONT_SIZE_OPTIONS, themeStore } from "../../lib/theme.svelte";
  import ThemePicker from "../ThemePicker.svelte";
</script>

<section class="rounded-lg border border-surface-0 bg-mantle p-4">
  <div class="flex items-start gap-2.5">
    <Palette class="mt-0.5 size-4 shrink-0 text-blue" />
    <div class="flex-1">
      <h2 class="text-sm font-semibold text-text">Appearance</h2>
      <p class="mt-0.5 text-xs text-subtext-0">
        Customize workspace theme and layout preferences.
      </p>

      <div class="mt-3 flex flex-col gap-2">
        <div class="flex items-center justify-between gap-4 rounded-md border border-surface-0 bg-base px-3.5 py-3">
          <div>
            <h3 class="text-xs font-semibold text-text">Theme</h3>
            <p class="mt-0.5 text-xs text-subtext-0">
              Choose your color theme and light/dark mode.
            </p>
          </div>
          <ThemePicker placement="header" />
        </div>

        <div class="flex items-center justify-between gap-4 rounded-md border border-surface-0 bg-base px-3.5 py-3">
          <div>
            <h3 class="text-xs font-semibold text-text">Font Size</h3>
            <p class="mt-0.5 text-xs text-subtext-0">
              Scale interface text and spacing across the workspace.
            </p>
          </div>
          <div class="inline-flex rounded-md border border-surface-1 bg-mantle p-0.5" role="group" aria-label="Font size">
            {#each FONT_SIZE_OPTIONS as option (option.id)}
              {@const active = themeStore.fontSize === option.id}
              <button
                type="button"
                onclick={() => themeStore.setFontSize(option.id)}
                class={`cursor-pointer rounded px-2.5 py-1 text-xs font-medium transition ${
                  active
                    ? "bg-blue font-semibold text-on-accent"
                    : "text-subtext-0 hover:text-text"
                }`}
                title={`${option.label} (${option.px}px base)`}
              >
                {option.label}
              </button>
            {/each}
          </div>
        </div>

        <div class="flex items-center justify-between gap-4 rounded-md border border-surface-0 bg-base px-3.5 py-3">
          <div>
            <h3 class="text-xs font-semibold text-text">Collapsed Inspector Tabs</h3>
            <p class="mt-0.5 text-xs text-subtext-0">
              Show open tab labels in the collapsed inspector rail.
            </p>
          </div>
          <button
            type="button"
            role="switch"
            aria-checked={ats.showCollapsedInspectorTabs}
            aria-label="Toggle collapsed inspector tabs"
            onclick={() => ats.setShowCollapsedInspectorTabs(!ats.showCollapsedInspectorTabs)}
            class={`relative inline-flex h-5 w-9 shrink-0 cursor-pointer items-center rounded-full transition-colors ${
              ats.showCollapsedInspectorTabs ? "bg-blue" : "bg-surface-1"
            }`}
          >
            <span
              class={`inline-block size-3.5 rounded-full bg-base transition-transform ${
                ats.showCollapsedInspectorTabs ? "translate-x-4.5" : "translate-x-1"
              }`}
            ></span>
          </button>
        </div>
      </div>
    </div>
  </div>
</section>
