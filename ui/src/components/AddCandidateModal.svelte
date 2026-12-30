<script lang="ts">
  import { UserPlus, X } from "@lucide/svelte";
  import { ats } from "../lib/state.svelte";
  import Modal from "./Modal.svelte";
  import Select from "./Select.svelte";

  let firstName = $state("");
  let lastName = $state("");
  let email = $state("");
  let phone = $state("");
  let linkedinUrl = $state("");
  let currentTitle = $state("");
  let currentCompany = $state("");
  let location = $state("");
  let source = $state("direct");
  let tags = $state("");
  let notes = $state("");
  let saving = $state(false);

  const editingCandidate = $derived(ats.candidateModal?.candidate ?? null);

  $effect(() => {
    const modal = ats.candidateModal;
    if (!modal) return;
    const c = modal.candidate;
    if (c) {
      firstName = c.first_name;
      lastName = c.last_name;
      email = c.email ?? "";
      phone = c.phone ?? "";
      linkedinUrl = c.linkedin_url ?? "";
      currentTitle = c.current_title ?? "";
      currentCompany = c.current_company ?? "";
      location = c.location ?? "";
      source = c.source || "direct";
      tags = c.tags ?? "";
      notes = c.notes ?? "";
    } else {
      firstName = "";
      lastName = "";
      email = "";
      phone = "";
      linkedinUrl = "";
      currentTitle = "";
      currentCompany = "";
      location = "";
      source = "direct";
      tags = "";
      notes = "";
    }
  });

  function close() {
    ats.closeCandidateModal();
  }

  async function submit(e: SubmitEvent) {
    e.preventDefault();
    if (!firstName.trim()) return;
    saving = true;
    try {
      if (editingCandidate) {
        await ats.updateCandidate(editingCandidate.id, {
          first_name: firstName.trim(),
          last_name: lastName.trim(),
          email: email.trim() || null,
          phone: phone.trim() || null,
          linkedin_url: linkedinUrl.trim() || null,
          current_title: currentTitle.trim() || null,
          current_company: currentCompany.trim() || null,
          location: location.trim() || null,
          highest_education: editingCandidate.highest_education ?? null,
          educations_json: editingCandidate.educations_json ?? null,
          total_experience_years: editingCandidate.total_experience_years ?? null,
          experiences_json: editingCandidate.experiences_json ?? null,
          additional_links_json: editingCandidate.additional_links_json ?? null,
          certifications_json: editingCandidate.certifications_json ?? null,
          languages_json: editingCandidate.languages_json ?? null,
          source: source.trim() || "direct",
          tags: tags.trim() || null,
          notes: notes.trim() || null,
        });
        ats.closeCandidateModal();
      } else {
        await ats.createCandidate({
          first_name: firstName.trim(),
          last_name: lastName.trim(),
          email: email.trim() || null,
          phone: phone.trim() || null,
          linkedin_url: linkedinUrl.trim() || null,
          current_title: currentTitle.trim() || null,
          current_company: currentCompany.trim() || null,
          location: location.trim() || null,
          source,
          tags: tags.trim() || null,
          notes: notes.trim() || null,
        });
      }
    } catch {
      // Error notice is displayed by store action
    } finally {
      saving = false;
    }
  }
</script>

