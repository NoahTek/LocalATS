<script lang="ts">
  import { onMount } from "svelte";
  import {
    Building2,
    Calendar,
    Cloud,
    CloudAlert,
    CloudCheck,
    CloudOff,
    FileCheck2,
    HardDrive,
    Kanban,
    LayoutDashboard,
    Loader2,
    PanelLeftClose,
    PanelLeftOpen,
    RefreshCw,
    Search,
    Settings,
    Users,
    X,
  } from "@lucide/svelte";
  import { isTauri } from "../lib/api/client";
  import { ats, syncStore, type AppTab } from "../lib/state.svelte";
  import BrandLogo from "./BrandLogo.svelte";

  let { onOpenSearch }: { onOpenSearch: () => void } = $props();

  onMount(() => {
    if (isTauri) {
      void syncStore.initSyncStore();
    }
  });

  const syncStatus = $derived(syncStore.syncStatus);
  const syncConfigured = $derived(
    Boolean(syncStore.syncConfig?.enabled && syncStore.syncConfig?.server_url?.trim())
  );

  function formatLastSynced(iso: string): string {
    try {
      const date = new Date(iso);
      if (Number.isNaN(date.getTime())) return iso;
      return date.toLocaleString(undefined, {
        month: "short",
        day: "numeric",
        hour: "2-digit",
        minute: "2-digit",
      });
    } catch {
      return iso;
    }
  }

  const syncTooltip = $derived.by(() => {
    if (!isTauri) {
      return "Server direct";
    }
    const label =
      syncStatus.state === "connected_syncing"
        ? "Syncing..."
        : syncStatus.state === "synced"
          ? "Synced"
          : syncStatus.state === "error"
            ? "Sync error"
            : syncConfigured
              ? "Offline"
              : "Sync not configured";
    const parts: string[] = [label];
    if (syncStatus.last_synced_at) {
      parts.push(`Last synced: ${formatLastSynced(syncStatus.last_synced_at)}`);
    }
    if (syncStatus.pending_changes > 0) {
      parts.push(
        `${syncStatus.pending_changes} pending change${syncStatus.pending_changes === 1 ? "" : "s"}`
      );
    }
    if (syncStatus.pending_uploads > 0) {
      parts.push(
        `${syncStatus.pending_uploads} pending upload${syncStatus.pending_uploads === 1 ? "" : "s"}`
      );
    }
    if (syncStatus.state === "error" && syncStatus.last_error) {
      parts.push(syncStatus.last_error);
    }
    return parts.join(" · ");
  });

  const syncAriaLabel = $derived.by(() => {
    if (!isTauri) return "Server direct";
    switch (syncStatus.state) {
      case "connected_syncing":
        return "Syncing";
      case "synced":
        return "Synced";
      case "error":
        return "Sync error";
      case "offline":
      default:
        return syncConfigured ? "Sync offline" : "Configure sync";
    }
  });

  const syncButtonClass = $derived.by(() => {
    if (!isTauri) return "text-overlay-0";
    switch (syncStatus.state) {
      case "connected_syncing":
        return "text-blue hover:bg-surface-0";
      case "synced":
        return "text-green hover:bg-surface-0";
      case "error":
        return "text-red hover:bg-surface-0";
      case "offline":
      default:
        return "text-overlay-0 hover:bg-surface-0 hover:text-text";
    }
  });

  function handleSyncClick() {
    if (!isTauri) return;
    if (!syncConfigured || syncStatus.state === "offline" || syncStatus.state === "error") {
      ats.selectTab("settings");
      return;
    }
    if (syncStore.syncBusy) return;
    void syncStore.triggerSyncNow();
  }

  const tabs: { id: AppTab; label: string }[] = [
    { id: "overview", label: "Overview" },
    { id: "pipeline", label: "Pipeline" },
    { id: "calendar", label: "Calendar" },
    { id: "talent_pool", label: "Talent Pool" },
    { id: "clients", label: "Clients & Jobs" },
    { id: "storage", label: "Storage" },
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
          aria-current={active ? "page" : undefined}
        >
          {#if tab.id === "overview"}
            <LayoutDashboard class="size-4" />
          {:else if tab.id === "pipeline"}
            <Kanban class="size-4" />
          {:else if tab.id === "calendar"}
            <Calendar class="size-4" />
          {:else if tab.id === "talent_pool"}
            <Users class="size-4" />
          {:else if tab.id === "storage"}
            <HardDrive class="size-4" />
          {:else}
            <Building2 class="size-4" />
          {/if}
        </button>
      {/each}
    </nav>

    <div class="mt-auto flex flex-col items-center gap-1.5 pt-3">
      {#if ats.ingesting}
        <div
          class="flex items-center justify-center rounded-md border border-blue/40 bg-blue/10 p-1.5 text-blue"
          role="status"
          aria-live="polite"
          title={ats.ingestingMessage ?? "Processing resumes..."}
          aria-label={ats.ingestingMessage ?? "Processing resumes..."}
        >
          <Loader2 class="size-4 animate-spin" />
        </div>
      {:else if ats.pendingReview}
        {@const count = ats.pendingReview.items.length}
        <button
          type="button"
          onclick={() => ats.openPendingReview()}
          class="relative cursor-pointer rounded-md border border-green/50 bg-green/15 p-1.5 text-green transition hover:bg-green/25"
          title={`${count} parsed resume${count === 1 ? "" : "s"} ready to review`}
          aria-label={`Review ${count} parsed resume${count === 1 ? "" : "s"}`}
        >
          <FileCheck2 class="size-4" />
          <span
            class="absolute -top-1.5 -right-1.5 flex min-w-4 items-center justify-center rounded-full bg-green px-1 text-[0.5625rem] font-bold leading-4 text-on-accent"
          >
            {count}
          </span>
        </button>
      {/if}
      {#if isTauri}
        <button
          type="button"
          onclick={handleSyncClick}
          disabled={syncStore.syncBusy}
          class={`cursor-pointer rounded p-1.5 transition disabled:cursor-not-allowed disabled:opacity-60 ${syncButtonClass}`}
          title={syncTooltip}
          aria-label={syncAriaLabel}
        >
          {#if syncStatus.state === "connected_syncing"}
            <RefreshCw class="size-4 animate-spin" />
          {:else if syncStatus.state === "synced"}
            <CloudCheck class="size-4" />
          {:else if syncStatus.state === "error"}
            <CloudAlert class="size-4" />
          {:else}
            <CloudOff class="size-4" />
          {/if}
        </button>
      {:else}
        <div
          class="flex items-center justify-center rounded p-1.5 text-overlay-0"
          role="status"
          title={syncTooltip}
          aria-label={syncAriaLabel}
        >
          <Cloud class="size-4" />
        </div>
      {/if}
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
        aria-current={ats.currentTab === "settings" ? "page" : undefined}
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
            aria-current={active ? "page" : undefined}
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
            {:else if tab.id === "storage"}
              <HardDrive class="size-3.5 shrink-0" />
            {:else}
              <Building2 class="size-3.5 shrink-0" />
            {/if}
            <span class="truncate">{tab.label}</span>
          </button>
        {/each}
      </nav>
    </div>

    <!-- Ingest Status -->
    {#if ats.ingesting}
      <div
        class="mx-3 mb-2 rounded-md border border-blue/40 bg-blue/10 p-2.5"
        role="status"
        aria-live="polite"
      >
        <div class="flex items-center gap-2">
          <Loader2 class="size-3.5 shrink-0 animate-spin text-blue" />
          <div class="min-w-0">
            <div class="truncate text-[0.6875rem] font-semibold text-text">
              {ats.ingestingMessage ?? "Processing resumes..."}
            </div>
            <div class="truncate text-[0.625rem] text-subtext-0">
              Running in background
            </div>
          </div>
        </div>
        <div class="mt-2 h-1 w-full overflow-hidden rounded-full bg-surface-0">
          <div class="h-full w-1/2 animate-pulse rounded-full bg-blue"></div>
        </div>
      </div>
    {:else if ats.pendingReview}
      {@const count = ats.pendingReview.items.length}
      <div class="mx-3 mb-2 flex items-center gap-1 rounded-md border border-green/40 bg-green/10 p-1.5">
        <button
          type="button"
          onclick={() => ats.openPendingReview()}
          class="flex min-w-0 flex-1 cursor-pointer items-center gap-2 rounded p-1 text-left transition hover:bg-green/15"
        >
          <FileCheck2 class="size-4 shrink-0 text-green" />
          <div class="min-w-0">
            <div class="truncate text-[0.6875rem] font-semibold text-text">
              {count} resume{count === 1 ? "" : "s"} ready
            </div>
            <div class="truncate text-[0.625rem] text-subtext-0">
              Click to review &amp; import
            </div>
          </div>
        </button>
        <button
          type="button"
          onclick={() => ats.dismissPendingReview()}
          class="cursor-pointer rounded p-1 text-overlay-0 transition hover:bg-surface-0 hover:text-text"
          title="Dismiss parsed resumes"
          aria-label="Dismiss parsed resumes"
        >
          <X class="size-3.5" />
        </button>
      </div>
    {/if}

    <!-- Sidebar Footer: Settings & Sync Status -->
    <div class="flex items-center gap-1.5 border-t border-surface-0 p-3">
      <button
        type="button"
        onclick={() => ats.selectTab("settings")}
        aria-current={ats.currentTab === "settings" ? "page" : undefined}
        class={`inline-flex min-w-0 flex-1 cursor-pointer items-center gap-2 rounded-md border px-2.5 py-1.5 text-left text-xs transition ${
          ats.currentTab === "settings"
            ? "border-blue bg-surface-1 font-semibold text-rosewater"
            : "border-transparent text-subtext-0 hover:border-surface-0 hover:bg-base hover:text-text"
        }`}
      >
        <Settings class="size-3.5 shrink-0" />
        <span class="truncate">Settings</span>
      </button>
      {#if isTauri}
        <button
          type="button"
          onclick={handleSyncClick}
          disabled={syncStore.syncBusy}
          class={`shrink-0 cursor-pointer rounded-md p-1.5 transition disabled:cursor-not-allowed disabled:opacity-60 ${syncButtonClass}`}
          title={syncTooltip}
          aria-label={syncAriaLabel}
        >
          {#if syncStatus.state === "connected_syncing"}
            <RefreshCw class="size-4 animate-spin" />
          {:else if syncStatus.state === "synced"}
            <CloudCheck class="size-4" />
          {:else if syncStatus.state === "error"}
            <CloudAlert class="size-4" />
          {:else}
            <CloudOff class="size-4" />
          {/if}
        </button>
      {:else}
        <div
          class="flex shrink-0 items-center justify-center rounded-md p-1.5 text-overlay-0"
          role="status"
          title={syncTooltip}
          aria-label={syncAriaLabel}
        >
          <Cloud class="size-4" />
        </div>
      {/if}
    </div>
  </aside>
{/if}
