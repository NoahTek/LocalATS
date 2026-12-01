<script lang="ts">
  import { onMount } from "svelte";
  import { getCurrentWebview } from "@tauri-apps/api/webview";
  import AddCandidateModal from "./components/AddCandidateModal.svelte";
  import ClientsView from "./components/ClientsView.svelte";
  import Header from "./components/Header.svelte";
  import InspectorPanel from "./components/InspectorPanel.svelte";
  import PipelineBoard from "./components/PipelineBoard.svelte";
  import SubmitModal from "./components/SubmitModal.svelte";
  import TalentPoolView from "./components/TalentPoolView.svelte";
  import { ats } from "./lib/state.svelte";

  let fileDropActive = $state(false);

  onMount(() => {
    void ats.init();

    let unlisten: (() => void) | null = null;
    void getCurrentWebview()
      .onDragDropEvent((event) => {
        if (event.payload.type === "enter" || event.payload.type === "over") {
          fileDropActive = true;
        } else if (event.payload.type === "leave") {
          fileDropActive = false;
        } else if (event.payload.type === "drop") {
          fileDropActive = false;
          const pdfs = event.payload.paths.filter((p) => p.toLowerCase().endsWith(".pdf"));
          if (pdfs.length > 0) {
            void ats.ingestResumes(pdfs);
          }
        }
      })
      .then((fn) => {
        unlisten = fn;
      })
      .catch(() => {
        // Ignore outside Tauri runtime (e.g., plain browser preview)
      });

    return () => {
      if (unlisten) unlisten();
    };
  });
</script>

<div class="relative flex h-screen w-screen flex-col overflow-hidden bg-crust text-text">
  <Header />

  {#if ats.notice}
    <div
      class={`flex items-center justify-between border-b px-4 py-1.5 text-xs ${
        ats.notice.kind === "error"
          ? "border-red/40 bg-red/15 text-red"
          : ats.notice.kind === "success"
            ? "border-green/40 bg-green/15 text-green"
            : "border-blue/40 bg-blue/15 text-blue"
      }`}
    >
      <span>{ats.notice.message}</span>
      <button
        type="button"
        onclick={() => ats.clearNotice()}
        class="cursor-pointer px-1 font-bold opacity-80 hover:opacity-100"
      >
        ✕
      </button>
    </div>
  {/if}

  {#if ats.loading}
    <div class="flex flex-1 items-center justify-center text-sm text-subtext-0">
      Loading LocalATS workspace...
    </div>
  {:else}
    <div class="flex flex-1 overflow-hidden">
      {#if ats.currentTab === "pipeline"}
        <PipelineBoard />
      {:else if ats.currentTab === "talent_pool"}
        <TalentPoolView />
      {:else}
        <ClientsView />
      {/if}

      <InspectorPanel />
    </div>
  {/if}

  {#if fileDropActive}
    <div class="pointer-events-none fixed inset-0 z-40 flex items-center justify-center bg-crust/80 backdrop-blur-xs">
      <div class="rounded-xl border-2 border-dashed border-blue bg-mantle px-8 py-6 text-center">
        <div class="text-sm font-bold text-blue">Drop PDF Resumes to Ingest</div>
        <div class="mt-1 text-xs text-subtext-0">
          Text and metadata will be extracted locally into SQLite FTS5
        </div>
      </div>
    </div>
  {/if}

  <SubmitModal />
  <AddCandidateModal />
</div>
