<script lang="ts">
  import {
    BriefcaseBusiness,
    Calendar,
    ExternalLink,
    FileText,
    Mail,
    Pencil,
    Phone,
    Plus,
    Send,
    Tag,
    Trash2,
    UserRound,
    X,
  } from "@lucide/svelte";
  import { formatDate, formatSize, parseTags } from "../lib/format";
  import { ats, type InspectorTab } from "../lib/state.svelte";
  import NotesLog from "./NotesLog.svelte";
  import TalentCvTab from "./TalentCvTab.svelte";
  import TalentProfileForm from "./TalentProfileForm.svelte";
  import TalentSubmissionsTab from "./TalentSubmissionsTab.svelte";

  let editingProfile = $state(false);
  let confirmDeleteCandidate = $state(false);
  let tagDraft = $state("");

  const details = $derived(ats.selectedDetails);
  const profile = $derived(details?.profile ?? null);
  const resumes = $derived(details?.resumes ?? []);
  const notes = $derived(details?.notes ?? []);
  const submissions = $derived(details?.submissions ?? []);

  $effect(() => {
    void ats.selectedCandidateId;
    editingProfile = false;
    confirmDeleteCandidate = false;
    tagDraft = "";
  });

  function startEditProfile() {
    if (!profile) return;
    editingProfile = true;
    ats.inspectorTab = "summary";
  }

  $effect(() => {
    if (
      profile &&
      ats.pendingEditTarget?.kind === "candidate" &&
      ats.pendingEditTarget.id === profile.id
    ) {
      ats.pendingEditTarget = null;
      startEditProfile();
    }
  });

  async function saveTagsList(nextTags: string[]) {
    if (!profile) return;
    await ats.updateCandidate(profile.id, {
      first_name: profile.first_name,
      last_name: profile.last_name,
      email: profile.email,
      phone: profile.phone,
      linkedin_url: profile.linkedin_url,
      current_company: profile.current_company,
      current_title: profile.current_title,
      source: profile.source,
      tags: nextTags.length > 0 ? nextTags.join(", ") : null,
      notes: profile.notes,
    });
  }

  async function addTag(e: SubmitEvent) {
    e.preventDefault();
    const raw = tagDraft.trim();
    if (!raw || !profile) return;
    const existing = parseTags(profile.tags);
    const additions = raw
      .split(",")
      .map((t) => t.trim())
      .filter((t) => t && !existing.some((x) => x.toLowerCase() === t.toLowerCase()));
    if (additions.length === 0) {
      tagDraft = "";
      return;
    }
    tagDraft = "";
    await saveTagsList([...existing, ...additions]);
  }

  async function removeTag(tagToRemove: string) {
    if (!profile) return;
    const next = parseTags(profile.tags).filter((t) => t !== tagToRemove);
    await saveTagsList(next);
  }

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

  const subTabs: { id: InspectorTab; label: string }[] = [
    { id: "summary", label: "Summary" },
    { id: "cv_text", label: "CV Text" },
    { id: "submissions", label: "Submissions" },
  ];
</script>

