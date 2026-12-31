<script lang="ts">
  import { ats } from "../../lib/state.svelte";
  import PipelineStageEditor, { type EditableStage } from "../PipelineStageEditor.svelte";

  let {
    clientId,
    customizePipeline = $bindable(false),
    customStages = $bindable<EditableStage[]>([]),
    saveAsClientDefault = $bindable(false),
  }: {
    clientId: string;
    customizePipeline: boolean;
    customStages: EditableStage[];
    saveAsClientDefault: boolean;
  } = $props();

  const clientName = $derived(ats.clients.find((c) => c.id === clientId)?.name ?? null);

  function initCustomStages(cid: string) {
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
</script>

<div class="col-span-2 border-t border-surface-0 pt-2">
  <label class="flex cursor-pointer items-center gap-2 text-subtext-1 select-none">
    <input
      type="checkbox"
      bind:checked={customizePipeline}
      onchange={() => {
        if (customizePipeline) initCustomStages(clientId);
      }}
      class="h-3.5 w-3.5 rounded border-surface-1 bg-base text-blue focus:ring-0"
    />
    <span>Customize pipeline stages</span>
  </label>
  {#if customizePipeline}
    <div class="mt-2">
      <PipelineStageEditor
        bind:stages={customStages}
        bind:saveAsClientDefault
        {clientName}
      />
    </div>
  {/if}
</div>
