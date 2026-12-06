import {
  api,
  isTauri,
  type CandidateBoardCard,
  type CandidateDetails,
  type CandidatePoolEntry,
  type CandidateResume,
  type CandidateSource,
  type TagRecord,
  type Client,
  type ClientNote,
  type CommitResumeItem,
  type IngestBatchResult,
  type Job,
  type JobBoardData,
  type JobNote,
  type NewCandidateProfile,
  type NewClient,
  type NewJob,
  type PipelineStage,
  type PreviewIngestResult,
  type UpdateCandidateProfile,
  type UpdateClient,
  type UpdateJob,
} from "./api";
import {
  isSingleIngestableName,
  isSupportedResumeName,
  removeTabId,
  toAutoCommitItems,
  toEditablePreviewItems,
  type AppTab,
  type CalendarModalState,
  type EditablePreviewItem,
  type InspectorEntity,
  type InspectorTab,
  type NoticeState,
  type ReviewModalState,
  type SubmitModalState,
} from "./store-types";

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
  pendingEditTarget = $state<{ kind: "client" | "job" | "candidate"; id: number } | null>(null);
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
  eventCache = $state<Record<number, import("./api").CalendarEventItem>>({});
  eventNotesCache = $state<Record<number, import("./api").EventNote[]>>({});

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

  get inspectedEvent(): import("./api").CalendarEventItem | null {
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

  submitModal = $state<SubmitModalState | null>(null);
  showAddCandidateModal = $state(false);
  reviewModal = $state<ReviewModalState | null>(null);
  skipReviewOnMultiIngest = $state(false);
  sidebarCollapsed = $state(false);
  inspectorCollapsed = $state(true);
  showCollapsedInspectorTabs = $state(
    typeof localStorage !== "undefined"
      ? localStorage.getItem("localats.showCollapsedInspectorTabs") !== "false"
      : true
  );

  setShowCollapsedInspectorTabs(value: boolean) {
    this.showCollapsedInspectorTabs = value;
    if (typeof localStorage !== "undefined") {
      localStorage.setItem("localats.showCollapsedInspectorTabs", String(value));
    }
  }

  toggleSidebar() {
    this.sidebarCollapsed = !this.sidebarCollapsed;
  }

  inspectorMaximized = $state(false);

  toggleInspector() {
    this.inspectorCollapsed = !this.inspectorCollapsed;
    if (this.inspectorCollapsed) {
      this.inspectorMaximized = false;
    }
  }

  toggleInspectorMaximized() {
    this.inspectorMaximized = !this.inspectorMaximized;
  }

  selectTab(tab: AppTab) {
    this.currentTab = tab;
    this.inspectorMaximized = false;
  }

  private noticeTimer: ReturnType<typeof setTimeout> | null = null;
  private fileInputEl: HTMLInputElement | null = null;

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
      await Promise.all([this.refreshClients(true), this.refreshTalentPool(), this.refreshSources(), this.refreshTags()]);
    } catch (e) {
      this.showNotice("error", `Failed to initialize database: ${String(e)}`, 0);
    } finally {
      this.loading = false;
    }
  }

  private ensureValidInspectorEntity() {
    const counts: Record<InspectorEntity, number> = {
      talent: this.openTalentIds.length,
      job: this.openJobIds.length,
      client: this.openClientIds.length,
      event: this.openEventIds.length,
    };
    if (counts[this.inspectorEntity] > 0) return;
    const fallback = (["talent", "job", "client"] as InspectorEntity[]).find(
      (k) => counts[k] > 0
    );
    if (fallback) {
      this.inspectorEntity = fallback;
    }
  }

  private applyInspectorOpen(
    entity: InspectorEntity,
    opts?: { focus?: boolean; expand?: boolean }
  ) {
    if (opts?.focus ?? true) {
      this.inspectorEntity = entity;
    }
    if (opts?.expand ?? true) {
      this.inspectorCollapsed = false;
    }
  }

  async openCandidateTab(
    candidateId: number,
    opts?: { focus?: boolean; expand?: boolean; edit?: boolean; focusNote?: boolean }
  ) {
    if (opts?.edit) {
      this.pendingEditTarget = { kind: "candidate", id: candidateId };
    }
    if (opts?.focusNote) {
      this.inspectorTab = "summary";
      this.pendingFocusNote = true;
    }
    if (!this.openTalentIds.includes(candidateId)) {
      this.openTalentIds = [...this.openTalentIds, candidateId];
    }
    this.selectedCandidateId = candidateId;
    this.applyInspectorOpen("talent", opts);
    const details = await api.getCandidateDetails(candidateId);
    if (details) {
      this.candidateDetailsCache = {
        ...this.candidateDetailsCache,
        [candidateId]: details,
      };
    }
  }

  closeCandidateTab(candidateId: number) {
    const { nextIds, nextActive } = removeTabId(
      this.openTalentIds,
      candidateId,
      this.selectedCandidateId
    );
    this.openTalentIds = nextIds;
    this.selectedCandidateId = nextActive;
    const { [candidateId]: _, ...rest } = this.candidateDetailsCache;
    this.candidateDetailsCache = rest;
    this.ensureValidInspectorEntity();
  }

  async openJobTab(jobId: number, opts?: { focus?: boolean; expand?: boolean; edit?: boolean; focusNote?: boolean }) {
    if (opts?.edit) {
      this.pendingEditTarget = { kind: "job", id: jobId };
    }
    if (opts?.focusNote) {
      this.inspectorTab = "summary";
      this.pendingFocusNote = true;
    }
    if (!this.openJobIds.includes(jobId)) {
      this.openJobIds = [...this.openJobIds, jobId];
    }
    this.inspectedJobId = jobId;
    this.applyInspectorOpen("job", opts);
    if (!(jobId in this.allJobsCache)) {
      const all = await api.listJobs(null);
      const nextCache = { ...this.allJobsCache };
      for (const j of all) nextCache[j.id] = j;
      this.allJobsCache = nextCache;
    }
    const [board, notes] = await Promise.all([
      api.getJobBoard(jobId),
      api.listJobNotes(jobId),
    ]);
    this.jobBoardsCache = { ...this.jobBoardsCache, [jobId]: board };
    this.jobNotesCache = { ...this.jobNotesCache, [jobId]: notes };
  }

  closeJobTab(jobId: number) {
    const { nextIds, nextActive } = removeTabId(
      this.openJobIds,
      jobId,
      this.inspectedJobId
    );
    this.openJobIds = nextIds;
    this.inspectedJobId = nextActive;
    const { [jobId]: _b, ...restBoards } = this.jobBoardsCache;
    const { [jobId]: _n, ...restNotes } = this.jobNotesCache;
    this.jobBoardsCache = restBoards;
    this.jobNotesCache = restNotes;
    this.ensureValidInspectorEntity();
  }

  async openClientTab(clientId: number, opts?: { focus?: boolean; expand?: boolean; edit?: boolean; focusNote?: boolean }) {
    if (opts?.edit) {
      this.pendingEditTarget = { kind: "client", id: clientId };
    }
    if (opts?.focusNote) {
      this.inspectorTab = "summary";
      this.pendingFocusNote = true;
    }
    if (!this.openClientIds.includes(clientId)) {
      this.openClientIds = [...this.openClientIds, clientId];
    }
    this.inspectedClientId = clientId;
    this.applyInspectorOpen("client", opts);
    const [jobs, notes] = await Promise.all([
      api.listJobs(clientId),
      api.listClientNotes(clientId),
    ]);
    this.clientJobsCache = { ...this.clientJobsCache, [clientId]: jobs };
    this.clientNotesCache = { ...this.clientNotesCache, [clientId]: notes };
  }

  closeClientTab(clientId: number) {
    const { nextIds, nextActive } = removeTabId(
      this.openClientIds,
      clientId,
      this.inspectedClientId
    );
    this.openClientIds = nextIds;
    this.inspectedClientId = nextActive;
    const { [clientId]: _j, ...restJobs } = this.clientJobsCache;
    const { [clientId]: _n, ...restNotes } = this.clientNotesCache;
    this.clientJobsCache = restJobs;
    this.clientNotesCache = restNotes;
    this.ensureValidInspectorEntity();
  }

  closeAllTabs(entity: InspectorEntity) {
    if (entity === "talent") {
      this.openTalentIds = [];
      this.selectedCandidateId = null;
      this.candidateDetailsCache = {};
    } else if (entity === "job") {
      this.openJobIds = [];
      this.inspectedJobId = null;
      this.jobBoardsCache = {};
      this.jobNotesCache = {};
    } else {
      this.openClientIds = [];
      this.inspectedClientId = null;
      this.clientJobsCache = {};
      this.clientNotesCache = {};
    }
    this.ensureValidInspectorEntity();
  }

  private async refreshCachedCandidate(candidateId: number) {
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

  private async refreshCachedJob(jobId: number) {
    if (!this.openJobIds.includes(jobId)) return;
    const [board, notes] = await Promise.all([
      api.getJobBoard(jobId),
      api.listJobNotes(jobId),
    ]);
    this.jobBoardsCache = { ...this.jobBoardsCache, [jobId]: board };
    this.jobNotesCache = { ...this.jobNotesCache, [jobId]: notes };
  }

  async refreshClients(autoSelectFirst = false) {
    const clients = await api.listClients();
    this.clients = clients;
    if (this.selectedClientId !== null && !clients.some((c) => c.id === this.selectedClientId)) {
      this.selectedClientId = clients[0]?.id ?? null;
      this.selectedJobId = null;
    } else if (autoSelectFirst && this.selectedClientId === null && clients.length > 0) {
      this.selectedClientId = clients[0].id;
    }
    await this.refreshJobs();
  }

  async selectClient(clientId: number | null) {
    this.selectedClientId = clientId;
    this.selectedJobId = null;
    await this.refreshJobs();
  }

  async archiveClient(clientId: number) {
    const client = this.clients.find((c) => c.id === clientId);
    if (!client) return;
    try {
      await api.updateClient(clientId, {
        name: client.name,
        website: client.website,
        contact_name: client.contact_name,
        contact_email: client.contact_email,
        contact_phone: client.contact_phone,
        fee_percentage: client.fee_percentage,
        notes: client.notes,
        status: "archived",
      });
      await this.refreshClients();
      this.showNotice("success", `Archived ${client.name}.`);
    } catch (e) {
      this.showNotice("error", `Failed to archive client: ${String(e)}`);
    }
  }

  async refreshJobs() {
    const jobs = await api.listJobs(this.selectedClientId);
    this.jobs = jobs;
    const nextCache = { ...this.allJobsCache };
    for (const j of jobs) {
      nextCache[j.id] = j;
    }
    this.allJobsCache = nextCache;
    if (
      (this.selectedJobId === null || !jobs.some((j) => j.id === this.selectedJobId)) &&
      jobs.length > 0
    ) {
      this.selectedJobId = jobs[0].id;
    } else if (jobs.length === 0) {
      this.selectedJobId = null;
    }
    await this.refreshBoard();
  }

  async selectJob(jobId: number) {
    this.selectedJobId = jobId;
    await this.refreshBoard();
  }

  async jumpToBoard(clientId: number, jobId: number, candidateId?: number, stageId?: number) {
    this.selectedClientId = clientId;
    this.selectedJobId = jobId;
    this.pendingFocusCandidateId = candidateId ?? null;
    this.pendingFocusStageId = stageId ?? null;
    await this.refreshJobs();
    this.currentTab = "pipeline";
  }

  async refreshBoard() {
    if (this.selectedJobId === null) {
      this.stages = [];
      this.boardCards = [];
      return;
    }
    const board = await api.getJobBoard(this.selectedJobId);
    this.stages = board.stages;
    this.boardCards = board.cards;
    if (this.openJobIds.includes(this.selectedJobId)) {
      this.jobBoardsCache = {
        ...this.jobBoardsCache,
        [this.selectedJobId]: board,
      };
    }
  }

  async refreshTalentPool() {
    this.talentPool = await api.queryTalentPool(
      this.searchQuery,
      this.sourceFilter,
      200
    );
  }

  async refreshSources() {
    this.sources = await api.listSources();
  }

  async createSource(label: string) {
    try {
      const created = await api.createSource(label);
      await this.refreshSources();
      this.showNotice("success", `Added source "${created.label}".`);
      return created;
    } catch (e) {
      this.showNotice("error", `Failed to add source: ${String(e)}`);
      return null;
    }
  }

  async updateSource(sourceId: number, label: string) {
    try {
      const updated = await api.updateSource(sourceId, label);
      await Promise.all([this.refreshSources(), this.refreshTalentPool()]);
      this.showNotice("success", `Updated source to "${updated.label}".`);
      return updated;
    } catch (e) {
      this.showNotice("error", `Failed to update source: ${String(e)}`);
      return null;
    }
  }

  async deleteSource(sourceId: number) {
    try {
      await api.deleteSource(sourceId);
      await Promise.all([this.refreshSources(), this.refreshTalentPool()]);
      this.showNotice("success", "Source deleted (candidates reassigned to Direct).");
    } catch (e) {
      this.showNotice("error", `Failed to delete source: ${String(e)}`);
    }
  }

  async refreshTags() {
    this.tags = await api.listTags();
  }

  async createTag(name: string) {
    try {
      const created = await api.createTag(name);
      await this.refreshTags();
      this.showNotice("success", `Added tag "${created.name}".`);
      return created;
    } catch (e) {
      this.showNotice("error", `Failed to add tag: ${String(e)}`);
      return null;
    }
  }

  async updateTag(tagId: number, name: string) {
    try {
      const updated = await api.updateTag(tagId, name);
      await Promise.all([this.refreshTags(), this.refreshTalentPool(), this.refreshBoard()]);
      this.showNotice("success", `Renamed tag to "${updated.name}".`);
      return updated;
    } catch (e) {
      this.showNotice("error", `Failed to rename tag: ${String(e)}`);
      return null;
    }
  }

  async deleteTag(tagId: number) {
    try {
      await api.deleteTag(tagId);
      await Promise.all([this.refreshTags(), this.refreshTalentPool(), this.refreshBoard()]);
      this.showNotice("success", "Tag deleted from all candidates.");
    } catch (e) {
      this.showNotice("error", `Failed to delete tag: ${String(e)}`);
    }
  }

  async setSourceFilter(source: string | null) {
    this.sourceFilter = source;
    await this.refreshTalentPool();
  }

  async selectCandidate(
    candidateId: number,
    opts?: { focus?: boolean; expand?: boolean }
  ) {
    await this.openCandidateTab(candidateId, { focus: true, ...opts });
  }

  async moveCardToStage(applicationId: number, targetStageId: number, position = 0) {
    try {
      await api.moveCandidateStage(applicationId, targetStageId, position);
      await this.refreshBoard();
      if (this.selectedCandidateId !== null) {
        await this.refreshCachedCandidate(this.selectedCandidateId);
      }
      if (this.inspectedJobId !== null && this.inspectedJobId !== this.selectedJobId) {
        await this.refreshCachedJob(this.inspectedJobId);
      }
    } catch (e) {
      this.showNotice("error", `Failed to move candidate: ${String(e)}`);
    }
  }

  async submitCandidate(candidateId: number, jobId: number) {
    try {
      await api.submitCandidateToJob({
        job_id: jobId,
        candidate_profile_id: candidateId,
        stage_position: 0,
        rating: 4,
        status: "active",
      });
      this.submitModal = null;
      await Promise.all([
        this.refreshBoard(),
        this.refreshTalentPool(),
        this.refreshCachedCandidate(candidateId),
        this.refreshCachedJob(jobId),
      ]);
      this.showNotice("success", "Candidate submitted to requisition.");
    } catch (e) {
      this.showNotice("error", `Submission failed: ${String(e)}`);
    }
  }

  async submitCandidates(candidateIds: number[], jobId: number) {
    let submitted = 0;
    let failed = 0;
    for (const candidateId of candidateIds) {
      try {
        await api.submitCandidateToJob({
          job_id: jobId,
          candidate_profile_id: candidateId,
          stage_position: 0,
          rating: 4,
          status: "active",
        });
        submitted += 1;
      } catch {
        failed += 1;
      }
    }
    this.submitModal = null;
    await Promise.all([
      this.refreshBoard(),
      this.refreshTalentPool(),
      this.refreshCachedJob(jobId),
    ]);
    if (failed === 0) {
      this.showNotice("success", `Submitted ${submitted} candidate${submitted === 1 ? "" : "s"} to requisition.`);
    } else if (submitted > 0) {
      this.showNotice("info", `Submitted ${submitted} candidate(s); ${failed} skipped or failed.`);
    } else {
      this.showNotice("error", "Failed to submit selected candidates.");
    }
  }

  async deleteSubmission(applicationId: number, candidateId: number, jobId: number) {
    try {
      await api.deleteJobApplication(applicationId);
      await Promise.all([
        this.refreshBoard(),
        this.refreshTalentPool(),
        this.refreshCachedCandidate(candidateId),
        this.refreshCachedJob(jobId),
      ]);
      this.showNotice("success", "Submission removed.");
    } catch (e) {
      this.showNotice("error", `Failed to remove submission: ${String(e)}`);
    }
  }

  async deleteResume(resumeId: number, candidateId: number) {
    try {
      await api.deleteCandidateResume(resumeId);
      await Promise.all([
        this.refreshTalentPool(),
        this.refreshCachedCandidate(candidateId),
      ]);
      this.showNotice("success", "CV deleted.");
    } catch (e) {
      this.showNotice("error", `Failed to delete CV: ${String(e)}`);
    }
  }

  async addQuickNote(
    candidateId: number,
    content: string,
    jobApplicationId?: number | null,
    pinned = false,
  ) {
    try {
      await api.addNote(candidateId, content, jobApplicationId ?? null, pinned);
      await this.refreshCachedCandidate(candidateId);
      if (this.selectedJobId != null) {
        await this.selectJob(this.selectedJobId);
      }
      this.showNotice("success", "Note saved.");
    } catch (e) {
      this.showNotice("error", `Failed to save note: ${String(e)}`);
    }
  }

  async updateNote(
    candidateId: number,
    noteId: number,
    content: string,
    jobApplicationId?: number | null,
    pinned = false,
  ) {
    try {
      await api.updateNote(noteId, content, jobApplicationId ?? null, pinned);
      await this.refreshCachedCandidate(candidateId);
      if (this.selectedJobId != null) {
        await this.selectJob(this.selectedJobId);
      }
      this.showNotice("success", "Note updated.");
    } catch (e) {
      this.showNotice("error", `Failed to update note: ${String(e)}`);
    }
  }

  async deleteNote(candidateId: number, noteId: number) {
    try {
      await api.deleteNote(noteId);
      await this.refreshCachedCandidate(candidateId);
      if (this.selectedJobId != null) {
        await this.selectJob(this.selectedJobId);
      }
      this.showNotice("success", "Note deleted.");
    } catch (e) {
      this.showNotice("error", `Failed to delete note: ${String(e)}`);
    }
  }

  async addClientNote(clientId: number, content: string) {
    try {
      await api.addClientNote(clientId, content);
      const notes = await api.listClientNotes(clientId);
      this.clientNotesCache = { ...this.clientNotesCache, [clientId]: notes };
      this.showNotice("success", "Client note saved.");
    } catch (e) {
      this.showNotice("error", `Failed to save client note: ${String(e)}`);
    }
  }

  async updateClientNote(clientId: number, noteId: number, content: string) {
    try {
      await api.updateClientNote(noteId, content);
      const notes = await api.listClientNotes(clientId);
      this.clientNotesCache = { ...this.clientNotesCache, [clientId]: notes };
      this.showNotice("success", "Client note updated.");
    } catch (e) {
      this.showNotice("error", `Failed to update client note: ${String(e)}`);
    }
  }

  async deleteClientNote(clientId: number, noteId: number) {
    try {
      await api.deleteClientNote(noteId);
      const notes = await api.listClientNotes(clientId);
      this.clientNotesCache = { ...this.clientNotesCache, [clientId]: notes };
      this.showNotice("success", "Client note deleted.");
    } catch (e) {
      this.showNotice("error", `Failed to delete client note: ${String(e)}`);
    }
  }

  async addJobNote(jobId: number, content: string) {
    try {
      await api.addJobNote(jobId, content);
      const notes = await api.listJobNotes(jobId);
      this.jobNotesCache = { ...this.jobNotesCache, [jobId]: notes };
      this.showNotice("success", "Job note saved.");
    } catch (e) {
      this.showNotice("error", `Failed to save job note: ${String(e)}`);
    }
  }

  async updateJobNote(jobId: number, noteId: number, content: string) {
    try {
      await api.updateJobNote(noteId, content);
      const notes = await api.listJobNotes(jobId);
      this.jobNotesCache = { ...this.jobNotesCache, [jobId]: notes };
      this.showNotice("success", "Job note updated.");
    } catch (e) {
      this.showNotice("error", `Failed to update job note: ${String(e)}`);
    }
  }

  async deleteJobNote(jobId: number, noteId: number) {
    try {
      await api.deleteJobNote(noteId);
      const notes = await api.listJobNotes(jobId);
      this.jobNotesCache = { ...this.jobNotesCache, [jobId]: notes };
      this.showNotice("success", "Job note deleted.");
    } catch (e) {
      this.showNotice("error", `Failed to delete job note: ${String(e)}`);
    }
  }

  async updateCandidate(candidateId: number, payload: UpdateCandidateProfile) {
    try {
      await api.updateCandidate(candidateId, payload);
      await Promise.all([
        this.refreshBoard(),
        this.refreshTalentPool(),
        this.refreshCachedCandidate(candidateId),
        this.refreshTags(),
      ]);
      this.showNotice("success", "Candidate profile updated.");
    } catch (e) {
      this.showNotice("error", `Failed to update candidate: ${String(e)}`);
      throw e;
    }
  }

  async deleteCandidate(candidateId: number) {
    try {
      await api.deleteCandidate(candidateId);
      this.closeCandidateTab(candidateId);
      await Promise.all([this.refreshBoard(), this.refreshTalentPool()]);
      this.showNotice("success", "Candidate deleted.");
    } catch (e) {
      this.showNotice("error", `Failed to delete candidate: ${String(e)}`);
    }
  }

  async bulkUpdateCandidates(
    candidateIds: number[],
    patch: {
      source?: string;
      current_company?: string | null;
      current_title?: string | null;
      tags?: string | null;
      tagMode?: "append" | "replace";
    }
  ) {
    if (candidateIds.length === 0) return;
    const byId = new Map(this.talentPool.map((c) => [c.id, c]));
    let updatedCount = 0;
    try {
      for (const id of candidateIds) {
        const existing = byId.get(id);
        if (!existing) continue;
        let nextTags = existing.tags;
        if (patch.tags !== undefined) {
          if (patch.tagMode === "append" && existing.tags) {
            const merged = new Set(
              [...existing.tags.split(","), ...(patch.tags ?? "").split(",")]
                .map((t) => t.trim())
                .filter(Boolean)
            );
            nextTags = merged.size > 0 ? Array.from(merged).join(", ") : null;
          } else {
            nextTags = patch.tags;
          }
        }
        await api.updateCandidate(id, {
          first_name: existing.first_name,
          last_name: existing.last_name,
          email: existing.email,
          phone: existing.phone,
          linkedin_url: existing.linkedin_url,
          current_company:
            patch.current_company !== undefined ? patch.current_company : existing.current_company,
          current_title:
            patch.current_title !== undefined ? patch.current_title : existing.current_title,
          source: patch.source !== undefined ? patch.source : existing.source,
          tags: nextTags,
          notes: existing.notes,
        });
        updatedCount += 1;
      }
      await Promise.all([
        this.refreshBoard(),
        this.refreshTalentPool(),
        this.refreshTags(),
        ...candidateIds.map((id) => this.refreshCachedCandidate(id)),
      ]);
      this.showNotice(
        "success",
        `Updated ${updatedCount} candidate${updatedCount === 1 ? "" : "s"}.`
      );
    } catch (e) {
      this.showNotice("error", `Bulk update failed after ${updatedCount} candidate(s): ${String(e)}`);
      await Promise.all([this.refreshBoard(), this.refreshTalentPool()]);
      throw e;
    }
  }

  async bulkDeleteCandidates(candidateIds: number[]) {
    if (candidateIds.length === 0) return;
    let deletedCount = 0;
    try {
      for (const id of candidateIds) {
        await api.deleteCandidate(id);
        this.closeCandidateTab(id);
        deletedCount += 1;
      }
      await Promise.all([this.refreshBoard(), this.refreshTalentPool()]);
      this.showNotice(
        "success",
        `Deleted ${deletedCount} candidate${deletedCount === 1 ? "" : "s"}.`
      );
    } catch (e) {
      this.showNotice("error", `Bulk delete failed after ${deletedCount} candidate(s): ${String(e)}`);
      await Promise.all([this.refreshBoard(), this.refreshTalentPool()]);
    }
  }

  async updateApplicationRating(applicationId: number, rating: number | null) {
    try {
      await api.updateApplicationRating(applicationId, rating);
      await this.refreshBoard();
      if (this.selectedCandidateId !== null) {
        await this.refreshCachedCandidate(this.selectedCandidateId);
      }
    } catch (e) {
      this.showNotice("error", `Failed to update rating: ${String(e)}`);
    }
  }

  async updateApplicationStatus(applicationId: number, status: string) {
    try {
      await api.updateApplicationStatus(applicationId, status);
      await this.refreshBoard();
      if (this.selectedCandidateId !== null) {
        await this.refreshCachedCandidate(this.selectedCandidateId);
      }
      this.showNotice("success", `Submission marked as ${status}.`);
    } catch (e) {
      this.showNotice("error", `Failed to update status: ${String(e)}`);
    }
  }

  async createClient(payload: NewClient) {
    const client = await api.createClient(payload);
    await this.refreshClients();
    await this.selectClient(client.id);
    await this.openClientTab(client.id, { focus: true });
    this.showNotice("success", `Client "${client.name}" created.`);
    return client;
  }

  async updateClient(clientId: number, payload: UpdateClient) {
    try {
      const client = await api.updateClient(clientId, payload);
      await this.refreshClients();
      if (this.selectedCandidateId !== null) {
        await this.refreshCachedCandidate(this.selectedCandidateId);
      }
      this.showNotice("success", `Client "${client.name}" updated.`);
      return client;
    } catch (e) {
      this.showNotice("error", `Failed to update client: ${String(e)}`);
      throw e;
    }
  }

  async deleteClient(clientId: number) {
    const targetName = this.clients.find((c) => c.id === clientId)?.name;
    try {
      const jobsToClose = this.openJobIds.filter(
        (jid) => this.allJobsCache[jid]?.client_id === clientId
      );
      await api.deleteClient(clientId);
      this.closeClientTab(clientId);
      for (const jid of jobsToClose) {
        this.closeJobTab(jid);
      }
      await Promise.all([this.refreshClients(), this.refreshTalentPool()]);
      if (this.selectedCandidateId !== null) {
        await this.refreshCachedCandidate(this.selectedCandidateId);
      }
      this.showNotice(
        "success",
        targetName ? `Client "${targetName}" deleted.` : "Client deleted."
      );
    } catch (e) {
      this.showNotice("error", `Failed to delete client: ${String(e)}`);
    }
  }

  async createJob(payload: NewJob) {
    const job = await api.createJob(payload);
    if (this.selectedClientId !== null && this.selectedClientId !== job.client_id) {
      this.selectedClientId = job.client_id;
    }
    await this.refreshJobs();
    await this.selectJob(job.id);
    if (this.openClientIds.includes(job.client_id)) {
      const clientJobs = await api.listJobs(job.client_id);
      this.clientJobsCache = { ...this.clientJobsCache, [job.client_id]: clientJobs };
    }
    await this.openJobTab(job.id, { focus: true });
    this.showNotice("success", `Requisition "${job.title}" created.`);
    return job;
  }

  async updateJob(jobId: number, payload: UpdateJob) {
    try {
      const job = await api.updateJob(jobId, payload);
      this.allJobsCache = { ...this.allJobsCache, [job.id]: job };
      await this.refreshJobs();
      if (this.openClientIds.includes(job.client_id)) {
        const clientJobs = await api.listJobs(job.client_id);
        this.clientJobsCache = { ...this.clientJobsCache, [job.client_id]: clientJobs };
      }
      if (this.selectedCandidateId !== null) {
        await this.refreshCachedCandidate(this.selectedCandidateId);
      }
      this.showNotice("success", `Requisition "${job.title}" updated.`);
      return job;
    } catch (e) {
      this.showNotice("error", `Failed to update requisition: ${String(e)}`);
      throw e;
    }
  }

  async deleteJob(jobId: number) {
    const target = this.allJobsCache[jobId] ?? this.jobs.find((j) => j.id === jobId);
    const targetTitle = target?.title;
    try {
      await api.deleteJob(jobId);
      this.closeJobTab(jobId);
      if (this.selectedJobId === jobId) {
        this.selectedJobId = null;
      }
      const { [jobId]: _, ...restJobs } = this.allJobsCache;
      this.allJobsCache = restJobs;
      await Promise.all([this.refreshJobs(), this.refreshTalentPool()]);
      if (target && this.openClientIds.includes(target.client_id)) {
        const clientJobs = await api.listJobs(target.client_id);
        this.clientJobsCache = { ...this.clientJobsCache, [target.client_id]: clientJobs };
      }
      if (this.selectedCandidateId !== null) {
        await this.refreshCachedCandidate(this.selectedCandidateId);
      }
      this.showNotice(
        "success",
        targetTitle ? `Requisition "${targetTitle}" deleted.` : "Requisition deleted."
      );
    } catch (e) {
      this.showNotice("error", `Failed to delete requisition: ${String(e)}`);
    }
  }

  async createCandidate(payload: NewCandidateProfile) {
    const profile = await api.createCandidate(payload);
    await this.refreshTalentPool();
    await this.selectCandidate(profile.id);
    this.showAddCandidateModal = false;
    this.showNotice("success", `Added ${profile.first_name} ${profile.last_name} to Talent Pool.`);
    return profile;
  }

  async reparseCandidateResume(candidateId: number, resumeId: number, ocrEngine: string) {
    const updated = await api.reparseCandidateResume(candidateId, resumeId, ocrEngine);
    this.candidateDetailsCache = {
      ...this.candidateDetailsCache,
      [candidateId]: updated,
    };
    await Promise.all([this.refreshBoard(), this.refreshTalentPool()]);
    return updated;
  }

  private async handlePreviewResult(preview: PreviewIngestResult) {
    const editableItems = toEditablePreviewItems(preview);

    if (this.skipReviewOnMultiIngest) {
      const autoCommit = toAutoCommitItems(editableItems);
      await this.commitReviewedIngest(autoCommit, "bulk_sourcing", null);
      return;
    }

    if (editableItems.length === 0) {
      this.showNotice(
        "error",
        preview.errors[0] ?? "No resumes could be extracted from selection."
      );
      return;
    }

    this.reviewModal = {
      items: editableItems,
      errors: preview.errors,
    };
  }

  private async finalizeBatchIngest(res: IngestBatchResult): Promise<IngestBatchResult> {
    await this.refreshTalentPool();
    if (res.ingested.length > 0) {
      await this.selectCandidate(res.ingested[0].profile.id);
      this.currentTab = "talent_pool";
    }

    if (res.errors.length > 0 && res.ingested.length === 0) {
      this.showNotice("error", `Failed to ingest resume: ${res.errors[0]}`);
    } else if (res.errors.length > 0) {
      this.showNotice(
        "info",
        `Ingested ${res.ingested.length} resume(s) with ${res.errors.length} error(s).`
      );
    } else {
      this.showNotice("success", `Ingested ${res.ingested.length} resume(s) into Talent Pool.`);
    }
    return res;
  }

  async handleResumeFiles(paths: string[]) {
    const supported = paths.filter((p) => isSupportedResumeName(p));
    if (supported.length === 0) {
      this.showNotice("info", "No supported resume files selected (PDF, DOCX, DOC, or ZIP).");
      return;
    }

    const hasZip = supported.some((p) => p.toLowerCase().endsWith(".zip"));
    const isSingleNonZip = supported.length === 1 && !hasZip;

    if (isSingleNonZip) {
      await this.ingestResumes(supported);
      return;
    }

    this.ingesting = true;
    this.ingestingMessage = `Extracting & parsing ${supported.length} item${supported.length === 1 ? "" : "s"}...`;
    try {
      const preview = await api.previewIngestResumes(supported);
      await this.handlePreviewResult(preview);
    } catch (e) {
      this.showNotice("error", `Resume preview failed: ${String(e)}`);
    } finally {
      this.ingesting = false;
      this.ingestingMessage = null;
    }
  }

  async handleResumeFileObjects(files: File[]) {
    const supported = files.filter((f) => isSupportedResumeName(f.name));
    if (supported.length === 0) {
      this.showNotice("info", "No supported resume files selected (PDF, DOCX, DOC, or ZIP).");
      return;
    }

    const hasZip = supported.some((f) => f.name.toLowerCase().endsWith(".zip"));
    const isSingleNonZip = supported.length === 1 && !hasZip;

    if (isSingleNonZip) {
      await this.ingestResumeFiles(supported);
      return;
    }

    this.ingesting = true;
    this.ingestingMessage = `Uploading & parsing ${supported.length} item${supported.length === 1 ? "" : "s"}...`;
    try {
      const preview = await api.previewIngestResumeFiles(supported);
      await this.handlePreviewResult(preview);
    } catch (e) {
      this.showNotice("error", `Resume preview failed: ${String(e)}`);
    } finally {
      this.ingesting = false;
      this.ingestingMessage = null;
    }
  }

  async commitReviewedIngest(
    items: CommitResumeItem[],
    source: string | null,
    jobId: number | null
  ) {
    this.ingesting = true;
    this.ingestingMessage = `Saving ${items.length} resume${items.length === 1 ? "" : "s"} to Talent Pool...`;
    try {
      const res = await api.commitIngestResumes(items, source, jobId);
      this.reviewModal = null;
      await Promise.all([this.refreshBoard(), this.refreshTalentPool()]);
      if (res.ingested.length > 0) {
        await this.selectCandidate(res.ingested[0].profile.id);
        this.currentTab = jobId ? "pipeline" : "talent_pool";
      }

      const summary = [
        res.created > 0 ? `${res.created} created` : null,
        res.updated > 0 ? `${res.updated} updated` : null,
        res.skipped > 0 ? `${res.skipped} duplicate(s) skipped` : null,
        res.submitted > 0 ? `${res.submitted} submitted` : null,
        res.errors.length > 0 ? `${res.errors.length} error(s)` : null,
      ]
        .filter(Boolean)
        .join(" • ");

      this.showNotice(
        res.errors.length > 0 && res.ingested.length === 0 ? "error" : "success",
        summary || "Batch ingest complete."
      );
    } catch (e) {
      this.showNotice("error", `Batch ingest failed: ${String(e)}`);
    } finally {
      this.ingesting = false;
      this.ingestingMessage = null;
    }
  }

  async ingestResumes(paths: string[]): Promise<IngestBatchResult | null> {
    const resumePaths = paths.filter((p) => isSingleIngestableName(p));
    if (resumePaths.length === 0) {
      this.showNotice("info", "No supported resume files selected.");
      return null;
    }

    this.ingesting = true;
    this.ingestingMessage = `Ingesting ${resumePaths.length} resume${resumePaths.length === 1 ? "" : "s"}...`;
    try {
      const res = await api.ingestResumes(resumePaths);
      return await this.finalizeBatchIngest(res);
    } catch (e) {
      this.showNotice("error", `Resume ingestion failed: ${String(e)}`);
      return null;
    } finally {
      this.ingesting = false;
      this.ingestingMessage = null;
    }
  }

  async ingestResumeFiles(files: File[]): Promise<IngestBatchResult | null> {
    const resumeFiles = files.filter((f) => isSingleIngestableName(f.name));
    if (resumeFiles.length === 0) {
      this.showNotice("info", "No supported resume files selected.");
      return null;
    }

    this.ingesting = true;
    this.ingestingMessage = `Ingesting ${resumeFiles.length} resume${resumeFiles.length === 1 ? "" : "s"}...`;
    try {
      const res = await api.ingestResumeFiles(resumeFiles);
      return await this.finalizeBatchIngest(res);
    } catch (e) {
      this.showNotice("error", `Resume ingestion failed: ${String(e)}`);
      return null;
    } finally {
      this.ingesting = false;
      this.ingestingMessage = null;
    }
  }

  async openResumeDialog() {
    try {
      if (isTauri) {
        const { open } = await import("@tauri-apps/plugin-dialog");
        const selected = await open({
          title: "Select Resumes (PDF, DOCX, DOC, ZIP)",
          multiple: true,
          filters: [
            { name: "Resumes & Archives", extensions: ["pdf", "docx", "doc", "zip"] },
          ],
        });
        if (!selected) return;
        const paths = Array.isArray(selected) ? selected : [selected];
        await this.handleResumeFiles(paths);
        return;
      }

      if (this.fileInputEl) {
        this.fileInputEl.value = "";
        this.fileInputEl.click();
        return;
      }

      const input = document.createElement("input");
      input.type = "file";
      input.multiple = true;
      input.accept = ".pdf,.docx,.doc,.zip";
      input.className = "hidden";
      input.onchange = () => {
        const picked = Array.from(input.files ?? []);
        input.remove();
        if (picked.length > 0) {
          void this.handleResumeFileObjects(picked);
        }
      };
      document.body.appendChild(input);
      input.click();
    } catch (e) {
      this.showNotice("error", `Could not open file picker: ${String(e)}`);
    }
  }

  async openResumeExternal(resume: Pick<CandidateResume, "id" | "file_path" | "file_name">) {
    try {
      await api.openResumeExternal(resume);
    } catch (e) {
      this.showNotice("error", `Failed to open resume: ${String(e)}`);
    }
  }

  calendarModal = $state<CalendarModalState | null>(null);
  calendarRefreshTick = $state(0);

  openCalendarEventModal(initial: CalendarModalState = {}) {
    this.calendarModal = initial;
  }

  closeCalendarEventModal() {
    this.calendarModal = null;
  }

  bumpCalendarRefresh() {
    this.calendarRefreshTick += 1;
  }

  openEventTab(
    event: import("./api").CalendarEventItem,
    opts?: { focus?: boolean }
  ) {
    this.eventCache = { ...this.eventCache, [event.id]: event };
    if (!this.openEventIds.includes(event.id)) {
      this.openEventIds = [...this.openEventIds, event.id];
    }
    this.inspectedEventId = event.id;
    this.inspectorEntity = "event";
    if (opts?.focus ?? true) {
      this.inspectorCollapsed = false;
    }
    void this.loadEventNotes(event.id);
  }

  async loadEventNotes(eventId: number) {
    try {
      const notes = await api.listEventNotes(eventId);
      this.eventNotesCache = { ...this.eventNotesCache, [eventId]: notes };
    } catch {
      // ignore
    }
  }

  async addEventNote(eventId: number, content: string) {
    const note = await api.addEventNote(eventId, content);
    const existing = this.eventNotesCache[eventId] ?? [];
    this.eventNotesCache = { ...this.eventNotesCache, [eventId]: [note, ...existing] };
  }

  async updateEventNote(eventId: number, noteId: number, content: string) {
    const updated = await api.updateEventNote(noteId, content);
    const existing = this.eventNotesCache[eventId] ?? [];
    this.eventNotesCache = {
      ...this.eventNotesCache,
      [eventId]: existing.map((n) => (n.id === noteId ? updated : n)),
    };
  }

  async deleteEventNote(eventId: number, noteId: number) {
    await api.deleteEventNote(noteId);
    const existing = this.eventNotesCache[eventId] ?? [];
    this.eventNotesCache = {
      ...this.eventNotesCache,
      [eventId]: existing.filter((n) => n.id !== noteId),
    };
  }

  closeEventTab(eventId: number) {
    const { nextIds, nextActive } = removeTabId(
      this.openEventIds,
      eventId,
      this.inspectedEventId
    );
    this.openEventIds = nextIds;
    this.inspectedEventId = nextActive;
    if (nextIds.length === 0 && this.inspectorEntity === "event") {
      if (this.openTalentIds.length > 0) this.inspectorEntity = "talent";
      else if (this.openJobIds.length > 0) this.inspectorEntity = "job";
      else if (this.openClientIds.length > 0) this.inspectorEntity = "client";
      else this.inspectorCollapsed = true;
    }
  }
}

export const ats = new AtsStore();
