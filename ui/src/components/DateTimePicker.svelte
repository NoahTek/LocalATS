<script lang="ts">
  import { Calendar, ChevronLeft, ChevronRight, Clock, X } from "@lucide/svelte";
  import { dateKey as toDateKey, startOfWeekMonday } from "../lib/calendar-utils";
  import { computeFloatingPosition, type FloatingPosition } from "../lib/utils/floating";

  interface Props {
    id?: string;
    value?: string;
    allDay?: boolean;
    placeholder?: string;
    allowClear?: boolean;
    align?: "left" | "right";
  }

  let {
    id,
    value = $bindable(""),
    allDay = false,
    placeholder = "Select date & time",
    allowClear = false,
    align = "left",
  }: Props = $props();

  let open = $state(false);
  let popoverPos = $state<FloatingPosition | null>(null);
  let containerEl: HTMLDivElement | null = null;
  let triggerEl = $state<HTMLButtonElement | null>(null);
  let dialogEl = $state<HTMLDivElement | null>(null);
  let viewMonth = $state(new Date(new Date().getFullYear(), new Date().getMonth(), 1));

  function updatePopoverPosition() {
    if (!containerEl) {
      popoverPos = null;
      return;
    }
    const rect = containerEl.getBoundingClientRect();
    const estimatedWidth = allDay ? 224 : 384;
    popoverPos = computeFloatingPosition(
      rect,
      { width: window.innerWidth, height: window.innerHeight },
      { align, gap: 6, padding: 8, preferredHeight: 320, minWidth: estimatedWidth }
    );
  }

  const dayLabelFormatter = new Intl.DateTimeFormat(undefined, {
    weekday: "long",
    month: "long",
    day: "numeric",
    year: "numeric",
  });

  function closePicker(restoreFocus = false) {
    open = false;
    if (restoreFocus) {
      triggerEl?.focus();
    }
  }

  function parseParts(val: string): { datePart: string; timePart: string } {
    if (!val) return { datePart: "", timePart: "" };
    const [d, t] = val.split("T");
    return { datePart: d ?? "", timePart: (t ?? "").slice(0, 5) };
  }

  const parsed = $derived(parseParts(value));

  const calendarDays = $derived.by(() => {
    const gridStart = startOfWeekMonday(viewMonth);
    return Array.from({ length: 42 }, (_, i) => {
      const d = new Date(gridStart);
      d.setDate(d.getDate() + i);
      return d;
    });
  });

  const displayLabel = $derived.by(() => {
    if (!parsed.datePart) return "";
    const [y, m, d] = parsed.datePart.split("-").map(Number);
    if (!y || !m || !d) return value;
    const dateObj = new Date(y, m - 1, d);
    const dateText = new Intl.DateTimeFormat(undefined, {
      month: "short",
      day: "numeric",
      year: "numeric",
    }).format(dateObj);
    if (allDay) return dateText;

    const timePart = parsed.timePart || "10:00";
    const [hh, mm] = timePart.split(":").map(Number);
    const period = (hh ?? 0) >= 12 ? "PM" : "AM";
    const h12 = (hh ?? 0) % 12 === 0 ? 12 : (hh ?? 0) % 12;
    const timeText = `${h12}:${String(mm ?? 0).padStart(2, "0")} ${period}`;
    return `${dateText} • ${timeText}`;
  });

  function toggleOpen() {
    open = !open;
    if (open) {
      if (parsed.datePart) {
        const [y, m] = parsed.datePart.split("-").map(Number);
        if (y && m) viewMonth = new Date(y, m - 1, 1);
      } else {
        const now = new Date();
        viewMonth = new Date(now.getFullYear(), now.getMonth(), 1);
      }
      updatePopoverPosition();
    } else {
      popoverPos = null;
    }
  }

  function toTimeParts(timeStr: string): { hour12: number; minute: number; ampm: "AM" | "PM" } {
    const [hhRaw, mmRaw] = (timeStr || "10:00").split(":").map(Number);
    const hh = Number.isFinite(hhRaw) ? Math.max(0, Math.min(23, hhRaw)) : 10;
    const minute = Number.isFinite(mmRaw) ? Math.max(0, Math.min(59, mmRaw)) : 0;
    const ampm: "AM" | "PM" = hh >= 12 ? "PM" : "AM";
    const hour12 = hh % 12 === 0 ? 12 : hh % 12;
    return { hour12, minute, ampm };
  }

  function setTimeParts(hour12: number, minute: number, ampm: "AM" | "PM") {
    const h24 = ampm === "AM" ? (hour12 === 12 ? 0 : hour12) : hour12 === 12 ? 12 : hour12 + 12;
    const nextTime = `${String(h24).padStart(2, "0")}:${String(minute).padStart(2, "0")}`;
    const nextDate = parsed.datePart || toDateKey(new Date());
    value = `${nextDate}T${nextTime}`;
  }

  const timeParts = $derived(toTimeParts(parsed.timePart || "10:00"));

  function stepHour(delta: number) {
    const next = ((timeParts.hour12 - 1 + delta + 12) % 12) + 1;
    setTimeParts(next, timeParts.minute, timeParts.ampm);
  }

  function stepMinute(delta: number) {
    const next = (timeParts.minute + delta + 60) % 60;
    setTimeParts(timeParts.hour12, next, timeParts.ampm);
  }

  function toggleAmPm() {
    setTimeParts(timeParts.hour12, timeParts.minute, timeParts.ampm === "AM" ? "PM" : "AM");
  }

  $effect(() => {
    if (!open || !dialogEl) return;
    const target =
      dialogEl.querySelector<HTMLElement>('button[aria-pressed="true"]') ??
      dialogEl.querySelector<HTMLElement>("button");
    target?.focus();
  });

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
        closePicker(true);
      }
    };
    const onFocusOut = (e: FocusEvent) => {
      const next = e.relatedTarget as Node | null;
      if (containerEl && (!next || !containerEl.contains(next))) {
        open = false;
      }
    };
    const onViewportChange = (e: Event) => {
      if (e.type === "scroll" && dialogEl && e.target instanceof Node && dialogEl.contains(e.target)) {
        return;
      }
      updatePopoverPosition();
    };
    const el = containerEl;
    window.addEventListener("pointerdown", onPointerDown);
    window.addEventListener("keydown", onKeyDown, true);
    window.addEventListener("resize", onViewportChange);
    window.addEventListener("scroll", onViewportChange, true);
    el?.addEventListener("focusout", onFocusOut);
    return () => {
      window.removeEventListener("pointerdown", onPointerDown);
      window.removeEventListener("keydown", onKeyDown, true);
      window.removeEventListener("resize", onViewportChange);
      window.removeEventListener("scroll", onViewportChange, true);
      el?.removeEventListener("focusout", onFocusOut);
    };
  });

  function selectDate(d: Date) {
    const nextDate = toDateKey(d);
    if (allDay) {
      value = nextDate;
      closePicker(true);
      return;
    }
    const nextTime = parsed.timePart || "10:00";
    value = `${nextDate}T${nextTime}`;
  }

  function pickToday() {
    const now = new Date();
    viewMonth = new Date(now.getFullYear(), now.getMonth(), 1);
    selectDate(now);
  }

  const todayKey = $derived.by(() => {
    void open;
    return toDateKey(new Date());
  });
