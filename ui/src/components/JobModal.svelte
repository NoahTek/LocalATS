<script lang="ts">
  import { BriefcaseBusiness, X } from "@lucide/svelte";
  import type { EmploymentType, JobStatus } from "../lib/api";
  import { ats } from "../lib/state.svelte";
  import Modal from "./Modal.svelte";
  import Select from "./Select.svelte";
  import PipelineStageEditor, { type EditableStage } from "./PipelineStageEditor.svelte";

  let clientIdStr = $state("");
  let title = $state("");
  let department = $state("");
  let location = $state("");
  let employmentType = $state<EmploymentType>("full_time");
  let status = $state<JobStatus>("open");
  let salaryMin = $state("");
  let salaryMax = $state("");
  let currency = $state("INR");
  let feePercentage = $state("");
  let saveFeeAsDefault = $state(false);
  let description = $state("");
  let customizePipeline = $state(false);
  let customStages = $state<EditableStage[]>([]);
  let savePipelineAsClientDefault = $state(false);
  let saving = $state(false);

  const editingJob = $derived(ats.jobModal?.job ?? null);

  function initCustomStages(cid: number) {
    const client = ats.clients.find((c) => c.id === cid);
    if (client?.default_pipeline_stages && client.default_pipeline_stages.length > 0) {
      customStages = client.default_pipeline_stages.map((s) => ({
        name: s.name,
        stage_type: s.stage_type,
      }));
    } else {
      customStages = [
        { name: "Screening", stage_type: "screening" },
        { name: "Interview", stage_type: "interview" },
        { name: "Shortlisted", stage_type: "shortlisted" },
        { name: "Offer", stage_type: "offer" },
      ];
    }
  }

  $effect(() => {
    const modal = ats.jobModal;
    if (!modal) return;
    const j = modal.job;
    if (j) {
      clientIdStr = String(j.client_id);
      title = j.title;
      department = j.department ?? "";
      location = j.location ?? "";
      employmentType = j.employment_type || "full_time";
      status = j.status;
      salaryMin = j.salary_min !== null ? String(j.salary_min) : "";
      salaryMax = j.salary_max !== null ? String(j.salary_max) : "";
      currency = j.currency || "INR";
      feePercentage =
        j.fee_percentage !== null && j.fee_percentage !== undefined ? String(j.fee_percentage) : "";
      saveFeeAsDefault = false;
      description = j.description ?? "";
      customizePipeline = false;
    } else {
      const defaultCid = modal.defaultClientId ?? ats.selectedClientId ?? ats.clients[0]?.id ?? 0;
      clientIdStr = defaultCid ? String(defaultCid) : "";
      title = "";
      department = "";
      location = "";
      employmentType = "full_time";
      status = "open";
      salaryMin = "";
      salaryMax = "";
      currency = "INR";
      feePercentage = "";
      saveFeeAsDefault = false;
      description = "";
      customizePipeline = false;
      savePipelineAsClientDefault = false;
      initCustomStages(defaultCid);
    }
  });

  function parseOptionalNumber(raw: string): number | null {
    const trimmed = String(raw ?? "").trim();
    if (!trimmed) return null;
    const n = Number(trimmed);
    return Number.isFinite(n) ? n : null;
  }

  function close() {
    ats.closeJobModal();
  }

  async function submit(e: SubmitEvent) {
    e.preventDefault();
    const targetClientId = Number(clientIdStr) || ats.selectedClientId || ats.clients[0]?.id;
    if (!targetClientId || !title.trim()) return;
    saving = true;
    try {
      const basePayload = {
        client_id: targetClientId,
        title: title.trim(),
        department: department.trim() || null,
        location: location.trim() || null,
        employment_type: employmentType,
        status,
        salary_min: parseOptionalNumber(salaryMin),
        salary_max: parseOptionalNumber(salaryMax),
        currency: currency.trim() || "INR",
        fee_percentage: parseOptionalNumber(feePercentage),
        save_fee_as_client_default: saveFeeAsDefault,
        description: description.trim() || null,
      };
      if (editingJob) {
        await ats.updateJob(editingJob.id, basePayload);
      } else {
        await ats.createJob({
          ...basePayload,
          ...(customizePipeline
            ? {
                pipeline_stages: customStages.map((s) => ({
                  name: s.name.trim() || s.stage_type,
                  stage_type: s.stage_type,
                })),
                save_as_client_default: savePipelineAsClientDefault,
              }
            : {}),
        });
      }
      ats.closeJobModal();
    } catch {
      // Error notice is displayed by store action
    } finally {
      saving = false;
    }
  }
</script>

