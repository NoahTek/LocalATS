<script lang="ts">
  import type { CandidateProfile } from "../lib/api";
  import { ats } from "../lib/state.svelte";
  import Select from "./Select.svelte";

  interface Props {
    profile: CandidateProfile;
    onCancel: () => void;
    onSaved: () => void;
  }

  let { profile, onCancel, onSaved }: Props = $props();

  let savingProfile = $state(false);
  let editFirstName = $state("");
  let editLastName = $state("");
  let editTitle = $state("");
  let editCompany = $state("");
  let editEmail = $state("");
  let editPhone = $state("");
  let editLinkedin = $state("");
  let editLocation = $state("");
  let editSource = $state("direct");
  let editProfileNotes = $state("");

  $effect(() => {
    editFirstName = profile.first_name;
    editLastName = profile.last_name;
    editTitle = profile.current_title ?? "";
    editCompany = profile.current_company ?? "";
    editEmail = profile.email ?? "";
    editPhone = profile.phone ?? "";
    editLinkedin = profile.linkedin_url ?? "";
    editLocation = profile.location ?? "";
    editSource = profile.source || "direct";
    editProfileNotes = profile.notes ?? "";
  });

  async function saveProfileEdit(e: SubmitEvent) {
    e.preventDefault();
    if (!editFirstName.trim()) return;
    savingProfile = true;
    try {
      await ats.updateCandidate(profile.id, {
        first_name: editFirstName.trim(),
        last_name: editLastName.trim(),
        email: editEmail.trim() || null,
        phone: editPhone.trim() || null,
        linkedin_url: editLinkedin.trim() || null,
        current_title: editTitle.trim() || null,
        current_company: editCompany.trim() || null,
        location: editLocation.trim() || null,
        highest_education: profile.highest_education ?? null,
        educations_json: profile.educations_json ?? null,
        total_experience_years: profile.total_experience_years ?? null,
        experiences_json: profile.experiences_json ?? null,
        additional_links_json: profile.additional_links_json ?? null,
        certifications_json: profile.certifications_json ?? null,
        languages_json: profile.languages_json ?? null,
        source: editSource.trim() || "direct",
        tags: profile.tags,
        notes: editProfileNotes.trim() || null,
      });
      onSaved();
    } finally {
      savingProfile = false;
    }
  }
</script>

<form
  onsubmit={saveProfileEdit}
  class="flex flex-col gap-2 rounded-lg border border-blue/40 bg-base p-3 text-xs"
>
  <div class="text-[0.6875rem] font-semibold tracking-wider text-blue uppercase">
    Edit Profile Details
  </div>
  <div class="grid grid-cols-2 gap-2">
    <input
      required
      bind:value={editFirstName}
      placeholder="First name *"
      class="rounded border border-surface-1 bg-mantle px-2 py-1.5 text-text focus:border-blue focus:outline-none"
    />
    <input
      bind:value={editLastName}
      placeholder="Last name"
      class="rounded border border-surface-1 bg-mantle px-2 py-1.5 text-text focus:border-blue focus:outline-none"
    />
    <input
      bind:value={editTitle}
      placeholder="Current title"
      class="rounded border border-surface-1 bg-mantle px-2 py-1.5 text-text focus:border-blue focus:outline-none"
    />
    <input
      bind:value={editCompany}
      placeholder="Current company"
      class="rounded border border-surface-1 bg-mantle px-2 py-1.5 text-text focus:border-blue focus:outline-none"
    />
    <input
      type="email"
      bind:value={editEmail}
      placeholder="Email"
      class="rounded border border-surface-1 bg-mantle px-2 py-1.5 text-text focus:border-blue focus:outline-none"
    />
    <input
      bind:value={editPhone}
      placeholder="Phone"
      class="rounded border border-surface-1 bg-mantle px-2 py-1.5 text-text focus:border-blue focus:outline-none"
    />
    <input
      bind:value={editLinkedin}
      placeholder="LinkedIn URL"
      class="rounded border border-surface-1 bg-mantle px-2 py-1.5 text-text focus:border-blue focus:outline-none"
    />
    <input
      bind:value={editLocation}
      placeholder="Location (City, State)"
      class="rounded border border-surface-1 bg-mantle px-2 py-1.5 text-text focus:border-blue focus:outline-none"
    />
    <Select
      ariaLabel="Candidate source"
      bind:value={editSource}
      options={[
        { value: "direct", label: "direct" },
        { value: "naukri", label: "naukri" },
        { value: "linkedin", label: "linkedin" },
        { value: "bulk_sourcing", label: "bulk_sourcing" },
        { value: "resume_ingestion", label: "resume_ingestion" },
        { value: "referral", label: "referral" },
      ]}
    />
  </div>
  <textarea
    rows="2"
    bind:value={editProfileNotes}
    placeholder="Profile summary..."
    class="rounded border border-surface-1 bg-mantle px-2 py-1.5 text-text focus:border-blue focus:outline-none"
  ></textarea>
  <div class="flex justify-end gap-2">
    <button
      type="button"
      onclick={onCancel}
      class="cursor-pointer rounded bg-surface-0 px-2.5 py-1 text-[0.6875rem] font-medium text-text hover:bg-surface-1"
    >
      Cancel
    </button>
    <button
      type="submit"
      disabled={savingProfile || !editFirstName.trim()}
      class="cursor-pointer rounded bg-green px-3 py-1 text-[0.6875rem] font-bold text-on-accent hover:brightness-110 disabled:opacity-50"
    >
      {savingProfile ? "Saving..." : "Save Profile"}
    </button>
  </div>
</form>
