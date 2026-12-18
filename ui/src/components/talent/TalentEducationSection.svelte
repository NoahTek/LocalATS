<script lang="ts">
  import type { EducationEntry } from "../../lib/api";

  interface Props {
    educations: EducationEntry[];
    highestEducation?: string | null;
  }

  let { educations, highestEducation }: Props = $props();
</script>

{#if educations.length > 0 || highestEducation}
  <div class="rounded-lg border border-surface-0 bg-base p-3 text-xs">
    <div class="mb-2 text-[0.6875rem] font-semibold tracking-wider text-overlay-0 uppercase">
      Education
    </div>
    {#if educations.length > 0}
      <ul class="space-y-1.5">
        {#each educations as edu}
          <li class="flex items-start justify-between gap-2">
            <div class="min-w-0">
              <div class="font-medium text-text">{edu.canonical}</div>
              {#if edu.institution}
                <div class="truncate text-[0.6875rem] text-subtext-0">{edu.institution}</div>
              {/if}
            </div>
            {#if edu.graduation_year}
              <span class="shrink-0 text-[0.6875rem] text-overlay-0">{edu.graduation_year}</span>
            {/if}
          </li>
        {/each}
      </ul>
    {:else}
      <div class="text-text">{highestEducation}</div>
    {/if}
  </div>
{/if}
