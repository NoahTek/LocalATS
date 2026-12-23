import type {
  CalendarEventItem,
  CandidateBoardCard,
  CandidateDetails,
  CandidatePoolEntry,
  CandidateProfile,
  CandidateResume,
  CandidateSource,
  Client,
  ClientNote,
  CommitResumeItem,
  EventNote,
  Job,
  JobAttachment,
  JobBoardData,
  JobNote,
  NewCandidateProfile,
  NewClient,
  NewJob,
  PipelineStage,
  TagRecord,
  UpdateCandidateProfile,
  UpdateClient,
  UpdateJob,
} from "../api";
import type {
  AppTab,
  CalendarModalState,
  InspectorEntity,
  InspectorTab,
  NoticeState,
  ReviewModalState,
  SubmitModalState,
} from "../store-types";

export interface AtsStoreContext {
  currentTab: AppTab;
  inspectorEntity: InspectorEntity;
  inspectorTab: InspectorTab;
  pendingScrollToNoteId: number | null;
  pendingFocusCandidateId: number | null;
  pendingFocusStageId: number | null;
  loading: boolean;
  ingesting: boolean;
  ingestingMessage: string | null;
  notice: NoticeState | null;

  clients: Client[];
  jobs: Job[];
  stages: PipelineStage[];
  boardCards: CandidateBoardCard[];
  talentPool: CandidatePoolEntry[];
  sources: CandidateSource[];
  tags: TagRecord[];

  selectedClientId: number | null;
  selectedJobId: number | null;
  pendingFocusNote: boolean;
  pendingEditPipelineJobId: number | null;
  selectedCandidateId: number | null;

  openTalentIds: number[];
  openJobIds: number[];
  openClientIds: number[];
  openEventIds: number[];

  inspectedJobId: number | null;
  inspectedClientId: number | null;
  inspectedEventId: number | null;

  candidateDetailsCache: Record<number, CandidateDetails>;
  allJobsCache: Record<number, Job>;
  jobBoardsCache: Record<number, JobBoardData>;
  jobNotesCache: Record<number, JobNote[]>;
  jobAttachmentsCache: Record<number, JobAttachment[]>;
  clientJobsCache: Record<number, Job[]>;
  clientNotesCache: Record<number, ClientNote[]>;
  eventCache: Record<number, CalendarEventItem>;
  eventNotesCache: Record<number, EventNote[]>;

  readonly selectedDetails: CandidateDetails | null;
  readonly inspectedJob: Job | null;
  readonly inspectedClient: Client | null;
  readonly inspectedEvent: CalendarEventItem | null;
  readonly hasOpenInspectorTabs: boolean;

  searchQuery: string;
  sourceFilter: string | null;
  talentStatusFilter: "active" | "archived";

  submitModal: SubmitModalState | null;
  candidateModal: { candidate?: CandidateProfile } | null;
  clientModal: { client?: Client } | null;
  jobModal: { job?: Job; defaultClientId?: number } | null;
  reviewModal: ReviewModalState | null;
  pendingReview: ReviewModalState | null;
  calendarModal: CalendarModalState | null;
  calendarRefreshTick: number;
  skipReviewOnMultiIngest: boolean;
  sidebarCollapsed: boolean;
  inspectorCollapsed: boolean;
  inspectorMaximized: boolean;
  showCollapsedInspectorTabs: boolean;
  clientsPanelCollapsed: boolean;
  unscheduledPanelCollapsed: boolean;
  fileInputEl: HTMLInputElement | null;

  setShowCollapsedInspectorTabs(value: boolean): void;
  toggleSidebar(): void;
  toggleInspector(): void;
  toggleInspectorMaximized(): void;
  toggleClientsPanel(): void;
  toggleUnscheduledPanel(): void;
  selectTab(tab: AppTab): void;
  registerFileInput(el: HTMLInputElement | null): void;
  showNotice(kind: NoticeState["kind"], message: string, autoHideMs?: number): void;
  clearNotice(): void;
  runAction<T>(
    errorPrefix: string,
    fn: () => Promise<T>,
    opts: { successMessage?: string | ((result: T) => string); rethrow: true }
  ): Promise<T>;
  runAction<T>(
    errorPrefix: string,
    fn: () => Promise<T>,
    opts?: { successMessage?: string | ((result: T) => string); rethrow?: false }
  ): Promise<T | null>;
  refreshCachedCandidate(candidateId: number): Promise<void>;
  refreshCachedJob(jobId: number): Promise<void>;
  openResumeExternal(
    resume: Pick<CandidateResume, "id" | "file_path" | "file_name">
  ): Promise<void>;
  bumpCalendarRefresh(): void;

