<script lang="ts">
  import { Pencil, Trash2 } from "@lucide/svelte";
  import { formatDate } from "../lib/format";
  import { ats } from "../lib/state.svelte";

  export interface NoteItem {
    id: number;
    content: string;
    created_at: string;
  }

  interface Props {
    title?: string;
    placeholder?: string;
    entityKey: string | number | null;
    notes: NoteItem[];
    onAdd: (content: string) => Promise<void>;
    onUpdate: (noteId: number, content: string) => Promise<void>;
    onDelete: (noteId: number) => Promise<void>;
  }

  let {
    title = "Notes",
    placeholder = "Add a timestamped note...",
    entityKey,
    notes,
    onAdd,
    onUpdate,
    onDelete,
  }: Props = $props();

  let noteDraft = $state("");
  let savingNote = $state(false);
  let editingNoteId = $state<number | null>(null);
  let editingNoteContent = $state("");
  let noteTextareaEl: HTMLTextAreaElement | undefined = $state();

  $effect(() => {
    if (ats.pendingFocusNote && noteTextareaEl) {
      ats.pendingFocusNote = false;
      requestAnimationFrame(() => {
        noteTextareaEl?.focus();
        noteTextareaEl?.scrollIntoView({ block: "nearest" });
      });
    }
  });

  $effect(() => {
    void entityKey;
    noteDraft = "";
    editingNoteId = null;
    editingNoteContent = "";
  });

  function formatTimestamp(iso: string): string {
    try {
      return new Date(iso).toLocaleString(undefined, {
        month: "short",
        day: "numeric",
        year: "numeric",
        hour: "2-digit",
        minute: "2-digit",
      });
    } catch {
      return formatDate(iso);
    }
  }

  async function submitNote(e: SubmitEvent) {
    e.preventDefault();
    if (!noteDraft.trim()) return;
    savingNote = true;
    try {
      await onAdd(noteDraft);
      noteDraft = "";
    } finally {
      savingNote = false;
    }
  }

  async function saveNoteEdit(noteId: number) {
    if (!editingNoteContent.trim()) return;
    await onUpdate(noteId, editingNoteContent);
    editingNoteId = null;
    editingNoteContent = "";
  }
</script>

<div>
  <div class="mb-1.5 text-[0.6875rem] font-semibold tracking-wider text-overlay-0 uppercase">
    {title} ({notes.length})
  </div>

  <form onsubmit={submitNote} class="mb-3 flex flex-col gap-2">
    <textarea
      bind:this={noteTextareaEl}
      rows="2"
      bind:value={noteDraft}
      {placeholder}
      class="w-full rounded-md border border-surface-1 bg-base p-2 text-xs text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
    ></textarea>
    <button
      type="submit"
      disabled={savingNote || !noteDraft.trim()}
      class="self-end cursor-pointer rounded-md bg-blue px-3 py-1 text-xs font-semibold text-on-accent transition hover:brightness-110 disabled:opacity-40"
    >
      {savingNote ? "Saving..." : "Add Note"}
    </button>
  </form>

  <div class="space-y-2">
    {#each notes as note (note.id)}
      <div class="rounded-md border border-surface-0 bg-base p-2.5 text-xs">
        {#if editingNoteId === note.id}
          <textarea
            rows="2"
            bind:value={editingNoteContent}
            class="w-full rounded border border-surface-1 bg-mantle p-1.5 text-xs text-text focus:border-blue focus:outline-none"
          ></textarea>
          <div class="mt-1.5 flex justify-end gap-1.5">
            <button
              type="button"
              onclick={() => {
                editingNoteId = null;
                editingNoteContent = "";
              }}
              class="cursor-pointer rounded bg-surface-0 px-2 py-0.5 text-[0.6875rem] text-subtext-1 hover:bg-surface-1"
            >
              Cancel
            </button>
            <button
              type="button"
              disabled={!editingNoteContent.trim()}
              onclick={() => void saveNoteEdit(note.id)}
              class="cursor-pointer rounded bg-green px-2.5 py-0.5 text-[0.6875rem] font-bold text-on-accent hover:brightness-110 disabled:opacity-40"
            >
              Save
            </button>
          </div>
        {:else}
          <p class="whitespace-pre-wrap text-subtext-1">{note.content}</p>
          <div class="mt-1.5 flex items-center justify-between text-[0.625rem] text-overlay-0">
            <span>{formatTimestamp(note.created_at)}</span>
            <div class="flex items-center gap-2">
              <button
                type="button"
                onclick={() => {
                  editingNoteId = note.id;
                  editingNoteContent = note.content;
                }}
                class="inline-flex cursor-pointer items-center gap-1 font-medium text-blue hover:underline"
              >
                <Pencil class="size-2.5" />
                <span>Edit</span>
              </button>
              <button
                type="button"
                onclick={() => void onDelete(note.id)}
                class="inline-flex cursor-pointer items-center gap-1 font-medium text-red hover:underline"
              >
                <Trash2 class="size-2.5" />
                <span>Delete</span>
              </button>
            </div>
          </div>
        {/if}
      </div>
    {/each}
  </div>
</div>
