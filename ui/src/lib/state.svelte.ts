import { formatError } from "./format";
import {
  api,
  DEFAULT_SYNC_RUNTIME_STATUS,
  type BulkFileAction,
  type BulkFileRef,
  type BulkFileResult,
  type CalendarEventItem,
  type CandidateBoardCard,
  type CandidateDetails,
  type CandidatePoolEntry,
  type CandidateProfile,
  type CandidateResume,
  type CandidateSource,
  type Client,
  type ClientNote,
  type EventNote,
  type FileKind,
  type Job,
  type JobAttachment,
  type JobBoardData,
  type JobNote,
  type PipelineStage,
  type SaveSyncConfigRequest,
  type StorageAuditReport,
  type StorageItem,
  type StorageLocation,
  type StorageRepairReport,
  type StorageSummary,
  type SyncConfig,
  type SyncConflictRecord,
  type SyncConflictResolution,
  type SyncRuntimeStatus,
  type SyncStatusInfo,
  type TagRecord,
} from "./api";
import {
  type AppTab,
  type CalendarModalState,
  type EditablePreviewItem,
  type InspectorEntity,
  type InspectorTab,
  type NoticeState,
  type ReviewModalState,
  type SubmitModalState,
} from "./store-types";
import * as bulkStore from "./store/bulk";
import * as calendarStore from "./store/calendar";
import * as clientStore from "./store/clients";
import {
  bindActions,
  isCurrentRequest,
  nextRequestId,
  type AtsStoreContext,
} from "./store/context";
import * as ingestStore from "./store/ingest";
import * as jobStore from "./store/jobs";
import * as modalStore from "./store/modals";
import * as syncActions from "./store/sync";
import * as tabStore from "./store/tabs";
import * as talentStore from "./store/talent";
import { readBoolPref, UI_PREF_KEYS, writeBoolPref } from "./store/uiPrefs";

export type {
  AppTab,
  CalendarModalState,
  EditablePreviewItem,
  InspectorEntity,
  InspectorTab,
  NoticeState,
  ReviewModalState,
  SubmitModalState,
};

class AtsStoreState {
  currentTab = $state<AppTab>("overview");
  inspectorEntity = $state<InspectorEntity>("talent");
  inspectorTab = $state<InspectorTab>("summary");
  pendingScrollToNoteId = $state<string | null>(null);
  pendingFocusCandidateId = $state<string | null>(null);
  pendingFocusStageId = $state<string | null>(null);
  loading = $state(false);
  ingesting = $state(false);
  ingestingMessage = $state<string | null>(null);
  notice = $state<NoticeState | null>(null);

  clients = $state<Client[]>([]);
  jobs = $state<Job[]>([]);
  stages = $state<PipelineStage[]>([]);
  boardCards = $state<CandidateBoardCard[]>([]);
  talentPool = $state<CandidatePoolEntry[]>([]);
  sources = $state<CandidateSource[]>([]);
  tags = $state<TagRecord[]>([]);

  selectedClientId = $state<string | null>(null);
  selectedJobId = $state<string | null>(null);
  pendingFocusNote = $state(false);
  pendingEditPipelineJobId = $state<string | null>(null);
  selectedCandidateId = $state<string | null>(null);

  openTalentIds = $state<string[]>([]);
  openJobIds = $state<string[]>([]);
  openClientIds = $state<string[]>([]);
  openEventIds = $state<string[]>([]);

  inspectedJobId = $state<string | null>(null);
  inspectedClientId = $state<string | null>(null);
  inspectedEventId = $state<string | null>(null);

  candidateDetailsCache = $state<Record<string, CandidateDetails>>({});
  allJobsCache = $state<Record<string, Job>>({});
  jobBoardsCache = $state<Record<string, JobBoardData>>({});
  jobNotesCache = $state<Record<string, JobNote[]>>({});
  jobAttachmentsCache = $state<Record<string, JobAttachment[]>>({});
  clientJobsCache = $state<Record<string, Job[]>>({});
  clientNotesCache = $state<Record<string, ClientNote[]>>({});
  eventCache = $state<Record<string, CalendarEventItem>>({});
  eventNotesCache = $state<Record<string, EventNote[]>>({});

