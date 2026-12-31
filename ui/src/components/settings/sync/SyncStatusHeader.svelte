<script lang="ts">
  import type { SyncConnectionState } from "../../../lib/api";
  import { stateBadgeClass, stateLabel } from "./syncHelpers";

  let {
    isTauri,
    loading,
    syncState,
  }: {
    isTauri: boolean;
    loading: boolean;
    syncState: SyncConnectionState;
  } = $props();
</script>

<div class="flex items-center justify-between gap-2">
  <h2 class="text-sm font-semibold text-text">Sync &amp; Storage</h2>
  {#if isTauri}
    {#if loading}
      <span class="text-[0.6875rem] text-subtext-0">Loading...</span>
    {:else}
      <span
        class={`rounded px-1.5 py-0.5 text-[0.625rem] font-medium ${stateBadgeClass(syncState)}`}
      >
        {stateLabel(syncState)}
      </span>
    {/if}
  {/if}
</div>
<p class="mt-0.5 text-xs text-subtext-0">
  {#if isTauri}
    Sync your local database and attachments with a self-hosted <code>localats-server</code>.
  {:else}
    Browser mode connects directly to <code>localats-server</code>.
  {/if}
</p>
