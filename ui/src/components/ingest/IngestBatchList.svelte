<script lang="ts">
  import { FileText, X } from "@lucide/svelte";
  import type { EditablePreviewItem } from "../../lib/state.svelte";

  interface Props {
    items: EditablePreviewItem[];
    parseErrorCount: number;
    reparsingId: string | null;
    onToggleAll: (checked: boolean) => void;
    onViewItem: (id: string) => void;
    onRemoveRow: (id: string) => void;
  }

  let {
    items,
    parseErrorCount,
    reparsingId,
    onToggleAll,
    onViewItem,
    onRemoveRow,
  }: Props = $props();

  const validItems = $derived(items.filter((i) => i.status !== "error"));
  const selectedCount = $derived(validItems.filter((i) => i.selected).length);
  const readyCount = $derived(items.filter((i) => i.status === "ready").length);
  const dupCount = $derived(items.filter((i) => i.status === "duplicate").length);
  const missingEmailCount = $derived(items.filter((i) => i.status === "missing_email").length);
</script>

<!-- Summary Counts -->
<div class="flex flex-wrap items-center justify-between gap-2 border-b border-surface-0 px-5 py-2 text-[0.6875rem]">
  <div class="flex flex-wrap items-center gap-3">
    <span class="font-semibold text-green">{readyCount} Ready</span>
    <span class="font-semibold text-yellow">{dupCount} Duplicate email</span>
    <span class="font-semibold text-peach">{missingEmailCount} Missing email</span>
    {#if parseErrorCount > 0}
      <span class="font-semibold text-red">{parseErrorCount} Parse error(s)</span>
    {/if}
  </div>
  <label class="flex cursor-pointer items-center gap-1.5 text-subtext-1">
    <input
      type="checkbox"
      checked={selectedCount > 0 && selectedCount === validItems.length}
      onchange={(e) => onToggleAll((e.currentTarget as HTMLInputElement).checked)}
    />
    Select all valid
  </label>
</div>

<!-- Review Table -->
<div class="flex-1 overflow-auto p-3">
  <div class="min-w-[900px] space-y-2">
    {#each items as item (item.id)}
      {@const isReparsing = reparsingId === item.id}
      <div
        class={`grid grid-cols-[20px_minmax(135px,1.1fr)_minmax(85px,0.85fr)_minmax(85px,0.85fr)_minmax(135px,1.15fr)_minmax(95px,0.85fr)_minmax(90px,0.85fr)_minmax(85px,0.85fr)_64px_24px] items-center gap-2 rounded-lg border p-2 text-xs ${
          item.status === "error"
            ? "border-red/40 bg-red/10 opacity-75"
            : item.selected
              ? "border-surface-1 bg-base"
              : "border-surface-0 bg-mantle opacity-60"
        }`}
      >
        <input
          type="checkbox"
          disabled={item.status === "error" || isReparsing}
          bind:checked={item.selected}
        />

        <div class="min-w-0">
          <div class="truncate font-medium text-text" title={item.file_name}>
            {item.file_name}
          </div>
          <div class="mt-0.5 flex items-center gap-1.5 text-[0.625rem] text-overlay-0">
            <span>{item.raw_text_len} chars</span>
            {#if item.raw_text_len > 0}
              <span>•</span>
              <button
                type="button"
                onclick={() => onViewItem(item.id)}
                class="inline-flex cursor-pointer items-center gap-0.5 font-medium text-blue hover:underline"
                title="View extracted CV text"
              >
                <FileText class="size-2.5" />
                <span>View CV</span>
              </button>
            {/if}
          </div>
          {#if item.location || item.highest_education || item.total_experience_years != null}
            <div class="mt-1 flex flex-wrap items-center gap-1 text-[0.625rem] text-subtext-0">
              {#if item.location}
                <span class="rounded bg-surface-0 px-1.5 py-0.5">{item.location}</span>
              {/if}
              {#if item.total_experience_years != null}
                <span class="rounded bg-surface-0 px-1.5 py-0.5">{item.total_experience_years}y exp</span>
              {/if}
              {#if item.highest_education}
                <span class="truncate rounded bg-surface-0 px-1.5 py-0.5" title={item.highest_education}>
                  {item.highest_education}
                </span>
              {/if}
            </div>
          {/if}
          {#if item.audit_flags?.some((f) => f.severity === "warning")}
            <div class="mt-1 flex flex-wrap items-center gap-1">
              {#each item.audit_flags.filter((f) => f.severity === "warning") as flag}
                <span
                  class="rounded bg-yellow/15 px-1.5 py-0.5 text-[0.625rem] font-medium text-yellow"
                  title={flag.message}
                >
                  {flag.code.replaceAll("_", " ")}
                </span>
              {/each}
            </div>
          {/if}
        </div>

        {#if item.status === "error"}
          <div class="col-span-6 truncate text-red">
            {item.error_message ?? "Failed to parse resume"}
          </div>
        {:else}
          <input
            bind:value={item.first_name}
            placeholder="First name"
            class="min-w-0 rounded border border-surface-1 bg-mantle px-2 py-1 text-text focus:border-blue focus:outline-none"
          />
          <input
            bind:value={item.last_name}
            placeholder="Last name"
            class="min-w-0 rounded border border-surface-1 bg-mantle px-2 py-1 text-text focus:border-blue focus:outline-none"
          />
          <input
            bind:value={item.email}
            placeholder="Email (optional)"
            class="min-w-0 rounded border border-surface-1 bg-mantle px-2 py-1 text-text focus:border-blue focus:outline-none"
          />
          <input
            bind:value={item.phone}
            placeholder="Phone"
            class="min-w-0 rounded border border-surface-1 bg-mantle px-2 py-1 text-text focus:border-blue focus:outline-none"
          />
          <input
            bind:value={item.current_title}
            placeholder="Title"
            class="min-w-0 rounded border border-surface-1 bg-mantle px-2 py-1 text-text focus:border-blue focus:outline-none"
          />
          <input
            bind:value={item.tags}
            placeholder="Skills / tags"
            class="min-w-0 rounded border border-surface-1 bg-mantle px-2 py-1 text-text focus:border-blue focus:outline-none"
          />
        {/if}

        <div class="flex flex-col items-end gap-1">
          {#if item.status === "ready"}
            <span class="rounded bg-green/15 px-1.5 py-0.5 text-[0.625rem] font-semibold text-green">
              Ready
            </span>
          {:else if item.status === "duplicate"}
            <span class="rounded bg-yellow/15 px-1.5 py-0.5 text-[0.625rem] font-semibold text-yellow">
              Duplicate
            </span>
            <label class="flex cursor-pointer items-center gap-1 text-[0.625rem] text-subtext-0">
              <input type="checkbox" bind:checked={item.update_if_duplicate} />
              Update
            </label>
          {:else if item.status === "missing_email"}
            <span class="rounded bg-peach/15 px-1.5 py-0.5 text-[0.625rem] font-semibold text-peach">
              No email
            </span>
          {:else}
            <span class="rounded bg-red/15 px-1.5 py-0.5 text-[0.625rem] font-semibold text-red">
              Error
            </span>
          {/if}
        </div>

        <button
          type="button"
          onclick={() => onRemoveRow(item.id)}
          class="flex cursor-pointer items-center justify-center text-overlay-0 hover:text-red"
          title="Remove from batch"
          aria-label="Remove from batch"
        >
          <X class="size-3.5" />
        </button>
      </div>
    {/each}
  </div>
</div>
