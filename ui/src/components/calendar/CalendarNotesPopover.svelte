<script lang="ts">
  import { Pin, X } from "@lucide/svelte";
  import type { CalendarEventItem } from "../../lib/api";
  import { getEventNoteCount, selectPreviewNotes } from "../../lib/calendar-utils";
  import { ats } from "../../lib/state.svelte";

  interface Props {
    event: CalendarEventItem;
    anchorRect: DOMRect;
    onClose: () => void;
  }

  let { event, anchorRect, onClose }: Props = $props();

  let popoverEl: HTMLDivElement | undefined = $state();
  let pos = $state<{ left: number; top: number } | null>(null);
  let loadFailed = $state(false);
  let retryCount = $state(0);

  const cachedNotes = $derived(ats.eventNotesCache[event.id]);
  const noteCount = $derived(getEventNoteCount(event, ats.eventNotesCache));
  const preview = $derived(cachedNotes ? selectPreviewNotes(cachedNotes) : null);

  $effect(() => {
    const id = event.id;
    void retryCount;
    if (cachedNotes !== undefined) {
      loadFailed = false;
      return;
    }
    let cancelled = false;
    loadFailed = false;
    void (async () => {
      try {
        await ats.loadEventNotes(id);
        if (!cancelled && !(id in ats.eventNotesCache)) {
          loadFailed = true;
        }
      } catch {
        if (!cancelled) loadFailed = true;
      }
    })();
    return () => {
      cancelled = true;
    };
  });

  $effect(() => {
    void anchorRect;
    void cachedNotes;
    if (!popoverEl) return;
    const rect = popoverEl.getBoundingClientRect();
    const pad = 8;
    const gap = 6;
    let left = anchorRect.left;
    let top = anchorRect.bottom + gap;

    if (left + rect.width > window.innerWidth - pad) {
      left = Math.max(pad, window.innerWidth - rect.width - pad);
    }
    if (left < pad) left = pad;

    if (top + rect.height > window.innerHeight - pad) {
      const aboveTop = anchorRect.top - rect.height - gap;
      top = aboveTop >= pad ? aboveTop : Math.max(pad, window.innerHeight - rect.height - pad);
    }

    pos = { left, top };
  });

  $effect(() => {
    const previouslyFocused =
      document.activeElement instanceof HTMLElement ? document.activeElement : null;
    popoverEl?.focus({ preventScroll: true });

    function handlePointerDown(e: PointerEvent) {
      const target = e.target as Node | null;
      if (popoverEl && target && popoverEl.contains(target)) return;
      onClose();
    }
    function handleKeydown(e: KeyboardEvent) {
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        onClose();
      }
    }
    function handleViewportChange() {
      onClose();
    }
    function handleScroll(e: Event) {
      if (e.target instanceof Node && popoverEl?.contains(e.target)) return;
      onClose();
    }

    window.addEventListener("pointerdown", handlePointerDown);
    window.addEventListener("keydown", handleKeydown, true);
    window.addEventListener("resize", handleViewportChange);
    window.addEventListener("scroll", handleScroll, true);
    return () => {
      window.removeEventListener("pointerdown", handlePointerDown);
      window.removeEventListener("keydown", handleKeydown, true);
      window.removeEventListener("resize", handleViewportChange);
      window.removeEventListener("scroll", handleScroll, true);
      if (
        previouslyFocused &&
        previouslyFocused.isConnected &&
        (!document.activeElement ||
          document.activeElement === document.body ||
          popoverEl?.contains(document.activeElement))
      ) {
        previouslyFocused.focus({ preventScroll: true });
      }
    };
  });

  function openInInspector(noteId: string | null) {
    ats.pendingScrollToNoteId = noteId;
    ats.openEventTab(event, { focus: true });
    onClose();
  }
</script>

<div
  bind:this={popoverEl}
  role="dialog"
  aria-label={`Notes for ${event.title}`}
  tabindex="-1"
  style="left: {pos?.left ?? anchorRect.left}px; top: {pos?.top ?? anchorRect.bottom + 6}px;"
  onclick={(e) => e.stopPropagation()}
  ondblclick={(e) => e.stopPropagation()}
  onkeydown={(e) => {
    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      onClose();
    }
  }}
  class="fixed z-50 w-[296px] rounded-lg border border-surface-1 bg-mantle p-3 shadow-2xl focus:outline-none"
>
  <div class="mb-2 flex items-center justify-between gap-2 border-b border-surface-0 pb-2">
    <div class="min-w-0">
      <div class="truncate text-xs font-semibold text-text" title={event.title}>
        {event.title}
      </div>
      <div class="text-[0.625rem] text-overlay-0">
        {noteCount} note{noteCount === 1 ? "" : "s"}
      </div>
    </div>
    <button
      type="button"
      onclick={onClose}
      class="shrink-0 cursor-pointer rounded p-1 text-overlay-0 transition hover:bg-surface-0 hover:text-text"
      aria-label="Close notes preview"
    >
      <X class="size-3.5" />
    </button>
  </div>

  {#if loadFailed}
    <div class="py-3 text-center text-xs text-red">
      <div>Failed to load notes.</div>
      <button
        type="button"
        onclick={() => {
          loadFailed = false;
          retryCount += 1;
        }}
        class="mt-1 cursor-pointer font-semibold text-blue hover:underline"
      >
        Retry
      </button>
    </div>
  {:else if cachedNotes === undefined}
    <div class="py-3 text-center text-xs text-subtext-0">Loading notes...</div>
  {:else if preview && (preview.pinned.length > 0 || preview.latest)}
    <div class="max-h-64 space-y-1.5 overflow-y-auto pr-0.5">
      {#each preview.pinned as note (note.id)}
        <button
          type="button"
          onclick={() => openInInspector(note.id)}
          class="block w-full cursor-pointer rounded-md border border-amber/40 bg-amber/5 px-2.5 py-1.5 text-left text-[0.6875rem] transition hover:border-amber"
        >
          <div class="mb-0.5 inline-flex items-center gap-1 text-[0.625rem] font-semibold tracking-wider text-amber uppercase">
            <Pin class="size-2.5" />
            <span>Pinned</span>
          </div>
          <p class="line-clamp-4 whitespace-pre-wrap [overflow-wrap:anywhere] text-subtext-1">
            {note.content}
          </p>
        </button>
      {/each}

      {#if preview.latest}
        <button
          type="button"
          onclick={() => openInInspector(preview.latest!.id)}
          class="block w-full cursor-pointer rounded-md border border-surface-0 bg-base px-2.5 py-1.5 text-left text-[0.6875rem] transition hover:border-blue/60"
        >
          <div class="mb-0.5 text-[0.625rem] font-semibold tracking-wider text-overlay-0 uppercase">
            Most recent
          </div>
          <p class="line-clamp-4 whitespace-pre-wrap [overflow-wrap:anywhere] text-subtext-1">
            {preview.latest.content}
          </p>
        </button>
      {/if}
    </div>

    <div class="mt-2.5 flex items-center justify-between gap-2 border-t border-surface-0 pt-2 text-[0.6875rem]">
      {#if preview.hiddenCount > 0}
        <span class="text-overlay-0">+{preview.hiddenCount} older</span>
      {:else}
        <span></span>
      {/if}
      <button
        type="button"
        onclick={() => openInInspector(null)}
        class="cursor-pointer font-semibold text-blue hover:underline"
      >
        View all in Inspector →
      </button>
    </div>
  {:else}
    <div class="py-2 text-center text-xs text-subtext-0">No notes yet.</div>
  {/if}
</div>
