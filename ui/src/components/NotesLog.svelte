<script lang="ts">
  import { Pencil, Pin, Trash2 } from "@lucide/svelte";
  import { formatDate } from "../lib/format";
  import Select from "./Select.svelte";
  import { ats } from "../lib/state.svelte";

  export interface NoteItem {
    id: string;
    content: string;
    created_at: string;
    job_application_id?: string | null;
    pinned?: boolean;
  }

  export interface SubmissionOption {
    id: string;
    label: string;
  }

  interface Props {
    title?: string;
    placeholder?: string;
    entityKey: string | number | null;
    notes: NoteItem[];
    submissions?: SubmissionOption[];
    defaultSubmissionId?: string | null;
    enablePinning?: boolean;
    onAdd: (
      content: string,
      jobApplicationId?: string | null,
      pinned?: boolean,
    ) => Promise<void>;
    onUpdate: (
      noteId: string,
      content: string,
      jobApplicationId?: string | null,
      pinned?: boolean,
    ) => Promise<void>;
    onDelete: (noteId: string) => Promise<void>;
  }

  let {
    title = "Notes",
    placeholder = "Add a timestamped note...",
    entityKey,
    notes,
    submissions = [],
    defaultSubmissionId = null,
    enablePinning = false,
    onAdd,
    onUpdate,
    onDelete,
  }: Props = $props();

  let noteDraft = $state("");
  let noteSubmissionId = $state<string | null>(null);
  let notePinned = $state(false);
  let savingNote = $state(false);
  let savingEditNote = $state(false);
  let editingNoteId = $state<string | null>(null);
  let editingNoteContent = $state("");
  let editingNoteSubmissionId = $state<string | null>(null);
  let editingNotePinned = $state(false);
  let confirmDeleteNoteId = $state<string | null>(null);
  let highlightedNoteId = $state<string | null>(null);
  let noteTextareaEl: HTMLTextAreaElement | undefined = $state();

  let highlightTimer: ReturnType<typeof setTimeout> | null = null;

  $effect(() => {
    const targetId = ats.pendingScrollToNoteId;
    if (targetId !== null && notes.some((n) => n.id === targetId)) {
      ats.pendingScrollToNoteId = null;
      highlightedNoteId = targetId;
      requestAnimationFrame(() => {
        document.getElementById(`note-${targetId}`)?.scrollIntoView({
          behavior: "smooth",
          block: "center",
        });
      });
      if (highlightTimer !== null) clearTimeout(highlightTimer);
      highlightTimer = setTimeout(() => {
        highlightTimer = null;
        if (highlightedNoteId === targetId) highlightedNoteId = null;
      }, 1800);
    }
    return () => {
      if (highlightTimer !== null) {
        clearTimeout(highlightTimer);
        highlightTimer = null;
      }
    };
  });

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
    noteSubmissionId = defaultSubmissionId ?? null;
    notePinned = false;
    editingNoteId = null;
    editingNoteContent = "";
    editingNoteSubmissionId = null;
    editingNotePinned = false;
    confirmDeleteNoteId = null;
  });

  function submissionLabel(appId: string | null | undefined): string | null {
    if (appId == null) return null;
    return submissions.find((s) => s.id === appId)?.label ?? null;
  }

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
    if (!noteDraft.trim() || savingNote) return;
    savingNote = true;
    try {
      await onAdd(noteDraft, noteSubmissionId, notePinned);
      noteDraft = "";
      notePinned = false;
    } catch {
      // Keep draft so the user can retry after a failure
    } finally {
      savingNote = false;
    }
  }

  async function saveNoteEdit(noteId: string) {
    if (!editingNoteContent.trim() || savingEditNote) return;
    savingEditNote = true;
    try {
      await onUpdate(noteId, editingNoteContent, editingNoteSubmissionId, editingNotePinned);
      editingNoteId = null;
      editingNoteContent = "";
      editingNoteSubmissionId = null;
      editingNotePinned = false;
    } catch {
      // Stay in edit mode so the user can retry after a failure
    } finally {
      savingEditNote = false;
    }
  }

  async function togglePin(note: NoteItem) {
    await onUpdate(
      note.id,
      note.content,
      note.job_application_id ?? null,
      !note.pinned,
    );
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
      aria-label="New note content"
      class="w-full rounded-md border border-surface-1 bg-base p-2 text-xs text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
    ></textarea>
    <div class="flex flex-wrap items-center justify-between gap-2">
      <div class="flex items-center gap-2">
        {#if submissions.length > 0}
          <Select
            value={noteSubmissionId === null ? "" : String(noteSubmissionId)}
            ariaLabel="Tag note with submission"
            class="w-52"
            onchange={(v) => (noteSubmissionId = v || null)}
            options={[
              { value: "", label: "General note" },
              ...submissions.map((sub) => ({ value: String(sub.id), label: sub.label })),
            ]}
          />
        {/if}
        {#if enablePinning}
          <button
            type="button"
            onclick={() => (notePinned = !notePinned)}
            title={notePinned ? "Unpin new note" : "Pin new note"}
            class={`inline-flex cursor-pointer items-center gap-1 rounded border px-2 py-1 text-[0.6875rem] transition ${
              notePinned
                ? "border-amber/50 bg-amber/15 font-semibold text-amber"
                : "border-surface-1 bg-base text-overlay-0 hover:text-subtext-1"
            }`}
          >
            <Pin class="size-3" />
            <span>{notePinned ? "Pinned" : "Pin"}</span>
          </button>
        {/if}
      </div>
      <button
        type="submit"
        disabled={savingNote || !noteDraft.trim()}
        class="ml-auto cursor-pointer rounded-md bg-blue px-3 py-1 text-xs font-semibold text-on-accent transition hover:brightness-110 disabled:cursor-not-allowed disabled:opacity-40"
      >
        {savingNote ? "Saving..." : "Add Note"}
      </button>
    </div>
  </form>

  <div class="space-y-2">
    {#each notes as note (note.id)}
      {@const tagLabel = submissionLabel(note.job_application_id)}
      <div
        id={`note-${note.id}`}
        class={`rounded-md border bg-base p-2.5 text-xs transition-shadow ${
          highlightedNoteId === note.id
            ? "border-blue ring-2 ring-blue/50"
            : note.pinned
              ? "border-amber/40 bg-amber/5"
              : "border-surface-0"
        }`}
      >
        {#if editingNoteId === note.id}
          <textarea
            rows="2"
            bind:value={editingNoteContent}
            aria-label="Edit note content"
            class="w-full rounded border border-surface-1 bg-mantle p-1.5 text-xs text-text focus:border-blue focus:outline-none"
          ></textarea>
          <div class="mt-1.5 flex flex-wrap items-center justify-between gap-1.5">
            {#if submissions.length > 0}
              <Select
                value={editingNoteSubmissionId === null ? "" : String(editingNoteSubmissionId)}
                ariaLabel="Edit note submission tag"
                class="w-52"
                onchange={(v) => (editingNoteSubmissionId = v || null)}
                options={[
                  { value: "", label: "General note" },
                  ...submissions.map((sub) => ({ value: String(sub.id), label: sub.label })),
                ]}
              />
            {/if}
            <div class="ml-auto flex gap-1.5">
              <button
                type="button"
                disabled={savingEditNote}
                onclick={() => {
                  editingNoteId = null;
                  editingNoteContent = "";
                  editingNoteSubmissionId = null;
                  editingNotePinned = false;
                }}
                class="cursor-pointer rounded bg-surface-0 px-2 py-0.5 text-[0.6875rem] text-subtext-1 hover:bg-surface-1 disabled:opacity-40"
              >
                Cancel
              </button>
              <button
                type="button"
                disabled={savingEditNote || !editingNoteContent.trim()}
                onclick={() => void saveNoteEdit(note.id)}
                class="cursor-pointer rounded bg-green px-2.5 py-0.5 text-[0.6875rem] font-bold text-on-accent hover:brightness-110 disabled:opacity-40"
              >
                {savingEditNote ? "Saving..." : "Save"}
              </button>
            </div>
          </div>
        {:else}
          {#if note.pinned || tagLabel}
            <div class="mb-1.5 flex flex-wrap items-center gap-1.5">
              {#if note.pinned}
                <span class="inline-flex items-center gap-1 rounded bg-amber/15 px-1.5 py-0.5 text-[0.625rem] font-semibold text-amber">
                  <Pin class="size-2.5" />
                  <span>Pinned</span>
                </span>
              {/if}
              {#if tagLabel}
                <span class="inline-flex items-center rounded bg-blue/12 px-1.5 py-0.5 text-[0.625rem] font-medium text-blue">
                  {tagLabel}
                </span>
              {/if}
            </div>
          {/if}
          <p class="whitespace-pre-wrap [overflow-wrap:anywhere] text-subtext-1">{note.content}</p>
          <div class="mt-1.5 flex items-center justify-between text-[0.625rem] text-overlay-0">
            <span>{formatTimestamp(note.created_at)}</span>
            <div class="flex items-center gap-2">
              {#if enablePinning}
                <button
                  type="button"
                  onclick={() => void togglePin(note)}
                  class={`inline-flex cursor-pointer items-center gap-1 font-medium hover:underline ${
                    note.pinned ? "text-amber" : "text-overlay-0 hover:text-subtext-1"
                  }`}
                >
                  <Pin class="size-2.5" />
                  <span>{note.pinned ? "Unpin" : "Pin"}</span>
                </button>
              {/if}
              <button
                type="button"
                onclick={() => {
                  editingNoteId = note.id;
                  editingNoteContent = note.content;
                  editingNoteSubmissionId = note.job_application_id ?? null;
                  editingNotePinned = Boolean(note.pinned);
                }}
                class="inline-flex cursor-pointer items-center gap-1 font-medium text-blue hover:underline"
              >
                <Pencil class="size-2.5" />
                <span>Edit</span>
              </button>
              {#if confirmDeleteNoteId === note.id}
                <button
                  type="button"
                  onclick={() => {
                    confirmDeleteNoteId = null;
                    void onDelete(note.id);
                  }}
                  class="cursor-pointer rounded bg-red px-1.5 py-0.5 text-[0.625rem] font-semibold text-on-accent hover:brightness-110"
                >
                  Confirm
                </button>
                <button
                  type="button"
                  onclick={() => (confirmDeleteNoteId = null)}
                  class="cursor-pointer rounded bg-surface-0 px-1.5 py-0.5 text-[0.625rem] text-subtext-1 hover:bg-surface-1"
                >
                  Cancel
                </button>
              {:else}
                <button
                  type="button"
                  onclick={() => (confirmDeleteNoteId = note.id)}
                  class="inline-flex cursor-pointer items-center gap-1 font-medium text-red hover:underline"
                >
                  <Trash2 class="size-2.5" />
                  <span>Delete</span>
                </button>
              {/if}
            </div>
          </div>
        {/if}
      </div>
    {/each}
  </div>
</div>
