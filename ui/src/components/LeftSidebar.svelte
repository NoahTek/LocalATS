<script lang="ts">
  import {
    Building2,
    Calendar,
    FileUp,
    Kanban,
    LayoutDashboard,
    PanelLeftClose,
    PanelLeftOpen,
    Settings,
    Users,
  } from "@lucide/svelte";
  import { ats, type AppTab } from "../lib/state.svelte";

  const tabs: { id: AppTab; label: string }[] = [
    { id: "overview", label: "Overview" },
    { id: "pipeline", label: "Pipeline" },
    { id: "calendar", label: "Calendar" },
    { id: "talent_pool", label: "Talent Pool" },
    { id: "clients", label: "Clients & Jobs" },
  ];
</script>

{#if ats.sidebarCollapsed}
  <aside class="hidden h-full w-12 shrink-0 flex-col items-center border-r border-surface-0 bg-mantle py-3 sm:flex">
    <button
      type="button"
      onclick={() => ats.toggleSidebar()}
      class="cursor-pointer rounded bg-surface-0 p-1.5 text-blue transition hover:bg-surface-1"
      title="Expand sidebar"
      aria-label="Expand sidebar"
    >
      <PanelLeftOpen class="size-3.5" />
    </button>

    <button
      type="button"
      disabled={ats.ingesting}
      onclick={() => void ats.openResumeDialog()}
      class="mt-3 cursor-pointer rounded-md bg-blue p-2 text-on-accent transition hover:brightness-110 disabled:opacity-50"
      title={ats.ingesting ? "Ingesting..." : "Ingest CVs"}
      aria-label="Ingest CVs"
    >
      <FileUp class="size-3.5" />
    </button>

    <div class="my-3 h-px w-6 bg-surface-0"></div>

    <nav class="flex flex-col items-center gap-1.5" aria-label="Main navigation">
      {#each tabs as tab (tab.id)}
        {@const active = ats.currentTab === tab.id}
        <button
          type="button"
          onclick={() => ats.selectTab(tab.id)}
          class={`cursor-pointer rounded-md border p-2 transition ${
            active
              ? "border-blue bg-surface-1 text-rosewater"
              : "border-transparent text-subtext-0 hover:border-surface-1 hover:bg-base hover:text-text"
          }`}
          title={tab.label}
          aria-label={tab.label}
        >
          {#if tab.id === "overview"}
            <LayoutDashboard class="size-4" />
          {:else if tab.id === "pipeline"}
            <Kanban class="size-4" />
          {:else if tab.id === "calendar"}
            <Calendar class="size-4" />
          {:else if tab.id === "talent_pool"}
            <Users class="size-4" />
          {:else}
            <Building2 class="size-4" />
          {/if}
        </button>
      {/each}
    </nav>

    <div class="mt-auto pt-3">
      <button
        type="button"
        onclick={() => ats.selectTab("settings")}
        class={`cursor-pointer rounded p-1.5 transition ${
          ats.currentTab === "settings"
            ? "bg-surface-1 text-rosewater"
            : "text-subtext-0 hover:bg-surface-0 hover:text-text"
        }`}
        title="Settings"
        aria-label="Settings"
      >
        <Settings class="size-4" />
      </button>
    </div>
  </aside>
{:else}
  <div
    class="fixed inset-0 z-30 bg-black/50 lg:hidden"
    role="presentation"
    onclick={() => ats.toggleSidebar()}
  ></div>
  <aside class="fixed inset-y-0 left-0 z-40 flex h-full w-60 shrink-0 flex-col border-r border-surface-0 bg-mantle shadow-2xl lg:static lg:z-auto lg:shadow-none">
    <!-- Sidebar Header -->
    <div class="flex items-center justify-between border-b border-surface-0 px-3 py-2">
      <span class="text-[0.6875rem] font-semibold tracking-wider text-overlay-0 uppercase">
        Workspace
      </span>
      <button
        type="button"
        onclick={() => ats.toggleSidebar()}
        class="cursor-pointer rounded p-1 text-subtext-0 transition hover:bg-surface-0 hover:text-blue"
        title="Collapse sidebar"
        aria-label="Collapse sidebar"
      >
        <PanelLeftClose class="size-3.5" />
      </button>
    </div>

    <div class="flex flex-1 flex-col gap-4 overflow-y-auto p-3">
      <!-- Primary Ingest Action -->
      <button
        type="button"
        disabled={ats.ingesting}
        onclick={() => void ats.openResumeDialog()}
        class="inline-flex w-full cursor-pointer items-center justify-center gap-1.5 rounded-md bg-blue px-3 py-2 text-xs font-semibold text-on-accent transition hover:brightness-110 disabled:opacity-50"
      >
        <FileUp class="size-3.5" />
        <span>{ats.ingesting ? "Ingesting..." : "Ingest CVs"}</span>
      </button>

      <!-- Navigation -->
      <div>
        <div class="mb-1.5 px-1 text-[0.625rem] font-semibold tracking-wider text-overlay-0 uppercase">
          Views
        </div>
        <nav class="flex flex-col gap-1" aria-label="Main navigation">
          {#each tabs as tab (tab.id)}
            {@const active = ats.currentTab === tab.id}
            <button
              type="button"
              onclick={() => ats.selectTab(tab.id)}
              class={`inline-flex w-full cursor-pointer items-center gap-2 rounded-md border px-2.5 py-1.5 text-left text-xs transition ${
                active
                  ? "border-blue bg-surface-1 font-semibold text-rosewater"
                  : "border-transparent text-subtext-0 hover:border-surface-0 hover:bg-base hover:text-text"
              }`}
            >
              {#if tab.id === "overview"}
                <LayoutDashboard class="size-3.5 shrink-0" />
              {:else if tab.id === "pipeline"}
                <Kanban class="size-3.5 shrink-0" />
              {:else if tab.id === "calendar"}
                <Calendar class="size-3.5 shrink-0" />
              {:else if tab.id === "talent_pool"}
                <Users class="size-3.5 shrink-0" />
              {:else}
                <Building2 class="size-3.5 shrink-0" />
              {/if}
              <span class="truncate">{tab.label}</span>
            </button>
          {/each}
        </nav>
      </div>
    </div>

    <!-- Sidebar Footer: Settings -->
    <div class="border-t border-surface-0 p-3">
      <button
        type="button"
        onclick={() => ats.selectTab("settings")}
        class={`inline-flex w-full cursor-pointer items-center gap-2 rounded-md border px-2.5 py-1.5 text-left text-xs transition ${
          ats.currentTab === "settings"
            ? "border-blue bg-surface-1 font-semibold text-rosewater"
            : "border-transparent text-subtext-0 hover:border-surface-0 hover:bg-base hover:text-text"
        }`}
      >
        <Settings class="size-3.5 shrink-0" />
        <span>Settings</span>
      </button>
    </div>
  </aside>
{/if}
