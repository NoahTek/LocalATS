<script lang="ts">
  import {
    BriefcaseBusiness,
    Database,
    FileText,
    Paperclip,
    User,
  } from "@lucide/svelte";
  import DataTable from "../DataTable.svelte";
  import DataTableCheckbox from "../DataTableCheckbox.svelte";
  import { dataTableRowClass } from "../dataTable";
  import type { StorageItem } from "../../lib/api";
  import { formatBytes } from "../../lib/format";
  import { formatUploadedDate, itemKey, LOCATION_BADGES } from "./utils";

  let {
    items,
    totalCount,
    loadingStorage,
    selectedKeys,
    allFilteredSelected,
    someFilteredSelected,
    onToggleSelectAll,
    onToggleRow,
    onOpenParent,
  }: {
    items: StorageItem[];
    totalCount: number;
    loadingStorage: boolean;
    selectedKeys: Set<string>;
    allFilteredSelected: boolean;
    someFilteredSelected: boolean;
    onToggleSelectAll: () => void;
    onToggleRow: (item: StorageItem) => void;
    onOpenParent: (item: StorageItem) => void;
  } = $props();

  const selectionActive = $derived(selectedKeys.size > 0);
</script>

<DataTable
  layout="table"
  ariaLabel="Storage files"
  loading={loadingStorage && totalCount === 0}
  loadingText="Loading storage inventory..."
  empty={items.length === 0}
>
  {#snippet emptyContent()}
    <div class="flex flex-col items-center justify-center gap-2 px-6 py-12 text-center">
      <Database class="size-6 text-overlay-0" />
      <div class="text-xs font-medium text-text">No files match these filters</div>
      <div class="text-[0.6875rem] text-overlay-0">
        {#if totalCount === 0}
          Resumes and job attachments will appear here once added.
        {:else}
          Try clearing the search, location, or file type filter.
        {/if}
      </div>
    </div>
  {/snippet}

  {#snippet header()}
    <th class="w-9 px-3 py-2.5">
      <DataTableCheckbox
        ariaLabel="Select all filtered files"
        checked={allFilteredSelected}
        indeterminate={someFilteredSelected}
        {selectionActive}
        header
        onchange={onToggleSelectAll}
      />
    </th>
    <th class="px-3 py-2.5">File</th>
    <th class="px-3 py-2.5">Parent</th>
    <th class="px-3 py-2.5">Storage</th>
    <th class="px-3 py-2.5 text-right">Size</th>
    <th class="px-3 py-2.5 text-right">Uploaded</th>
  {/snippet}

  {#each items as item (itemKey(item))}
    {@const key = itemKey(item)}
    {@const isSelected = selectedKeys.has(key)}
    {@const badges = LOCATION_BADGES[item.location]}
    <tr class={dataTableRowClass({ checked: isSelected })}>
      <td class="px-3 py-2.5">
        <DataTableCheckbox
          ariaLabel={`Select ${item.file_name}`}
          checked={isSelected}
          {selectionActive}
          onchange={() => onToggleRow(item)}
        />
      </td>

              <td class="max-w-[280px] px-3 py-2.5">
                <div class="flex min-w-0 items-center gap-2">
                  {#if item.kind === "resume"}
                    <FileText class="size-3.5 shrink-0 text-blue" />
                  {:else}
                    <Paperclip class="size-3.5 shrink-0 text-green" />
                  {/if}
                  <div class="min-w-0">
                    <div class="truncate font-medium text-text" title={item.file_name}>
                      {item.file_name}
                    </div>
                    <div class="text-[0.6875rem] text-overlay-0">
                      {item.kind === "resume" ? "Resume" : "Job attachment"}
                    </div>
                  </div>
                </div>
              </td>

              <td class="max-w-[220px] px-3 py-2.5">
                <button
                  type="button"
                  onclick={() => onOpenParent(item)}
                  class="inline-flex max-w-full cursor-pointer items-center gap-1 truncate text-blue hover:underline"
                  title={item.kind === "resume"
                    ? `Open candidate ${item.parent_label}`
                    : `Open job ${item.parent_label}`}
                >
                  {#if item.kind === "resume"}
                    <User class="size-3 shrink-0" />
                  {:else}
                    <BriefcaseBusiness class="size-3 shrink-0" />
                  {/if}
                  <span class="truncate">{item.parent_label}</span>
                </button>
              </td>

              <td class="px-3 py-2.5">
                <div class="flex flex-wrap items-center gap-1">
                  {#each badges as badge (badge.label)}
                    <span
                      class={`inline-flex items-center rounded px-1.5 py-0.5 text-[0.625rem] font-semibold tracking-wide uppercase ${badge.badgeClass}`}
                    >
                      {badge.label}
                    </span>
                  {/each}
                </div>
              </td>

              <td class="whitespace-nowrap px-3 py-2.5 text-right font-mono text-[0.6875rem] text-subtext-1">
                {formatBytes(item.file_size)}
              </td>

      <td class="whitespace-nowrap px-3 py-2.5 text-right text-[0.6875rem] text-overlay-0">
        {formatUploadedDate(item.uploaded_at)}
      </td>
    </tr>
  {/each}
</DataTable>
