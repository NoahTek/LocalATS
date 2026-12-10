<script lang="ts">
  import { Pin } from "@lucide/svelte";

  export interface CardNoteItem {
    id: number;
    content: string;
    pinned?: boolean;
    job_application_id?: number | null;
  }

  interface Props {
    notes: CardNoteItem[];
    applicationId?: number | null;
    clamp?: boolean;
    onNoteClick?: (noteId: number) => void;
  }

  let { notes, applicationId = null, clamp = false, onNoteClick }: Props = $props();
</script>

{#if notes.length > 0}
  <div class="mt-2 space-y-1.5">
    {#each notes as note (note.id)}
      {@const isThisJob = applicationId !== null && note.job_application_id === applicationId}
      {@const cardClass = `block w-full rounded border px-2 py-1.5 text-left text-[0.6875rem] transition ${
        note.pinned ? "border-amber/40 bg-amber/5" : "border-surface-0 bg-mantle/60"
      } ${onNoteClick ? "cursor-pointer hover:border-blue/50" : ""}`}
      {#if onNoteClick}
        <button
          type="button"
          onclick={() => onNoteClick(note.id)}
          class={cardClass}
        >
          {#if note.pinned || isThisJob}
            <div class="mb-0.5 flex items-center gap-1.5">
              {#if note.pinned}
                <span class="inline-flex items-center gap-0.5 text-[0.625rem] font-semibold text-amber">
                  <Pin class="size-2.5" />
                  <span>Pinned</span>
                </span>
              {/if}
              {#if isThisJob}
                <span class="rounded bg-blue/12 px-1 py-0.2 text-[0.625rem] font-medium text-blue">
                  This job
                </span>
              {/if}
            </div>
          {/if}
          <p class={`${clamp ? "line-clamp-3 " : ""}whitespace-pre-wrap [overflow-wrap:anywhere] text-subtext-1`}>
            {note.content}
          </p>
        </button>
      {:else}
        <div class={cardClass}>
          {#if note.pinned || isThisJob}
            <div class="mb-0.5 flex items-center gap-1.5">
              {#if note.pinned}
                <span class="inline-flex items-center gap-0.5 text-[0.625rem] font-semibold text-amber">
                  <Pin class="size-2.5" />
                  <span>Pinned</span>
                </span>
              {/if}
              {#if isThisJob}
                <span class="rounded bg-blue/12 px-1 py-0.2 text-[0.625rem] font-medium text-blue">
                  This job
                </span>
              {/if}
            </div>
          {/if}
          <p class={`${clamp ? "line-clamp-3 " : ""}whitespace-pre-wrap [overflow-wrap:anywhere] text-subtext-1`}>
            {note.content}
          </p>
        </div>
      {/if}
    {/each}
  </div>
{/if}
