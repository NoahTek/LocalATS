<script lang="ts">
  import { Pencil, Plus, Search, Tag, Trash2, X } from "@lucide/svelte";

  export interface ManageListItem {
    id: number;
    label: string;
    badge?: string;
    monoBadge?: boolean;
    locked?: boolean;
    searchText?: string;
  }

  interface Props {
    title: string;
    description: string;
    countLabel?: string;
    searchPlaceholder: string;
    addPlaceholder: string;
    addButtonLabel: string;
    renameTitle: string;
    deleteTitle: string;
    items: ManageListItem[];
    onAdd: (label: string) => Promise<boolean>;
    onRename: (id: number, label: string) => Promise<boolean>;
    onDelete: (id: number) => Promise<void>;
  }

  let {
    title,
    description,
    countLabel,
    searchPlaceholder,
    addPlaceholder,
    addButtonLabel,
    renameTitle,
    deleteTitle,
    items,
    onAdd,
    onRename,
    onDelete,
  }: Props = $props();

  let search = $state("");
  let newLabel = $state("");
  let editingId = $state<number | null>(null);
  let editingLabel = $state("");
  let confirmDeleteId = $state<number | null>(null);

  const filteredItems = $derived(
    search.trim()
      ? items.filter((item) => {
          const q = search.trim().toLowerCase();
          return (
            item.label.toLowerCase().includes(q) ||
            (item.searchText?.toLowerCase().includes(q) ?? false)
          );
        })
      : items
  );

  async function handleAdd(e: SubmitEvent) {
    e.preventDefault();
    if (!newLabel.trim()) return;
    if (await onAdd(newLabel)) {
      newLabel = "";
    }
  }

  async function handleSave(id: number) {
    if (!editingLabel.trim()) return;
    if (await onRename(id, editingLabel)) {
      editingId = null;
      editingLabel = "";
    }
  }
</script>

<section class="rounded-lg border border-surface-0 bg-mantle p-4">
  <div class="flex items-start gap-2.5">
    <Tag class="mt-0.5 size-4 shrink-0 text-blue" />
    <div class="flex-1">
      <div class="flex items-center justify-between gap-2">
        <h2 class="text-sm font-semibold text-text">{title}</h2>
        {#if countLabel}
          <span class="text-[0.6875rem] text-overlay-0">{countLabel}</span>
        {/if}
      </div>
      <p class="mt-0.5 text-xs text-subtext-0">{description}</p>

      <div class="mt-3 flex flex-wrap items-center gap-2">
        <div class="relative min-w-[140px] flex-1">
          <Search class="pointer-events-none absolute left-2.5 top-1/2 size-3.5 -translate-y-1/2 text-overlay-0" />
          <input
            type="text"
            bind:value={search}
            placeholder={searchPlaceholder}
            class="w-full rounded-md border border-surface-1 bg-base py-1.5 pl-8 pr-3 text-xs text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
          />
        </div>
        <form onsubmit={handleAdd} class="flex flex-1 items-center gap-2">
          <input
            type="text"
            bind:value={newLabel}
            placeholder={addPlaceholder}
            class="min-w-[140px] flex-1 rounded-md border border-surface-1 bg-base px-3 py-1.5 text-xs text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
          />
          <button
            type="submit"
            disabled={!newLabel.trim()}
            class="inline-flex shrink-0 cursor-pointer items-center gap-1 rounded-md bg-blue px-3 py-1.5 text-xs font-semibold text-on-accent transition hover:brightness-110 disabled:opacity-40"
          >
            <Plus class="size-3.5" />
            <span>{addButtonLabel}</span>
          </button>
        </form>
      </div>

      <div class="mt-2.5 max-h-60 divide-y divide-surface-0 overflow-y-auto rounded-md border border-surface-0 bg-base">
        {#each filteredItems as item (item.id)}
          <div class="flex items-center justify-between gap-2 px-3 py-2 text-xs">
            {#if editingId === item.id}
              <div class="flex flex-1 items-center gap-2">
                <input
                  type="text"
                  bind:value={editingLabel}
                  class="flex-1 rounded border border-surface-1 bg-mantle px-2 py-1 text-xs text-text focus:border-blue focus:outline-none"
                />
                <button
                  type="button"
                  onclick={() => void handleSave(item.id)}
                  class="cursor-pointer rounded bg-green px-2 py-1 text-[0.6875rem] font-semibold text-on-accent"
                >
                  Save
                </button>
                <button
                  type="button"
                  onclick={() => (editingId = null)}
                  class="cursor-pointer p-1 text-subtext-0 hover:text-text"
                >
                  <X class="size-3.5" />
                </button>
              </div>
            {:else}
              <div class="flex items-center gap-2">
                <span class="font-medium text-text">{item.label}</span>
                {#if item.badge !== undefined}
                  <span
                    class={`rounded bg-surface-0 px-1.5 py-0.5 text-[0.625rem] ${
                      item.monoBadge ? "font-mono text-overlay-0" : "text-subtext-0"
                    }`}
                  >
                    {item.badge}
                  </span>
                {/if}
              </div>
              <div class="flex items-center gap-1.5">
                <button
                  type="button"
                  onclick={() => {
                    editingId = item.id;
                    editingLabel = item.label;
                  }}
                  class="cursor-pointer rounded p-1 text-subtext-0 hover:bg-surface-0 hover:text-text"
                  title={renameTitle}
                >
                  <Pencil class="size-3.5" />
                </button>
                {#if !item.locked}
                  {#if confirmDeleteId === item.id}
                    <button
                      type="button"
                      onclick={() => {
                        confirmDeleteId = null;
                        void onDelete(item.id);
                      }}
                      class="cursor-pointer rounded bg-red px-2 py-0.5 text-[0.6875rem] font-semibold text-on-accent"
                    >
                      Confirm
                    </button>
                    <button
                      type="button"
                      onclick={() => (confirmDeleteId = null)}
                      class="cursor-pointer text-[0.6875rem] text-subtext-0 hover:text-text"
                    >
                      Cancel
                    </button>
                  {:else}
                    <button
                      type="button"
                      onclick={() => (confirmDeleteId = item.id)}
                      class="cursor-pointer rounded p-1 text-subtext-0 hover:bg-surface-0 hover:text-red"
                      title={deleteTitle}
                    >
                      <Trash2 class="size-3.5" />
                    </button>
                  {/if}
                {/if}
              </div>
            {/if}
          </div>
        {/each}
      </div>
    </div>
  </div>
</section>
