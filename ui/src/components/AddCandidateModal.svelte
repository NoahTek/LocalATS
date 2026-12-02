<script lang="ts">
  import { UserPlus, X } from "@lucide/svelte";
  import { ats } from "../lib/state.svelte";

  let firstName = $state("");
  let lastName = $state("");
  let email = $state("");
  let phone = $state("");
  let linkedinUrl = $state("");
  let currentTitle = $state("");
  let currentCompany = $state("");
  let source = $state("direct");
  let tags = $state("");
  let notes = $state("");
  let saving = $state(false);

  function close() {
    ats.showAddCandidateModal = false;
  }

  async function submit(e: SubmitEvent) {
    e.preventDefault();
    if (!firstName.trim()) return;
    saving = true;
    try {
      await ats.createCandidate({
        first_name: firstName.trim(),
        last_name: lastName.trim(),
        email: email.trim() || null,
        phone: phone.trim() || null,
        linkedin_url: linkedinUrl.trim() || null,
        current_title: currentTitle.trim() || null,
        current_company: currentCompany.trim() || null,
        source,
        tags: tags.trim() || null,
        notes: notes.trim() || null,
      });
      firstName = "";
      lastName = "";
      email = "";
      phone = "";
      linkedinUrl = "";
      currentTitle = "";
      currentCompany = "";
      source = "direct";
      tags = "";
      notes = "";
    } catch (err) {
      ats.showNotice("error", `Failed to add candidate: ${String(err)}`);
    } finally {
      saving = false;
    }
  }
</script>

{#if ats.showAddCandidateModal}
  <div
    class="fixed inset-0 z-50 flex items-center justify-center bg-black/60 p-4"
    role="dialog"
    aria-modal="true"
  >
    <form
      onsubmit={submit}
      class="w-full max-w-lg overflow-hidden rounded-xl border border-surface-1 bg-mantle shadow-2xl"
    >
      <div class="flex items-center justify-between border-b border-surface-0 bg-base px-5 py-3.5">
        <h2 class="inline-flex items-center gap-2 text-sm font-bold text-text">
          <UserPlus class="size-4 text-blue" />
          <span>Add Candidate to Talent Pool</span>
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

      <div class="grid grid-cols-2 gap-3 p-5 text-xs">
        <input
          required
          bind:value={firstName}
          placeholder="First name *"
          class="rounded border border-surface-1 bg-base px-3 py-2 text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
        />
        <input
          bind:value={lastName}
          placeholder="Last name"
          class="rounded border border-surface-1 bg-base px-3 py-2 text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
        />
        <input
          type="email"
          bind:value={email}
          placeholder="Email"
          class="rounded border border-surface-1 bg-base px-3 py-2 text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
        />
        <input
          bind:value={phone}
          placeholder="Phone"
          class="rounded border border-surface-1 bg-base px-3 py-2 text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
        />
        <input
          bind:value={currentTitle}
          placeholder="Current title"
          class="rounded border border-surface-1 bg-base px-3 py-2 text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
        />
        <input
          bind:value={currentCompany}
          placeholder="Current company"
          class="rounded border border-surface-1 bg-base px-3 py-2 text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
        />
        <input
          bind:value={linkedinUrl}
          placeholder="LinkedIn URL"
          class="rounded border border-surface-1 bg-base px-3 py-2 text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
        />
        <select
          bind:value={source}
          class="rounded border border-surface-1 bg-base px-3 py-2 text-text focus:border-blue focus:outline-none"
        >
          <option value="direct">Direct</option>
          <option value="naukri">Naukri</option>
          <option value="linkedin">LinkedIn</option>
          <option value="bulk_sourcing">Bulk Sourcing</option>
        </select>
        <input
          bind:value={tags}
          placeholder="Skills / tags (comma-separated, e.g. Rust, SQLite, AWS)"
          class="col-span-2 rounded border border-surface-1 bg-base px-3 py-2 text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
        />
        <textarea
          rows="2"
          bind:value={notes}
          placeholder="Recruiter summary / notes..."
          class="col-span-2 rounded border border-surface-1 bg-base px-3 py-2 text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
        ></textarea>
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
  </div>
{/if}
