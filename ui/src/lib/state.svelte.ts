import {
  api,
  type CalendarEventItem,
  type CandidateBoardCard,
  type CandidateDetails,
  type CandidatePoolEntry,
  type CandidateProfile,
  type CandidateResume,
  type CandidateSource,
  type TagRecord,
  type Client,
  type ClientNote,
  type CommitResumeItem,
  type EventNote,
  type IngestBatchResult,
  type Job,
  type JobBoardData,
  type JobNote,
  type NewCandidateProfile,
  type NewClient,
  type NewJob,
  type PipelineStage,
  type UpdateCandidateProfile,
  type UpdateClient,
  type UpdateJob,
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
import * as ingestStore from "./store/ingest";
import * as jobStore from "./store/jobs";
import * as tabStore from "./store/tabs";
import * as talentStore from "./store/talent";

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

class AtsStore {
  currentTab = $state<AppTab>("overview");
  inspectorEntity = $state<InspectorEntity>("talent");
  inspectorTab = $state<InspectorTab>("summary");
  pendingScrollToNoteId = $state<number | null>(null);
  pendingFocusCandidateId = $state<number | null>(null);
  pendingFocusStageId = $state<number | null>(null);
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

  selectedClientId = $state<number | null>(null);
  selectedJobId = $state<number | null>(null);
  pendingFocusNote = $state(false);
  pendingEditPipelineJobId = $state<number | null>(null);
  selectedCandidateId = $state<number | null>(null);

  openTalentIds = $state<number[]>([]);
  openJobIds = $state<number[]>([]);
  openClientIds = $state<number[]>([]);
  openEventIds = $state<number[]>([]);

  inspectedJobId = $state<number | null>(null);
  inspectedClientId = $state<number | null>(null);
  inspectedEventId = $state<number | null>(null);

  candidateDetailsCache = $state<Record<number, CandidateDetails>>({});
  allJobsCache = $state<Record<number, Job>>({});
  jobBoardsCache = $state<Record<number, JobBoardData>>({});
  jobNotesCache = $state<Record<number, JobNote[]>>({});
  clientJobsCache = $state<Record<number, Job[]>>({});
  clientNotesCache = $state<Record<number, ClientNote[]>>({});
  eventCache = $state<Record<number, CalendarEventItem>>({});
  eventNotesCache = $state<Record<number, EventNote[]>>({});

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
  talentStatusFilter = $state<"active" | "archived">("active");

  submitModal = $state<SubmitModalState | null>(null);
  candidateModal = $state<{ candidate?: CandidateProfile } | null>(null);
  clientModal = $state<{ client?: Client } | null>(null);
  jobModal = $state<{ job?: Job; defaultClientId?: number } | null>(null);
  reviewModal = $state<ReviewModalState | null>(null);
  calendarModal = $state<CalendarModalState | null>(null);
  calendarRefreshTick = $state(0);
  skipReviewOnMultiIngest = $state(false);
  sidebarCollapsed = $state(typeof window !== "undefined" ? window.innerWidth < 1024 : false);
  inspectorCollapsed = $state(true);
  inspectorMaximized = $state(false);
  showCollapsedInspectorTabs = $state(
    typeof localStorage !== "undefined"
      ? localStorage.getItem("localats.showCollapsedInspectorTabs") !== "false"
      : true
  );
  clientsPanelCollapsed = $state(
    typeof localStorage !== "undefined"
      ? localStorage.getItem("localats.clientsPanelCollapsed") === "true"
      : false
  );

  private noticeTimer: ReturnType<typeof setTimeout> | null = null;
  fileInputEl: HTMLInputElement | null = null;

  setShowCollapsedInspectorTabs(value: boolean) {
    this.showCollapsedInspectorTabs = value;
    if (typeof localStorage !== "undefined") {
      localStorage.setItem("localats.showCollapsedInspectorTabs", String(value));
    }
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
    if (typeof localStorage !== "undefined") {
      localStorage.setItem("localats.clientsPanelCollapsed", String(this.clientsPanelCollapsed));
    }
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

  async init() {
    this.loading = true;
    try {
      await Promise.all([
        this.refreshClients(true),
        this.refreshTalentPool(),
        this.refreshSources(),
        this.refreshTags(),
      ]);
    } catch (e) {
      this.showNotice("error", `Failed to initialize database: ${String(e)}`, 0);
    } finally {
      this.loading = false;
    }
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
      this.showNotice("error", `${errorPrefix}: ${String(e)}`);
      if (opts?.rethrow) throw e;
      return null;
    }
  }

  // Tabs
  openCandidateTab(
    candidateId: number,
    opts?: { focus?: boolean; expand?: boolean; edit?: boolean; focusNote?: boolean }
  ) {
    return tabStore.openCandidateTab(this, candidateId, opts);
  }

  closeCandidateTab(candidateId: number) {
    tabStore.closeCandidateTab(this, candidateId);
  }

  openJobTab(
    jobId: number,
    opts?: { focus?: boolean; expand?: boolean; edit?: boolean; focusNote?: boolean }
  ) {
    return tabStore.openJobTab(this, jobId, opts);
  }

  closeJobTab(jobId: number) {
    tabStore.closeJobTab(this, jobId);
  }

  openClientTab(
    clientId: number,
    opts?: { focus?: boolean; expand?: boolean; edit?: boolean; focusNote?: boolean }
  ) {
    return tabStore.openClientTab(this, clientId, opts);
  }

  closeClientTab(clientId: number) {
    tabStore.closeClientTab(this, clientId);
  }

  openEventTab(event: CalendarEventItem, opts?: { focus?: boolean }) {
    tabStore.openEventTab(this, event, opts);
  }

  closeEventTab(eventId: number) {
    tabStore.closeEventTab(this, eventId);
  }

  closeAllTabs(entity: InspectorEntity) {
    tabStore.closeAllTabs(this, entity);
  }

  async refreshCachedCandidate(candidateId: number) {
    if (!this.openTalentIds.includes(candidateId) && this.selectedCandidateId !== candidateId) {
      return;
    }
    const details = await api.getCandidateDetails(candidateId);
    if (details) {
      this.candidateDetailsCache = {
        ...this.candidateDetailsCache,
        [candidateId]: details,
      };
    }
  }

  async refreshCachedJob(jobId: number) {
    if (!this.openJobIds.includes(jobId)) return;
    const [board, notes] = await Promise.all([
      api.getJobBoard(jobId),
      api.listJobNotes(jobId),
    ]);
    this.jobBoardsCache = { ...this.jobBoardsCache, [jobId]: board };
    this.jobNotesCache = { ...this.jobNotesCache, [jobId]: notes };
  }

  // Clients
  refreshClients(autoSelectFirst = false) {
    return clientStore.refreshClients(this, autoSelectFirst);
  }

  selectClient(clientId: number | null) {
    return clientStore.selectClient(this, clientId);
  }

  archiveClient(clientId: number) {
    return clientStore.archiveClient(this, clientId);
  }

  createClient(payload: NewClient) {
    return clientStore.createClient(this, payload);
  }

  updateClient(clientId: number, payload: UpdateClient) {
    return clientStore.updateClient(this, clientId, payload);
  }

  deleteClient(clientId: number) {
    return clientStore.deleteClient(this, clientId);
  }

  addClientNote(clientId: number, content: string, pinned = false) {
    return clientStore.addClientNote(this, clientId, content, pinned);
  }

  updateClientNote(clientId: number, noteId: number, content: string, pinned = false) {
    return clientStore.updateClientNote(this, clientId, noteId, content, pinned);
  }

  deleteClientNote(clientId: number, noteId: number) {
    return clientStore.deleteClientNote(this, clientId, noteId);
  }

  // Jobs & Pipeline
  refreshJobs() {
    return jobStore.refreshJobs(this);
  }

  selectJob(jobId: number) {
    return jobStore.selectJob(this, jobId);
  }

  jumpToBoard(clientId: number, jobId: number, candidateId?: number, stageId?: number) {
    return jobStore.jumpToBoard(this, clientId, jobId, candidateId, stageId);
  }

  refreshBoard() {
    return jobStore.refreshBoard(this);
  }

  moveCardToStage(applicationId: number, targetStageId: number, position = 0) {
    return jobStore.moveCardToStage(this, applicationId, targetStageId, position);
  }

  submitCandidate(candidateId: number, jobId: number) {
    return jobStore.submitCandidate(this, candidateId, jobId);
  }

  submitCandidates(candidateIds: number[], jobId: number) {
    return jobStore.submitCandidates(this, candidateIds, jobId);
  }

  deleteSubmission(applicationId: number, candidateId: number, jobId: number) {
    return jobStore.deleteSubmission(this, applicationId, candidateId, jobId);
  }

  updateApplicationRating(applicationId: number, rating: number | null) {
    return jobStore.updateApplicationRating(this, applicationId, rating);
  }

  updateApplicationStatus(applicationId: number, status: string) {
    return jobStore.updateApplicationStatus(this, applicationId, status);
  }

  createJob(payload: NewJob) {
    return jobStore.createJob(this, payload);
  }

  updateJob(jobId: number, payload: UpdateJob) {
    return jobStore.updateJob(this, jobId, payload);
  }

  archiveJob(jobId: number) {
    return jobStore.archiveJob(this, jobId);
  }

  deleteJob(jobId: number) {
    return jobStore.deleteJob(this, jobId);
  }

  addJobNote(jobId: number, content: string, pinned = false) {
    return jobStore.addJobNote(this, jobId, content, pinned);
  }

  updateJobNote(jobId: number, noteId: number, content: string, pinned = false) {
    return jobStore.updateJobNote(this, jobId, noteId, content, pinned);
  }

  deleteJobNote(jobId: number, noteId: number) {
    return jobStore.deleteJobNote(this, jobId, noteId);
  }

  // Talent, Sources & Tags
  refreshTalentPool() {
    return talentStore.refreshTalentPool(this);
  }

  refreshSources() {
    return talentStore.refreshSources(this);
  }

  createSource(label: string) {
    return talentStore.createSource(this, label);
  }

  updateSource(sourceId: number, label: string) {
    return talentStore.updateSource(this, sourceId, label);
  }

  deleteSource(sourceId: number) {
    return talentStore.deleteSource(this, sourceId);
  }

  refreshTags() {
    return talentStore.refreshTags(this);
  }

  createTag(name: string) {
    return talentStore.createTag(this, name);
  }

  updateTag(tagId: number, name: string) {
    return talentStore.updateTag(this, tagId, name);
  }

  deleteTag(tagId: number) {
    return talentStore.deleteTag(this, tagId);
  }

  setSourceFilter(source: string | null) {
    return talentStore.setSourceFilter(this, source);
  }

  setTalentStatusFilter(status: "active" | "archived") {
    return talentStore.setTalentStatusFilter(this, status);
  }

  setCandidateStatus(candidateId: number, status: "active" | "archived") {
    return talentStore.setCandidateStatus(this, candidateId, status);
  }

  selectCandidate(candidateId: number, opts?: { focus?: boolean; expand?: boolean }) {
    return this.openCandidateTab(candidateId, { focus: true, ...opts });
  }

  deleteResume(resumeId: number, candidateId: number) {
    return talentStore.deleteResume(this, resumeId, candidateId);
  }

  addQuickNote(
    candidateId: number,
    content: string,
    jobApplicationId?: number | null,
    pinned = false
  ) {
    return talentStore.addQuickNote(this, candidateId, content, jobApplicationId, pinned);
  }

  updateNote(
    candidateId: number,
    noteId: number,
    content: string,
    jobApplicationId?: number | null,
    pinned = false
  ) {
    return talentStore.updateNote(this, candidateId, noteId, content, jobApplicationId, pinned);
  }

  deleteNote(candidateId: number, noteId: number) {
    return talentStore.deleteNote(this, candidateId, noteId);
  }

  createCandidate(payload: NewCandidateProfile) {
    return talentStore.createCandidate(this, payload);
  }

  updateCandidate(candidateId: number, payload: UpdateCandidateProfile) {
    return talentStore.updateCandidate(this, candidateId, payload);
  }

  deleteCandidate(candidateId: number) {
    return talentStore.deleteCandidate(this, candidateId);
  }

  reparseCandidateResume(candidateId: number, resumeId: number, ocrEngine: string) {
    return talentStore.reparseCandidateResume(this, candidateId, resumeId, ocrEngine);
  }

  updateCandidateResumeText(candidateId: number, resumeId: number, rawText: string) {
    return talentStore.updateCandidateResumeText(this, candidateId, resumeId, rawText);
  }

  // Bulk & Ingest
  bulkUpdateCandidates(
    candidateIds: number[],
    patch: {
      source?: string;
      current_company?: string | null;
      current_title?: string | null;
      tags?: string | null;
      tagMode?: "append" | "replace";
    }
  ) {
    return bulkStore.bulkUpdateCandidates(this, candidateIds, patch);
  }

  bulkSetCandidateStatus(candidateIds: number[], status: "active" | "archived") {
    return bulkStore.bulkSetCandidateStatus(this, candidateIds, status);
  }

  bulkDeleteCandidates(candidateIds: number[]) {
    return bulkStore.bulkDeleteCandidates(this, candidateIds);
  }

  handleResumeFiles(paths: string[]) {
    return ingestStore.handleResumeFiles(this, paths);
  }

  handleResumeFileObjects(files: File[]) {
    return ingestStore.handleResumeFileObjects(this, files);
  }

  commitReviewedIngest(
    items: CommitResumeItem[],
    source: string | null,
    jobId: number | null
  ) {
    return ingestStore.commitReviewedIngest(this, items, source, jobId);
  }

  ingestResumes(paths: string[]): Promise<IngestBatchResult | null> {
    return ingestStore.ingestResumes(this, paths);
  }

  ingestResumeFiles(files: File[]): Promise<IngestBatchResult | null> {
    return ingestStore.ingestResumeFiles(this, files);
  }

  openResumeDialog() {
    return ingestStore.openResumeDialog(this);
  }

  async openResumeExternal(resume: Pick<CandidateResume, "id" | "file_path" | "file_name">) {
    await this.runAction("Failed to open resume", () => api.openResumeExternal(resume));
  }

  // Modals
  openCandidateModal(candidate?: CandidateProfile) {
    this.candidateModal = { candidate };
  }

  async openCandidateEditModal(candidateId: number) {
    const cached =
      this.candidateDetailsCache[candidateId]?.profile ??
      this.talentPool.find((c) => c.id === candidateId);
    if (cached) {
      this.openCandidateModal(cached);
      return;
    }
    const details = await api.getCandidateDetails(candidateId);
    if (details) {
      this.candidateDetailsCache = {
        ...this.candidateDetailsCache,
        [candidateId]: details,
      };
      this.openCandidateModal(details.profile);
    }
  }

  closeCandidateModal() {
    this.candidateModal = null;
  }

  openClientModal(client?: Client) {
    this.clientModal = { client };
  }

  closeClientModal() {
    this.clientModal = null;
  }

  openJobModal(opts: { job?: Job; defaultClientId?: number } = {}) {
    this.jobModal = opts;
  }

  closeJobModal() {
    this.jobModal = null;
  }

  openCalendarEventModal(initial: CalendarModalState = {}) {
    this.calendarModal = initial;
  }

  closeCalendarEventModal() {
    this.calendarModal = null;
  }

  bumpCalendarRefresh() {
    this.calendarRefreshTick += 1;
  }

  // Calendar Notes
  loadEventNotes(eventId: number) {
    return calendarStore.loadEventNotes(this, eventId);
  }

  addEventNote(eventId: number, content: string, pinned = false) {
    return calendarStore.addEventNote(this, eventId, content, pinned);
  }

  updateEventNote(eventId: number, noteId: number, content: string, pinned = false) {
    return calendarStore.updateEventNote(this, eventId, noteId, content, pinned);
  }

  deleteEventNote(eventId: number, noteId: number) {
    return calendarStore.deleteEventNote(this, eventId, noteId);
  }
}

export const ats = new AtsStore();