  // tabs
  openCandidateTab(
    candidateId: number,
    opts?: { focus?: boolean; expand?: boolean; focusNote?: boolean }
  ): Promise<void>;
  closeCandidateTab(candidateId: number): void;
  openJobTab(
    jobId: number,
    opts?: { focus?: boolean; expand?: boolean; focusNote?: boolean }
  ): Promise<void>;
  closeJobTab(jobId: number): void;
  openClientTab(
    clientId: number,
    opts?: { focus?: boolean; expand?: boolean; focusNote?: boolean }
  ): Promise<void>;
  closeClientTab(clientId: number): void;
  closeAllTabs(entity: InspectorEntity): void;
  openEventTab(event: CalendarEventItem, opts?: { focus?: boolean }): void;
  closeEventTab(eventId: number): void;

  // clients
  refreshClients(autoSelectFirst?: boolean): Promise<void>;
  selectClient(clientId: number | null): Promise<void>;
  archiveClient(clientId: number): Promise<void>;
  createClient(payload: NewClient): Promise<Client>;
  updateClient(clientId: number, payload: UpdateClient): Promise<Client>;
  deleteClient(clientId: number): Promise<void>;
  addClientNote(clientId: number, content: string, pinned?: boolean): Promise<void>;
  updateClientNote(
    clientId: number,
    noteId: number,
    content: string,
    pinned?: boolean
  ): Promise<void>;
  deleteClientNote(clientId: number, noteId: number): Promise<void>;

  // jobs
  refreshJobs(): Promise<void>;
  selectJob(jobId: number): Promise<void>;
  jumpToBoard(
    clientId: number,
    jobId: number,
    candidateId?: number,
    stageId?: number
  ): Promise<void>;
  refreshBoard(): Promise<void>;
  moveCardToStage(applicationId: number, targetStageId: number, position?: number): Promise<void>;
  submitCandidate(candidateId: number, jobId: number, rating?: number | null): Promise<void>;
  submitCandidates(candidateIds: number[], jobId: number, rating?: number | null): Promise<void>;
  deleteSubmission(applicationId: number, candidateId: number, jobId: number): Promise<void>;
  updateApplicationRating(applicationId: number, rating: number | null): Promise<void>;
  updateApplicationStatus(applicationId: number, status: string): Promise<void>;
  createJob(payload: NewJob): Promise<Job>;
  updateJob(jobId: number, payload: UpdateJob): Promise<Job>;
  archiveJob(jobId: number): Promise<void>;
  deleteJob(jobId: number): Promise<void>;
  addJobNote(jobId: number, content: string, pinned?: boolean): Promise<void>;
  updateJobNote(jobId: number, noteId: number, content: string, pinned?: boolean): Promise<void>;
  deleteJobNote(jobId: number, noteId: number): Promise<void>;
  refreshJobAttachments(jobId: number): Promise<void>;
  attachJobFilePaths(jobId: number, paths: string[]): Promise<void>;
  uploadJobAttachmentFiles(jobId: number, files: File[]): Promise<void>;
  deleteJobAttachment(jobId: number, attachmentId: number): Promise<void>;
  openJobAttachment(
    attachment: Pick<JobAttachment, "id" | "file_path" | "file_name">
  ): Promise<void>;
  downloadJobAttachment(
    attachment: Pick<JobAttachment, "id" | "file_path" | "file_name">
  ): Promise<void>;

  // talent
  refreshTalentPool(): Promise<void>;
  setTalentStatusFilter(status: "active" | "archived"): Promise<void>;
  refreshSources(): Promise<void>;
  createSource(label: string): Promise<CandidateSource | null>;
  updateSource(sourceId: number, label: string): Promise<CandidateSource | null>;
  deleteSource(sourceId: number): Promise<void>;
  refreshTags(): Promise<void>;
  createTag(name: string): Promise<TagRecord | null>;
  updateTag(tagId: number, name: string): Promise<TagRecord | null>;
  deleteTag(tagId: number): Promise<void>;
  setSourceFilter(source: string | null): Promise<void>;
  deleteResume(resumeId: number, candidateId: number): Promise<void>;
  addQuickNote(
    candidateId: number,
    content: string,
    jobApplicationId?: number | null,
    pinned?: boolean
  ): Promise<void>;
  updateNote(
    candidateId: number,
    noteId: number,
    content: string,
    jobApplicationId?: number | null,
    pinned?: boolean
  ): Promise<void>;
  deleteNote(candidateId: number, noteId: number): Promise<void>;
  createCandidate(payload: NewCandidateProfile): Promise<CandidateProfile>;
  updateCandidate(candidateId: number, payload: UpdateCandidateProfile): Promise<void>;
  setCandidateStatus(candidateId: number, status: "active" | "archived"): Promise<void>;
  deleteCandidate(candidateId: number): Promise<void>;
  reparseCandidateResume(
    candidateId: number,
    resumeId: number,
    ocrEngine: string
  ): Promise<CandidateDetails>;
  updateCandidateResumeText(
    candidateId: number,
    resumeId: number,
    rawText: string
  ): Promise<CandidateDetails>;

