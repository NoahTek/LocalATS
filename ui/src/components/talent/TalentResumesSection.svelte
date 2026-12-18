<script lang="ts">
  import { ExternalLink, FileText } from "@lucide/svelte";
  import type { CandidateResume } from "../../lib/api";
  import { formatDate, formatSize } from "../../lib/format";
  import { ats } from "../../lib/state.svelte";

  interface Props {
    resumes: CandidateResume[];
  }

  let { resumes }: Props = $props();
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
        <div class="flex items-center justify-between gap-2 rounded-md border border-surface-0 bg-base px-3 py-2 text-xs">
          <div class="flex min-w-0 items-center gap-2">
            <FileText class="size-4 shrink-0 text-blue" />
            <div class="min-w-0">
              <div class="truncate font-medium text-text">{resume.file_name}</div>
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
