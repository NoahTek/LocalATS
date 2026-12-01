<script lang="ts">
  import { ats, type InspectorTab } from "../lib/state.svelte";

  let noteDraft = $state("");
  let savingNote = $state(false);
  let copiedCv = $state(false);
  let selectedResumeIndex = $state(0);

  const details = $derived(ats.selectedDetails);
  const profile = $derived(details?.profile ?? null);
  const resumes = $derived(details?.resumes ?? []);
  const notes = $derived(details?.notes ?? []);
  const submissions = $derived(details?.submissions ?? []);

  const activeResume = $derived(
    resumes[selectedResumeIndex] ?? resumes[0] ?? null
  );

  $effect(() => {
    // Reset resume selection when switching candidates
    void ats.selectedCandidateId;
    selectedResumeIndex = 0;
    copiedCv = false;
  });

  function fullName(): string {
    if (!profile) return "";
    return `${profile.first_name} ${profile.last_name}`.trim();
  }

  function headline(): string {
    if (!profile) return "";
    if (profile.current_title && profile.current_company) {
      return `${profile.current_title} @ ${profile.current_company}`;
    }
    return profile.current_title ?? profile.current_company ?? "Candidate";
  }

  function parseTags(tags: string | null): string[] {
    if (!tags) return [];
    return tags
      .split(",")
      .map((t) => t.trim())
      .filter(Boolean);
  }

  async function submitNote(e: SubmitEvent) {
    e.preventDefault();
    if (!profile || !noteDraft.trim()) return;
    savingNote = true;
    try {
      await ats.addQuickNote(profile.id, noteDraft);
      noteDraft = "";
    } finally {
      savingNote = false;
    }
  }

  async function copyCvText() {
    const text = activeResume?.raw_text;
    if (!text) return;
    try {
      await navigator.clipboard.writeText(text);
      copiedCv = true;
      setTimeout(() => (copiedCv = false), 2000);
    } catch {
      ats.showNotice("error", "Clipboard write failed.");
    }
  }

  function formatSize(bytes: number | null): string {
    if (!bytes) return "";
    if (bytes < 1024) return `${bytes} B`;
    return `${Math.round(bytes / 1024)} KB`;
  }

  function formatDate(iso: string): string {
    try {
      return new Date(iso).toLocaleDateString(undefined, {
        month: "short",
        day: "numeric",
        year: "numeric",
      });
    } catch {
      return iso;
    }
  }

  const subTabs: { id: InspectorTab; label: string }[] = [
    { id: "summary", label: "Summary" },
    { id: "cv_text", label: "CV Text" },
    { id: "submissions", label: "Submissions" },
  ];
</script>