</script>

<div bind:this={containerEl} class="relative">
  <div class="relative flex items-center">
    <button
      bind:this={triggerEl}
      {id}
      type="button"
      onclick={toggleOpen}
      aria-haspopup="dialog"
      aria-expanded={open}
      class={`flex w-full cursor-pointer items-center justify-between gap-2 rounded-md border bg-base px-2.5 py-1.5 text-left text-xs transition outline-none ${
        allowClear && value ? "pr-12" : ""
      } ${
        open ? "border-blue" : "border-surface-1 hover:border-surface-2"
      }`}
    >
      <span class={`truncate ${displayLabel ? "text-text" : "text-overlay-0"}`}>
        {displayLabel || placeholder}
      </span>
      <span class="flex shrink-0 items-center gap-1 text-subtext-0">
        <Calendar class="size-3.5" />
      </span>
    </button>
    {#if allowClear && value}
      <button
        type="button"
        onclick={(e) => {
          e.stopPropagation();
          value = "";
        }}
        class="absolute right-7 cursor-pointer rounded p-0.5 text-subtext-0 hover:bg-surface-0 hover:text-text"
        aria-label="Clear date"
      >
        <X class="size-3" />
      </button>
    {/if}
  </div>

  {#if open}
    <div
      bind:this={dialogEl}
      role="dialog"
      aria-label={allDay ? "Date picker" : "Date and time picker"}
      class="fixed z-[60] overflow-hidden rounded-lg border border-surface-1 bg-mantle shadow-2xl"
      style={popoverPos
        ? `left: ${popoverPos.left}px; top: ${popoverPos.top}px;`
        : undefined}
    >
      <div class="flex">
        <!-- Mini Calendar -->
        <div class="w-56 p-3">
          <div class="mb-2 flex items-center justify-between">
            <button
              type="button"
              onclick={() =>
                (viewMonth = new Date(viewMonth.getFullYear(), viewMonth.getMonth() - 1, 1))
              }
              class="cursor-pointer rounded p-1 text-subtext-0 transition hover:bg-surface-0 hover:text-text"
              aria-label="Previous month"
            >
              <ChevronLeft class="size-3.5" />
            </button>
            <span class="text-xs font-semibold text-text">
              {new Intl.DateTimeFormat(undefined, {
                month: "long",
                year: "numeric",
              }).format(viewMonth)}
            </span>
            <button
              type="button"
              onclick={() =>
                (viewMonth = new Date(viewMonth.getFullYear(), viewMonth.getMonth() + 1, 1))
              }
              class="cursor-pointer rounded p-1 text-subtext-0 transition hover:bg-surface-0 hover:text-text"
              aria-label="Next month"
            >
              <ChevronRight class="size-3.5" />
            </button>
          </div>

          <div class="mb-1 grid grid-cols-7 text-center text-[0.625rem] font-semibold text-overlay-0">
            <span>Mo</span>
            <span>Tu</span>
            <span>We</span>
            <span>Th</span>
            <span>Fr</span>
            <span>Sa</span>
            <span>Su</span>
          </div>

          <div class="grid grid-cols-7 gap-0.5">
            {#each calendarDays as day (day.toISOString())}
              {@const key = toDateKey(day)}
              {@const inMonth = day.getMonth() === viewMonth.getMonth()}
              {@const isSelected = parsed.datePart === key}
              {@const isToday = key === todayKey}
              <button
                type="button"
                aria-label={dayLabelFormatter.format(day)}
                aria-pressed={isSelected}
                onclick={() => selectDate(day)}
                class={`flex h-7 w-7 cursor-pointer items-center justify-center rounded text-[0.6875rem] transition ${
                  isSelected
                    ? "bg-blue font-semibold text-on-accent"
                    : isToday
                      ? "border border-blue/60 font-medium text-blue hover:bg-surface-0"
                      : inMonth
                        ? "text-text hover:bg-surface-0"
                        : "text-overlay-0/60 hover:bg-surface-0/50"
                }`}
              >
                {day.getDate()}
              </button>
            {/each}
          </div>
        </div>

        <!-- 3-Column Wheel + Type Time Picker (HH | MM | AM/PM) -->
        {#if !allDay}
          <div class="flex flex-col border-l border-surface-0 bg-base/40 px-2.5 py-3">
            <div class="mb-2 flex items-center justify-center gap-1 text-[0.625rem] font-semibold tracking-wider text-overlay-0 uppercase">
              <Clock class="size-3" />
              <span>Time</span>
            </div>

            <div class="my-auto flex items-center gap-1.5">
              <!-- Hours -->
              <div
                onwheel={(e) => {
                  e.preventDefault();
                  stepHour(e.deltaY > 0 ? 1 : -1);
                }}
                class="flex flex-col items-center gap-1 select-none"
              >
                <span class="text-[0.625rem] text-overlay-0/70">
                  {String(((timeParts.hour12 - 2 + 12) % 12) + 1).padStart(2, "0")}
                </span>
                <input
                  type="text"
                  inputmode="numeric"
                  maxlength="2"
                  value={String(timeParts.hour12).padStart(2, "0")}
                  onkeydown={(e) => {
                    if (e.key === "ArrowUp") {
                      e.preventDefault();
                      stepHour(-1);
                    } else if (e.key === "ArrowDown") {
                      e.preventDefault();
                      stepHour(1);
                    }
                  }}
                  onchange={(e) => {
                    const n = parseInt((e.currentTarget as HTMLInputElement).value, 10);
                    if (Number.isFinite(n) && n >= 1 && n <= 12) {
                      setTimeParts(n, timeParts.minute, timeParts.ampm);
                    } else {
                      (e.currentTarget as HTMLInputElement).value = String(timeParts.hour12).padStart(2, "0");
                    }
                  }}
                  class="h-8 w-10 rounded-md border border-blue/60 bg-mantle text-center text-xs font-semibold text-text outline-none focus:border-blue"
                  aria-label="Hours"
                />
                <span class="text-[0.625rem] text-overlay-0/70">
                  {String((timeParts.hour12 % 12) + 1).padStart(2, "0")}
                </span>
              </div>

              <span class="text-xs font-bold text-overlay-0">:</span>

              <!-- Minutes -->
              <div
                onwheel={(e) => {
                  e.preventDefault();
                  stepMinute(e.deltaY > 0 ? 1 : -1);
                }}
                class="flex flex-col items-center gap-1 select-none"
              >
                <span class="text-[0.625rem] text-overlay-0/70">
                  {String((timeParts.minute - 1 + 60) % 60).padStart(2, "0")}
                </span>
                <input
                  type="text"
                  inputmode="numeric"
                  maxlength="2"
                  value={String(timeParts.minute).padStart(2, "0")}
                  onkeydown={(e) => {
                    if (e.key === "ArrowUp") {
                      e.preventDefault();
                      stepMinute(-1);
                    } else if (e.key === "ArrowDown") {
                      e.preventDefault();
                      stepMinute(1);
                    }
                  }}
                  onchange={(e) => {
                    const n = parseInt((e.currentTarget as HTMLInputElement).value, 10);
                    if (Number.isFinite(n) && n >= 0 && n <= 59) {
                      setTimeParts(timeParts.hour12, n, timeParts.ampm);
                    } else {
                      (e.currentTarget as HTMLInputElement).value = String(timeParts.minute).padStart(2, "0");
                    }
                  }}
                  class="h-8 w-10 rounded-md border border-blue/60 bg-mantle text-center text-xs font-semibold text-text outline-none focus:border-blue"
                  aria-label="Minutes"
                />
                <span class="text-[0.625rem] text-overlay-0/70">
                  {String((timeParts.minute + 1) % 60).padStart(2, "0")}
                </span>
              </div>

              <!-- AM / PM -->
              <div
                onwheel={(e) => {
                  e.preventDefault();
                  toggleAmPm();
                }}
                class="flex flex-col items-center gap-1 select-none"
              >
                <span class="text-[0.625rem] text-transparent">.</span>
                <button
                  type="button"
                  onclick={toggleAmPm}
                  onkeydown={(e) => {
                    if (e.key === "ArrowUp" || e.key === "ArrowDown") {
                      e.preventDefault();
                      toggleAmPm();
                    }
                  }}
                  class="h-8 w-10 cursor-pointer rounded-md border border-surface-1 bg-mantle text-xs font-semibold text-blue transition hover:border-blue"
                  aria-label="Toggle AM or PM"
                >
                  {timeParts.ampm}
                </button>
                <span class="text-[0.625rem] text-transparent">.</span>
              </div>
            </div>
          </div>
        {/if}
      </div>

      <div class="flex items-center justify-between border-t border-surface-0 bg-crust/40 px-3 py-1.5">
        <button
          type="button"
          onclick={pickToday}
          class="cursor-pointer text-[0.6875rem] font-medium text-blue hover:underline"
        >
          Today
        </button>
        <button
          type="button"
          onclick={() => closePicker(true)}
          class="cursor-pointer rounded bg-surface-0 px-2 py-0.5 text-[0.6875rem] font-medium text-text hover:bg-surface-1"
        >
          Done
        </button>
      </div>
    </div>
  {/if}
</div>