  get selectedDetails(): CandidateDetails | null {
    if (this.selectedCandidateId === null) return null;
    return this.candidateDetailsCache[this.selectedCandidateId] ?? null;
  }

  get inspectedJob(): Job | null {
    if (this.inspectedJobId === null) return null;
    return (
      this.allJobsCache[this.inspectedJobId] ??
      this.jobs.find((j) => j.id === this.inspectedJobId) ??
      null
    );
  }

  get inspectedClient(): Client | null {
    if (this.inspectedClientId === null) return null;
    return this.clients.find((c) => c.id === this.inspectedClientId) ?? null;
  }

  get inspectedEvent(): CalendarEventItem | null {
    if (this.inspectedEventId === null) return null;
    return this.eventCache[this.inspectedEventId] ?? null;
  }

  get hasOpenInspectorTabs(): boolean {
    return (
      this.openTalentIds.length > 0 ||
      this.openJobIds.length > 0 ||
      this.openClientIds.length > 0 ||
      this.openEventIds.length > 0
    );
  }

  searchQuery = $state("");
  sourceFilter = $state<string | null>(null);
  tagFilter = $state<string | null>(null);
  talentStatusFilter = $state<"active" | "archived">("active");

  submitModal = $state<SubmitModalState | null>(null);
  candidateModal = $state<{ candidate?: CandidateProfile } | null>(null);
  clientModal = $state<{ client?: Client } | null>(null);
  jobModal = $state<{ job?: Job; defaultClientId?: string } | null>(null);
  reviewModal = $state<ReviewModalState | null>(null);
  pendingReview = $state<ReviewModalState | null>(null);
  calendarModal = $state<CalendarModalState | null>(null);
  calendarRefreshTick = $state(0);
  skipReviewOnMultiIngest = $state(false);
  sidebarCollapsed = $state(typeof window !== "undefined" ? window.innerWidth < 1024 : false);
  inspectorCollapsed = $state(true);
  inspectorMaximized = $state(false);
  showCollapsedInspectorTabs = $state(readBoolPref(UI_PREF_KEYS.showCollapsedInspectorTabs, true));
  clientsPanelCollapsed = $state(readBoolPref(UI_PREF_KEYS.clientsPanelCollapsed, false));
  unscheduledPanelCollapsed = $state(readBoolPref(UI_PREF_KEYS.unscheduledPanelCollapsed, false));

  private noticeTimer: ReturnType<typeof setTimeout> | null = null;
  fileInputEl: HTMLInputElement | null = null;

  setShowCollapsedInspectorTabs(value: boolean) {
    this.showCollapsedInspectorTabs = value;
    writeBoolPref(UI_PREF_KEYS.showCollapsedInspectorTabs, value);
  }

  toggleSidebar() {
    this.sidebarCollapsed = !this.sidebarCollapsed;
    if (!this.sidebarCollapsed && typeof window !== "undefined" && window.innerWidth < 1024) {
      this.inspectorCollapsed = true;
      this.inspectorMaximized = false;
    }
  }

  toggleInspector() {
    this.inspectorCollapsed = !this.inspectorCollapsed;
    if (this.inspectorCollapsed) {
      this.inspectorMaximized = false;
    } else if (typeof window !== "undefined" && window.innerWidth < 1024) {
      this.sidebarCollapsed = true;
    }
  }

  toggleInspectorMaximized() {
    this.inspectorMaximized = !this.inspectorMaximized;
  }

  toggleClientsPanel() {
    this.clientsPanelCollapsed = !this.clientsPanelCollapsed;
    writeBoolPref(UI_PREF_KEYS.clientsPanelCollapsed, this.clientsPanelCollapsed);
  }

  toggleUnscheduledPanel() {
    this.unscheduledPanelCollapsed = !this.unscheduledPanelCollapsed;
    writeBoolPref(UI_PREF_KEYS.unscheduledPanelCollapsed, this.unscheduledPanelCollapsed);
  }

  selectTab(tab: AppTab) {
    this.currentTab = tab;
    this.inspectorMaximized = false;
    if (typeof window !== "undefined" && window.innerWidth < 1024) {
      this.sidebarCollapsed = true;
    }
  }

