import type {
  CalendarEventItem,
  CandidateDetails,
  CandidatePoolEntry,
  Client,
  ClientNote,
  EventNote,
  Job,
  JobBoardData,
  JobNote,
} from "../api";
import type {
  AppTab,
  InspectorEntity,
  InspectorTab,
  NoticeState,
  ReviewModalState,
} from "../store-types";

export interface AtsStoreContext {
  currentTab: AppTab;
  inspectorEntity: InspectorEntity;
  inspectorTab: InspectorTab;
  inspectorCollapsed: boolean;
  ingesting: boolean;
  ingestingMessage: string | null;

  clients: Client[];
  talentPool: CandidatePoolEntry[];
  selectedClientId: number | null;
  selectedJobId: number | null;
  selectedCandidateId: number | null;
  inspectedJobId: number | null;
  inspectedClientId: number | null;
  inspectedEventId: number | null;

  pendingEditTarget: { kind: "client" | "job" | "candidate"; id: number } | null;
  pendingFocusNote: boolean;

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

  reviewModal: ReviewModalState | null;
  skipReviewOnMultiIngest: boolean;
  fileInputEl: HTMLInputElement | null;

  showNotice(kind: NoticeState["kind"], message: string, autoHideMs?: number): void;
  runAction<T>(
    errorPrefix: string,
    fn: () => Promise<T>,
    opts?: { successMessage?: string | ((result: T) => string); rethrow?: boolean }
  ): Promise<T | null>;

  refreshBoard(): Promise<void>;
  refreshTalentPool(): Promise<void>;
  refreshTags(): Promise<void>;
  refreshCachedCandidate(candidateId: number): Promise<void>;
  selectCandidate(candidateId: number, opts?: { focus?: boolean; expand?: boolean }): Promise<void>;
  closeCandidateTab(candidateId: number): void;
  loadEventNotes(eventId: number): Promise<void>;
}
