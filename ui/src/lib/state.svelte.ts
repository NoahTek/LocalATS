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
import * as ingestStore from "./store/ingest";
import * as tabStore from "./store/tabs";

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

  submitModal = $state<SubmitModalState | null>(null);
  candidateModal = $state<{ candidate?: CandidateProfile } | null>(null);
  clientModal = $state<{ client?: Client } | null>(null);
  jobModal = $state<{ job?: Job; defaultClientId?: number } | null>(null);
  reviewModal = $state<ReviewModalState | null>(null);
  skipReviewOnMultiIngest = $state(false);
  sidebarCollapsed = $state(typeof window !== "undefined" ? window.innerWidth < 1024 : false);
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
    if (!this.sidebarCollapsed && typeof window !== "undefined" && window.innerWidth < 1024) {
      this.inspectorCollapsed = true;
      this.inspectorMaximized = false;
    }
  }

  inspectorMaximized = $state(false);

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

  selectTab(tab: AppTab) {
    this.currentTab = tab;
    this.inspectorMaximized = false;
    if (typeof window !== "undefined" && window.innerWidth < 1024) {
      this.sidebarCollapsed = true;
    }
  }

  private noticeTimer: ReturnType<typeof setTimeout> | null = null;
  fileInputEl: HTMLInputElement | null = null;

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

  async openCandidateTab(
    candidateId: number,
    opts?: { focus?: boolean; expand?: boolean; edit?: boolean; focusNote?: boolean }
  ) {
    return tabStore.openCandidateTab(this, candidateId, opts);
  }

  closeCandidateTab(candidateId: number) {
    tabStore.closeCandidateTab(this, candidateId);
  }

  async openJobTab(
    jobId: number,
    opts?: { focus?: boolean; expand?: boolean; edit?: boolean; focusNote?: boolean }
  ) {
    return tabStore.openJobTab(this, jobId, opts);
  }

  closeJobTab(jobId: number) {
    tabStore.closeJobTab(this, jobId);
  }

  async openClientTab(
    clientId: number,
    opts?: { focus?: boolean; expand?: boolean; edit?: boolean; focusNote?: boolean }
  ) {
    return tabStore.openClientTab(this, clientId, opts);
  }

  closeClientTab(clientId: number) {
    tabStore.closeClientTab(this, clientId);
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
    await this.runAction(
      "Failed to archive client",
      async () => {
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
      },
      { successMessage: `Archived ${client.name}.` }
    );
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
    return this.runAction(
      "Failed to add source",
      async () => {
        const created = await api.createSource(label);
        await this.refreshSources();
        return created;
      },
      { successMessage: (c) => `Added source "${c.label}".` }
    );
  }

  async updateSource(sourceId: number, label: string) {
    return this.runAction(
      "Failed to update source",
      async () => {
        const updated = await api.updateSource(sourceId, label);
        await Promise.all([this.refreshSources(), this.refreshTalentPool()]);
        return updated;
      },
      { successMessage: (u) => `Updated source to "${u.label}".` }
    );
  }

  async deleteSource(sourceId: number) {
    await this.runAction(
      "Failed to delete source",
      async () => {
        await api.deleteSource(sourceId);
        await Promise.all([this.refreshSources(), this.refreshTalentPool()]);
      },
      { successMessage: "Source deleted (candidates reassigned to Direct)." }
    );
  }

  async refreshTags() {
    this.tags = await api.listTags();
  }

  async createTag(name: string) {
    return this.runAction(
      "Failed to add tag",
      async () => {
        const created = await api.createTag(name);
        await this.refreshTags();
        return created;
      },
      { successMessage: (c) => `Added tag "${c.name}".` }
    );
  }

  async updateTag(tagId: number, name: string) {
    return this.runAction(
      "Failed to rename tag",
      async () => {
        const updated = await api.updateTag(tagId, name);
        await Promise.all([this.refreshTags(), this.refreshTalentPool(), this.refreshBoard()]);
        return updated;
      },
      { successMessage: (u) => `Renamed tag to "${u.name}".` }
    );
  }

  async deleteTag(tagId: number) {
    await this.runAction(
      "Failed to delete tag",
      async () => {
        await api.deleteTag(tagId);
        await Promise.all([this.refreshTags(), this.refreshTalentPool(), this.refreshBoard()]);
      },
      { successMessage: "Tag deleted from all candidates." }
    );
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
    await this.runAction("Failed to move candidate", async () => {
      await api.moveCandidateStage(applicationId, targetStageId, position);
      await this.refreshBoard();
      if (this.selectedCandidateId !== null) {
        await this.refreshCachedCandidate(this.selectedCandidateId);
      }
      if (this.inspectedJobId !== null && this.inspectedJobId !== this.selectedJobId) {
        await this.refreshCachedJob(this.inspectedJobId);
      }
    });
  }

  async submitCandidate(candidateId: number, jobId: number) {
    await this.runAction(
      "Submission failed",
      async () => {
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
      },
      { successMessage: "Candidate submitted to requisition." }
    );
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
    await this.runAction(
      "Failed to remove submission",
      async () => {
        await api.deleteJobApplication(applicationId);
        await Promise.all([
          this.refreshBoard(),
          this.refreshTalentPool(),
          this.refreshCachedCandidate(candidateId),
          this.refreshCachedJob(jobId),
        ]);
      },
      { successMessage: "Submission removed." }
    );
  }

  async deleteResume(resumeId: number, candidateId: number) {
    await this.runAction(
      "Failed to delete CV",
      async () => {
        await api.deleteCandidateResume(resumeId);
        await Promise.all([this.refreshTalentPool(), this.refreshCachedCandidate(candidateId)]);
      },
      { successMessage: "CV deleted." }
    );
  }

  private async refreshAfterCandidateNote(candidateId: number) {
    await this.refreshCachedCandidate(candidateId);
    if (this.selectedJobId != null) {
      await this.selectJob(this.selectedJobId);
    }
  }

  async addQuickNote(
    candidateId: number,
    content: string,
    jobApplicationId?: number | null,
    pinned = false,
  ) {
    await this.runAction(
      "Failed to save note",
      async () => {
        await api.addNote(candidateId, content, jobApplicationId ?? null, pinned);
        await this.refreshAfterCandidateNote(candidateId);
      },
      { successMessage: "Note saved." }
    );
  }

  async updateNote(
    candidateId: number,
    noteId: number,
    content: string,
    jobApplicationId?: number | null,
    pinned = false,
  ) {
    await this.runAction(
      "Failed to update note",
      async () => {
        await api.updateNote(noteId, content, jobApplicationId ?? null, pinned);
        await this.refreshAfterCandidateNote(candidateId);
      },
      { successMessage: "Note updated." }
    );
  }

  async deleteNote(candidateId: number, noteId: number) {
    await this.runAction(
      "Failed to delete note",
      async () => {
        await api.deleteNote(noteId);
        await this.refreshAfterCandidateNote(candidateId);
      },
      { successMessage: "Note deleted." }
    );
  }

  async addClientNote(clientId: number, content: string) {
    await this.runAction(
      "Failed to save client note",
      async () => {
        await api.addClientNote(clientId, content);
        this.clientNotesCache = { ...this.clientNotesCache, [clientId]: await api.listClientNotes(clientId) };
      },
      { successMessage: "Client note saved." }
    );
  }

  async updateClientNote(clientId: number, noteId: number, content: string) {
    await this.runAction(
      "Failed to update client note",
      async () => {
        await api.updateClientNote(noteId, content);
        this.clientNotesCache = { ...this.clientNotesCache, [clientId]: await api.listClientNotes(clientId) };
      },
      { successMessage: "Client note updated." }
    );
  }

  async deleteClientNote(clientId: number, noteId: number) {
    await this.runAction(
      "Failed to delete client note",
      async () => {
        await api.deleteClientNote(noteId);
        this.clientNotesCache = { ...this.clientNotesCache, [clientId]: await api.listClientNotes(clientId) };
      },
      { successMessage: "Client note deleted." }
    );
  }

  async addJobNote(jobId: number, content: string) {
    await this.runAction(
      "Failed to save job note",
      async () => {
        await api.addJobNote(jobId, content);
        this.jobNotesCache = { ...this.jobNotesCache, [jobId]: await api.listJobNotes(jobId) };
      },
      { successMessage: "Job note saved." }
    );
  }

  async updateJobNote(jobId: number, noteId: number, content: string) {
    await this.runAction(
      "Failed to update job note",
      async () => {
        await api.updateJobNote(noteId, content);
        this.jobNotesCache = { ...this.jobNotesCache, [jobId]: await api.listJobNotes(jobId) };
      },
      { successMessage: "Job note updated." }
    );
  }

  async deleteJobNote(jobId: number, noteId: number) {
    await this.runAction(
      "Failed to delete job note",
      async () => {
        await api.deleteJobNote(noteId);
        this.jobNotesCache = { ...this.jobNotesCache, [jobId]: await api.listJobNotes(jobId) };
      },
      { successMessage: "Job note deleted." }
    );
  }

  async updateCandidate(candidateId: number, payload: UpdateCandidateProfile) {
    await this.runAction(
      "Failed to update candidate",
      async () => {
        await api.updateCandidate(candidateId, payload);
        await Promise.all([
          this.refreshBoard(),
          this.refreshTalentPool(),
          this.refreshCachedCandidate(candidateId),
          this.refreshTags(),
        ]);
      },
      { successMessage: "Candidate profile updated.", rethrow: true }
    );
  }

  async deleteCandidate(candidateId: number) {
    await this.runAction(
      "Failed to delete candidate",
      async () => {
        await api.deleteCandidate(candidateId);
        this.closeCandidateTab(candidateId);
        await Promise.all([this.refreshBoard(), this.refreshTalentPool()]);
      },
      { successMessage: "Candidate deleted." }
    );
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
    return bulkStore.bulkUpdateCandidates(this, candidateIds, patch);
  }

  async bulkDeleteCandidates(candidateIds: number[]) {
    return bulkStore.bulkDeleteCandidates(this, candidateIds);
  }

  async updateApplicationRating(applicationId: number, rating: number | null) {
    await this.runAction("Failed to update rating", async () => {
      await api.updateApplicationRating(applicationId, rating);
      await this.refreshBoard();
      if (this.selectedCandidateId !== null) {
        await this.refreshCachedCandidate(this.selectedCandidateId);
      }
    });
  }

  async updateApplicationStatus(applicationId: number, status: string) {
    await this.runAction(
      "Failed to update status",
      async () => {
        await api.updateApplicationStatus(applicationId, status);
        await this.refreshBoard();
        if (this.selectedCandidateId !== null) {
          await this.refreshCachedCandidate(this.selectedCandidateId);
        }
      },
      { successMessage: `Submission marked as ${status}.` }
    );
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
    return this.runAction(
      "Failed to update client",
      async () => {
        const client = await api.updateClient(clientId, payload);
        await this.refreshClients();
        if (this.selectedCandidateId !== null) {
          await this.refreshCachedCandidate(this.selectedCandidateId);
        }
        return client;
      },
      { successMessage: (c) => `Client "${c.name}" updated.`, rethrow: true }
    );
  }

  async deleteClient(clientId: number) {
    const targetName = this.clients.find((c) => c.id === clientId)?.name;
    await this.runAction(
      "Failed to delete client",
      async () => {
        const jobsToClose = this.openJobIds.filter(
          (jid) => this.allJobsCache[jid]?.client_id === clientId
        );
        await api.deleteClient(clientId);
        this.closeClientTab(clientId);
        for (const jid of jobsToClose) this.closeJobTab(jid);
        await Promise.all([this.refreshClients(), this.refreshTalentPool()]);
        if (this.selectedCandidateId !== null) {
          await this.refreshCachedCandidate(this.selectedCandidateId);
        }
      },
      { successMessage: targetName ? `Client "${targetName}" deleted.` : "Client deleted." }
    );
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
    return this.runAction(
      "Failed to update requisition",
      async () => {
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
        return job;
      },
      { successMessage: (j) => `Requisition "${j.title}" updated.`, rethrow: true }
    );
  }

  async deleteJob(jobId: number) {
    const target = this.allJobsCache[jobId] ?? this.jobs.find((j) => j.id === jobId);
    const targetTitle = target?.title;
    await this.runAction(
      "Failed to delete requisition",
      async () => {
        await api.deleteJob(jobId);
        this.closeJobTab(jobId);
        if (this.selectedJobId === jobId) this.selectedJobId = null;
        this.allJobsCache = tabStore.omitKey(this.allJobsCache, jobId);
        await Promise.all([this.refreshJobs(), this.refreshTalentPool()]);
        if (target && this.openClientIds.includes(target.client_id)) {
          const clientJobs = await api.listJobs(target.client_id);
          this.clientJobsCache = { ...this.clientJobsCache, [target.client_id]: clientJobs };
        }
        if (this.selectedCandidateId !== null) {
          await this.refreshCachedCandidate(this.selectedCandidateId);
        }
      },
      { successMessage: targetTitle ? `Requisition "${targetTitle}" deleted.` : "Requisition deleted." }
    );
  }

  async createCandidate(payload: NewCandidateProfile) {
    const profile = await api.createCandidate(payload);
    await this.refreshTalentPool();
    await this.selectCandidate(profile.id);
    this.candidateModal = null;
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

  async handleResumeFiles(paths: string[]) {
    return ingestStore.handleResumeFiles(this, paths);
  }

  async handleResumeFileObjects(files: File[]) {
    return ingestStore.handleResumeFileObjects(this, files);
  }

  async commitReviewedIngest(
    items: CommitResumeItem[],
    source: string | null,
    jobId: number | null
  ) {
    return ingestStore.commitReviewedIngest(this, items, source, jobId);
  }

  async ingestResumes(paths: string[]): Promise<IngestBatchResult | null> {
    return ingestStore.ingestResumes(this, paths);
  }

  async ingestResumeFiles(files: File[]): Promise<IngestBatchResult | null> {
    return ingestStore.ingestResumeFiles(this, files);
  }

  async openResumeDialog() {
    return ingestStore.openResumeDialog(this);
  }

  async openResumeExternal(resume: Pick<CandidateResume, "id" | "file_path" | "file_name">) {
    await this.runAction("Failed to open resume", () => api.openResumeExternal(resume));
  }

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
    event: CalendarEventItem,
    opts?: { focus?: boolean }
  ) {
    tabStore.openEventTab(this, event, opts);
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
    tabStore.closeEventTab(this, eventId);
  }
}

export const ats = new AtsStore();
