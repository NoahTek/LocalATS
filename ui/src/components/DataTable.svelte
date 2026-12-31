<script lang="ts">
  import type { Snippet } from "svelte";
  import { Loader2 } from "@lucide/svelte";
  import { DATA_TABLE_HEADER_CLASS, DATA_TABLE_SHELL_CLASS } from "./dataTable";

  interface Props {
    layout?: "table" | "grid";
    fill?: boolean;
    loading?: boolean;
    loadingText?: string;
    empty?: boolean;
    emptyContent?: Snippet;
    minWidthClass?: string;
    gridColsClass?: string;
    ariaLabel?: string;
    header: Snippet;
    children: Snippet;
  }

  let {
    layout = "table",
    fill = false,
    loading = false,
    loadingText = "Loading...",
    empty = false,
    emptyContent,
    minWidthClass = "",
    gridColsClass = "",
    ariaLabel,
    header,
    children,
  }: Props = $props();

  const containerClass = $derived(
    `${fill ? "flex-1 overflow-auto" : "shrink-0 overflow-hidden"} ${DATA_TABLE_SHELL_CLASS}`
  );
</script>

<div class={containerClass}>
  {#if loading}
    <div class="flex items-center justify-center gap-2 px-6 py-12 text-xs text-overlay-0">
      <Loader2 class="size-4 animate-spin" />
      <span>{loadingText}</span>
    </div>
  {:else if empty && emptyContent && layout === "table"}
    {@render emptyContent()}
  {:else if layout === "grid"}
    <div role="table" aria-label={ariaLabel ?? "Data table"} class={minWidthClass}>
      <div role="rowgroup" class={`sticky top-0 z-10 ${DATA_TABLE_HEADER_CLASS}`}>
        <div
          role="row"
          class={`grid items-center px-4 py-2.5 ${gridColsClass}`}
        >
          {@render header()}
        </div>
      </div>
      <div role="rowgroup">
        {#if empty && emptyContent}
          {@render emptyContent()}
        {:else}
          {@render children()}
        {/if}
      </div>
    </div>
  {:else}
    <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
    <div
      tabindex="0"
      role="region"
      aria-label={ariaLabel ?? "Data table"}
      class="overflow-x-auto"
    >
      <table class={`w-full border-collapse text-left text-xs ${minWidthClass}`}>
        <thead>
          <tr class={DATA_TABLE_HEADER_CLASS}>
            {@render header()}
          </tr>
        </thead>
        <tbody class="divide-y divide-surface-0">
          {@render children()}
        </tbody>
      </table>
    </div>
  {/if}
</div>
