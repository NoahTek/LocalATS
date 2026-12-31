<script lang="ts">
  import { Trash2 } from "@lucide/svelte";
  import type { CalendarEventStatus } from "../../lib/api";

  interface Props {
    isEditing: boolean;
    status: CalendarEventStatus;
    saving: boolean;
    deleting: boolean;
    confirmDelete: boolean;
    onDelete: () => void;
    onCancel: () => void;
  }

  let {
    isEditing,
    status,
    saving,
    deleting,
    confirmDelete = $bindable(),
    onDelete,
    onCancel,
  }: Props = $props();
</script>

<div class="flex items-center justify-between border-t border-surface-0 pt-3">
  {#if isEditing}
    {#if confirmDelete}
      <div class="inline-flex items-center gap-1.5">
        <span class="sr-only" role="status" aria-live="polite">
          Confirm deletion of this event
        </span>
        <button
          type="button"
          disabled={deleting || saving}
          onclick={onDelete}
          class="inline-flex cursor-pointer items-center gap-1.5 rounded-md bg-red px-3 py-1.5 text-xs font-bold text-on-accent transition hover:brightness-110 disabled:opacity-50"
        >
          <Trash2 class="size-3.5" />
          <span>{deleting ? "Deleting..." : "Confirm?"}</span>
        </button>
        <button
          type="button"
          disabled={deleting}
          onclick={() => (confirmDelete = false)}
          class="cursor-pointer rounded-md border border-surface-1 bg-surface-0 px-2.5 py-1.5 text-xs font-medium text-subtext-0 transition hover:text-text disabled:opacity-50"
        >
          Cancel
        </button>
      </div>
    {:else}
      <button
        type="button"
        disabled={deleting || saving}
        onclick={() => (confirmDelete = true)}
        class="inline-flex cursor-pointer items-center gap-1.5 rounded-md border border-red/40 bg-red/10 px-3 py-1.5 text-xs font-medium text-red transition hover:bg-red/20 disabled:opacity-50"
        title="Delete event"
        aria-label="Delete event"
      >
        <Trash2 class="size-3.5" />
        <span>Delete</span>
      </button>
    {/if}
  {:else}
    <span></span>
  {/if}

  <div class="flex items-center gap-2">
    <button
      type="button"
      onclick={onCancel}
      class="cursor-pointer rounded-md border border-surface-1 bg-surface-0 px-3 py-1.5 text-xs font-medium text-subtext-0 transition hover:text-text"
    >
      Cancel
    </button>
    <button
      type="submit"
      disabled={saving || deleting}
      class="cursor-pointer rounded-md bg-blue px-4 py-1.5 text-xs font-semibold text-on-accent transition hover:brightness-110 disabled:opacity-50"
    >
      {saving ? "Saving..." : isEditing ? "Save Changes" : status === "unscheduled" ? "Add to Queue" : "Schedule"}
    </button>
  </div>
</div>
