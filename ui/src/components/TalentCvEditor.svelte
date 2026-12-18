<script lang="ts">
  import { Loader2, Save, X } from "@lucide/svelte";
  import type { CandidateResume } from "../lib/api";
  import { ats } from "../lib/state.svelte";

  interface Props {
    candidateId: number;
    resume: CandidateResume;
    onCancel: () => void;
    onSaved: () => void;
  }

  let { candidateId, resume, onCancel, onSaved }: Props = $props();

  let draftText = $state("");
  let savingCv = $state(false);

  $effect(() => {
    void candidateId;
    void resume.id;
    draftText = resume.raw_text ?? "";
    savingCv = false;
  });

  function cancelEdit() {
    draftText = resume.raw_text ?? "";
    onCancel();
  }

  async function saveCvText() {
    if (savingCv) return;
    savingCv = true;
    try {
      await ats.updateCandidateResumeText(candidateId, resume.id, draftText);
      onSaved();
      ats.showNotice("success", `Updated ${resume.file_name}.`);
    } catch (e) {
      ats.showNotice("error", `Failed to save CV text: ${String(e)}`);
    } finally {
      savingCv = false;
    }
  }
</script>

<div class="flex flex-col gap-2">
  <textarea
    bind:value={draftText}
    rows={18}
    placeholder="Enter resume markdown or plain text..."
    class="max-h-[calc(100vh-360px)] min-h-[260px] w-full resize-y rounded-lg border border-surface-1 bg-base p-3 font-mono text-xs leading-relaxed text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
  ></textarea>
  <div class="flex items-center justify-end gap-2">
    <button
      type="button"
      disabled={savingCv}
      onclick={cancelEdit}
      class="inline-flex cursor-pointer items-center gap-1 rounded border border-surface-1 bg-base px-2.5 py-1 text-xs text-subtext-0 hover:text-text disabled:opacity-50"
    >
      <X class="size-3.5" />
      Cancel
    </button>
    <button
      type="button"
      disabled={savingCv}
      onclick={() => void saveCvText()}
      class="inline-flex cursor-pointer items-center gap-1 rounded bg-blue px-3 py-1 text-xs font-semibold text-on-accent hover:brightness-110 disabled:opacity-50"
    >
      {#if savingCv}
        <Loader2 class="size-3.5 animate-spin" />
      {:else}
        <Save class="size-3.5" />
      {/if}
      Save
    </button>
  </div>
</div>