{#if ats.candidateModal}
  <Modal
    onClose={close}
    ariaLabelledBy="candidate-modal-title"
    class="max-w-lg"
  >
    <form onsubmit={submit} class="flex max-h-[90vh] flex-col overflow-hidden">
      <div class="flex items-center justify-between border-b border-surface-0 bg-base px-5 py-3.5">
        <h2 id="candidate-modal-title" class="inline-flex items-center gap-2 text-sm font-bold text-text">
          <UserPlus class="size-4 text-blue" />
          <span>{editingCandidate ? "Edit Candidate" : "Add Candidate to Talent Pool"}</span>
        </h2>
        <button
          type="button"
          onclick={close}
          class="cursor-pointer rounded p-1 text-overlay-0 hover:text-text"
          aria-label="Close"
        >
          <X class="size-4" />
        </button>
      </div>

      <div class="grid flex-1 grid-cols-2 gap-3 overflow-y-auto p-5 text-xs">
        <div>
          <label for="cand-first-name" class="mb-1 block text-[0.6875rem] font-medium text-subtext-0">
            First name *
          </label>
          <input
            id="cand-first-name"
            required
            autocomplete="given-name"
            bind:value={firstName}
            placeholder="First name *"
            class="w-full rounded border border-surface-1 bg-base px-3 py-2 text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
          />
        </div>
        <div>
          <label for="cand-last-name" class="mb-1 block text-[0.6875rem] font-medium text-subtext-0">
            Last name
          </label>
          <input
            id="cand-last-name"
            autocomplete="family-name"
            bind:value={lastName}
            placeholder="Last name"
            class="w-full rounded border border-surface-1 bg-base px-3 py-2 text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
          />
        </div>
        <div>
          <label for="cand-email" class="mb-1 block text-[0.6875rem] font-medium text-subtext-0">
            Email
          </label>
          <input
            id="cand-email"
            type="email"
            autocomplete="email"
            bind:value={email}
            placeholder="Email"
            class="w-full rounded border border-surface-1 bg-base px-3 py-2 text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
          />
        </div>
        <div>
          <label for="cand-phone" class="mb-1 block text-[0.6875rem] font-medium text-subtext-0">
            Phone
          </label>
          <input
            id="cand-phone"
            type="tel"
            autocomplete="tel"
            bind:value={phone}
            placeholder="Phone"
            class="w-full rounded border border-surface-1 bg-base px-3 py-2 text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
          />
        </div>
        <div>
          <label for="cand-current-title" class="mb-1 block text-[0.6875rem] font-medium text-subtext-0">
            Current title
          </label>
          <input
            id="cand-current-title"
            autocomplete="organization-title"
            bind:value={currentTitle}
            placeholder="Current title"
            class="w-full rounded border border-surface-1 bg-base px-3 py-2 text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
          />
        </div>
        <div>
          <label for="cand-current-company" class="mb-1 block text-[0.6875rem] font-medium text-subtext-0">
            Current company
          </label>
          <input
            id="cand-current-company"
            autocomplete="organization"
            bind:value={currentCompany}
            placeholder="Current company"
            class="w-full rounded border border-surface-1 bg-base px-3 py-2 text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
          />
        </div>
        <div>
          <label for="cand-linkedin-url" class="mb-1 block text-[0.6875rem] font-medium text-subtext-0">
            LinkedIn URL
          </label>
          <input
            id="cand-linkedin-url"
            type="url"
            autocomplete="url"
            bind:value={linkedinUrl}
            placeholder="LinkedIn URL"
            class="w-full rounded border border-surface-1 bg-base px-3 py-2 text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
          />
        </div>
        <div>
          <label for="cand-source" class="mb-1 block text-[0.6875rem] font-medium text-subtext-0">
            Source
          </label>
          <Select
            id="cand-source"
            bind:value={source}
            options={ats.sources.map((s) => ({ value: s.key, label: s.label }))}
          />
        </div>
        <div class="col-span-2">
          <label for="cand-location" class="mb-1 block text-[0.6875rem] font-medium text-subtext-0">
            Location
          </label>
          <input
            id="cand-location"
            bind:value={location}
            placeholder="Location"
            class="w-full rounded border border-surface-1 bg-base px-3 py-2 text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
          />
        </div>
        <div class="col-span-2">
          <label for="cand-tags" class="mb-1 block text-[0.6875rem] font-medium text-subtext-0">
            Skills / tags
          </label>
          <input
            id="cand-tags"
            bind:value={tags}
            placeholder="Skills / tags (comma-separated, e.g. Rust, SQLite, AWS)"
            class="w-full rounded border border-surface-1 bg-base px-3 py-2 text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
          />
        </div>
        <div class="col-span-2">
          <label for="cand-notes" class="mb-1 block text-[0.6875rem] font-medium text-subtext-0">
            Notes
          </label>
          <textarea
            id="cand-notes"
            rows="2"
            bind:value={notes}
            placeholder="Recruiter summary / notes..."
            class="w-full rounded border border-surface-1 bg-base px-3 py-2 text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
          ></textarea>
        </div>
      </div>

      <div class="flex justify-end gap-2.5 border-t border-surface-0 bg-base px-5 py-3">
        <button
          type="button"
          onclick={close}
          class="cursor-pointer rounded-md bg-surface-0 px-3.5 py-1.5 text-xs font-semibold text-text hover:bg-surface-1"
        >
          Cancel
        </button>
        <button
          type="submit"
          disabled={saving || !firstName.trim()}
          class="cursor-pointer rounded-md bg-blue px-4 py-1.5 text-xs font-bold text-on-accent hover:brightness-110 disabled:opacity-40"
        >
          {saving ? "Saving..." : "Save Candidate"}
        </button>
      </div>
    </form>
  </Modal>
{/if}
