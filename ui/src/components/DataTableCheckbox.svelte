<script lang="ts">
  interface Props {
    checked: boolean;
    indeterminate?: boolean;
    ariaLabel: string;
    selectionActive?: boolean;
    header?: boolean;
    onclick?: (e: MouseEvent) => void;
    onchange: (e: Event) => void;
  }

  let {
    checked,
    indeterminate = false,
    ariaLabel,
    selectionActive = false,
    header = false,
    onclick,
    onchange,
  }: Props = $props();

  const revealClass = $derived(
    selectionActive
      ? "opacity-100"
      : header
        ? "opacity-0 hover:opacity-100 focus:opacity-100 [@media(hover:none)]:opacity-100"
        : "opacity-0 group-hover:opacity-100 focus:opacity-100 [@media(hover:none)]:opacity-100"
  );
</script>

<input
  type="checkbox"
  {checked}
  {indeterminate}
  aria-label={ariaLabel}
  {onclick}
  {onchange}
  class={`size-3.5 cursor-pointer accent-blue transition-opacity ${revealClass}`}
/>
