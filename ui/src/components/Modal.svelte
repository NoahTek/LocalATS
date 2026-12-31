<script module lang="ts">
  const modalStack: symbol[] = [];

  export function pushModal(id: symbol): void {
    modalStack.push(id);
  }

  export function popModal(id: symbol): void {
    const idx = modalStack.lastIndexOf(id);
    if (idx !== -1) modalStack.splice(idx, 1);
  }

  export function isTopModal(id: symbol): boolean {
    return modalStack[modalStack.length - 1] === id;
  }

  export function hasOpenModal(): boolean {
    return modalStack.length > 0;
  }
</script>

<script lang="ts">
  import type { Snippet } from "svelte";

  interface Props {
    onClose: () => void;
    ariaLabel?: string;
    ariaLabelledBy?: string;
    class?: string;
    zClass?: string;
    closeOnBackdrop?: boolean;
    closeOnEscape?: boolean;
    children: Snippet;
  }

  let {
    onClose,
    ariaLabel,
    ariaLabelledBy,
    class: panelClass = "max-w-lg",
    zClass = "z-50",
    closeOnBackdrop = true,
    closeOnEscape = true,
    children,
  }: Props = $props();

  let dialogEl = $state<HTMLDivElement | null>(null);
  let pointerDownOnBackdrop = false;

  const FOCUSABLE_SELECTOR = [
    "a[href]",
    "button:not([disabled])",
    "input:not([disabled]):not([type='hidden'])",
    "select:not([disabled])",
    "textarea:not([disabled])",
    "[tabindex]:not([tabindex='-1'])",
  ].join(", ");

  function getFocusable(): HTMLElement[] {
    if (!dialogEl) return [];
    return Array.from(dialogEl.querySelectorAll<HTMLElement>(FOCUSABLE_SELECTOR)).filter(
      (el) => el.offsetParent !== null || el.getClientRects().length > 0
    );
  }

  $effect(() => {
    const modalId = Symbol("modal");
    pushModal(modalId);
    const previouslyFocused = document.activeElement as HTMLElement | null;

    if (dialogEl && !dialogEl.contains(document.activeElement)) {
      const focusable = getFocusable();
      if (focusable.length > 0) {
        focusable[0].focus();
      } else {
        dialogEl.focus();
      }
    }

    const onKeyDown = (e: KeyboardEvent) => {
      if (!isTopModal(modalId)) return;

      if (e.key === "Escape" && closeOnEscape) {
        e.preventDefault();
        onClose();
        return;
      }

      if (e.key === "Tab" && dialogEl) {
        const focusable = getFocusable();
        if (focusable.length === 0) {
          e.preventDefault();
          dialogEl.focus();
          return;
        }
        const first = focusable[0];
        const last = focusable[focusable.length - 1];
        const active = document.activeElement as HTMLElement | null;

        if (e.shiftKey) {
          if (!active || active === first || !dialogEl.contains(active)) {
            e.preventDefault();
            last.focus();
          }
        } else {
          if (!active || active === last || !dialogEl.contains(active)) {
            e.preventDefault();
            first.focus();
          }
        }
      }
    };

    window.addEventListener("keydown", onKeyDown);
    return () => {
      window.removeEventListener("keydown", onKeyDown);
      popModal(modalId);
      if (
        previouslyFocused &&
        previouslyFocused.isConnected &&
        typeof previouslyFocused.focus === "function"
      ) {
        previouslyFocused.focus();
      }
    };
  });
</script>

<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<div
  class={`fixed inset-0 ${zClass} flex items-center justify-center overflow-hidden overscroll-contain bg-black/60 p-4 backdrop-blur-[1px]`}
  role="presentation"
  onpointerdown={(e) => {
    pointerDownOnBackdrop = e.target === e.currentTarget;
  }}
  onclick={(e) => {
    if (closeOnBackdrop && pointerDownOnBackdrop && e.target === e.currentTarget) {
      onClose();
    }
    pointerDownOnBackdrop = false;
  }}
>
  <div
    bind:this={dialogEl}
    role="dialog"
    aria-modal="true"
    aria-labelledby={ariaLabelledBy}
    aria-label={ariaLabelledBy ? undefined : ariaLabel}
    tabindex="-1"
    class={`w-full overflow-hidden overscroll-contain rounded-xl border border-surface-1 bg-mantle shadow-2xl focus:outline-none ${panelClass}`}
  >
    {@render children()}
  </div>
</div>