  // bulk
  bulkUpdateCandidates(
    candidateIds: number[],
    patch: {
      source?: string;
      current_company?: string | null;
      current_title?: string | null;
      tags?: string | null;
      tagMode?: "append" | "replace";
    }
  ): Promise<void>;
  bulkSetCandidateStatus(candidateIds: number[], status: "active" | "archived"): Promise<void>;
  bulkDeleteCandidates(candidateIds: number[]): Promise<void>;

  // ingest
  handleResumeFiles(paths: string[]): Promise<void>;
  handleResumeFileObjects(files: File[]): Promise<void>;
  commitReviewedIngest(
    items: CommitResumeItem[],
    source: string | null,
    jobId: number | null
  ): Promise<void>;
  openResumeDialog(): Promise<void>;
  openPendingReview(): void;
  dismissPendingReview(): void;

  // modals
  openCandidateModal(candidate?: CandidateProfile): void;
  openCandidateEditModal(candidateId: number): Promise<void>;
  closeCandidateModal(): void;
  openClientModal(client?: Client): void;
  closeClientModal(): void;
  openJobModal(opts?: { job?: Job; defaultClientId?: number }): void;
  closeJobModal(): void;
  openCalendarEventModal(initial?: CalendarModalState): void;
  closeCalendarEventModal(): void;

  // calendar
  loadEventNotes(eventId: number): Promise<void>;
  addEventNote(eventId: number, content: string, pinned?: boolean): Promise<void>;
  updateEventNote(
    eventId: number,
    noteId: number,
    content: string,
    pinned?: boolean
  ): Promise<void>;
  deleteEventNote(eventId: number, noteId: number): Promise<void>;

  // store-level helpers
  selectCandidate(candidateId: number, opts?: { focus?: boolean; expand?: boolean }): Promise<void>;
  init(): Promise<void>;
}

const requestIdsByContext = new WeakMap<object, Map<string, number>>();

/** Advance and return a monotonic request ID for a named async operation on a store instance. */
export function nextRequestId(ctx: object, key: string): number {
  let map = requestIdsByContext.get(ctx);
  if (!map) {
    map = new Map<string, number>();
    requestIdsByContext.set(ctx, map);
  }
  const next = (map.get(key) ?? 0) + 1;
  map.set(key, next);
  return next;
}

/** Return true if `id` is still the latest request ID issued for `key` on `ctx`. */
export function isCurrentRequest(ctx: object, key: string, id: number): boolean {
  return requestIdsByContext.get(ctx)?.get(key) === id;
}

const pickDefined = <T>(override: T | undefined, fallback: T): T =>
  override !== undefined ? override : fallback;

/** Build an `UpdateCandidateProfile` from an existing profile while preserving all structured CV fields. */
export function toUpdateCandidateProfile(
  existing: CandidateProfile,
  overrides: Partial<UpdateCandidateProfile> = {}
): UpdateCandidateProfile {
  return {
    first_name: pickDefined(overrides.first_name, existing.first_name),
    last_name: pickDefined(overrides.last_name, existing.last_name),
    email: pickDefined(overrides.email, existing.email),
    phone: pickDefined(overrides.phone, existing.phone),
    linkedin_url: pickDefined(overrides.linkedin_url, existing.linkedin_url),
    current_company: pickDefined(overrides.current_company, existing.current_company),
    current_title: pickDefined(overrides.current_title, existing.current_title),
    location: pickDefined(overrides.location, existing.location),
    highest_education: pickDefined(overrides.highest_education, existing.highest_education),
    educations_json: pickDefined(overrides.educations_json, existing.educations_json),
    total_experience_years: pickDefined(
      overrides.total_experience_years,
      existing.total_experience_years
    ),
    experiences_json: pickDefined(overrides.experiences_json, existing.experiences_json),
    additional_links_json: pickDefined(
      overrides.additional_links_json,
      existing.additional_links_json
    ),
    certifications_json: pickDefined(overrides.certifications_json, existing.certifications_json),
    languages_json: pickDefined(overrides.languages_json, existing.languages_json),
    source: pickDefined(overrides.source, existing.source),
    tags: pickDefined(overrides.tags, existing.tags),
    notes: pickDefined(overrides.notes, existing.notes),
    status: pickDefined(overrides.status, existing.status),
  };
}

export type BoundActions<M extends Record<string, unknown>> = {
  [K in keyof M]: M[K] extends (ctx: AtsStoreContext, ...args: infer A) => infer R
    ? (...args: A) => R
    : never;
};

export function bindActions<M extends Record<string, unknown>>(
  getCtx: () => AtsStoreContext,
  mod: M
): BoundActions<M> {
  const out: Record<string, (...args: unknown[]) => unknown> = {};
  for (const [key, fn] of Object.entries(mod)) {
    if (typeof fn === "function") {
      out[key] = (...args: unknown[]) =>
        (fn as (c: AtsStoreContext, ...a: unknown[]) => unknown)(getCtx(), ...args);
    }
  }
  return out as BoundActions<M>;
}
