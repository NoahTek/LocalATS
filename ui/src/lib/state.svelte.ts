import { open } from "@tauri-apps/plugin-dialog";
import {
  api,
  type CandidateBoardCard,
  type CandidateDetails,
  type CandidateProfile,
  type Client,
  type IngestBatchResult,
  type Job,
  type NewCandidateProfile,
  type NewClient,
  type NewJob,
  type PipelineStage,
} from "./api";

export type AppTab = "pipeline" | "talent_pool" | "clients";
export type InspectorTab = "summary" | "cv_text" | "submissions";

export interface SubmitModalState {
  candidateId: number;
  candidateName: string;
}

export interface NoticeState {
  kind: "info" | "success" | "error";
  message: string;
}

class AtsStore {
  currentTab = $state<AppTab>("pipeline");
  inspectorTab = $state<InspectorTab>("summary");
  loading = $state(false);
  ingesting = $state(false);
  notice = $state<NoticeState | null>(null);

  clients = $state<Client[]>([]);
  jobs = $state<Job[]>([]);
  stages = $state<PipelineStage[]>([]);
  boardCards = $state<CandidateBoardCard[]>([]);
  talentPool = $state<CandidateProfile[]>([]);

  selectedClientId = $state<number | null>(null);
  selectedJobId = $state<number | null>(null);
  selectedCandidateId = $state<number | null>(null);
  selectedDetails = $state<CandidateDetails | null>(null);

  searchQuery = $state("");
  sourceFilter = $state<string | null>(null);

  submitModal = $state<SubmitModalState | null>(null);
  showAddCandidateModal = $state(false);

  private noticeTimer: ReturnType<typeof setTimeout> | null = null;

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
      await Promise.all([this.refreshClients(), this.refreshTalentPool()]);
      const firstCard = this.boardCards[0];
      const firstCandidate = this.talentPool[0];
      if (firstCard) {
        await this.selectCandidate(firstCard.candidate_profile_id);
      } else if (firstCandidate) {
        await this.selectCandidate(firstCandidate.id);
      }
    } catch (e) {
      this.showNotice("error", `Failed to initialize database: ${String(e)}`, 0);
    } finally {
      this.loading = false;
    }
  }

  async refreshClients() {
    const clients = await api.listClients();
    this.clients = clients;
    if (this.selectedClientId === null && clients.length > 0) {
      this.selectedClientId = clients[0].id;
    }
    await this.refreshJobs();
  }

  async selectClient(clientId: number | null) {
    this.selectedClientId = clientId;
    this.selectedJobId = null;
    await this.refreshJobs();
    if (this.boardCards.length > 0) {
      await this.selectCandidate(this.boardCards[0].candidate_profile_id);
    }
  }

  async refreshJobs() {
    const jobs = await api.listJobs(this.selectedClientId);
    this.jobs = jobs;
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
    if (this.boardCards.length > 0) {
      await this.selectCandidate(this.boardCards[0].candidate_profile_id);
    }
  }

  async jumpToBoard(clientId: number, jobId: number) {
    this.selectedClientId = clientId;
    this.selectedJobId = jobId;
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
  }

  async refreshTalentPool() {
    const q = this.searchQuery.trim();
    if (q) {
      const results = await api.searchCandidates(q, 50);
      this.talentPool = this.sourceFilter
        ? results.filter((c) => c.source === this.sourceFilter)
        : results;
    } else {
      this.talentPool = await api.listCandidates(this.sourceFilter);
    }
  }

  async setSourceFilter(source: string | null) {
    this.sourceFilter = source;
    await this.refreshTalentPool();
  }

  async selectCandidate(candidateId: number) {
    this.selectedCandidateId = candidateId;
    this.selectedDetails = await api.getCandidateDetails(candidateId);
  }

  async moveCardToStage(applicationId: number, targetStageId: number, position = 0) {
    try {
      await api.moveCandidateStage(applicationId, targetStageId, position);
      await this.refreshBoard();
      if (this.selectedCandidateId !== null) {
        await this.selectCandidate(this.selectedCandidateId);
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
      await Promise.all([this.refreshBoard(), this.refreshTalentPool()]);
      if (this.selectedCandidateId !== null) {
        await this.selectCandidate(this.selectedCandidateId);
      }
      this.showNotice("success", "Candidate submitted to requisition.");
    } catch (e) {
      this.showNotice("error", `Submission failed: ${String(e)}`);
    }
  }

  async addQuickNote(candidateId: number, content: string) {
    try {
      await api.addNote(candidateId, content);
      await this.selectCandidate(candidateId);
      this.showNotice("success", "Note saved.");
    } catch (e) {
      this.showNotice("error", `Failed to save note: ${String(e)}`);
    }
  }

  async createClient(payload: NewClient) {
    const client = await api.createClient(payload);
    await this.refreshClients();
    await this.selectClient(client.id);
    this.showNotice("success", `Client "${client.name}" created.`);
    return client;
  }

  async createJob(payload: NewJob) {
    const job = await api.createJob(payload);
    await this.refreshJobs();
    await this.selectJob(job.id);
    this.showNotice("success", `Requisition "${job.title}" created.`);
    return job;
  }

  async createCandidate(payload: NewCandidateProfile) {
    const profile = await api.createCandidate(payload);
    await this.refreshTalentPool();
    await this.selectCandidate(profile.id);
    this.showAddCandidateModal = false;
    this.showNotice("success", `Added ${profile.first_name} ${profile.last_name} to Talent Pool.`);
    return profile;
  }

  async ingestResumes(paths: string[]): Promise<IngestBatchResult | null> {
    const pdfPaths = paths.filter((p) => p.toLowerCase().endsWith(".pdf"));
    if (pdfPaths.length === 0) {
      this.showNotice("info", "No PDF files selected.");
      return null;
    }

    this.ingesting = true;
    try {
      const res = await api.ingestResumes(pdfPaths);
      await this.refreshTalentPool();
      if (res.ingested.length > 0) {
        await this.selectCandidate(res.ingested[0].profile.id);
        this.currentTab = "talent_pool";
      }

      if (res.errors.length > 0 && res.ingested.length === 0) {
        this.showNotice("error", `Failed to ingest PDFs: ${res.errors[0]}`);
      } else if (res.errors.length > 0) {
        this.showNotice(
          "info",
          `Ingested ${res.ingested.length} resume(s) with ${res.errors.length} error(s).`
        );
      } else {
        this.showNotice("success", `Ingested ${res.ingested.length} resume(s) into Talent Pool.`);
      }
      return res;
    } catch (e) {
      this.showNotice("error", `Resume ingestion failed: ${String(e)}`);
      return null;
    } finally {
      this.ingesting = false;
    }
  }

  async openResumeDialog() {
    try {
      const selected = await open({
        title: "Select Candidate Resume PDFs",
        multiple: true,
        filters: [{ name: "PDF Resumes", extensions: ["pdf"] }],
      });
      if (!selected) return;
      const paths = Array.isArray(selected) ? selected : [selected];
      await this.ingestResumes(paths);
    } catch (e) {
      this.showNotice("error", `Could not open file picker: ${String(e)}`);
    }
  }

  async openResumeExternal(filePath: string) {
    try {
      await api.openResumeExternal(filePath);
    } catch (e) {
      this.showNotice("error", `Failed to open PDF: ${String(e)}`);
    }
  }
}

export const ats = new AtsStore();
