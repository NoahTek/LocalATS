<script lang="ts">
  import { onMount } from "svelte";
  import { FileUp, Loader2, PanelLeftOpen, PanelRightOpen, Search, X } from "@lucide/svelte";
  import AddCandidateModal from "./components/AddCandidateModal.svelte";
  import AuthTokenModal from "./components/AuthTokenModal.svelte";
  import BrandLogo from "./components/BrandLogo.svelte";
  import BulkIngestReviewModal from "./components/BulkIngestReviewModal.svelte";
  import CalendarEventModal from "./components/CalendarEventModal.svelte";
  import ClientModal from "./components/ClientModal.svelte";
  import CalendarView from "./components/CalendarView.svelte";
  import ClientsView from "./components/ClientsView.svelte";
  import CommandPalette from "./components/CommandPalette.svelte";
  import InspectorPanel from "./components/InspectorPanel.svelte";
  import JobModal from "./components/JobModal.svelte";
  import LeftSidebar from "./components/LeftSidebar.svelte";
  import OverviewView from "./components/OverviewView.svelte";
  import PipelineBoard from "./components/PipelineBoard.svelte";
  import SettingsView from "./components/SettingsView.svelte";
  import SubmitModal from "./components/SubmitModal.svelte";
  import TalentPoolView from "./components/TalentPoolView.svelte";
  import { isTauri } from "./lib/api";
  import { ats } from "./lib/state.svelte";
  import { isSupportedResumeName } from "./lib/store-types";

  let fileDropActive = $state(false);
  let commandPaletteOpen = $state(false);
  let browserFileInput = $state<HTMLInputElement | null>(null);

  $effect(() => {
    ats.registerFileInput(browserFileInput);
    return () => ats.registerFileInput(null);
  });

  function hasDroppedFiles(e: DragEvent): boolean {
    const types = e.dataTransfer?.types;
    return Boolean(types && Array.from(types).includes("Files"));
  }

  onMount(() => {
    void ats.init();

    let dragDepth = 0;

    const onDragEnter = (e: DragEvent) => {
      if (!hasDroppedFiles(e)) return;
      e.preventDefault();
      dragDepth++;
      fileDropActive = true;
    };

    const onDragOver = (e: DragEvent) => {
      if (!hasDroppedFiles(e)) return;
      e.preventDefault();
      if (e.dataTransfer) e.dataTransfer.dropEffect = "copy";
    };

    const onDragLeave = (e: DragEvent) => {
      if (!hasDroppedFiles(e)) return;
      dragDepth = Math.max(0, dragDepth - 1);
      if (dragDepth === 0) {
        fileDropActive = false;
      }
    };

    const onDrop = (e: DragEvent) => {
      if (!hasDroppedFiles(e)) return;
      e.preventDefault();
      dragDepth = 0;
      fileDropActive = false;
      const dropped = Array.from(e.dataTransfer?.files ?? []).filter((f) =>
        isSupportedResumeName(f.name)
      );
      if (dropped.length > 0) {
        void ats.handleResumeFileObjects(dropped);
      }
    };

    const mediaQuery = window.matchMedia("(max-width: 1023px)");
    let sidebarAutoCollapsed = false;
    let inspectorAutoCollapsed = false;
    const onBreakpointChange = (e: MediaQueryListEvent) => {
      if (e.matches) {
        if (!ats.sidebarCollapsed) {
          sidebarAutoCollapsed = true;
          ats.sidebarCollapsed = true;
        }
        if (!ats.inspectorCollapsed) {
          inspectorAutoCollapsed = true;
          ats.inspectorCollapsed = true;
        }
        ats.inspectorMaximized = false;
      } else {
        if (sidebarAutoCollapsed) {
          ats.sidebarCollapsed = false;
          sidebarAutoCollapsed = false;
        }
        if (inspectorAutoCollapsed) {
          ats.inspectorCollapsed = false;
          inspectorAutoCollapsed = false;
        }
      }
    };
    mediaQuery.addEventListener("change", onBreakpointChange);

    window.addEventListener("dragenter", onDragEnter);
    window.addEventListener("dragover", onDragOver);
    window.addEventListener("dragleave", onDragLeave);
    window.addEventListener("drop", onDrop);

    return () => {
      mediaQuery.removeEventListener("change", onBreakpointChange);
      window.removeEventListener("dragenter", onDragEnter);
      window.removeEventListener("dragover", onDragOver);
      window.removeEventListener("dragleave", onDragLeave);
      window.removeEventListener("drop", onDrop);
    };
  });
</script>

