<script lang="ts">
  import type { Snippet } from "svelte";
  import {
    Archive,
    Calendar,
    Download,
    ExternalLink,
    MoreHorizontal,
    Pencil,
    Trash2,
  } from "@lucide/svelte";

  export type InspectorMenuIcon =
    | "edit"
    | "schedule"
    | "archive"
    | "download"
    | "external"
    | "delete";

  export interface InspectorOverflowItem {
    id?: string;
    label: string;
    icon?: InspectorMenuIcon;
    danger?: boolean;
    dividerBefore?: boolean;
    onClick: () => void;
  }

  interface Props {
    entityKey: string | number | null;
    overflowItems: InspectorOverflowItem[];
    moreAriaLabel?: string;
    class?: string;
    children: Snippet;
  }

  let {
    entityKey,
    overflowItems,
    moreAriaLabel = "More actions",
    class: extraClass = "border-t border-surface-0 bg-base p-3",
    children,
  }: Props = $props();

  let menuOpen = $state(false);
  let confirmingItem = $state<string | null>(null);
  let menuWrapEl: HTMLDivElement | undefined = $state();

  $effect(() => {
    void entityKey;
    menuOpen = false;
    confirmingItem = null;
  });

  $effect(() => {
    if (!menuOpen) return;
    function handleWindowClick(e: MouseEvent) {
      if (menuWrapEl && e.target instanceof Node && menuWrapEl.contains(e.target)) return;
      menuOpen = false;
      confirmingItem = null;
    }
    function handleKeydown(e: KeyboardEvent) {
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        menuOpen = false;
        confirmingItem = null;
      }
    }
    window.addEventListener("click", handleWindowClick);
    window.addEventListener("keydown", handleKeydown, true);
    return () => {
      window.removeEventListener("click", handleWindowClick);
      window.removeEventListener("keydown", handleKeydown, true);
    };
  });
</script>

<div class={`@container ${extraClass}`}>
  <div class="flex items-center gap-2 @[460px]:justify-end">
    {@render children()}

    {#if overflowItems.length > 0}
    <div class="relative shrink-0" bind:this={menuWrapEl}>
      <button
        type="button"
        onclick={(e) => {
          e.stopPropagation();
          menuOpen = !menuOpen;
          if (!menuOpen) confirmingItem = null;
        }}
        aria-haspopup="menu"
        aria-expanded={menuOpen}
        aria-label={moreAriaLabel}
        title="More actions"
        class="inline-flex size-[30px] cursor-pointer items-center justify-center rounded-md border border-surface-1 bg-mantle text-subtext-0 transition hover:border-surface-2 hover:text-text"
      >
        <MoreHorizontal class="size-4" />
      </button>

      {#if menuOpen}
        <div
          role="menu"
          class="absolute right-0 bottom-full z-40 mb-1.5 w-48 rounded-md border border-surface-1 bg-mantle p-1 shadow-xl"
        >
          {#each overflowItems as item, idx (item.id ?? `${item.label}:${idx}`)}
            {@const itemKey = item.id ?? `${item.label}:${idx}`}
            {@const isConfirming = Boolean(item.danger && confirmingItem === itemKey)}
            {#if item.dividerBefore && idx > 0}
              <div class="my-1 h-px bg-surface-0"></div>
            {/if}
            <button
              type="button"
              role="menuitem"
              onclick={() => {
                if (item.danger && confirmingItem !== itemKey) {
                  confirmingItem = itemKey;
                  return;
                }
                menuOpen = false;
                confirmingItem = null;
                item.onClick();
              }}
              class={`flex w-full cursor-pointer items-center gap-2 rounded px-2.5 py-1.5 text-left text-xs transition ${
                isConfirming
                  ? "bg-red font-semibold text-on-accent hover:brightness-110"
                  : item.danger
                    ? "font-medium text-red hover:bg-red/10"
                    : "font-medium text-text hover:bg-surface-0"
              }`}
            >
              {#if item.icon === "edit"}
                <Pencil class="size-3.5 text-subtext-0" />
              {:else if item.icon === "schedule"}
                <Calendar class="size-3.5 text-subtext-0" />
              {:else if item.icon === "archive"}
                <Archive class="size-3.5 text-yellow" />
              {:else if item.icon === "download"}
                <Download class="size-3.5 text-subtext-0" />
              {:else if item.icon === "external"}
                <ExternalLink class="size-3.5 text-subtext-0" />
              {:else if item.icon === "delete"}
                <Trash2 class="size-3.5" />
              {/if}
              <span>{isConfirming ? `Confirm ${item.label}?` : item.label}</span>
            </button>
          {/each}
        </div>
      {/if}
    </div>
    {/if}
  </div>
</div>