  registerFileInput(el: HTMLInputElement | null) {
    this.fileInputEl = el;
  }

  showNotice(kind: NoticeState["kind"], message: string, autoHideMs = 5000) {
    this.notice = { kind, message };
    if (this.noticeTimer) {
      clearTimeout(this.noticeTimer);
      this.noticeTimer = null;
    }
    if (autoHideMs > 0) {
      this.noticeTimer = setTimeout(() => {
        this.notice = null;
      }, autoHideMs);
    }
  }

  clearNotice() {
    if (this.noticeTimer) {
      clearTimeout(this.noticeTimer);
      this.noticeTimer = null;
    }
    this.notice = null;
  }

  async runAction<T>(
    errorPrefix: string,
    fn: () => Promise<T>,
    opts: { successMessage?: string | ((result: T) => string); rethrow: true }
  ): Promise<T>;
  async runAction<T>(
    errorPrefix: string,
    fn: () => Promise<T>,
    opts?: { successMessage?: string | ((result: T) => string); rethrow?: false }
  ): Promise<T | null>;
  async runAction<T>(
    errorPrefix: string,
    fn: () => Promise<T>,
    opts?: { successMessage?: string | ((result: T) => string); rethrow?: boolean }
  ): Promise<T | null> {
    try {
      const result = await fn();
      if (opts?.successMessage) {
        const msg =
          typeof opts.successMessage === "function"
            ? opts.successMessage(result)
            : opts.successMessage;
        this.showNotice("success", msg);
      }
      return result;
    } catch (e) {
      this.showNotice("error", `${errorPrefix}: ${formatError(e)}`);
      if (opts?.rethrow) throw e;
      return null;
    }
  }

  async refreshCachedCandidate(candidateId: string) {
    if (!this.openTalentIds.includes(candidateId) && this.selectedCandidateId !== candidateId) {
      return;
    }
    const reqId = nextRequestId(this, `candidate:${candidateId}`);
    const details = await api.getCandidateDetails(candidateId);
    if (!isCurrentRequest(this, `candidate:${candidateId}`, reqId)) return;
    if (!this.openTalentIds.includes(candidateId) && this.selectedCandidateId !== candidateId) {
      return;
    }
    if (details) {
      this.candidateDetailsCache = {
        ...this.candidateDetailsCache,
        [candidateId]: details,
      };
    }
  }

  async refreshCachedJob(jobId: string) {
    if (!this.openJobIds.includes(jobId)) return;
    const reqId = nextRequestId(this, `job:${jobId}`);
    const [board, notes, attachments] = await Promise.all([
      api.getJobBoard(jobId),
      api.listJobNotes(jobId),
      api.listJobAttachments(jobId),
    ]);
    if (!isCurrentRequest(this, `job:${jobId}`, reqId) || !this.openJobIds.includes(jobId)) {
      return;
    }
    this.jobBoardsCache = { ...this.jobBoardsCache, [jobId]: board };
    this.jobNotesCache = { ...this.jobNotesCache, [jobId]: notes };
    this.jobAttachmentsCache = { ...this.jobAttachmentsCache, [jobId]: attachments };
  }

  async openResumeExternal(resume: Pick<CandidateResume, "id" | "file_path" | "file_name">) {
    await this.runAction("Failed to open resume", () => api.openResumeExternal(resume));
  }

  bumpCalendarRefresh() {
    this.calendarRefreshTick += 1;
  }
}

export function createAtsStore() {
  const state = new AtsStoreState();
  let ctx: AtsStoreContext | undefined;
  const getCtx = (): AtsStoreContext => {
    if (!ctx) {
      throw new Error("AtsStoreContext accessed before initialization");
    }
    return ctx;
  };
  const store = Object.assign(state, {
    ...bindActions(getCtx, tabStore),
    ...bindActions(getCtx, clientStore),
    ...bindActions(getCtx, jobStore),
    ...bindActions(getCtx, talentStore),
    ...bindActions(getCtx, bulkStore),
    ...bindActions(getCtx, ingestStore),
    ...bindActions(getCtx, modalStore),
    ...bindActions(getCtx, calendarStore),
    selectCandidate(
      candidateId: string,
      opts?: { focus?: boolean; expand?: boolean }
    ): Promise<void> {
      return tabStore.openCandidateTab(getCtx(), candidateId, { focus: true, ...opts });
    },
    async init() {
      state.loading = true;
      try {
        const c = getCtx();
        await Promise.all([
          c.refreshClients(),
          c.refreshTalentPool(),
          c.refreshSources(),
          c.refreshTags(),
        ]);
      } catch (e) {
        state.showNotice("error", `Failed to initialize database: ${formatError(e)}`, 0);
      } finally {
        state.loading = false;
      }
    },
  });
  ctx = store;
  return store;
}

