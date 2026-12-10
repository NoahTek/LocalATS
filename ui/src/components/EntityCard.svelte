<script lang="ts">
  import type { Snippet } from "svelte";

  interface Props {
    id?: string;
    selected?: boolean;
    dragging?: boolean;
    draggable?: boolean;
    class?: string;
    onclick?: (e: MouseEvent) => void;
    ondblclick?: (e: MouseEvent) => void;
    oncontextmenu?: (e: MouseEvent) => void;
    ondragstart?: (e: DragEvent) => void;
    ondragend?: (e: DragEvent) => void;
    ondragover?: (e: DragEvent) => void;
    ondrop?: (e: DragEvent) => void;
    children: Snippet;
  }

  let {
    id,
    selected = false,
    dragging = false,
    draggable = false,
    class: extraClass = "",
    onclick,
    ondblclick,
    oncontextmenu,
    ondragstart,
    ondragend,
    ondragover,
    ondrop,
    children,
  }: Props = $props();
</script>

<!-- svelte-ignore a11y_no_noninteractive_tabindex -->
<div
  {id}
  role="button"
  tabindex="0"
  {draggable}
  {onclick}
  {ondblclick}
  {oncontextmenu}
  {ondragstart}
  {ondragend}
  {ondragover}
  {ondrop}
  onkeydown={(e) => {
    if ((e.key === "Enter" || e.key === " ") && onclick && e.target === e.currentTarget) {
      e.preventDefault();
      onclick(e as unknown as MouseEvent);
    }
  }}
  class={`cursor-pointer rounded-lg border p-3 text-left transition ${
    dragging ? "opacity-45" : ""
  } ${
    selected
      ? "border-blue bg-surface-0/70"
      : "border-surface-0 bg-base hover:border-surface-2"
  } ${extraClass}`}
>
  {@render children()}
</div>
