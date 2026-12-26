<script lang="ts">
  import { onMount, untrack } from "svelte";
  import { Loader2, RefreshCw, ShieldCheck } from "@lucide/svelte";
  import {
    isTauri,
    type BulkFileAction,
    type BulkFileRef,
    type FileKind,
    type StorageAuditReport,
    type StorageItem,
    type StorageRepairEntry,
  } from "../lib/api";
  import { ats, syncStore } from "../lib/state.svelte";
  import StorageAuditBanners from "./storage/StorageAuditBanners.svelte";
  import StorageBulkBar from "./storage/StorageBulkBar.svelte";
  import StorageFiltersBar from "./storage/StorageFiltersBar.svelte";
  import StorageModals from "./storage/StorageModals.svelte";
  import StorageSummaryBar from "./storage/StorageSummaryBar.svelte";
  import StorageTable from "./storage/StorageTable.svelte";
  import {
    itemKey,
    LOCATION_ORDER,
    parseUtcTimestamp,
    type KindFilter,
    type LocationFilter,
    type SortKey,
  } from "./storage/utils";

  let locationFilter = $state<LocationFilter>("all");
  let kindFilter = $state<KindFilter>("all");
  let searchQuery = $state("");
  let sortKey = $state<SortKey>("uploaded_at");
  let sortDir = $state<"asc" | "desc">("desc");
  let selectedKeys = $state<Set<string>>(new Set());
  let activeAction = $state<BulkFileAction | null>(null);
  let pendingBulkAction = $state<"remove_local" | "remove_remote" | null>(null);
  let showResultBanner = $state(false);
  let showRepairModal = $state(false);
  let deleteOrphans = $state(false);

  onMount(() => {
    void syncStore.loadStorage();
  });

  const filteredItems = $derived.by(() => {
    const q = searchQuery.trim().toLowerCase();
    const items = syncStore.storageItems.filter((item) => {
      if (locationFilter === "has_local" && !item.has_local) return false;
      if (locationFilter === "has_remote" && !item.has_remote) return false;
      if (
        locationFilter !== "all" &&
        locationFilter !== "has_local" &&
        locationFilter !== "has_remote" &&
        item.location !== locationFilter
      ) {
        return false;
      }
      if (kindFilter !== "all" && item.kind !== kindFilter) return false;
      if (
        q &&
        !item.file_name.toLowerCase().includes(q) &&
        !item.parent_label.toLowerCase().includes(q)
      ) {
        return false;
      }
      return true;
    });

    const dir = sortDir === "asc" ? 1 : -1;
    return [...items].sort((a, b) => {
      if (sortKey === "file_size") {
        return (a.file_size - b.file_size) * dir;
      }
      if (sortKey === "location") {
        const diff = LOCATION_ORDER[a.location] - LOCATION_ORDER[b.location];
        return (diff !== 0 ? diff : a.file_name.localeCompare(b.file_name)) * dir;
      }
      const ta = parseUtcTimestamp(a.uploaded_at);
      const tb = parseUtcTimestamp(b.uploaded_at);
      return ((ta ?? 0) - (tb ?? 0)) * dir;
    });
  });

  const filteredKeySet = $derived(new Set(filteredItems.map(itemKey)));

  const selectedItems = $derived(
    filteredItems.filter((item) => selectedKeys.has(itemKey(item)))
  );

  const selectedCount = $derived(selectedItems.length);
  const allFilteredSelected = $derived(
    filteredItems.length > 0 && selectedCount === filteredItems.length
  );
  const someFilteredSelected = $derived(
    selectedCount > 0 && selectedCount < filteredItems.length
  );

  const summary = $derived.by(() => {
    if (syncStore.storageSummary) return syncStore.storageSummary;
    let local_bytes = 0;
    let server_bytes = 0;
    let local_only_count = 0;
    let server_only_count = 0;
    let both_count = 0;
    let pending_count = 0;
    for (const item of syncStore.storageItems) {
      if (item.has_local) local_bytes += item.file_size;
      if (item.has_remote) server_bytes += item.file_size;
      if (item.location === "local") local_only_count += 1;
      else if (item.location === "server") server_only_count += 1;
      else if (item.location === "both") both_count += 1;
      else if (item.location === "pending") pending_count += 1;
    }
    return {
      local_bytes,
      server_bytes,
      local_only_count,
      server_only_count,
      both_count,
      pending_count,
      total_count: syncStore.storageItems.length,
    };
  });

  const localOnlySelectedCount = $derived(
    selectedItems.filter((i) => i.has_local && !i.has_remote).length
  );
  const serverOnlySelectedCount = $derived(
    selectedItems.filter((i) => i.has_remote && !i.has_local).length
  );

  const bulkResult = $derived(showResultBanner ? syncStore.lastBulkResult : null);

  const fileNameByKey = $derived.by(() => {
    const map = new Map<string, string>();
    for (const item of syncStore.storageItems) {
      map.set(itemKey(item), item.file_name);
    }
    return map;
  });

  function resolveFileName(kind: FileKind, id: string): string {
    return fileNameByKey.get(`${kind}:${id}`) ?? id;
  }

  const auditReports = $derived.by(() => {
    const reports: { scope: "local" | "server"; label: string; report: StorageAuditReport }[] = [];
    if (syncStore.localAudit) {
      reports.push({ scope: "local", label: "Local", report: syncStore.localAudit });
    }
    if (syncStore.serverAudit) {
      reports.push({ scope: "server", label: "Server", report: syncStore.serverAudit });
    }
    return reports;
  });

  const auditHasIssues = $derived(
    auditReports.some(
      ({ report }) =>
        report.missing_count > 0 || report.mismatch_count > 0 || report.orphaned_count > 0
    )
  );

  const localRepairableCount = $derived(
    (syncStore.localAudit?.missing_count ?? 0) + (syncStore.localAudit?.mismatch_count ?? 0)
  );
  const serverRepairableCount = $derived(
    (syncStore.serverAudit?.missing_count ?? 0) + (syncStore.serverAudit?.mismatch_count ?? 0)
  );
  const orphanedCount = $derived(
    isTauri
      ? (syncStore.localAudit?.orphaned_count ?? 0) + (syncStore.serverAudit?.orphaned_count ?? 0)
      : (syncStore.serverAudit?.orphaned_count ?? 0)
  );

  const repairReport = $derived(syncStore.lastRepairReport);
  const repairEntries = $derived.by(() => {
    if (!repairReport) return [] as StorageRepairEntry[];
    return [
      ...repairReport.failed,
      ...repairReport.unrepairable,
      ...repairReport.skipped,
      ...repairReport.repaired,
    ];
  });

  function clearAuditReports() {
    syncStore.localAudit = null;
    syncStore.serverAudit = null;
  }

  function openRepairModal() {
    deleteOrphans = false;
    showRepairModal = true;
  }

  function closeRepairModal() {
    showRepairModal = false;
  }

  function confirmRepair() {
    const shouldDeleteOrphans = deleteOrphans;
    showRepairModal = false;
    const localHasIssues =
      syncStore.localAudit != null &&
      (syncStore.localAudit.missing_count > 0 ||
        syncStore.localAudit.mismatch_count > 0 ||
        syncStore.localAudit.orphaned_count > 0);
    const serverHasIssues =
      syncStore.serverAudit != null &&
      (syncStore.serverAudit.missing_count > 0 ||
        syncStore.serverAudit.mismatch_count > 0 ||
        syncStore.serverAudit.orphaned_count > 0);
    let scope: "local" | "server" | "both" = "server";
    if (isTauri) {
      if (localHasIssues && serverHasIssues) scope = "both";
      else if (localHasIssues) scope = "local";
      else if (serverHasIssues) scope = "server";
      else scope = "both";
    }
    void syncStore.runStorageRepair({
      scope,
      deleteOrphans: shouldDeleteOrphans,
    });
  }

  function clearRepairReport() {
    syncStore.lastRepairReport = null;
  }

  // Drop stale selections whenever items reload.
  $effect(() => {
    const validKeys = new Set(syncStore.storageItems.map(itemKey));
    const current = untrack(() => selectedKeys);
    let changed = false;
    const next = new Set<string>();
    for (const key of current) {
      if (validKeys.has(key)) next.add(key);
      else changed = true;
    }
    if (changed) selectedKeys = next;
  });

  function toggleRow(item: StorageItem) {
    const key = itemKey(item);
    const next = new Set(selectedKeys);
    if (next.has(key)) next.delete(key);
    else next.add(key);
    selectedKeys = next;
  }

  function toggleSelectAll() {
    const next = new Set(selectedKeys);
    if (allFilteredSelected) {
      for (const key of filteredKeySet) next.delete(key);
    } else {
      for (const key of filteredKeySet) next.add(key);
    }
    selectedKeys = next;
  }

  function clearSelection() {
    selectedKeys = new Set();
  }

  function toggleSortDir() {
    sortDir = sortDir === "asc" ? "desc" : "asc";
  }

  function setLocationFromCard(loc: LocationFilter) {
    locationFilter = locationFilter === loc ? "all" : loc;
  }

  function requestBulkAction(action: "remove_local" | "remove_remote") {
    if (selectedItems.length === 0 || syncStore.syncBusy) return;
    pendingBulkAction = action;
  }

  function closeBulkConfirmModal() {
    pendingBulkAction = null;
  }

  function confirmBulkAction() {
    const action = pendingBulkAction;
    pendingBulkAction = null;
    if (action) void runBulk(action);
  }

  async function runBulk(action: BulkFileAction) {
    if (selectedItems.length === 0 || syncStore.syncBusy) return;
    const refs: BulkFileRef[] = selectedItems.map((i) => ({ kind: i.kind, id: i.id }));
    activeAction = action;
    try {
      const res = await syncStore.runBulkFileAction(action, refs);
      if (res) {
        showResultBanner = true;
        const keepKeys = new Set<string>();
        for (const f of res.failed) keepKeys.add(`${f.kind}:${f.id}`);
        for (const s of res.skipped) keepKeys.add(`${s.kind}:${s.id}`);
        selectedKeys = keepKeys;
      }
    } finally {
      activeAction = null;
    }
  }

  function openParent(item: StorageItem) {
    if (item.kind === "resume") {
      ats.selectTab("talent_pool");
      void ats.openCandidateTab(item.parent_id, { focus: true });
    } else {
      ats.selectTab("clients");
      void ats.openJobTab(item.parent_id, { focus: true });
    }
  }
