<script lang="ts">
  import { Check, ChevronDown, Search } from "@lucide/svelte";
  import { computeFloatingPosition, type FloatingPosition } from "../lib/utils/floating";

  export interface SelectOption {
    value: string;
    label: string;
  }

  interface Props {
    id?: string;
    value?: string;
    options: SelectOption[];
    placeholder?: string;
    searchable?: boolean;
    disabled?: boolean;
    ariaLabel?: string;
    class?: string;
    onchange?: (value: string) => void;
    onsearch?: (query: string) => void;
  }

  let {
    id,
    value = $bindable(""),
    options,
    placeholder = "Select...",
    searchable = false,
    disabled = false,
    ariaLabel,
    class: extraClass = "",
    onchange,
    onsearch,
  }: Props = $props();

  let open = $state(false);
  let menuPos = $state<FloatingPosition | null>(null);
  let searchQuery = $state("");
  let activeIndex = $state(0);
  const uid = $props.id();
  const listboxId = `${uid}-listbox`;
  let containerEl: HTMLDivElement | null = null;
  let searchInputEl = $state<HTMLInputElement | null>(null);
  let listboxEl = $state<HTMLDivElement | null>(null);

  function updateMenuPosition() {
    if (!containerEl) {
      menuPos = null;
      return;
    }
    const rect = containerEl.getBoundingClientRect();
    menuPos = computeFloatingPosition(
      rect,
      { width: window.innerWidth, height: window.innerHeight },
      { gap: 4, padding: 8, preferredHeight: searchable ? 256 : 220, minWidth: rect.width }
    );
  }

  const selectedOption = $derived(options.find((o) => o.value === value) ?? null);

  const filteredOptions = $derived.by(() => {
    const q = searchQuery.trim().toLowerCase();
    if (!q) return options;
    return options.filter((o) => o.label.toLowerCase().includes(q));
  });

  const activeOptionId = $derived(
    open && filteredOptions.length > 0
      ? `${uid}-option-${Math.min(activeIndex, filteredOptions.length - 1)}`
      : undefined
  );

  function toggleOpen() {
    if (disabled) return;
    open = !open;
    if (open) {
      searchQuery = "";
      const idx = options.findIndex((o) => o.value === value);
      activeIndex = idx >= 0 ? idx : 0;
      updateMenuPosition();
    } else {
      menuPos = null;
    }
  }

  function pickOption(opt: SelectOption) {
    if (disabled) return;
    value = opt.value;
    open = false;
    searchQuery = "";
    onchange?.(opt.value);
  }

  $effect(() => {
    if (disabled && open) {
      open = false;
    }
  });

  $effect(() => {
    const q = searchQuery;
    activeIndex = 0;
    if (open && searchable && onsearch) {
      onsearch(q);
    }
  });

  $effect(() => {
    const maxIndex = Math.max(0, filteredOptions.length - 1);
    if (activeIndex > maxIndex) {
      activeIndex = maxIndex;
    }
  });

  $effect(() => {
    if (open && searchable && searchInputEl) {
      searchInputEl.focus();
    }
  });

  function scrollActiveIntoView() {
    const optionsEls = listboxEl?.querySelectorAll<HTMLElement>('[role="option"]');
    optionsEls?.[activeIndex]?.scrollIntoView({ block: "nearest" });
  }

  $effect(() => {
    if (!open) return;
    const onPointerDown = (e: PointerEvent) => {
      if (containerEl && !containerEl.contains(e.target as Node)) {
        open = false;
      }
    };
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        open = false;
      } else if (e.key === "Tab") {
        open = false;
      } else if (e.key === "Home") {
        if (!containerEl || !containerEl.contains(document.activeElement)) return;
        e.preventDefault();
        if (filteredOptions.length > 0) {
          activeIndex = 0;
          scrollActiveIntoView();
        }
      } else if (e.key === "End") {
        if (!containerEl || !containerEl.contains(document.activeElement)) return;
        e.preventDefault();
        if (filteredOptions.length > 0) {
          activeIndex = filteredOptions.length - 1;
          scrollActiveIntoView();
        }
      } else if (e.key === "ArrowDown") {
        if (!containerEl || !containerEl.contains(document.activeElement)) return;
        e.preventDefault();
        if (filteredOptions.length > 0) {
          activeIndex = (activeIndex + 1) % filteredOptions.length;
          scrollActiveIntoView();
        }
      } else if (e.key === "ArrowUp") {
        if (!containerEl || !containerEl.contains(document.activeElement)) return;
        e.preventDefault();
        if (filteredOptions.length > 0) {
          activeIndex = (activeIndex - 1 + filteredOptions.length) % filteredOptions.length;
          scrollActiveIntoView();
        }
      } else if (e.key === "Enter" && open) {
        if (!containerEl || !containerEl.contains(document.activeElement)) return;
        e.preventDefault();
        const clamped = Math.min(activeIndex, Math.max(0, filteredOptions.length - 1));
        const opt = filteredOptions[clamped];
        if (opt) pickOption(opt);
      }
    };
    const onViewportChange = (e: Event) => {
      if (e.type === "scroll" && listboxEl && e.target instanceof Node && listboxEl.contains(e.target)) {
        return;
      }
      updateMenuPosition();
    };
    window.addEventListener("pointerdown", onPointerDown);
    window.addEventListener("keydown", onKeyDown, true);
    window.addEventListener("resize", onViewportChange);
    window.addEventListener("scroll", onViewportChange, true);
    return () => {
      window.removeEventListener("pointerdown", onPointerDown);
      window.removeEventListener("keydown", onKeyDown, true);
      window.removeEventListener("resize", onViewportChange);
      window.removeEventListener("scroll", onViewportChange, true);
    };
  });
