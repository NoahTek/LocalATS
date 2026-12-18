import type {
  CalendarEventItem,
  CandidateBoardCard,
  CandidateDetails,
  CandidatePoolEntry,
  CandidateProfile,
  CandidateSource,
  Client,
  ClientNote,
  EventNote,
  Job,
  JobBoardData,
  JobNote,
  PipelineStage,
  TagRecord,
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
  inspectorCollapsed: boolean;
  inspectorMaximized: boolean;
  ingesting: boolean;
  ingestingMessage: string | null;

  clients: Client[];
  jobs: Job[];
  stages: PipelineStage[];
  boardCards: CandidateBoardCard[];
  talentPool: CandidatePoolEntry[];
  sources: CandidateSource[];
  tags: TagRecord[];

  selectedClientId: number | null;
  selectedJobId: number | null;
  selectedCandidateId: number | null;
  inspectedJobId: number | null;
  inspectedClientId: number | null;
  inspectedEventId: number | null;

  pendingFocusNote: boolean;
  pendingFocusCandidateId: number | null;
  pendingFocusStageId: number | null;

  openTalentIds: number[];
  openJobIds: number[];
  openClientIds: number[];
  openEventIds: number[];

  candidateDetailsCache: Record<number, CandidateDetails>;
  allJobsCache: Record<number, Job>;
  jobBoardsCache: Record<number, JobBoardData>;
  jobNotesCache: Record<number, JobNote[]>;
  clientJobsCache: Record<number, Job[]>;
  clientNotesCache: Record<number, ClientNote[]>;
  eventCache: Record<number, CalendarEventItem>;
  eventNotesCache: Record<number, EventNote[]>;

  searchQuery: string;
  sourceFilter: string | null;
  talentStatusFilter: "active" | "archived";

  submitModal: SubmitModalState | null;
  candidateModal: { candidate?: CandidateProfile } | null;
  clientModal: { client?: Client } | null;
  jobModal: { job?: Job; defaultClientId?: number } | null;
  reviewModal: ReviewModalState | null;
  calendarModal: CalendarModalState | null;
  skipReviewOnMultiIngest: boolean;
  fileInputEl: HTMLInputElement | null;

  showNotice(kind: NoticeState["kind"], message: string, autoHideMs?: number): void;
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

  refreshClients(autoSelectFirst?: boolean): Promise<void>;
  refreshJobs(): Promise<void>;
  refreshBoard(): Promise<void>;
  refreshTalentPool(): Promise<void>;
  refreshSources(): Promise<void>;
  refreshTags(): Promise<void>;
  refreshCachedCandidate(candidateId: number): Promise<void>;
  refreshCachedJob(jobId: number): Promise<void>;

  selectClient(clientId: number | null): Promise<void>;
  selectJob(jobId: number): Promise<void>;
  selectCandidate(candidateId: number, opts?: { focus?: boolean; expand?: boolean }): Promise<void>;

  openClientTab(
    clientId: number,
    opts?: { focus?: boolean; expand?: boolean; focusNote?: boolean }
  ): Promise<void>;
  closeClientTab(clientId: number): void;
  openJobTab(
    jobId: number,
    opts?: { focus?: boolean; expand?: boolean; focusNote?: boolean }
  ): Promise<void>;
  closeJobTab(jobId: number): void;
  closeCandidateTab(candidateId: number): void;
  loadEventNotes(eventId: number): Promise<void>;
}

export type BoundActions<M extends Record<string, unknown>> = {
  [K in keyof M]: M[K] extends (ctx: AtsStoreContext, ...args: infer A) => infer R
    ? (...args: A) => R
    : never;
};

export function bindActions<M extends Record<string, unknown>>(
  ctx: AtsStoreContext,
  mod: M
): BoundActions<M> {
  const out: Record<string, (...args: unknown[]) => unknown> = {};
  for (const [key, fn] of Object.entries(mod)) {
    if (typeof fn === "function") {
      out[key] = (...args: unknown[]) =>
        (fn as (c: AtsStoreContext, ...a: unknown[]) => unknown)(ctx, ...args);
    }
  }
  return out as BoundActions<M>;
}
