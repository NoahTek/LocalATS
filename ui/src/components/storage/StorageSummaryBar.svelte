<script lang="ts">
  import { HardDrive, Server } from "@lucide/svelte";
  import { isTauri, type StorageSummary } from "../../lib/api";
  import { formatBytes } from "../../lib/format";
  import type { LocationFilter } from "./utils";

  let {
    summary,
    locationFilter,
    onToggleLocation,
  }: {
    summary: StorageSummary;
    locationFilter: LocationFilter;
    onToggleLocation: (loc: LocationFilter) => void;
  } = $props();
</script>

<div class="grid grid-cols-2 gap-3 lg:grid-cols-6">
  {#if isTauri}
    <div class="flex items-center gap-3 rounded-lg border border-surface-0 bg-mantle px-3.5 py-3">
      <div class="flex h-8 w-8 shrink-0 items-center justify-center rounded-md bg-blue/15 text-blue">
        <HardDrive class="size-4" />
      </div>
      <div class="min-w-0">
        <div class="truncate text-[0.6875rem] font-medium text-overlay-0">Local disk used</div>
        <div class="text-sm font-bold text-text">{formatBytes(summary.local_bytes)}</div>
      </div>
    </div>

    <div class="flex items-center gap-3 rounded-lg border border-surface-0 bg-mantle px-3.5 py-3">
      <div class="flex h-8 w-8 shrink-0 items-center justify-center rounded-md bg-mauve/15 text-mauve">
        <Server class="size-4" />
      </div>
      <div class="min-w-0">
        <div class="truncate text-[0.6875rem] font-medium text-overlay-0">Server used</div>
        <div class="text-sm font-bold text-text">{formatBytes(summary.server_bytes)}</div>
      </div>
    </div>
  {:else}
    <div class="flex items-center gap-3 rounded-lg border border-surface-0 bg-mantle px-3.5 py-3">
      <div class="flex h-8 w-8 shrink-0 items-center justify-center rounded-md bg-mauve/15 text-mauve">
        <Server class="size-4" />
      </div>
      <div class="min-w-0">
        <div class="truncate text-[0.6875rem] font-medium text-overlay-0">Server used</div>
        <div class="text-sm font-bold text-text">{formatBytes(summary.server_bytes)}</div>
      </div>
    </div>

    <div class="flex items-center gap-3 rounded-lg border border-surface-0 bg-mantle px-3.5 py-3">
      <div class="flex h-8 w-8 shrink-0 items-center justify-center rounded-md bg-blue/15 text-blue">
        <HardDrive class="size-4" />
      </div>
      <div class="min-w-0">
        <div class="truncate text-[0.6875rem] font-medium text-overlay-0">Desktop copies</div>
        <div class="text-sm font-bold text-text">{formatBytes(summary.local_bytes)}</div>
      </div>
    </div>
  {/if}

  <button
    type="button"
    onclick={() => onToggleLocation("local")}
    aria-pressed={locationFilter === "local"}
    class={`flex cursor-pointer flex-col items-start rounded-lg border px-3.5 py-2.5 text-left transition ${
      locationFilter === "local"
        ? "border-blue bg-blue/10 ring-2 ring-blue/40"
        : "border-surface-0 bg-mantle hover:border-surface-1"
    }`}
  >
    <span class="text-[0.6875rem] font-medium text-overlay-0">Local only</span>
    <span class="mt-0.5 text-sm font-bold text-blue">{summary.local_only_count}</span>
  </button>

  <button
    type="button"
    onclick={() => onToggleLocation("both")}
    aria-pressed={locationFilter === "both"}
    class={`flex cursor-pointer flex-col items-start rounded-lg border px-3.5 py-2.5 text-left transition ${
      locationFilter === "both"
        ? "border-green bg-green/10 ring-2 ring-green/40"
        : "border-surface-0 bg-mantle hover:border-surface-1"
    }`}
  >
    <span class="text-[0.6875rem] font-medium text-overlay-0">Both</span>
    <span class="mt-0.5 text-sm font-bold text-green">{summary.both_count}</span>
  </button>

  <button
    type="button"
    onclick={() => onToggleLocation("server")}
    aria-pressed={locationFilter === "server"}
    class={`flex cursor-pointer flex-col items-start rounded-lg border px-3.5 py-2.5 text-left transition ${
      locationFilter === "server"
        ? "border-mauve bg-mauve/10 ring-2 ring-mauve/40"
        : "border-surface-0 bg-mantle hover:border-surface-1"
    }`}
  >
    <span class="text-[0.6875rem] font-medium text-overlay-0">Server only</span>
    <span class="mt-0.5 text-sm font-bold text-mauve">{summary.server_only_count}</span>
  </button>

  <button
    type="button"
    onclick={() => onToggleLocation("pending")}
    aria-pressed={locationFilter === "pending"}
    class={`flex cursor-pointer flex-col items-start rounded-lg border px-3.5 py-2.5 text-left transition ${
      locationFilter === "pending"
        ? "border-yellow bg-yellow/10 ring-2 ring-yellow/40"
        : "border-surface-0 bg-mantle hover:border-surface-1"
    }`}
  >
    <span class="text-[0.6875rem] font-medium text-overlay-0">Pending upload</span>
    <span class="mt-0.5 text-sm font-bold text-yellow">{summary.pending_count}</span>
  </button>
</div>
