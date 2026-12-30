<script lang="ts">
  import {
    Archive,
    CheckCircle2,
    Download,
    ExternalLink,
    Kanban,
    Pencil,
    RotateCcw,
    Send,
    StickyNote,
    Trash2,
  } from "@lucide/svelte";

  export type ContextMenuIcon =
    | "edit"
    | "submit"
    | "note"
    | "pipeline"
    | "archive"
    | "delete"
    | "done"
    | "reopen"
    | "download"
    | "external";

  export interface ContextMenuItem {
    label: string;
    icon?: ContextMenuIcon;
    danger?: boolean;
    onClick: () => void;
  }

  let {
    x,
    y,
    items,
    label = "Edit",
    onEdit,
    onClose,
  }: {
    x: number;
    y: number;
    items?: ContextMenuItem[];
    label?: string;
    onEdit?: () => void;
    onClose: () => void;
  } = $props();

  const resolvedItems = $derived<ContextMenuItem[]>(
    items && items.length > 0
      ? items
      : onEdit
        ? [{ label, icon: "edit", onClick: onEdit }]
        : []
  );

  let menuEl: HTMLDivElement | undefined = $state();
  let confirmingIndex = $state<number | null>(null);
  let clampedPos = $state<{ x: number; y: number } | null>(null);

  $effect(() => {
    void x;
    void y;
    void resolvedItems.length;
    if (!menuEl) return;
    const rect = menuEl.getBoundingClientRect();
    const pad = 8;
    const maxX = Math.max(pad, window.innerWidth - rect.width - pad);
    const maxY = Math.max(pad, window.innerHeight - rect.height - pad);
    clampedPos = {
      x: Math.min(Math.max(pad, x), maxX),
      y: Math.min(Math.max(pad, y), maxY),
    };
  });

  $effect(() => {
    const previouslyFocused = document.activeElement as HTMLElement | null;
    const firstItem = menuEl?.querySelector<HTMLElement>('[role="menuitem"]');
    firstItem?.focus();

    function handleWindowPointerDown(e: PointerEvent) {
      if (!menuEl?.contains(e.target as Node)) {
        onClose();
      }
    }
    function handleWindowClick() {
      onClose();
    }
    function handleKeydown(e: KeyboardEvent) {
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        onClose();
      }
    }
    window.addEventListener("pointerdown", handleWindowPointerDown, true);
    window.addEventListener("click", handleWindowClick);
    window.addEventListener("keydown", handleKeydown, true);
    return () => {
      window.removeEventListener("pointerdown", handleWindowPointerDown, true);
      window.removeEventListener("click", handleWindowClick);
      window.removeEventListener("keydown", handleKeydown, true);
      if (
        previouslyFocused &&
        document.contains(previouslyFocused) &&
        (!document.activeElement ||
          document.activeElement === document.body ||
          menuEl?.contains(document.activeElement))
      ) {
        previouslyFocused.focus();
      }
    };
  });

  function handleMenuFocusOut(e: FocusEvent) {
    const next = e.relatedTarget as Node | null;
    if (next && !menuEl?.contains(next)) {
      onClose();
    }
  }

  function handleMenuKeydown(e: KeyboardEvent) {
    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      onClose();
      return;
    }
    if (e.key !== "ArrowDown" && e.key !== "ArrowUp" && e.key !== "Home" && e.key !== "End") return;
    const menuItems = Array.from(menuEl?.querySelectorAll<HTMLElement>('[role="menuitem"]') ?? []);
    if (menuItems.length === 0) return;
    e.preventDefault();
    if (e.key === "Home") {
      menuItems[0]?.focus();
      return;
    }
    if (e.key === "End") {
      menuItems[menuItems.length - 1]?.focus();
      return;
    }
    const currentIndex = menuItems.indexOf(document.activeElement as HTMLElement);
    const nextIndex =
      e.key === "ArrowDown"
        ? (currentIndex + 1) % menuItems.length
        : (currentIndex - 1 + menuItems.length) % menuItems.length;
    menuItems[nextIndex]?.focus();
  }
</script>

<div
  bind:this={menuEl}
  class="fixed z-50 min-w-[160px] rounded-md border border-surface-1 bg-base p-1 shadow-xl focus:outline-none"
  style="left: {clampedPos?.x ?? x}px; top: {clampedPos?.y ?? y}px;"
  onclick={(e) => e.stopPropagation()}
  onfocusout={handleMenuFocusOut}
  onkeydown={handleMenuKeydown}
  oncontextmenu={(e) => e.preventDefault()}
  role="menu"
  tabindex="-1"
>
  <div class="sr-only" role="status" aria-live="polite">
    {#if confirmingIndex !== null && resolvedItems[confirmingIndex]}
      Press Enter again to confirm {resolvedItems[confirmingIndex].label}
    {/if}
  </div>
  {#each resolvedItems as item, idx (`${item.label}-${idx}`)}
    {@const isConfirming = item.danger && confirmingIndex === idx}
    <button
      type="button"
      onclick={() => {
        if (item.danger && confirmingIndex !== idx) {
          confirmingIndex = idx;
          return;
        }
        item.onClick();
        onClose();
      }}
      class={`flex w-full cursor-pointer items-center gap-2 rounded px-2.5 py-1.5 text-left text-xs font-medium transition ${
        isConfirming
          ? "bg-red text-on-accent font-semibold"
          : item.danger
            ? "text-red hover:bg-red/10"
            : "text-text hover:bg-surface-0"
      }`}
      role="menuitem"
    >
      {#if item.icon === "submit"}
        <Send class="size-3.5 text-blue" />
      {:else if item.icon === "note"}
        <StickyNote class="size-3.5 text-yellow" />
      {:else if item.icon === "pipeline"}
        <Kanban class="size-3.5 text-mauve" />
      {:else if item.icon === "archive"}
        <Archive class="size-3.5 text-yellow" />
      {:else if item.icon === "done"}
        <CheckCircle2 class="size-3.5 text-green" />
      {:else if item.icon === "reopen"}
        <RotateCcw class="size-3.5 text-blue" />
      {:else if item.icon === "download"}
        <Download class="size-3.5 text-subtext-0" />
      {:else if item.icon === "external"}
        <ExternalLink class="size-3.5" />
      {:else if item.icon === "delete"}
        <Trash2 class={`size-3.5 ${isConfirming ? "text-on-accent" : "text-red"}`} />
      {:else}
        <Pencil class="size-3.5 text-blue" />
      {/if}
      <span>{isConfirming ? `Confirm ${item.label}` : item.label}</span>
    </button>
  {/each}
</div>
