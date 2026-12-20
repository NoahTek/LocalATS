<script lang="ts">
  import {
    Archive,
    BriefcaseBusiness,
    Calendar,
    FileText,
    Pencil,
    Send,
    Trash2,
    UserRound,
  } from "@lucide/svelte";
  import type { EducationEntry, ExperienceEntry } from "../lib/api";
  import { ats, type InspectorTab } from "../lib/state.svelte";
  import NotesLog from "./NotesLog.svelte";
  import TalentCvTab from "./TalentCvTab.svelte";
  import TalentSubmissionsTab from "./TalentSubmissionsTab.svelte";
  import TalentContactCard from "./talent/TalentContactCard.svelte";
  import TalentCredentialsSection from "./talent/TalentCredentialsSection.svelte";
  import TalentEducationSection from "./talent/TalentEducationSection.svelte";
  import TalentExperienceSection from "./talent/TalentExperienceSection.svelte";
  import TalentResumesSection from "./talent/TalentResumesSection.svelte";
  import TalentTagsSection from "./talent/TalentTagsSection.svelte";

  let confirmDeleteCandidate = $state(false);

  const details = $derived(ats.selectedDetails);
  const profile = $derived(details?.profile ?? null);
  const resumes = $derived(details?.resumes ?? []);
  const notes = $derived(details?.notes ?? []);
  const submissions = $derived(details?.submissions ?? []);

  function parseJsonArray<T>(raw?: string | null): T[] {
    if (!raw) return [];
    try {
      const parsed = JSON.parse(raw);
      return Array.isArray(parsed) ? (parsed as T[]) : [];
    } catch {
      return [];
    }
  }

  const educations = $derived(parseJsonArray<EducationEntry>(profile?.educations_json));
  const experiences = $derived(parseJsonArray<ExperienceEntry>(profile?.experiences_json));
  const additionalLinks = $derived(parseJsonArray<string>(profile?.additional_links_json));
  const certifications = $derived(parseJsonArray<string>(profile?.certifications_json));
  const languages = $derived(parseJsonArray<string>(profile?.languages_json));

  $effect(() => {
    void ats.selectedCandidateId;
    confirmDeleteCandidate = false;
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
        <div class="flex flex-wrap items-center gap-1.5">
          <h2 class="truncate text-base font-bold text-rosewater">{fullName()}</h2>
          {#if profile.status === "archived"}
            <span class="rounded bg-yellow/15 px-1.5 py-0.5 text-[0.625rem] font-semibold uppercase text-yellow">
              archived
            </span>
          {/if}
        </div>
        <p class="truncate text-xs text-subtext-0">{headline()}</p>
      </div>
    </div>

    <!-- Sub-tabs -->
    <div role="tablist" aria-label="Candidate inspector tabs" class="mt-3 flex gap-1.5">
      {#each subTabs as tab (tab.id)}
        {@const active = ats.inspectorTab === tab.id}
        <button
          type="button"
          role="tab"
          aria-selected={active}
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
        <TalentContactCard {profile} />

        <TalentEducationSection {educations} highestEducation={profile.highest_education} />

        <TalentExperienceSection {experiences} />

        <TalentCredentialsSection {additionalLinks} {certifications} {languages} />

        <TalentTagsSection {profile} />

        <TalentResumesSection {resumes} />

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

  <!-- Candidate Footer Actions -->
  <div class="@container border-t border-surface-0 bg-base p-3">
    <div class="grid grid-cols-2 gap-2 @[460px]:flex @[460px]:items-center @[460px]:justify-between">
      <div class="contents @[460px]:order-2 @[460px]:flex @[460px]:items-center @[460px]:gap-2">
        <button
          type="button"
          onclick={() => {
            ats.submitModal = {
              candidateId: profile.id,
              candidateName: fullName(),
            };
          }}
          class="col-span-2 inline-flex cursor-pointer items-center justify-center gap-1.5 rounded-md bg-green px-2.5 py-1.5 text-xs font-bold text-on-accent transition hover:brightness-110 @[460px]:order-3 @[460px]:px-3.5"
        >
          <Send class="size-3.5" />
          <span>Submit</span>
        </button>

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
          class="inline-flex cursor-pointer items-center justify-center gap-1.5 rounded-md border border-surface-1 bg-mantle px-2.5 py-1.5 text-xs font-medium text-text transition hover:border-blue hover:text-blue @[460px]:order-2 @[460px]:px-3"
          title="Schedule interview or follow-up"
        >
          <Calendar class="size-3.5" />
          <span>Schedule</span>
        </button>

        <button
          type="button"
          onclick={() => ats.openCandidateModal(profile)}
          class="inline-flex cursor-pointer items-center justify-center gap-1.5 rounded-md border border-surface-1 bg-mantle px-2.5 py-1.5 text-xs font-medium text-text transition hover:border-blue hover:text-blue @[460px]:order-1 @[460px]:px-3"
          title="Edit candidate profile"
        >
          <Pencil class="size-3.5" />
          <span>Edit</span>
        </button>
      </div>

      <div class="contents @[460px]:order-1 @[460px]:flex @[460px]:items-center @[460px]:gap-2">
        <button
          type="button"
          onclick={() =>
            void ats.setCandidateStatus(
              profile.id,
              profile.status === "archived" ? "active" : "archived"
            )
          }
          class="inline-flex cursor-pointer items-center justify-center gap-1.5 rounded-md border border-surface-1 bg-mantle px-2.5 py-1.5 text-xs font-medium text-subtext-1 transition hover:border-yellow hover:text-yellow @[460px]:px-3"
          title={profile.status === "archived" ? "Unarchive candidate" : "Archive candidate"}
        >
          <Archive class="size-3.5" />
          <span>{profile.status === "archived" ? "Unarchive" : "Archive"}</span>
        </button>

        {#if confirmDeleteCandidate}
          <button
            type="button"
            onclick={() => void ats.deleteCandidate(profile.id)}
            class="inline-flex cursor-pointer items-center justify-center gap-1.5 rounded-md bg-red px-2.5 py-1.5 text-xs font-bold text-on-accent transition hover:brightness-110 @[460px]:px-3"
          >
            <Trash2 class="size-3.5" />
            <span>Confirm?</span>
          </button>
        {:else}
          <button
            type="button"
            onclick={() => (confirmDeleteCandidate = true)}
            class="inline-flex cursor-pointer items-center justify-center gap-1.5 rounded-md border border-red/30 bg-red/10 px-2.5 py-1.5 text-xs font-medium text-red transition hover:bg-red/20 @[460px]:px-3"
            title="Delete candidate"
            aria-label="Delete candidate"
          >
            <Trash2 class="size-3.5" />
            <span>Delete</span>
          </button>
        {/if}
      </div>
    </div>
  </div>
{/if}
