<script lang="ts">
  import {
    BriefcaseBusiness,
    Building2,
    Calendar,
    PanelRightOpen,
    UserRound,
    X,
  } from "@lucide/svelte";
  import { ats } from "../../lib/state.svelte";
  import type { InspectorCategoryItem, InspectorTabItem } from "./tabs";

  let {
    visibleCategories,
    activeEntityTabs,
  }: {
    visibleCategories: InspectorCategoryItem[];
    activeEntityTabs: InspectorTabItem[];
  } = $props();
</script>

<aside class="hidden h-full w-9 shrink-0 flex-col items-center border-l border-surface-0 bg-mantle py-3 sm:flex">
  {#if visibleCategories.length > 0}
    <div class="flex flex-col items-center gap-1.5">
      {#each visibleCategories as cat (cat.id)}
        {@const active = ats.inspectorEntity === cat.id}
        <div
          class={`group flex flex-col items-center gap-0.5 rounded border px-1 py-1 text-[0.625rem] font-semibold transition ${
            active
              ? "border-blue bg-surface-0 text-blue"
              : "border-transparent text-subtext-0 hover:border-surface-1 hover:bg-base hover:text-text"
          }`}
        >
          <button
            type="button"
            onclick={() => {
              ats.inspectorEntity = cat.id;
            }}
            class="cursor-pointer rounded p-0.5"
            title={`${cat.label} (${cat.count} open)`}
            aria-label={`Open ${cat.label} inspector (${cat.count} open)`}
          >
            {#if cat.id === "talent"}
              <UserRound class="size-3" />
            {:else if cat.id === "job"}
              <BriefcaseBusiness class="size-3" />
            {:else if cat.id === "client"}
              <Building2 class="size-3" />
            {:else}
              <Calendar class="size-3" />
            {/if}
          </button>
          <span class="relative inline-flex h-3.5 min-w-3.5 items-center justify-center">
            <button
              type="button"
              onclick={() => ats.closeAllTabs(cat.id)}
              class="peer pointer-events-none absolute inset-0 inline-flex cursor-pointer items-center justify-center rounded-full text-overlay-0 opacity-0 transition-opacity group-hover:pointer-events-auto group-hover:opacity-100 group-focus-within:pointer-events-auto group-focus-within:opacity-100 hover:bg-mantle hover:text-red focus-visible:pointer-events-auto focus-visible:opacity-100"
              title={`Close all ${cat.label} tabs`}
              aria-label={`Close all ${cat.label} tabs`}
            >
              <X class="size-2.5" />
            </button>
            <span
              class="pointer-events-none leading-none transition-opacity group-hover:opacity-0 group-focus-within:opacity-0 peer-focus-visible:opacity-0"
            >
              {cat.count}
            </span>
          </span>
        </div>
      {/each}
    </div>
  {/if}

  {#if ats.showCollapsedInspectorTabs && activeEntityTabs.length > 0}
    <div class="my-2.5 h-px w-5 shrink-0 bg-surface-0"></div>
    <div class="flex min-h-0 w-full flex-1 flex-col items-center gap-2 overflow-y-auto py-0.5 [scrollbar-width:none] [&::-webkit-scrollbar]:hidden">
      {#each activeEntityTabs as tab (tab.id)}
        <div class="group relative flex w-full shrink-0 items-center justify-center rounded py-1">
          <button
            type="button"
            onclick={() => tab.open()}
            title={tab.label}
            aria-label={tab.label}
            class={`flex w-full cursor-pointer items-center justify-center transition ${
              tab.active
                ? "font-semibold text-blue"
                : "font-medium text-subtext-0 hover:text-text"
            }`}
          >
            <span class="block max-h-28 truncate text-[0.6875rem] tracking-wider [writing-mode:vertical-rl]">
              {tab.label}
            </span>
          </button>
          <span
            class="pointer-events-none absolute inset-x-0 bottom-0 flex justify-center bg-linear-to-t from-mantle via-mantle to-transparent pt-3 pb-0.5 opacity-0 transition-opacity group-hover:pointer-events-auto group-hover:opacity-100 has-[button:focus-visible]:pointer-events-auto has-[button:focus-visible]:opacity-100"
          >
            <button
              type="button"
              onclick={() => tab.close()}
              class="cursor-pointer rounded p-0.5 text-overlay-0 hover:bg-surface-0 hover:text-red"
              title="Close tab"
              aria-label={`Close ${tab.label}`}
            >
              <X class="size-2.5" />
            </button>
          </span>
        </div>
      {/each}
    </div>
  {/if}

  <div class="mt-auto pt-3">
    <button
      type="button"
      onclick={() => ats.toggleInspector()}
      class="cursor-pointer rounded bg-surface-0 p-1.5 text-blue transition hover:bg-surface-1"
      title="Expand inspector"
      aria-label="Expand inspector"
    >
      <PanelRightOpen class="size-3.5" />
    </button>
  </div>
</aside>
