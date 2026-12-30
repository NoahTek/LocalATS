<script lang="ts">
  import { Building2, X } from "@lucide/svelte";
  import { ats } from "../lib/state.svelte";
  import Modal from "./Modal.svelte";
  import Select from "./Select.svelte";

  let name = $state("");
  let contactName = $state("");
  let contactEmail = $state("");
  let contactPhone = $state("");
  let website = $state("");
  let status = $state<"active" | "archived">("active");
  let notes = $state("");
  let saving = $state(false);

  const editingClient = $derived(ats.clientModal?.client ?? null);

  $effect(() => {
    const modal = ats.clientModal;
    if (!modal) return;
    const c = modal.client;
    if (c) {
      name = c.name;
      contactName = c.contact_name ?? "";
      contactEmail = c.contact_email ?? "";
      contactPhone = c.contact_phone ?? "";
      website = c.website ?? "";
      status = c.status === "archived" ? "archived" : "active";
      notes = c.notes ?? "";
    } else {
      name = "";
      contactName = "";
      contactEmail = "";
      contactPhone = "";
      website = "";
      status = "active";
      notes = "";
    }
  });

  function close() {
    ats.closeClientModal();
  }

  async function submit(e: SubmitEvent) {
    e.preventDefault();
    if (!name.trim()) return;
    saving = true;
    try {
      const payload = {
        name: name.trim(),
        contact_name: contactName.trim() || null,
        contact_email: contactEmail.trim() || null,
        contact_phone: contactPhone.trim() || null,
        website: website.trim() || null,
        status,
        notes: notes.trim() || null,
      };
      if (editingClient) {
        await ats.updateClient(editingClient.id, payload);
      } else {
        await ats.createClient(payload);
      }
      ats.closeClientModal();
    } catch {
      // Error notice is displayed by store action
    } finally {
      saving = false;
    }
  }
</script>

{#if ats.clientModal}
  <Modal
    onClose={close}
    ariaLabelledBy="client-modal-title"
    class="max-w-lg"
  >
    <form onsubmit={submit}>
      <div class="flex items-center justify-between border-b border-surface-0 bg-base px-5 py-3.5">
        <h2 id="client-modal-title" class="inline-flex items-center gap-2 text-sm font-bold text-text">
          <Building2 class="size-4 text-rosewater" />
          <span>{editingClient ? "Edit Client Account" : "New Client Account"}</span>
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
        <div class="col-span-2">
          <label for="client-name" class="mb-1 block text-[0.6875rem] font-medium text-subtext-0">
            Client company name *
          </label>
          <input
            id="client-name"
            required
            autocomplete="organization"
            bind:value={name}
            placeholder="Client company name *"
            class="w-full rounded border border-surface-1 bg-base px-3 py-2 text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
          />
        </div>
        <div>
          <label for="client-contact-name" class="mb-1 block text-[0.6875rem] font-medium text-subtext-0">
            Contact name
          </label>
          <input
            id="client-contact-name"
            autocomplete="name"
            bind:value={contactName}
            placeholder="Contact name"
            class="w-full rounded border border-surface-1 bg-base px-3 py-2 text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
          />
        </div>
        <div>
          <label for="client-contact-email" class="mb-1 block text-[0.6875rem] font-medium text-subtext-0">
            Contact email
          </label>
          <input
            id="client-contact-email"
            type="email"
            autocomplete="email"
            bind:value={contactEmail}
            placeholder="Contact email"
            class="w-full rounded border border-surface-1 bg-base px-3 py-2 text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
          />
        </div>
        <div>
          <label for="client-contact-phone" class="mb-1 block text-[0.6875rem] font-medium text-subtext-0">
            Contact phone
          </label>
          <input
            id="client-contact-phone"
            type="tel"
            autocomplete="tel"
            bind:value={contactPhone}
            placeholder="Contact phone"
            class="w-full rounded border border-surface-1 bg-base px-3 py-2 text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
          />
        </div>
        <div>
          <label for="client-website" class="mb-1 block text-[0.6875rem] font-medium text-subtext-0">
            Website
          </label>
          <input
            id="client-website"
            type="url"
            autocomplete="url"
            bind:value={website}
            placeholder="Website"
            class="w-full rounded border border-surface-1 bg-base px-3 py-2 text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
          />
        </div>
        {#if editingClient}
          <div>
            <label for="client-status" class="mb-1 block text-[0.6875rem] font-medium text-subtext-0">
              Status
            </label>
            <Select
              id="client-status"
              bind:value={status}
              options={[
                { value: "active", label: "Active" },
                { value: "archived", label: "Archived" },
              ]}
            />
          </div>
        {/if}
        <div class="col-span-2">
          <label for="client-notes" class="mb-1 block text-[0.6875rem] font-medium text-subtext-0">
            Account notes
          </label>
          <textarea
            id="client-notes"
            rows="2"
            bind:value={notes}
            placeholder="Account notes..."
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
          disabled={saving || !name.trim()}
          class="cursor-pointer rounded-md bg-blue px-4 py-1.5 text-xs font-bold text-on-accent hover:brightness-110 disabled:opacity-40"
        >
          {saving ? "Saving..." : editingClient ? "Save Client" : "Create Client"}
        </button>
      </div>
    </form>
  </Modal>
{/if}
