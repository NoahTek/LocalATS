<script lang="ts">
  import {
    Building2,
    Calendar,
    Kanban,
    LayoutDashboard,
    PanelLeftClose,
    PanelLeftOpen,
    Search,
    Settings,
    Users,
  } from "@lucide/svelte";
  import { ats, type AppTab } from "../lib/state.svelte";
  import BrandLogo from "./BrandLogo.svelte";

  let { onOpenSearch }: { onOpenSearch: () => void } = $props();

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
      onclick={() => ats.selectTab("overview")}
      class="cursor-pointer rounded-md p-1.5 text-blue transition hover:bg-surface-0"
      title="Overview"
      aria-label="Go to Overview"
    >
      <BrandLogo class="size-6 shrink-0" />
    </button>

    <button
      type="button"
      onclick={onOpenSearch}
      class="mt-3 cursor-pointer rounded-md border border-surface-1 bg-base p-2 text-subtext-0 transition hover:border-blue hover:text-blue"
      title="Search (Ctrl+K)"
      aria-label="Search"
    >
      <Search class="size-4" />
    </button>

    <nav class="mt-2.5 flex flex-col items-center gap-1.5" aria-label="Main navigation">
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

    <div class="mt-auto flex flex-col items-center gap-1.5 pt-3">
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
      <button
        type="button"
        onclick={() => ats.toggleSidebar()}
        class="cursor-pointer rounded bg-surface-0 p-1.5 text-blue transition hover:bg-surface-1"
        title="Expand sidebar"
        aria-label="Expand sidebar"
      >
        <PanelLeftOpen class="size-3.5" />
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
    <div class="flex items-center justify-between px-3 pt-3 pb-2">
      <button
        type="button"
        onclick={() => ats.selectTab("overview")}
        class="flex min-w-0 cursor-pointer items-center gap-2 rounded-md px-1 py-0.5 transition hover:bg-surface-0"
        title="Overview"
        aria-label="Go to Overview"
      >
        <BrandLogo class="size-6 shrink-0 text-blue" />
        <span class="truncate text-sm font-bold text-text">LocalATS</span>
      </button>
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

    <div class="flex flex-1 flex-col overflow-y-auto px-3 pt-1 pb-3">
      <!-- Command Palette Trigger -->
      <button
        type="button"
        onclick={onOpenSearch}
        class="mb-3 inline-flex w-full cursor-pointer items-center justify-between gap-2 rounded-md border border-surface-1 bg-base px-2.5 py-1.5 text-left text-xs text-overlay-0 transition hover:border-blue/60 hover:text-text"
        aria-label="Search"
      >
        <span class="inline-flex items-center gap-2">
          <Search class="size-3.5 shrink-0" />
          <span>Search...</span>
        </span>
        <kbd class="rounded border border-surface-1 bg-mantle px-1.5 py-0.5 text-[0.625rem] font-medium text-overlay-0">
          Ctrl+K
        </kbd>
      </button>

      <!-- Navigation -->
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
