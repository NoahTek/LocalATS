<script lang="ts">
  import type { Snippet } from "svelte";

  interface Props {
    id?: string;
    selected?: boolean;
    dragging?: boolean;
    draggable?: boolean;
    ariaLabel?: string;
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
    ariaLabel = "Select item",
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

<div
  {id}
  role="group"
  {draggable}
  {oncontextmenu}
  {ondragstart}
  {ondragend}
  {ondragover}
  {ondrop}
  class={`relative rounded-lg border p-3 text-left transition [&_a]:relative [&_a]:z-10 [&_button]:relative [&_button]:z-10 ${
    dragging ? "opacity-45" : ""
  } ${
    selected
      ? "border-blue bg-surface-0/70"
      : "border-surface-0 bg-base hover:border-surface-2"
  } ${extraClass}`}
>
  {#if onclick || ondblclick}
    <button
      type="button"
      {onclick}
      {ondblclick}
      aria-label={ariaLabel}
      class="!absolute inset-0 !z-0 cursor-pointer rounded-lg bg-transparent outline-none focus-visible:ring-2 focus-visible:ring-blue"
    ></button>
  {/if}
  {@render children()}
</div>
