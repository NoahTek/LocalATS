<script lang="ts">
  import type { ExperienceEntry } from "../../lib/api";

  interface Props {
    experiences: ExperienceEntry[];
  }

  let { experiences }: Props = $props();
</script>

{#if experiences.length > 0}
  <div class="rounded-lg border border-surface-0 bg-base p-3 text-xs">
    <div class="mb-2 text-[0.6875rem] font-semibold tracking-wider text-overlay-0 uppercase">
      Work History
    </div>
    <ul class="space-y-1.5">
      {#each experiences as exp}
        <li class="flex items-start justify-between gap-2">
          <div class="min-w-0">
            <div class="font-medium text-text">
              {exp.title ?? exp.company ?? "Role"}
            </div>
            {#if exp.title && exp.company}
              <div class="truncate text-[0.6875rem] text-subtext-0">{exp.company}</div>
            {/if}
          </div>
          {#if exp.start_date || exp.end_date}
            <span class="shrink-0 text-[0.6875rem] text-overlay-0">
              {exp.start_date ?? "?"} – {exp.end_date ?? (exp.is_current ? "Present" : "?")}
            </span>
          {/if}
        </li>
      {/each}
    </ul>
  </div>
{/if}
