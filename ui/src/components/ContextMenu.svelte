<script lang="ts">
  import { Pencil } from "@lucide/svelte";

  let {
    x,
    y,
    label = "Edit",
    onEdit,
    onClose,
  }: {
    x: number;
    y: number;
    label?: string;
    onEdit: () => void;
    onClose: () => void;
  } = $props();

  $effect(() => {
    function handleWindowClick() {
      onClose();
    }
    function handleKeydown(e: KeyboardEvent) {
      if (e.key === "Escape") onClose();
    }
    window.addEventListener("click", handleWindowClick);
    window.addEventListener("keydown", handleKeydown);
    return () => {
      window.removeEventListener("click", handleWindowClick);
      window.removeEventListener("keydown", handleKeydown);
    };
  });
</script>

<div
  class="fixed z-50 min-w-[130px] rounded-md border border-surface-1 bg-base p-1 shadow-xl"
  style="left: {x}px; top: {y}px;"
  onclick={(e) => e.stopPropagation()}
  oncontextmenu={(e) => e.preventDefault()}
  role="menu"
>
  <button
    type="button"
    onclick={() => {
      onEdit();
      onClose();
    }}
    class="flex w-full cursor-pointer items-center gap-2 rounded px-2.5 py-1.5 text-left text-xs font-medium text-text hover:bg-surface-0"
    role="menuitem"
  >
    <Pencil class="size-3.5 text-blue" />
    <span>{label}</span>
  </button>
</div>