{#if ats.jobModal}
  <Modal
    onClose={close}
    ariaLabel={editingJob ? "Edit Job Requisition" : "New Job Requisition"}
    class="max-w-lg"
  >
    <form
      onsubmit={submit}
      class="flex max-h-[90vh] flex-col overflow-hidden"
    >
      <div class="flex items-center justify-between border-b border-surface-0 bg-base px-5 py-3.5">
        <h2 class="inline-flex items-center gap-2 text-sm font-bold text-text">
          <BriefcaseBusiness class="size-4 text-green" />
          <span>{editingJob ? "Edit Job Requisition" : "New Job Requisition"}</span>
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
        <div class="col-span-2">
          <Select
            bind:value={clientIdStr}
            ariaLabel="Client account"
            options={ats.clients.map((c) => ({ value: String(c.id), label: c.name }))}
          />
        </div>
        <input
          required
          aria-label="Job title"
          bind:value={title}
          placeholder="Job title *"
          class="col-span-2 rounded border border-surface-1 bg-base px-3 py-2 text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
        />
        <input
          aria-label="Department"
          bind:value={department}
          placeholder="Department"
          class="rounded border border-surface-1 bg-base px-3 py-2 text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
        />
        <input
          aria-label="Location"
          bind:value={location}
          placeholder="Location (e.g. Remote, Bengaluru)"
          class="rounded border border-surface-1 bg-base px-3 py-2 text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
        />
        <Select
          bind:value={employmentType}
          ariaLabel="Employment type"
          options={[
            { value: "full_time", label: "Full-time" },
            { value: "contract", label: "Contract" },
            { value: "part_time", label: "Part-time" },
            { value: "internship", label: "Internship" },
          ]}
        />
        <Select
          bind:value={status}
          ariaLabel="Job status"
          options={[
            { value: "open", label: "Open" },
            { value: "draft", label: "Draft" },
            { value: "closed", label: "Closed" },
            { value: "archived", label: "Archived" },
          ]}
        />
        <input
          type="number"
          aria-label="Minimum salary"
          bind:value={salaryMin}
          placeholder="Min salary"
          class="rounded border border-surface-1 bg-base px-3 py-2 text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
        />
        <input
          type="number"
          aria-label="Maximum salary"
          bind:value={salaryMax}
          placeholder="Max salary"
          class="rounded border border-surface-1 bg-base px-3 py-2 text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
        />
        <input
          aria-label="Currency"
          bind:value={currency}
          placeholder="Currency (e.g. INR, USD)"
          class="rounded border border-surface-1 bg-base px-3 py-2 text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
        />
        <input
          type="number"
          step="0.5"
          min="0"
          max="100"
          aria-label="Fee percentage"
          bind:value={feePercentage}
          placeholder="Fee % (overrides client default)"
          class="rounded border border-surface-1 bg-base px-3 py-2 text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
        />
        <label class="col-span-2 flex cursor-pointer items-center gap-2 text-subtext-1 select-none">
          <input
            type="checkbox"
            bind:checked={saveFeeAsDefault}
            class="h-3.5 w-3.5 rounded border-surface-1 bg-base text-blue focus:ring-0"
          />
          <span>Save fee % as client default</span>
        </label>
        <textarea
          rows="3"
          aria-label="Role description"
          bind:value={description}
          placeholder="Role description / requirements..."
          class="col-span-2 rounded border border-surface-1 bg-base px-3 py-2 text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none"
        ></textarea>

        {#if !editingJob}
          <div class="col-span-2 border-t border-surface-0 pt-2">
            <label class="flex cursor-pointer items-center gap-2 text-subtext-1 select-none">
              <input
                type="checkbox"
                bind:checked={customizePipeline}
                onchange={() => {
                  if (customizePipeline) initCustomStages(Number(clientIdStr));
                }}
                class="h-3.5 w-3.5 rounded border-surface-1 bg-base text-blue focus:ring-0"
              />
              <span>Customize pipeline stages</span>
            </label>
            {#if customizePipeline}
              <div class="mt-2">
                <PipelineStageEditor
                  bind:stages={customStages}
                  bind:saveAsClientDefault={savePipelineAsClientDefault}
                  clientName={ats.clients.find((c) => c.id === Number(clientIdStr))?.name ?? null}
                />
              </div>
            {/if}
          </div>
        {/if}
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
          disabled={saving || !title.trim()}
          class="cursor-pointer rounded-md bg-green px-4 py-1.5 text-xs font-bold text-on-accent hover:brightness-110 disabled:opacity-40"
        >
          {saving ? "Saving..." : editingJob ? "Save Job" : "Create Job"}
        </button>
      </div>
    </form>
  </Modal>
{/if}