<div class="relative flex h-screen w-screen flex-col overflow-hidden bg-crust text-text">
  <!-- Mobile-only compact navigation strip (hidden on sm+ desktop) -->
  <div class="flex items-center justify-between border-b border-surface-0 bg-mantle px-3 py-2 sm:hidden">
    <div class="flex items-center gap-2">
      <button
        type="button"
        onclick={() => ats.toggleSidebar()}
        class="cursor-pointer rounded p-1 text-subtext-0 transition hover:bg-surface-0 hover:text-blue"
        title="Toggle navigation"
        aria-label="Toggle navigation"
      >
        <PanelLeftOpen class="size-4" />
      </button>
      <BrandLogo class="size-5 shrink-0 text-blue" />
      <span class="text-sm font-bold text-text">LocalATS</span>
    </div>
    <div class="flex items-center gap-1">
      <button
        type="button"
        onclick={() => (commandPaletteOpen = true)}
        class="cursor-pointer rounded p-1 text-subtext-0 transition hover:bg-surface-0 hover:text-blue"
        title="Search (Ctrl+K)"
        aria-label="Search"
      >
        <Search class="size-4" />
      </button>
      <button
        type="button"
        onclick={() => ats.toggleInspector()}
        class="cursor-pointer rounded p-1 text-subtext-0 transition hover:bg-surface-0 hover:text-blue"
        title="Toggle inspector"
        aria-label="Toggle inspector"
      >
        <PanelRightOpen class="size-4" />
      </button>
    </div>
  </div>

  {#if ats.notice}
    <div
      role={ats.notice.kind === "error" ? "alert" : "status"}
      aria-live="polite"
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
        class="cursor-pointer p-0.5 opacity-80 hover:opacity-100"
        aria-label="Dismiss notice"
      >
        <X class="size-3.5" />
      </button>
    </div>
  {/if}

  {#if ats.loading}
    <div class="flex flex-1 items-center justify-center text-sm text-subtext-0">
      Loading LocalATS workspace...
    </div>
  {:else}
    <div class="relative flex flex-1 overflow-hidden">
      <LeftSidebar onOpenSearch={() => (commandPaletteOpen = true)} />

      {#if !(ats.inspectorMaximized && !ats.inspectorCollapsed)}
        <div class="flex min-w-0 flex-1 overflow-hidden">
          {#if ats.currentTab === "overview"}
            <OverviewView />
          {:else if ats.currentTab === "pipeline"}
            <PipelineBoard />
          {:else if ats.currentTab === "calendar"}
            <CalendarView />
          {:else if ats.currentTab === "talent_pool"}
            <TalentPoolView />
          {:else if ats.currentTab === "clients"}
            <ClientsView />
          {:else}
            <SettingsView />
          {/if}
        </div>
      {/if}

      <InspectorPanel />
    </div>
  {/if}

  {#if fileDropActive}
    <div class="pointer-events-none fixed inset-0 z-40 flex items-center justify-center bg-crust/80 backdrop-blur-xs">
      <div class="flex flex-col items-center rounded-xl border-2 border-dashed border-blue bg-mantle px-8 py-6 text-center">
        <FileUp class="mb-2 size-8 text-blue" />
        <div class="text-sm font-bold text-blue">Drop Resumes to Ingest (PDF, DOCX, DOC, ZIP)</div>
        <div class="mt-1 text-xs text-subtext-0">
          Text and metadata will be extracted locally into SQLite FTS5
        </div>
      </div>
    </div>
  {/if}

  <SubmitModal />
  <AddCandidateModal />
  <ClientModal />
  <JobModal />
  <BulkIngestReviewModal />
  <CalendarEventModal />
  <AuthTokenModal />
  <CommandPalette bind:open={commandPaletteOpen} />

  {#if ats.ingesting}
    <div
      class="fixed inset-0 z-[60] flex items-center justify-center bg-crust/70 p-4 backdrop-blur-xs"
      role="status"
      aria-live="polite"
    >
      <div class="w-full max-w-sm rounded-xl border border-surface-1 bg-mantle p-5 shadow-2xl">
        <div class="flex items-center gap-3">
          <Loader2 class="size-5 shrink-0 animate-spin text-blue" />
          <div class="min-w-0">
            <div class="text-sm font-semibold text-text">
              {ats.ingestingMessage ?? "Processing resumes..."}
            </div>
            <div class="mt-0.5 text-[0.6875rem] text-subtext-0">
              Running local text extraction, OCR fallback, and deduplication
            </div>
          </div>
        </div>
        <div class="mt-4 h-1.5 w-full overflow-hidden rounded-full bg-surface-0">
          <div class="h-full w-1/2 animate-pulse rounded-full bg-blue"></div>
        </div>
      </div>
    </div>
  {/if}

  {#if !isTauri}
    <input
      bind:this={browserFileInput}
      type="file"
      multiple
      accept=".pdf,.docx,.doc,.rtf,.zip"
      class="hidden"
      onchange={(e) => {
        const input = e.currentTarget as HTMLInputElement;
        const picked = Array.from(input.files ?? []);
        input.value = "";
        if (picked.length > 0) {
          void ats.handleResumeFileObjects(picked);
        }
      }}
    />
  {/if}
</div>