<aside class="flex h-full w-96 shrink-0 flex-col overflow-hidden border-l border-surface-0 bg-mantle">
  {#if !profile}
    <div class="flex flex-1 flex-col items-center justify-center gap-2 p-6 text-center">
      <div class="flex h-10 w-10 items-center justify-center rounded-full bg-surface-0 text-sm font-bold text-blue">
        CV
      </div>
      <h2 class="text-sm font-semibold text-text">No Candidate Selected</h2>
      <p class="text-xs leading-relaxed text-overlay-0">
        Click any candidate card in the Pipeline or Talent Pool to inspect their profile, extracted CV text, notes, and submissions.
      </p>
    </div>
  {:else}
    <!-- Candidate Header -->
    <div class="border-b border-surface-0 bg-base p-4">
      <div class="flex items-start justify-between gap-2">
        <div class="min-w-0">
          <h2 class="truncate text-base font-bold text-rosewater">{fullName()}</h2>
          <p class="truncate text-xs text-subtext-0">{headline()}</p>
        </div>
        <button
          type="button"
          onclick={() => {
            ats.submitModal = {
              candidateId: profile.id,
              candidateName: fullName(),
            };
          }}
          class="shrink-0 cursor-pointer rounded-md bg-green px-2.5 py-1 text-xs font-bold text-crust transition hover:brightness-110"
        >
          Submit to Job
        </button>
      </div>

      <!-- Sub-tabs -->
      <div class="mt-3 flex gap-1.5">
        {#each subTabs as tab (tab.id)}
          {@const active = ats.inspectorTab === tab.id}
          <button
            type="button"
            onclick={() => (ats.inspectorTab = tab.id)}
            class={`cursor-pointer rounded-md border px-2.5 py-1 text-xs transition ${
              active
                ? "border-blue bg-surface-0 font-semibold text-blue"
                : "border-surface-0 bg-mantle text-subtext-0 hover:text-text"
            }`}
          >
            {#if tab.id === "submissions"}
              Submissions ({submissions.length})
            {:else}
              {tab.label}
            {/if}
          </button>
        {/each}
      </div>
    </div>

    <!-- Sub-tab Body -->
    <div class="flex-1 overflow-y-auto p-4">
      {#if ats.inspectorTab === "summary"}
        <div class="flex flex-col gap-4">
          <!-- Contact Info -->
          <div class="rounded-lg border border-surface-0 bg-base p-3 text-xs">
            <div class="mb-2 text-[11px] font-semibold tracking-wider text-overlay-0 uppercase">
              Contact & Source
            </div>
            <dl class="space-y-1.5">
              <div class="flex justify-between gap-2">
                <dt class="text-overlay-0">Email</dt>
                <dd class="select-all truncate text-subtext-1">{profile.email ?? "—"}</dd>
              </div>
              <div class="flex justify-between gap-2">
                <dt class="text-overlay-0">Phone</dt>
                <dd class="select-all truncate text-subtext-1">{profile.phone ?? "—"}</dd>
              </div>
              <div class="flex justify-between gap-2">
                <dt class="text-overlay-0">LinkedIn</dt>
                <dd class="truncate text-blue">{profile.linkedin_url ?? "—"}</dd>
              </div>
              <div class="flex justify-between gap-2">
                <dt class="text-overlay-0">Source</dt>
                <dd class="font-medium text-sky">{profile.source}</dd>
              </div>
            </dl>
          </div>

          <!-- Skills -->
          <div>
            <div class="mb-1.5 text-[11px] font-semibold tracking-wider text-overlay-0 uppercase">
              Skills & Tags
            </div>
            {#if parseTags(profile.tags).length === 0}
              <p class="text-xs text-overlay-0">No tags parsed.</p>
            {:else}
              <div class="flex flex-wrap gap-1.5">
                {#each parseTags(profile.tags) as tag}
                  <span class="rounded bg-surface-0 px-2 py-0.5 text-xs text-blue">
                    {tag}
                  </span>
                {/each}
              </div>
            {/if}
          </div>

          <!-- Resumes -->
          <div>
            <div class="mb-1.5 text-[11px] font-semibold tracking-wider text-overlay-0 uppercase">
              Resumes ({resumes.length})
            </div>
            {#if resumes.length === 0}
              <p class="text-xs text-overlay-0">No PDF resumes attached yet.</p>
            {:else}
              <div class="space-y-1.5">
                {#each resumes as resume (resume.id)}
                  <div class="flex items-center justify-between gap-2 rounded-md border border-surface-0 bg-base px-3 py-2 text-xs">
                    <div class="min-w-0">
                      <div class="truncate font-medium text-text">{resume.file_name}</div>
                      <div class="text-[11px] text-overlay-0">
                        {formatSize(resume.file_size)}
                        {resume.file_size ? "•" : ""}
                        {formatDate(resume.uploaded_at)}
                      </div>
                    </div>
                    <button
                      type="button"
                      onclick={() => void ats.openResumeExternal(resume.file_path)}
                      class="shrink-0 cursor-pointer rounded bg-surface-0 px-2 py-1 text-[11px] font-semibold text-blue hover:bg-surface-1"
                    >
                      Open PDF
                    </button>
                  </div>
                {/each}
              </div>
            {/if}
          </div>

          <!-- Profile Summary Note -->
          {#if profile.notes}
            <div class="rounded-lg border border-surface-0 bg-base p-3">
              <div class="mb-1 text-[11px] font-semibold tracking-wider text-overlay-0 uppercase">
                Profile Summary
              </div>
              <p class="text-xs leading-relaxed text-subtext-1">{profile.notes}</p>
            </div>
          {/if}

          <!-- Recruiter Notes -->
          <div>
            <div class="mb-1.5 text-[11px] font-semibold tracking-wider text-overlay-0 uppercase">
              Recruiter Notes ({notes.length})
            </div>

            <form onsubmit={submitNote} class="mb-3 flex flex-col gap-2">
              <textarea
                rows="2"
                bind:value={noteDraft}
                placeholder="Add screening note, salary expectations, notice period..."
                class="w-full rounded-md border border-surface-1 bg-base p-2 text-xs text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
              ></textarea>
              <button
                type="submit"
                disabled={savingNote || !noteDraft.trim()}
                class="self-end cursor-pointer rounded-md bg-blue px-3 py-1 text-xs font-semibold text-crust transition hover:brightness-110 disabled:opacity-40"
              >
                {savingNote ? "Saving..." : "Add Note"}
              </button>
            </form>

            <div class="space-y-2">
              {#each notes as note (note.id)}
                <div class="rounded-md border border-surface-0 bg-base p-2.5 text-xs">
                  <p class="whitespace-pre-wrap text-subtext-1">{note.content}</p>
                  <div class="mt-1 text-[10px] text-overlay-0">
                    {formatDate(note.created_at)}
                  </div>
                </div>
              {/each}
            </div>
          </div>
        </div>
      {:else if ats.inspectorTab === "cv_text"}
        {#if !activeResume}
          <div class="rounded-lg border border-dashed border-surface-0 p-6 text-center text-xs text-overlay-0">
            No resume attached for this candidate.
          </div>
        {:else}
          <div class="flex flex-col gap-3">
            <div class="flex flex-wrap items-center justify-between gap-2">
              {#if resumes.length > 1}
                <select
                  bind:value={selectedResumeIndex}
                  class="max-w-48 rounded border border-surface-1 bg-base px-2 py-1 text-xs text-text"
                >
                  {#each resumes as r, i (r.id)}
                    <option value={i}>{r.file_name}</option>
                  {/each}
                </select>
              {:else}
                <span class="truncate text-xs font-medium text-subtext-1">
                  {activeResume.file_name}
                </span>
              {/if}

              <div class="flex items-center gap-1.5">
                <button
                  type="button"
                  onclick={() => void copyCvText()}
                  class="cursor-pointer rounded border border-surface-1 bg-base px-2.5 py-1 text-[11px] font-medium text-text hover:bg-surface-0"
                >
                  {copiedCv ? "Copied!" : "Copy Text"}
                </button>
                <button
                  type="button"
                  onclick={() => void ats.openResumeExternal(activeResume.file_path)}
                  class="cursor-pointer rounded bg-blue px-2.5 py-1 text-[11px] font-semibold text-crust hover:brightness-110"
                >
                  Open PDF
                </button>
              </div>
            </div>

            <pre class="max-h-[calc(100vh-230px)] overflow-y-auto rounded-lg border border-surface-0 bg-base p-3 font-mono text-[11px] leading-relaxed whitespace-pre-wrap text-subtext-1 select-text">{activeResume.raw_text || "No text could be extracted from this PDF."}</pre>
          </div>
        {/if}
      {:else}
        <!-- Submissions Tab -->
        {#if submissions.length === 0}
          <div class="rounded-lg border border-dashed border-surface-0 p-6 text-center text-xs text-overlay-0">
            Candidate has not been submitted to any job requisitions yet.
          </div>
        {:else}
          <div class="space-y-2.5">
            {#each submissions as sub (sub.application_id)}
              <div class="rounded-lg border border-surface-0 bg-base p-3 text-xs">
                <div class="flex items-start justify-between gap-2">
                  <div>
                    <div class="font-semibold text-rosewater">{sub.job_title}</div>
                    <div class="text-subtext-0">{sub.client_name}</div>
                  </div>
                  <span class="rounded bg-surface-0 px-2 py-0.5 text-[10px] font-semibold text-blue">
                    {sub.stage_name ?? sub.status}
                  </span>
                </div>
                <div class="mt-2.5 flex items-center justify-between border-t border-surface-0 pt-2 text-[11px] text-overlay-0">
                  <span>Applied {formatDate(sub.applied_at)}</span>
                  <button
                    type="button"
                    onclick={() => void ats.jumpToBoard(sub.client_id, sub.job_id)}
                    class="cursor-pointer font-semibold text-green hover:underline"
                  >
                    View on Board →
                  </button>
                </div>
              </div>
            {/each}
          </div>
        {/if}
      {/if}
    </div>
  {/if}
</aside>