</script>

<div bind:this={containerEl} class={`relative ${extraClass}`}>
  <button
    {id}
    type="button"
    role="combobox"
    {disabled}
    onclick={toggleOpen}
    aria-label={ariaLabel}
    aria-haspopup="listbox"
    aria-expanded={open}
    aria-controls={open ? listboxId : undefined}
    aria-activedescendant={open && !searchable ? activeOptionId : undefined}
    class={`flex w-full items-center justify-between gap-2 rounded-md border bg-base px-2.5 py-1.5 text-left text-xs transition outline-none disabled:cursor-not-allowed disabled:opacity-60 ${
      disabled
        ? "border-surface-1"
        : open
          ? "cursor-pointer border-blue"
          : "cursor-pointer border-surface-1 hover:border-surface-2"
    }`}
  >
    <span class={`truncate ${selectedOption ? "text-text" : "text-overlay-0"}`}>
      {selectedOption ? selectedOption.label : placeholder}
    </span>
    <ChevronDown class={`size-3.5 shrink-0 text-subtext-0 transition ${open ? "rotate-180" : ""}`} />
  </button>

  {#if open}
    <div
      class="fixed z-[60] overflow-hidden rounded-lg border border-surface-1 bg-mantle shadow-2xl"
      style={menuPos
        ? `left: ${menuPos.left}px; top: ${menuPos.top}px; min-width: ${menuPos.minWidth}px;${menuPos.maxHeight ? ` max-height: ${menuPos.maxHeight}px;` : ""}`
        : undefined}
    >
      {#if searchable}
        <div class="flex items-center gap-1.5 border-b border-surface-0 px-2.5 py-1.5">
          <Search class="size-3 shrink-0 text-overlay-0" />
          <input
            bind:this={searchInputEl}
            type="text"
            bind:value={searchQuery}
            placeholder="Filter..."
            aria-label="Filter options"
            aria-activedescendant={open && searchable ? activeOptionId : undefined}
            class="w-full bg-transparent text-xs text-text outline-none placeholder:text-overlay-0"
          />
        </div>
      {/if}

      <div
        bind:this={listboxEl}
        id={listboxId}
        role="listbox"
        aria-label={ariaLabel}
        class="max-h-52 overflow-y-auto p-1"
      >
        {#if filteredOptions.length === 0}
          <div class="px-2.5 py-2 text-center text-[0.6875rem] text-overlay-0">
            No matches
          </div>
        {:else}
          {#each filteredOptions as opt, idx (opt.value)}
            {@const isSelected = opt.value === value}
            {@const isActive = idx === activeIndex}
            <button
              id={`${uid}-option-${idx}`}
              type="button"
              role="option"
              aria-selected={isSelected}
              onclick={() => pickOption(opt)}
              onmouseenter={() => (activeIndex = idx)}
              class={`flex w-full cursor-pointer items-center justify-between gap-2 rounded px-2.5 py-1.5 text-left text-xs transition ${
                isSelected
                  ? "bg-blue font-semibold text-on-accent"
                  : isActive
                    ? "bg-surface-0 text-text"
                    : "text-subtext-0 hover:bg-surface-0 hover:text-text"
              }`}
            >
              <span class="truncate">{opt.label}</span>
              {#if isSelected}
                <Check class="size-3 shrink-0" />
              {/if}
            </button>
          {/each}
        {/if}
      </div>
    </div>
  {/if}
</div>