export const ats = createAtsStore();
const _ctx: AtsStoreContext = ats;
const _missingFromContext: Exclude<keyof typeof ats, keyof AtsStoreContext> extends never
  ? true
  : never = true;
void _ctx;
void _missingFromContext;

class SyncStoreState implements syncActions.SyncStoreContext {
  syncConfig = $state<SyncConfig | null>(null);
  syncStatus = $state<SyncRuntimeStatus>({ ...DEFAULT_SYNC_RUNTIME_STATUS });
  syncConflicts = $state<SyncConflictRecord[]>([]);
  storageItems = $state<StorageItem[]>([]);
  storageSummary = $state<StorageSummary | null>(null);
  loadingStorage = $state(false);
  syncBusy = $state(false);
  lastBulkResult = $state<BulkFileResult | null>(null);
  localAudit = $state<StorageAuditReport | null>(null);
  serverAudit = $state<StorageAuditReport | null>(null);
  auditingStorage = $state(false);
  repairingStorage = $state(false);
  lastRepairReport = $state<StorageRepairReport | null>(null);

  showNotice(kind: NoticeState["kind"], message: string, autoHideMs?: number) {
    ats.showNotice(kind, message, autoHideMs);
  }
}

export function createSyncStore() {
  const state = new SyncStoreState();
  return Object.assign(state, {
    initSyncStore(): Promise<void> {
      return syncActions.initSyncStore(state);
    },
    disposeSyncStore(): void {
      syncActions.disposeSyncStore(state);
    },
    loadSyncConfig(): Promise<SyncConfig | null> {
      return syncActions.loadSyncConfig(state);
    },
    loadSyncConflicts(): Promise<SyncConflictRecord[]> {
      return syncActions.loadSyncConflicts(state);
    },
    retrySyncConflict(table: string, recordId: string): Promise<boolean> {
      return syncActions.retrySyncConflict(state, table, recordId);
    },
    resolveSyncConflict(
      table: string,
      recordId: string,
      resolution: SyncConflictResolution,
      targetId?: string | null
    ): Promise<boolean> {
      return syncActions.resolveSyncConflict(state, table, recordId, resolution, targetId);
    },
    saveSyncConfig(config: SaveSyncConfigRequest): Promise<SyncConfig | null> {
      return syncActions.saveSyncConfig(state, config);
    },
    testServerConnection(
      serverUrl: string,
      authToken?: string | null
    ): Promise<SyncStatusInfo | null> {
      return syncActions.testServerConnection(state, serverUrl, authToken);
    },
    triggerSyncNow(): Promise<SyncRuntimeStatus | null> {
      return syncActions.triggerSyncNow(state);
    },
    loadStorage(
      kind?: FileKind | null,
      location?: StorageLocation | null
    ): Promise<void> {
      return syncActions.loadStorage(state, kind, location);
    },
    runBulkFileAction(
      action: BulkFileAction,
      items: BulkFileRef[]
    ): Promise<BulkFileResult | null> {
      return syncActions.runBulkFileAction(state, action, items);
    },
    runStorageAudit(target?: "local" | "server" | "both"): Promise<void> {
      return syncActions.runStorageAudit(state, target);
    },
    runStorageRepair(options?: {
      scope?: "local" | "server" | "both";
      deleteOrphans?: boolean;
    }): Promise<StorageRepairReport | null> {
      return syncActions.runStorageRepair(state, options);
    },
  });
}

export const syncStore = createSyncStore();
export type { SyncStoreContext } from "./store/sync";