</script>

<div class="flex flex-1 flex-col overflow-hidden bg-base">
  <!-- Header -->
  <div class="flex shrink-0 items-center justify-between gap-4 border-b border-surface-0 px-6 py-4">
    <div>
      <h1 class="text-base font-bold text-text">Storage</h1>
      <p class="mt-0.5 text-xs text-subtext-0">
        {#if isTauri}
          Inspect where resumes and job attachments live across this device and your server.
        {:else}
          Inspect resumes and job attachments stored on your server and desktop copies.
        {/if}
      </p>
    </div>

    <div class="flex shrink-0 items-center gap-2">
      <button
        type="button"
        disabled={syncStore.auditingStorage || syncStore.syncBusy}
        onclick={() => void syncStore.runStorageAudit(isTauri ? "both" : "server")}
        class="inline-flex cursor-pointer items-center gap-1.5 rounded-md border border-surface-1 bg-mantle px-3 py-1.5 text-xs font-medium text-text transition hover:border-blue hover:text-blue disabled:cursor-not-allowed disabled:opacity-60"
      >
        {#if syncStore.auditingStorage}
          <Loader2 class="size-3.5 animate-spin" />
        {:else}
          <ShieldCheck class="size-3.5" />
        {/if}
        <span>Verify Disk</span>
      </button>

      <button
        type="button"
        disabled={syncStore.loadingStorage || syncStore.syncBusy}
        onclick={() => void syncStore.loadStorage()}
        class="inline-flex cursor-pointer items-center gap-1.5 rounded-md border border-surface-1 bg-mantle px-3 py-1.5 text-xs font-medium text-text transition hover:border-blue hover:text-blue disabled:cursor-not-allowed disabled:opacity-60"
      >
        <RefreshCw class={`size-3.5 ${syncStore.loadingStorage ? "animate-spin" : ""}`} />
        <span>Refresh</span>
      </button>
    </div>
  </div>

  <!-- Body -->
  <div class="flex min-h-0 flex-1 flex-col gap-4 overflow-y-auto p-6">
    <StorageSummaryBar {summary} {locationFilter} onToggleLocation={setLocationFromCard} />

    <StorageFiltersBar
      bind:locationFilter
      bind:kindFilter
      bind:searchQuery
      bind:sortKey
      {sortDir}
      filteredCount={filteredItems.length}
      totalCount={syncStore.storageItems.length}
      onToggleSortDir={toggleSortDir}
    />

    <StorageBulkBar
      {selectedCount}
      {localOnlySelectedCount}
      {serverOnlySelectedCount}
      syncBusy={syncStore.syncBusy}
      {activeAction}
      {bulkResult}
      {resolveFileName}
      onClearSelection={clearSelection}
      onRunBulk={(action) => void runBulk(action)}
      onRequestBulkAction={requestBulkAction}
      onDismissResult={() => (showResultBanner = false)}
    />

    <StorageAuditBanners
      {auditReports}
      {auditHasIssues}
      {orphanedCount}
      repairingStorage={syncStore.repairingStorage}
      auditingStorage={syncStore.auditingStorage}
      syncBusy={syncStore.syncBusy}
      {repairReport}
      {repairEntries}
      onOpenRepairModal={openRepairModal}
      onClearAuditReports={clearAuditReports}
      onClearRepairReport={clearRepairReport}
    />

    <StorageTable
      items={filteredItems}
      totalCount={syncStore.storageItems.length}
      loadingStorage={syncStore.loadingStorage}
      {selectedKeys}
      {allFilteredSelected}
      {someFilteredSelected}
      onToggleSelectAll={toggleSelectAll}
      onToggleRow={toggleRow}
      onOpenParent={openParent}
    />
  </div>
</div>

<StorageModals
  {showRepairModal}
  bind:deleteOrphans
  {localRepairableCount}
  {serverRepairableCount}
  {orphanedCount}
  {pendingBulkAction}
  {selectedCount}
  {localOnlySelectedCount}
  {serverOnlySelectedCount}
  onCloseRepairModal={closeRepairModal}
  onConfirmRepair={confirmRepair}
  onCloseBulkConfirmModal={closeBulkConfirmModal}
  onConfirmBulkAction={confirmBulkAction}
/>
