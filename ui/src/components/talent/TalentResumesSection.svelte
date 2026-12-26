<script lang="ts">
  import { onMount } from "svelte";
  import { ExternalLink, FileText } from "@lucide/svelte";
  import type { CandidateResume, StorageLocation } from "../../lib/api";
  import { formatDate, formatSize } from "../../lib/format";
  import { ats, syncStore } from "../../lib/state.svelte";

  interface Props {
    resumes: CandidateResume[];
  }

  const LOCATION_BADGES: Record<StorageLocation, { label: string; className: string }[]> = {
    local: [{ label: "Local", className: "border border-blue/30 bg-blue/15 text-blue" }],
    server: [{ label: "Server", className: "border border-mauve/30 bg-mauve/15 text-mauve" }],
    both: [
      { label: "Local", className: "border border-blue/30 bg-blue/15 text-blue" },
      { label: "Server", className: "border border-mauve/30 bg-mauve/15 text-mauve" },
    ],
    pending: [{ label: "Pending", className: "border border-yellow/30 bg-yellow/15 text-yellow" }],
  };

  let { resumes }: Props = $props();

  const resumeLocations = $derived.by(() => {
    const map = new Map<string, StorageLocation>();
    for (const item of syncStore.storageItems) {
      if (item.kind === "resume") map.set(item.id, item.location);
    }
    return map;
  });

  onMount(() => {
    if (syncStore.storageItems.length === 0 && !syncStore.loadingStorage) {
      void syncStore.loadStorage();
    }
  });
</script>

<div>
  <div class="mb-1.5 text-[0.6875rem] font-semibold tracking-wider text-overlay-0 uppercase">
    Resumes ({resumes.length})
  </div>
  {#if resumes.length === 0}
    <p class="text-xs text-overlay-0">No resumes attached yet.</p>
  {:else}
    <div class="space-y-1.5">
      {#each resumes as resume (resume.id)}
        {@const location = resumeLocations.get(resume.id)}
        {@const badges = location ? LOCATION_BADGES[location] : []}
        <div class="flex items-center justify-between gap-2 rounded-md border border-surface-0 bg-base px-3 py-2 text-xs">
          <div class="flex min-w-0 items-center gap-2">
            <FileText class="size-4 shrink-0 text-blue" />
            <div class="min-w-0">
              <div class="flex items-center gap-1.5">
                <span class="truncate font-medium text-text">{resume.file_name}</span>
                {#each badges as badge (badge.label)}
                  <span
                    class={`shrink-0 rounded px-1.5 py-0.5 text-[0.5625rem] font-semibold tracking-wide uppercase ${badge.className}`}
                    title={`Storage: ${badge.label}`}
                  >
                    {badge.label}
                  </span>
                {/each}
              </div>
              <div class="text-[0.6875rem] text-overlay-0">
                {formatSize(resume.file_size)}
                {resume.file_size ? "•" : ""}
                {formatDate(resume.uploaded_at)}
              </div>
            </div>
          </div>
          <button
            type="button"
            onclick={() => void ats.openResumeExternal(resume)}
            class="inline-flex shrink-0 cursor-pointer items-center gap-1 rounded bg-surface-0 px-2 py-1 text-[0.6875rem] font-semibold text-blue hover:bg-surface-1"
          >
            <span>Open</span>
            <ExternalLink class="size-3" />
          </button>
        </div>
      {/each}
    </div>
  {/if}
</div>
