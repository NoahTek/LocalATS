<script lang="ts">
  import { onMount, untrack } from "svelte";
  import {
    AlertTriangle,
    ArrowDown,
    ArrowUp,
    BriefcaseBusiness,
    CheckCircle2,
    Cloud,
    CloudDownload,
    CloudUpload,
    Database,
    FileText,
    HardDrive,
    Loader2,
    Paperclip,
    RefreshCw,
    Search,
    Server,
    ShieldCheck,
    Trash2,
    User,
    Wrench,
    X,
  } from "@lucide/svelte";
  import {
    isTauri,
    type BulkFileAction,
    type BulkFileRef,
    type FileKind,
    type StorageAuditReport,
    type StorageAuditStatus,
    type StorageItem,
    type StorageLocation,
    type StorageRepairEntry,
  } from "../lib/api";
  import { ats, syncStore } from "../lib/state.svelte";
  import Modal from "./Modal.svelte";
  import Select from "./Select.svelte";

  type LocationFilter = "all" | "has_local" | "has_remote" | StorageLocation;
  type KindFilter = "all" | FileKind;
  type SortKey = "uploaded_at" | "file_size" | "location";

  const LOCATION_ORDER: Record<StorageLocation, number> = {
    pending: 0,
    local: 1,
    both: 2,
    server: 3,
  };

  const LOCATION_BADGES: Record<StorageLocation, { label: string; badgeClass: string }[]> = {
    local: [
      {
        label: "Local",
        badgeClass: "bg-blue/15 text-blue border border-blue/30",
      },
    ],
    server: [
      {
        label: "Server",
        badgeClass: "bg-mauve/15 text-mauve border border-mauve/30",
      },
    ],
    both: [
      {
        label: "Local",
        badgeClass: "bg-blue/15 text-blue border border-blue/30",
      },
      {
        label: "Server",
        badgeClass: "bg-mauve/15 text-mauve border border-mauve/30",
      },
    ],
    pending: [
      {
        label: "Pending",
        badgeClass: "bg-yellow/15 text-yellow border border-yellow/30",
      },
    ],
  };

  const LOCATION_FILTERS: { value: LocationFilter; label: string }[] = [
    { value: "all", label: "All" },
    { value: "has_local", label: "Local" },
    { value: "has_remote", label: "Server" },
    { value: "both", label: "Both" },
    { value: "pending", label: "Pending" },
  ];

  const AUDIT_STATUS_LABELS: Record<StorageAuditStatus, { label: string; badgeClass: string }> = {
    present: {
      label: "OK",
      badgeClass: "bg-green/15 text-green border border-green/30",
    },
    missing: {
      label: "Missing",
      badgeClass: "bg-red/15 text-red border border-red/30",
    },
    size_mismatch: {
      label: "Size mismatch",
      badgeClass: "bg-yellow/15 text-yellow border border-yellow/30",
    },
    sha256_mismatch: {
      label: "Hash mismatch",
      badgeClass: "bg-red/15 text-red border border-red/30",
    },
  };

  const KIND_FILTERS: { value: KindFilter; label: string }[] = [
    { value: "all", label: "All types" },
    { value: "resume", label: "Resume" },
    { value: "job_attachment", label: "Job attachment" },
  ];

  const SORT_OPTIONS: { value: SortKey; label: string }[] = [
    { value: "uploaded_at", label: "Uploaded date" },
    { value: "file_size", label: "Size" },
    { value: "location", label: "Storage" },
  ];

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
  let selectAllEl = $state<HTMLInputElement | null>(null);

  function itemKey(item: Pick<StorageItem, "kind" | "id">): string {
    return `${item.kind}:${item.id}`;
  }

  function parseUtcTimestamp(raw: string): number {
    const trimmed = raw.trim();
    if (!trimmed) return 0;
    const normalized =
      /^\d{4}-\d{2}-\d{2} \d{2}:\d{2}:\d{2}/.test(trimmed) &&
      !/(Z|[+-]\d{2}:?\d{2})$/i.test(trimmed)
        ? `${trimmed.replace(" ", "T")}Z`
        : trimmed;
    return Date.parse(normalized) || 0;
  }

  function formatUploadedDate(raw: string): string {
    const ts = parseUtcTimestamp(raw);
    if (!ts) return raw.trim() || "—";
    try {
      return new Date(ts).toLocaleDateString(undefined, {
        month: "short",
        day: "numeric",
        year: "numeric",
      });
    } catch {
      return raw.trim() || "—";
    }
  }

  function formatBytes(bytes: number): string {
    if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
    if (bytes < 1024) return `${bytes} B`;
    const units = ["KB", "MB", "GB", "TB"];
    let value = bytes / 1024;
    let unitIdx = 0;
    while (value >= 1024 && unitIdx < units.length - 1) {
      value /= 1024;
      unitIdx += 1;
    }
    return `${value >= 10 ? value.toFixed(1).replace(/\.0$/, "") : value.toFixed(2).replace(/\.?0+$/, "")} ${units[unitIdx]}`;
  }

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
      return (ta - tb) * dir;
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

  $effect(() => {
    if (selectAllEl) {
      selectAllEl.indeterminate = someFilteredSelected;
    }
  });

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
    if (allFilteredSelected) {
      const next = new Set(selectedKeys);
      for (const key of filteredKeySet) next.delete(key);
      selectedKeys = next;
    } else {
      const next = new Set(selectedKeys);
      for (const key of filteredKeySet) next.add(key);
      selectedKeys = next;
    }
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

  const desktopOnlyTooltip = isTauri
    ? undefined
    : "Available only in the LocalATS desktop app";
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
    <!-- Summary Bar -->
    <div class="grid grid-cols-2 gap-3 lg:grid-cols-6">
      {#if isTauri}
        <div class="flex items-center gap-3 rounded-lg border border-surface-0 bg-mantle px-3.5 py-3">
          <div class="flex h-8 w-8 shrink-0 items-center justify-center rounded-md bg-blue/15 text-blue">
            <HardDrive class="size-4" />
          </div>
          <div class="min-w-0">
            <div class="truncate text-[0.6875rem] font-medium text-overlay-0">Local disk used</div>
            <div class="text-sm font-bold text-text">{formatBytes(summary.local_bytes)}</div>
          </div>
        </div>

        <div class="flex items-center gap-3 rounded-lg border border-surface-0 bg-mantle px-3.5 py-3">
          <div class="flex h-8 w-8 shrink-0 items-center justify-center rounded-md bg-mauve/15 text-mauve">
            <Server class="size-4" />
          </div>
          <div class="min-w-0">
            <div class="truncate text-[0.6875rem] font-medium text-overlay-0">Server used</div>
            <div class="text-sm font-bold text-text">{formatBytes(summary.server_bytes)}</div>
          </div>
        </div>
      {:else}
        <div class="flex items-center gap-3 rounded-lg border border-surface-0 bg-mantle px-3.5 py-3">
          <div class="flex h-8 w-8 shrink-0 items-center justify-center rounded-md bg-mauve/15 text-mauve">
            <Server class="size-4" />
          </div>
          <div class="min-w-0">
            <div class="truncate text-[0.6875rem] font-medium text-overlay-0">Server used</div>
            <div class="text-sm font-bold text-text">{formatBytes(summary.server_bytes)}</div>
          </div>
        </div>

        <div class="flex items-center gap-3 rounded-lg border border-surface-0 bg-mantle px-3.5 py-3">
          <div class="flex h-8 w-8 shrink-0 items-center justify-center rounded-md bg-blue/15 text-blue">
            <HardDrive class="size-4" />
          </div>
          <div class="min-w-0">
            <div class="truncate text-[0.6875rem] font-medium text-overlay-0">Desktop copies</div>
            <div class="text-sm font-bold text-text">{formatBytes(summary.local_bytes)}</div>
          </div>
        </div>
      {/if}

      <button
        type="button"
        onclick={() => setLocationFromCard("local")}
        aria-pressed={locationFilter === "local"}
        class={`flex cursor-pointer flex-col items-start rounded-lg border px-3.5 py-2.5 text-left transition ${
          locationFilter === "local"
            ? "border-blue bg-blue/10 ring-2 ring-blue/40"
            : "border-surface-0 bg-mantle hover:border-surface-1"
        }`}
      >
        <span class="text-[0.6875rem] font-medium text-overlay-0">Local only</span>
        <span class="mt-0.5 text-sm font-bold text-blue">{summary.local_only_count}</span>
      </button>

      <button
        type="button"
        onclick={() => setLocationFromCard("both")}
        aria-pressed={locationFilter === "both"}
        class={`flex cursor-pointer flex-col items-start rounded-lg border px-3.5 py-2.5 text-left transition ${
          locationFilter === "both"
            ? "border-green bg-green/10 ring-2 ring-green/40"
            : "border-surface-0 bg-mantle hover:border-surface-1"
        }`}
      >
        <span class="text-[0.6875rem] font-medium text-overlay-0">Both</span>
        <span class="mt-0.5 text-sm font-bold text-green">{summary.both_count}</span>
      </button>

      <button
        type="button"
        onclick={() => setLocationFromCard("server")}
        aria-pressed={locationFilter === "server"}
        class={`flex cursor-pointer flex-col items-start rounded-lg border px-3.5 py-2.5 text-left transition ${
          locationFilter === "server"
            ? "border-mauve bg-mauve/10 ring-2 ring-mauve/40"
            : "border-surface-0 bg-mantle hover:border-surface-1"
        }`}
      >
        <span class="text-[0.6875rem] font-medium text-overlay-0">Server only</span>
        <span class="mt-0.5 text-sm font-bold text-mauve">{summary.server_only_count}</span>
      </button>

      <button
        type="button"
        onclick={() => setLocationFromCard("pending")}
        aria-pressed={locationFilter === "pending"}
        class={`flex cursor-pointer flex-col items-start rounded-lg border px-3.5 py-2.5 text-left transition ${
          locationFilter === "pending"
            ? "border-yellow bg-yellow/10 ring-2 ring-yellow/40"
            : "border-surface-0 bg-mantle hover:border-surface-1"
        }`}
      >
        <span class="text-[0.6875rem] font-medium text-overlay-0">Pending upload</span>
        <span class="mt-0.5 text-sm font-bold text-yellow">{summary.pending_count}</span>
      </button>
    </div>

    <!-- Filters & Sorting -->
    <div class="flex flex-wrap items-center justify-between gap-3">
      <div class="flex flex-wrap items-center gap-2">
        <div class="inline-flex items-center rounded-md border border-surface-0 bg-mantle p-0.5">
          {#each LOCATION_FILTERS as f (f.value)}
            <button
              type="button"
              onclick={() => (locationFilter = f.value)}
              class={`cursor-pointer rounded px-2.5 py-1 text-xs font-medium transition ${
                locationFilter === f.value
                  ? "bg-surface-0 text-text shadow-xs"
                  : "text-subtext-0 hover:text-text"
              }`}
            >
              {f.label}
            </button>
          {/each}
        </div>

        {#if locationFilter === "local" || locationFilter === "server"}
          <button
            type="button"
            onclick={() => (locationFilter = "all")}
            aria-label={`Clear ${locationFilter === "local" ? "Local only" : "Server only"} filter`}
            class={`inline-flex cursor-pointer items-center gap-1 rounded-md border px-2 py-1 text-xs font-medium transition ${
              locationFilter === "local"
                ? "border-blue/40 bg-blue/10 text-blue hover:bg-blue/20"
                : "border-mauve/40 bg-mauve/10 text-mauve hover:bg-mauve/20"
            }`}
          >
            <span>{locationFilter === "local" ? "Local only" : "Server only"}</span>
            <X class="size-3" />
          </button>
        {/if}

        <Select
          ariaLabel="Filter by file type"
          bind:value={kindFilter}
          options={KIND_FILTERS}
          class="w-36"
        />

        <div class="relative flex items-center">
          <Search class="pointer-events-none absolute left-2.5 size-3.5 text-overlay-0" />
          <input
            type="text"
            bind:value={searchQuery}
            placeholder="Search files or parent..."
            aria-label="Search files by name or parent"
            class="h-[30px] w-48 rounded-md border border-surface-0 bg-mantle pl-8 pr-7 text-xs text-text placeholder:text-overlay-0 focus:border-blue focus:outline-none sm:w-56"
          />
          {#if searchQuery}
            <button
              type="button"
              aria-label="Clear search"
              onclick={() => (searchQuery = "")}
              class="absolute right-2 cursor-pointer text-overlay-0 hover:text-text"
            >
              <X class="size-3" />
            </button>
          {/if}
        </div>
      </div>

      <div class="flex items-center gap-2">
        <span class="text-xs text-overlay-0">
          {filteredItems.length} of {syncStore.storageItems.length} files
        </span>

        <div class="flex items-center gap-1.5 text-xs text-subtext-0">
          <span>Sort</span>
          <Select
            ariaLabel="Sort files"
            bind:value={sortKey}
            options={SORT_OPTIONS}
            class="w-36"
          />
        </div>

        <button
          type="button"
          onclick={toggleSortDir}
          title={sortDir === "asc" ? "Ascending order" : "Descending order"}
          aria-label={`Sort direction: ${sortDir === "asc" ? "ascending" : "descending"}`}
          class="inline-flex h-[30px] w-[30px] cursor-pointer items-center justify-center rounded-md border border-surface-0 bg-mantle text-subtext-1 transition hover:border-blue hover:text-blue"
        >
          {#if sortDir === "asc"}
            <ArrowUp class="size-3.5" />
          {:else}
            <ArrowDown class="size-3.5" />
          {/if}
        </button>
      </div>
    </div>

    <!-- Bulk Action Bar -->
    {#if selectedCount > 0}
      <div class="flex flex-col gap-2 rounded-lg border border-blue/40 bg-mantle px-4 py-2.5">
        <div class="flex flex-wrap items-center justify-between gap-2">
          <div class="flex items-center gap-2">
            <span class="rounded bg-blue/15 px-2 py-0.5 text-xs font-semibold text-blue">
              {selectedCount} selected
            </span>
            <button
              type="button"
              onclick={clearSelection}
              class="inline-flex cursor-pointer items-center gap-1 text-xs text-subtext-0 hover:text-text"
            >
              <X class="size-3" />
              <span>Clear</span>
            </button>
          </div>

          <div class="flex flex-wrap items-center gap-1.5">
            <button
              type="button"
              disabled={!isTauri || syncStore.syncBusy}
              title={desktopOnlyTooltip ?? "Upload selected local files to server"}
              onclick={() => void runBulk("backup")}
              class="inline-flex cursor-pointer items-center gap-1.5 rounded-md border border-surface-1 bg-base px-2.5 py-1.5 text-xs font-medium text-text transition hover:border-green hover:text-green disabled:cursor-not-allowed disabled:opacity-50"
            >
              {#if activeAction === "backup"}
                <Loader2 class="size-3.5 animate-spin" />
              {:else}
                <CloudUpload class="size-3.5" />
              {/if}
              <span>Back up to server</span>
            </button>

            <button
              type="button"
              disabled={!isTauri || syncStore.syncBusy}
              title={desktopOnlyTooltip ?? "Download selected server files to this device"}
              onclick={() => void runBulk("download")}
              class="inline-flex cursor-pointer items-center gap-1.5 rounded-md border border-surface-1 bg-base px-2.5 py-1.5 text-xs font-medium text-text transition hover:border-blue hover:text-blue disabled:cursor-not-allowed disabled:opacity-50"
            >
              {#if activeAction === "download"}
                <Loader2 class="size-3.5 animate-spin" />
              {:else}
                <CloudDownload class="size-3.5" />
              {/if}
              <span>Download locally</span>
            </button>

            <button
              type="button"
              disabled={!isTauri || syncStore.syncBusy}
              title={desktopOnlyTooltip ??
                "Remove local copies that are safely stored on the server"}
              onclick={() => requestBulkAction("remove_local")}
              class="inline-flex cursor-pointer items-center gap-1.5 rounded-md border border-surface-1 bg-base px-2.5 py-1.5 text-xs font-medium text-text transition hover:border-yellow hover:text-yellow disabled:cursor-not-allowed disabled:opacity-50"
            >
              {#if activeAction === "remove_local"}
                <Loader2 class="size-3.5 animate-spin" />
              {:else}
                <Trash2 class="size-3.5" />
              {/if}
              <span>Remove local copy</span>
            </button>

            <button
              type="button"
              disabled={syncStore.syncBusy}
              title="Remove server copies that still exist locally (last-copy files are protected)"
              onclick={() => requestBulkAction("remove_remote")}
              class="inline-flex cursor-pointer items-center gap-1.5 rounded-md border border-red/40 bg-red/10 px-2.5 py-1.5 text-xs font-medium text-red transition hover:bg-red/20 disabled:cursor-not-allowed disabled:opacity-50"
            >
              {#if activeAction === "remove_remote"}
                <Loader2 class="size-3.5 animate-spin" />
              {:else}
                <Cloud class="size-3.5" />
              {/if}
              <span>Remove from server</span>
            </button>
          </div>
        </div>

        {#if localOnlySelectedCount > 0 || serverOnlySelectedCount > 0}
          <div class="flex items-center gap-1.5 text-[0.6875rem] text-yellow">
            <AlertTriangle class="size-3 shrink-0" />
            <span>
              Last-copy safety is enforced:
              {#if localOnlySelectedCount > 0}
                {localOnlySelectedCount} local-only file{localOnlySelectedCount === 1 ? "" : "s"} cannot have local copy removed.
              {/if}
              {#if serverOnlySelectedCount > 0}
                {serverOnlySelectedCount} server-only file{serverOnlySelectedCount === 1 ? "" : "s"} cannot be removed from server.
              {/if}
            </span>
          </div>
        {/if}
      </div>
    {/if}

    <!-- Last Bulk Result Summary -->
    {#if bulkResult}
      {@const okCount = bulkResult.succeeded.length}
      {@const skipCount = bulkResult.skipped.length}
      {@const failCount = bulkResult.failed.length}
      <div
        class={`rounded-lg border px-4 py-2.5 text-xs ${
          failCount > 0
            ? "border-red/40 bg-red/10 text-red"
            : skipCount > 0
              ? "border-yellow/40 bg-yellow/10 text-yellow"
              : "border-green/40 bg-green/10 text-green"
        }`}
      >
        <div class="flex items-center justify-between gap-2">
          <div class="flex items-center gap-2 font-medium">
            {#if failCount > 0}
              <AlertTriangle class="size-4 shrink-0" />
            {:else}
              <CheckCircle2 class="size-4 shrink-0" />
            {/if}
            <span>
              {okCount} succeeded, {skipCount} skipped, {failCount} failed
            </span>
          </div>
          <button
            type="button"
            aria-label="Dismiss result summary"
            onclick={() => (showResultBanner = false)}
            class="cursor-pointer rounded p-0.5 opacity-80 hover:opacity-100"
          >
            <X class="size-3.5" />
          </button>
        </div>

        {#if bulkResult.skipped.length > 0 || bulkResult.failed.length > 0}
          <ul class="mt-2 space-y-1 text-[0.6875rem] text-subtext-1">
            {#each bulkResult.skipped as skip (`skip:${skip.kind}:${skip.id}`)}
              <li>
                Skipped <span class="font-medium text-text">{resolveFileName(skip.kind, skip.id)}</span>: {skip.reason}
              </li>
            {/each}
            {#each bulkResult.failed as fail (`fail:${fail.kind}:${fail.id}`)}
              <li class="text-red">
                Failed <span class="font-medium">{resolveFileName(fail.kind, fail.id)}</span>: {fail.error}
              </li>
            {/each}
          </ul>
        {/if}
      </div>
    {/if}

    <!-- Disk Audit Results -->
    {#if auditReports.length > 0}
      <div
        class={`rounded-lg border px-4 py-3 text-xs ${
          auditHasIssues
            ? "border-yellow/40 bg-yellow/8"
            : "border-green/40 bg-green/8"
        }`}
      >
        <div class="flex items-center justify-between gap-2">
          <div class="flex items-center gap-2 font-medium text-text">
            {#if auditHasIssues}
              <AlertTriangle class="size-4 shrink-0 text-yellow" />
              <span>Disk verification found issues</span>
            {:else}
              <CheckCircle2 class="size-4 shrink-0 text-green" />
              <span>Disk verification passed</span>
            {/if}
          </div>
          <div class="flex shrink-0 items-center gap-2">
            {#if auditHasIssues}
              <button
                type="button"
                disabled={syncStore.repairingStorage ||
                  syncStore.auditingStorage ||
                  syncStore.syncBusy ||
                  (!isTauri && orphanedCount === 0)}
                title={!isTauri && orphanedCount === 0
                  ? "No server orphans to clean up; cross-side repair requires the desktop app"
                  : undefined}
                onclick={openRepairModal}
                class="inline-flex cursor-pointer items-center gap-1.5 rounded-md border border-yellow/40 bg-yellow/10 px-2.5 py-1 text-xs font-medium text-yellow transition hover:bg-yellow/20 disabled:cursor-not-allowed disabled:opacity-60"
              >
                {#if syncStore.repairingStorage}
                  <Loader2 class="size-3.5 animate-spin" />
                {:else}
                  <Wrench class="size-3.5" />
                {/if}
                <span>Auto-Repair</span>
              </button>
            {/if}
            <button
              type="button"
              aria-label="Dismiss audit results"
              onclick={clearAuditReports}
              class="cursor-pointer rounded p-0.5 text-subtext-0 hover:text-text"
            >
              <X class="size-3.5" />
            </button>
          </div>
        </div>

        <div class="mt-2.5 space-y-3">
          {#each auditReports as { scope, label, report } (scope)}
            {@const problemEntries = report.entries.filter((e) => e.status !== "present")}
            <div class="rounded-md border border-surface-0 bg-mantle/80 px-3 py-2">
              <div class="flex flex-wrap items-center justify-between gap-2">
                <span class="text-[0.6875rem] font-semibold tracking-wide text-text uppercase">
                  {label}
                </span>
                <div class="flex flex-wrap items-center gap-3 text-[0.6875rem]">
                  <span class="text-green">{report.present_count} verified</span>
                  <span class={report.missing_count > 0 ? "font-medium text-red" : "text-overlay-0"}>
                    {report.missing_count} missing
                  </span>
                  <span class={report.mismatch_count > 0 ? "font-medium text-yellow" : "text-overlay-0"}>
                    {report.mismatch_count} mismatched
                  </span>
                  <span class={report.orphaned_count > 0 ? "font-medium text-yellow" : "text-overlay-0"}>
                    {report.orphaned_count} orphaned
                  </span>
                </div>
              </div>

              {#if problemEntries.length > 0}
                <ul class="mt-2 divide-y divide-surface-0 border-t border-surface-0 pt-1 text-[0.6875rem]">
                  {#each problemEntries as entry (`${scope}:${entry.kind}:${entry.id}`)}
                    {@const statusMeta = AUDIT_STATUS_LABELS[entry.status]}
                    <li class="flex flex-wrap items-center justify-between gap-2 py-1">
                      <div class="flex min-w-0 items-center gap-2">
                        <span
                          class={`inline-flex shrink-0 items-center rounded px-1.5 py-0.5 text-[0.625rem] font-semibold tracking-wide uppercase ${statusMeta.badgeClass}`}
                        >
                          {statusMeta.label}
                        </span>
                        <span class="truncate font-medium text-text" title={entry.file_name}>
                          {entry.file_name}
                        </span>
                        {#if entry.parent_label}
                          <span class="truncate text-overlay-0">({entry.parent_label})</span>
                        {/if}
                      </div>
                      {#if entry.status === "size_mismatch" && entry.actual_size !== null}
                        <span class="shrink-0 font-mono text-overlay-0">
                          {formatBytes(entry.actual_size)} / {formatBytes(entry.expected_size)}
                        </span>
                      {:else if entry.status === "sha256_mismatch"}
                        <span class="shrink-0 font-mono text-overlay-0">
                          SHA-256 mismatch
                        </span>
                      {/if}
                    </li>
                  {/each}
                </ul>
              {/if}

              {#if report.orphaned_files.length > 0}
                <div class="mt-2 border-t border-surface-0 pt-2">
                  <div class="mb-1 text-[0.625rem] font-semibold tracking-wide text-overlay-0 uppercase">
                    Orphaned files
                  </div>
                  <ul class="space-y-1 text-[0.6875rem]">
                    {#each report.orphaned_files as orphan (`${scope}:orphan:${orphan.kind}:${orphan.path}`)}
                      <li class="flex items-center justify-between gap-2">
                        <div class="flex min-w-0 items-center gap-2">
                          <span class="inline-flex shrink-0 items-center rounded border border-yellow/30 bg-yellow/15 px-1.5 py-0.5 text-[0.625rem] font-semibold tracking-wide text-yellow uppercase">
                            Orphaned
                          </span>
                          <span class="truncate font-medium text-text" title={orphan.path}>
                            {orphan.file_name}
                          </span>
                          <span class="truncate font-mono text-overlay-0" title={orphan.path}>
                            {orphan.path}
                          </span>
                        </div>
                        <span class="shrink-0 font-mono text-overlay-0">
                          {formatBytes(orphan.file_size)}
                        </span>
                      </li>
                    {/each}
                  </ul>
                </div>
              {/if}
            </div>
          {/each}
        </div>
      </div>
    {/if}

    <!-- Repair Results Summary -->
    {#if repairReport}
      {@const repairedCount = repairReport.repaired.length}
      {@const skippedCount = repairReport.skipped.length}
      {@const unrepairableCount = repairReport.unrepairable.length}
      {@const failedCount = repairReport.failed.length}
      <div
        class={`rounded-lg border px-4 py-2.5 text-xs ${
          failedCount > 0
            ? "border-red/40 bg-red/10 text-red"
            : unrepairableCount > 0 || skippedCount > 0
              ? "border-yellow/40 bg-yellow/10 text-yellow"
              : "border-green/40 bg-green/10 text-green"
        }`}
      >
        <div class="flex items-center justify-between gap-2">
          <div class="flex items-center gap-2 font-medium">
            {#if failedCount > 0 || unrepairableCount > 0}
              <AlertTriangle class="size-4 shrink-0" />
            {:else}
              <CheckCircle2 class="size-4 shrink-0" />
            {/if}
            <span>
              Storage repair: {repairedCount} repaired, {skippedCount} skipped, {unrepairableCount} unrepairable, {failedCount} failed
            </span>
          </div>
          <button
            type="button"
            aria-label="Dismiss repair summary"
            onclick={clearRepairReport}
            class="cursor-pointer rounded p-0.5 opacity-80 hover:opacity-100"
          >
            <X class="size-3.5" />
          </button>
        </div>

        {#if repairEntries.length > 0}
          <ul class="mt-2 max-h-48 space-y-1 overflow-y-auto border-t border-current/15 pt-2 text-[0.6875rem] text-subtext-1">
            {#each repairEntries as entry, i (`${entry.outcome}:${entry.scope}:${entry.kind}:${entry.id ?? entry.file_name}:${i}`)}
              <li class="flex flex-wrap items-baseline gap-x-1.5 gap-y-0.5">
                <span
                  class={`inline-flex shrink-0 items-center rounded px-1.5 py-0.5 text-[0.625rem] font-semibold tracking-wide uppercase ${
                    entry.outcome === "repaired"
                      ? "bg-green/15 text-green border border-green/30"
                      : entry.outcome === "failed"
                        ? "bg-red/15 text-red border border-red/30"
                        : "bg-yellow/15 text-yellow border border-yellow/30"
                  }`}
                >
                  {entry.outcome}
                </span>
                <span class="font-medium text-text">{entry.file_name}</span>
                <span class="text-overlay-0">({entry.scope} · {entry.action})</span>
                {#if entry.error}
                  <span class="text-red">— {entry.error}</span>
                {:else if entry.reason}
                  <span class="text-subtext-0">— {entry.reason}</span>
                {/if}
              </li>
            {/each}
          </ul>
        {/if}
      </div>
    {/if}

    <!-- Files Table -->
    <div class="shrink-0 overflow-hidden rounded-lg border border-surface-0 bg-mantle">
      {#if syncStore.loadingStorage && syncStore.storageItems.length === 0}
        <div class="flex items-center justify-center gap-2 px-6 py-12 text-xs text-overlay-0">
          <Loader2 class="size-4 animate-spin" />
          <span>Loading storage inventory...</span>
        </div>
      {:else if filteredItems.length === 0}
        <div class="flex flex-col items-center justify-center gap-2 px-6 py-12 text-center">
          <Database class="size-6 text-overlay-0" />
          <div class="text-xs font-medium text-text">No files match these filters</div>
          <div class="text-[0.6875rem] text-overlay-0">
            {#if syncStore.storageItems.length === 0}
              Resumes and job attachments will appear here once added.
            {:else}
              Try clearing the search, location, or file type filter.
            {/if}
          </div>
        </div>
      {:else}
        <div class="overflow-x-auto">
          <table class="w-full border-collapse text-left text-xs">
            <thead>
              <tr class="border-b border-surface-0 bg-crust/60 text-[0.6875rem] font-semibold tracking-wider text-overlay-0 uppercase">
                <th class="w-9 px-3 py-2.5">
                  <input
                    bind:this={selectAllEl}
                    type="checkbox"
                    aria-label="Select all filtered files"
                    checked={allFilteredSelected}
                    onchange={toggleSelectAll}
                    class="h-3.5 w-3.5 cursor-pointer accent-blue"
                  />
                </th>
                <th class="px-3 py-2.5">File</th>
                <th class="px-3 py-2.5">Parent</th>
                <th class="px-3 py-2.5">Storage</th>
                <th class="px-3 py-2.5 text-right">Size</th>
                <th class="px-3 py-2.5 text-right">Uploaded</th>
              </tr>
            </thead>
            <tbody class="divide-y divide-surface-0">
              {#each filteredItems as item (itemKey(item))}
                {@const key = itemKey(item)}
                {@const isSelected = selectedKeys.has(key)}
                {@const badges = LOCATION_BADGES[item.location]}
                <tr
                  class={`group transition ${
                    isSelected ? "bg-blue/8" : "hover:bg-surface-0/40"
                  }`}
                >
                  <td class="px-3 py-2.5">
                    <input
                      type="checkbox"
                      aria-label={`Select ${item.file_name}`}
                      checked={isSelected}
                      onchange={() => toggleRow(item)}
                      class="h-3.5 w-3.5 cursor-pointer accent-blue"
                    />
                  </td>

                  <td class="max-w-[280px] px-3 py-2.5">
                    <div class="flex min-w-0 items-center gap-2">
                      {#if item.kind === "resume"}
                        <FileText class="size-3.5 shrink-0 text-blue" />
                      {:else}
                        <Paperclip class="size-3.5 shrink-0 text-green" />
                      {/if}
                      <div class="min-w-0">
                        <div class="truncate font-medium text-text" title={item.file_name}>
                          {item.file_name}
                        </div>
                        <div class="text-[0.6875rem] text-overlay-0">
                          {item.kind === "resume" ? "Resume" : "Job attachment"}
                        </div>
                      </div>
                    </div>
                  </td>

                  <td class="max-w-[220px] px-3 py-2.5">
                    <button
                      type="button"
                      onclick={() => openParent(item)}
                      class="inline-flex max-w-full cursor-pointer items-center gap-1 truncate text-blue hover:underline"
                      title={item.kind === "resume"
                        ? `Open candidate ${item.parent_label}`
                        : `Open job ${item.parent_label}`}
                    >
                      {#if item.kind === "resume"}
                        <User class="size-3 shrink-0" />
                      {:else}
                        <BriefcaseBusiness class="size-3 shrink-0" />
                      {/if}
                      <span class="truncate">{item.parent_label}</span>
                    </button>
                  </td>

                  <td class="px-3 py-2.5">
                    <div class="flex flex-wrap items-center gap-1">
                      {#each badges as badge (badge.label)}
                        <span
                          class={`inline-flex items-center rounded px-1.5 py-0.5 text-[0.625rem] font-semibold tracking-wide uppercase ${badge.badgeClass}`}
                        >
                          {badge.label}
                        </span>
                      {/each}
                    </div>
                  </td>

                  <td class="whitespace-nowrap px-3 py-2.5 text-right font-mono text-[0.6875rem] text-subtext-1">
                    {formatBytes(item.file_size)}
                  </td>

                  <td class="whitespace-nowrap px-3 py-2.5 text-right text-[0.6875rem] text-overlay-0">
                    {formatUploadedDate(item.uploaded_at)}
                  </td>
                </tr>
              {/each}
            </tbody>
          </table>
        </div>
      {/if}
    </div>
  </div>
</div>

{#if showRepairModal}
  <Modal onClose={closeRepairModal} ariaLabel={isTauri ? "Confirm Auto-Repair" : "Confirm Orphan Cleanup"} class="max-w-md">
    <div class="flex items-center justify-between border-b border-surface-0 px-5 py-3.5">
      <div class="flex items-center gap-2">
        <Wrench class="size-4 text-yellow" />
        <h2 class="text-sm font-semibold text-text">
          {isTauri ? "Auto-Repair Storage" : "Clean Up Server Orphans"}
        </h2>
      </div>
      <button
        type="button"
        aria-label="Close repair dialog"
        onclick={closeRepairModal}
        class="cursor-pointer rounded p-1 text-subtext-0 hover:bg-surface-0 hover:text-text"
      >
        <X class="size-4" />
      </button>
    </div>

    <div class="space-y-3 px-5 py-4 text-xs text-subtext-1">
      {#if isTauri}
        <p>LocalATS will attempt to repair disk mismatches across both locations:</p>
        <ul class="space-y-1.5 rounded-md border border-surface-0 bg-base px-3 py-2.5">
          <li class="flex items-center justify-between gap-2">
            <span>Restore local missing/mismatched files from server</span>
            <span class="font-semibold text-text">{localRepairableCount}</span>
          </li>
          <li class="flex items-center justify-between gap-2">
            <span>Upload server missing/mismatched files from local</span>
            <span class="font-semibold text-text">{serverRepairableCount}</span>
          </li>
        </ul>
        <p class="text-[0.6875rem] text-overlay-0">
          Files missing or corrupted on both sides cannot be recovered and will be marked unrepairable.
        </p>
      {:else}
        <p class="rounded-md border border-yellow/30 bg-yellow/10 px-3 py-2 text-yellow">
          Cross-side blob repair is only available in the desktop app. Only server orphan cleanup is available here.
        </p>
      {/if}

      {#if orphanedCount > 0}
        <label class="flex cursor-pointer items-center gap-2 rounded-md border border-surface-0 bg-base px-3 py-2 text-text hover:border-surface-1">
          <input
            type="checkbox"
            bind:checked={deleteOrphans}
            class="h-3.5 w-3.5 cursor-pointer accent-yellow"
          />
          <span>Delete orphaned files ({orphanedCount})</span>
        </label>
      {/if}
    </div>

    <div class="flex items-center justify-end gap-2 border-t border-surface-0 px-5 py-3">
      <button
        type="button"
        onclick={closeRepairModal}
        class="cursor-pointer rounded-md border border-surface-1 bg-base px-3 py-1.5 text-xs font-medium text-text transition hover:bg-surface-0"
      >
        Cancel
      </button>
      <button
        type="button"
        disabled={!isTauri && !deleteOrphans}
        onclick={confirmRepair}
        class="inline-flex cursor-pointer items-center gap-1.5 rounded-md border border-yellow/40 bg-yellow/15 px-3 py-1.5 text-xs font-medium text-yellow transition hover:bg-yellow/25 disabled:cursor-not-allowed disabled:opacity-50"
      >
        <Wrench class="size-3.5" />
        <span>{isTauri ? "Start Repair" : "Clean Up Orphans"}</span>
      </button>
    </div>
  </Modal>
{/if}

{#if pendingBulkAction}
  {@const isRemote = pendingBulkAction === "remove_remote"}
  {@const protectedCount = isRemote ? serverOnlySelectedCount : localOnlySelectedCount}
  <Modal
    onClose={closeBulkConfirmModal}
    ariaLabel={isRemote ? "Confirm Remove from Server" : "Confirm Remove Local Copies"}
    class="max-w-md"
  >
    <div class="flex items-center justify-between border-b border-surface-0 px-5 py-3.5">
      <div class="flex items-center gap-2">
        {#if isRemote}
          <Cloud class="size-4 text-red" />
        {:else}
          <Trash2 class="size-4 text-yellow" />
        {/if}
        <h2 class="text-sm font-semibold text-text">
          {isRemote ? "Remove from server?" : "Remove local copies?"}
        </h2>
      </div>
      <button
        type="button"
        aria-label="Close confirmation dialog"
        onclick={closeBulkConfirmModal}
        class="cursor-pointer rounded p-1 text-subtext-0 hover:bg-surface-0 hover:text-text"
      >
        <X class="size-4" />
      </button>
    </div>

    <div class="space-y-3 px-5 py-4 text-xs text-subtext-1">
      <p>
        You are about to remove the {isRemote ? "server" : "local"} copy of
        <strong class="text-text">{selectedCount}</strong>
        selected {selectedCount === 1 ? "file" : "files"}.
      </p>
      {#if protectedCount > 0}
        <div class="flex items-start gap-2 rounded-md border border-yellow/30 bg-yellow/10 px-3 py-2 text-yellow">
          <AlertTriangle class="mt-0.5 size-3.5 shrink-0" />
          <span>
            {protectedCount} {isRemote ? "server-only" : "local-only"} {protectedCount === 1 ? "file" : "files"} will be skipped automatically to protect your last copy.
          </span>
        </div>
      {/if}
    </div>

    <div class="flex items-center justify-end gap-2 border-t border-surface-0 px-5 py-3">
      <button
        type="button"
        onclick={closeBulkConfirmModal}
        class="cursor-pointer rounded-md border border-surface-1 bg-base px-3 py-1.5 text-xs font-medium text-text transition hover:bg-surface-0"
      >
        Cancel
      </button>
      <button
        type="button"
        onclick={confirmBulkAction}
        class={`inline-flex cursor-pointer items-center gap-1.5 rounded-md border px-3 py-1.5 text-xs font-medium transition ${
          isRemote
            ? "border-red/40 bg-red/15 text-red hover:bg-red/25"
            : "border-yellow/40 bg-yellow/15 text-yellow hover:bg-yellow/25"
        }`}
      >
        {#if isRemote}
          <Cloud class="size-3.5" />
          <span>Remove from server</span>
        {:else}
          <Trash2 class="size-3.5" />
          <span>Remove local copies</span>
        {/if}
      </button>
    </div>
  </Modal>
{/if}