{#if !profile}
  <div class="flex flex-1 flex-col items-center justify-center gap-2 p-6 text-center">
    <div class="flex h-10 w-10 items-center justify-center rounded-full bg-surface-0 text-blue">
      <UserRound class="size-5" />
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
      <div class="flex shrink-0 items-center gap-1.5">
        <button
          type="button"
          onclick={() => (editingProfile ? (editingProfile = false) : startEditProfile())}
          class="inline-flex cursor-pointer items-center gap-1 rounded-md border border-surface-1 bg-mantle px-2 py-1 text-[0.6875rem] font-medium text-subtext-1 hover:border-blue hover:text-blue"
          title="Edit candidate profile"
        >
          {#if editingProfile}
            <X class="size-3" />
            <span>Cancel</span>
          {:else}
            <Pencil class="size-3" />
            <span>Edit</span>
          {/if}
        </button>
        {#if confirmDeleteCandidate}
          <button
            type="button"
            onclick={() => void ats.deleteCandidate(profile.id)}
            class="cursor-pointer rounded-md bg-red px-2 py-1 text-[0.6875rem] font-bold text-on-accent hover:brightness-110"
          >
            Confirm?
          </button>
        {:else}
          <button
            type="button"
            onclick={() => (confirmDeleteCandidate = true)}
            class="cursor-pointer rounded-md border border-surface-1 bg-mantle p-1.5 text-red hover:border-red/60 hover:bg-red/10"
            title="Delete candidate"
            aria-label="Delete candidate"
          >
            <Trash2 class="size-3.5" />
          </button>
        {/if}
        <button
          type="button"
          onclick={() =>
            ats.openCalendarEventModal({
              candidateProfileId: profile.id,
              candidateName: fullName(),
              jobId: ats.selectedJobId,
              clientId: ats.selectedClientId,
            })
          }
          class="inline-flex cursor-pointer items-center gap-1 rounded-md border border-surface-1 bg-surface-0 px-2.5 py-1 text-xs font-medium text-text transition hover:border-blue hover:text-blue"
          title="Schedule interview or follow-up"
        >
          <Calendar class="size-3" />
          <span>Schedule</span>
        </button>
        <button
          type="button"
          onclick={() => {
            ats.submitModal = {
              candidateId: profile.id,
              candidateName: fullName(),
            };
          }}
          class="inline-flex cursor-pointer items-center gap-1 rounded-md bg-green px-2.5 py-1 text-xs font-bold text-on-accent transition hover:brightness-110"
        >
          <Send class="size-3" />
          <span>Submit</span>
        </button>
      </div>
    </div>

    <!-- Sub-tabs -->
    <div class="mt-3 flex gap-1.5">
      {#each subTabs as tab (tab.id)}
        {@const active = ats.inspectorTab === tab.id}
        <button
          type="button"
          onclick={() => (ats.inspectorTab = tab.id)}
          class={`inline-flex cursor-pointer items-center gap-1.5 rounded-md border px-2.5 py-1 text-xs transition ${
            active
              ? "border-blue bg-surface-0 font-semibold text-blue"
              : "border-surface-0 bg-mantle text-subtext-0 hover:text-text"
          }`}
        >
          {#if tab.id === "summary"}
            <UserRound class="size-3" />
          {:else if tab.id === "cv_text"}
            <FileText class="size-3" />
          {:else}
            <BriefcaseBusiness class="size-3" />
          {/if}
          <span>
            {#if tab.id === "submissions"}
              Submissions ({submissions.length})
            {:else}
              {tab.label}
            {/if}
          </span>
        </button>
      {/each}
    </div>
  </div>

  <!-- Sub-tab Body -->
  <div class="flex-1 overflow-y-auto p-4">
    {#if ats.inspectorTab === "summary"}
      <div class="flex flex-col gap-4">
        {#if editingProfile}
          <TalentProfileForm
            {profile}
            onCancel={() => (editingProfile = false)}
            onSaved={() => (editingProfile = false)}
          />
        {:else}
          <!-- Contact Info -->
          <div class="rounded-lg border border-surface-0 bg-base p-3 text-xs">
            <div class="mb-2 text-[0.6875rem] font-semibold tracking-wider text-overlay-0 uppercase">
              Contact & Source
            </div>
            <dl class="space-y-1.5">
              <div class="flex items-center justify-between gap-2">
                <dt class="inline-flex items-center gap-1.5 text-overlay-0">
                  <Mail class="size-3" />
                  <span>Email</span>
                </dt>
                <dd class="select-all truncate text-subtext-1">{profile.email ?? "—"}</dd>
              </div>
              <div class="flex items-center justify-between gap-2">
                <dt class="inline-flex items-center gap-1.5 text-overlay-0">
                  <Phone class="size-3" />
                  <span>Phone</span>
                </dt>
                <dd class="select-all truncate text-subtext-1">{profile.phone ?? "—"}</dd>
              </div>
              <div class="flex items-center justify-between gap-2">
                <dt class="inline-flex items-center gap-1.5 text-overlay-0">
                  <ExternalLink class="size-3" />
                  <span>LinkedIn</span>
                </dt>
                <dd class="truncate text-blue">{profile.linkedin_url ?? "—"}</dd>
              </div>
              <div class="flex items-center justify-between gap-2">
                <dt class="inline-flex items-center gap-1.5 text-overlay-0">
                  <Tag class="size-3" />
                  <span>Source</span>
                </dt>
                <dd class="font-medium text-sky">{profile.source}</dd>
              </div>
              <div class="flex items-center justify-between gap-2">
                <dt class="text-overlay-0">Date Added</dt>
                <dd class="text-subtext-0">{formatDate(profile.created_at)}</dd>
              </div>
            </dl>
          </div>
        {/if}

        <!-- Skills -->
        <div>
          <div class="mb-1.5 text-[0.6875rem] font-semibold tracking-wider text-overlay-0 uppercase">
            Skills & Tags
          </div>
          <div class="flex flex-wrap gap-1.5">
            {#each parseTags(profile.tags) as tag}
              <span class="inline-flex items-center gap-1 rounded bg-surface-0 px-2 py-0.5 text-xs text-blue">
                <span>{tag}</span>
                <button
                  type="button"
                  onclick={() => void removeTag(tag)}
                  class="cursor-pointer text-overlay-0 hover:text-red"
                  aria-label={`Remove ${tag}`}
                >
                  <X class="size-3" />
                </button>
              </span>
            {/each}
          </div>
          <form onsubmit={addTag} class="mt-2 flex gap-1.5">
            <input
              bind:value={tagDraft}
              placeholder="Add skill tags (comma-separated)..."
              class="flex-1 rounded border border-surface-1 bg-base px-2.5 py-1 text-xs text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
            />
            <button
              type="submit"
              disabled={!tagDraft.trim()}
              class="inline-flex cursor-pointer items-center gap-1 rounded bg-surface-0 px-2.5 py-1 text-xs font-semibold text-blue hover:bg-surface-1 disabled:opacity-40"
            >
              <Plus class="size-3" />
              <span>Tag</span>
            </button>
          </form>
        </div>

        <!-- Resumes -->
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

        <!-- Profile Summary Note -->
        {#if profile.notes}
          <div class="rounded-lg border border-surface-0 bg-base p-3">
            <div class="mb-1 text-[0.6875rem] font-semibold tracking-wider text-overlay-0 uppercase">
              Profile Summary
            </div>
            <p class="text-xs leading-relaxed text-subtext-1">{profile.notes}</p>
          </div>
        {/if}

        <!-- Recruiter Notes -->
        <NotesLog
          title="Recruiter Notes"
          placeholder="Add screening note, salary expectations, notice period..."
          entityKey={profile.id}
          {notes}
          submissions={submissions.map((s) => ({
            id: s.application_id,
            label: `${s.job_title} — ${s.client_name}`,
          }))}
          defaultSubmissionId={ats.currentTab === "pipeline" && ats.selectedJobId != null
            ? (submissions.find((s) => s.job_id === ats.selectedJobId)?.application_id ?? null)
            : null}
          enablePinning={true}
          onAdd={(content, jobApplicationId, pinned) =>
            ats.addQuickNote(profile.id, content, jobApplicationId, pinned)}
          onUpdate={(noteId, content, jobApplicationId, pinned) =>
            ats.updateNote(profile.id, noteId, content, jobApplicationId, pinned)}
          onDelete={(noteId) => ats.deleteNote(profile.id, noteId)}
        />
      </div>
    {:else if ats.inspectorTab === "cv_text"}
      <TalentCvTab candidateId={profile.id} {resumes} />
    {:else}
      <TalentSubmissionsTab candidateId={profile.id} {submissions} />
    {/if}
  </div>
{/if}
