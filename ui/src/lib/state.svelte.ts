import {
  api,
  isTauri,
  type CandidateBoardCard,
  type CandidateDetails,
  type CandidatePoolEntry,
  type CandidateProfile,
  type CandidateResume,
  type Client,
  type CommitResumeItem,
  type IngestBatchResult,
  type Job,
  type NewCandidateProfile,
  type NewClient,
  type NewJob,
  type PipelineStage,
  type PreviewIngestResult,
  type ResumePreviewItem,
  type UpdateCandidateProfile,
  type UpdateClient,
  type UpdateJob,
} from "./api";

export type AppTab = "pipeline" | "talent_pool" | "clients";
export type InspectorTab = "summary" | "cv_text" | "submissions";

export interface EditablePreviewItem extends ResumePreviewItem {
  selected: boolean;
  update_if_duplicate: boolean;
}

export interface ReviewModalState {
  items: EditablePreviewItem[];
  errors: string[];
}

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
  talentPool = $state<CandidatePoolEntry[]>([]);

  selectedClientId = $state<number | null>(null);
  selectedJobId = $state<number | null>(null);
  selectedCandidateId = $state<number | null>(null);
  selectedDetails = $state<CandidateDetails | null>(null);

  searchQuery = $state("");
  sourceFilter = $state<string | null>(null);

  submitModal = $state<SubmitModalState | null>(null);
  showAddCandidateModal = $state(false);
  reviewModal = $state<ReviewModalState | null>(null);
  skipReviewOnMultiIngest = $state(false);
  sidebarCollapsed = $state(false);
  inspectorCollapsed = $state(false);

  toggleSidebar() {
    this.sidebarCollapsed = !this.sidebarCollapsed;
  }

  toggleInspector() {
    this.inspectorCollapsed = !this.inspectorCollapsed;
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
      await Promise.all([this.refreshClients(true), this.refreshTalentPool()]);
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
    this.talentPool = await api.queryTalentPool(
      this.searchQuery,
      this.sourceFilter,
      200
    );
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

  async updateNote(candidateId: number, noteId: number, content: string) {
    try {
      await api.updateNote(noteId, content);
      await this.selectCandidate(candidateId);
      this.showNotice("success", "Note updated.");
    } catch (e) {
      this.showNotice("error", `Failed to update note: ${String(e)}`);
    }
  }

  async deleteNote(candidateId: number, noteId: number) {
    try {
      await api.deleteNote(noteId);
      await this.selectCandidate(candidateId);
      this.showNotice("success", "Note deleted.");
    } catch (e) {
      this.showNotice("error", `Failed to delete note: ${String(e)}`);
    }
  }

  async updateCandidate(candidateId: number, payload: UpdateCandidateProfile) {
    try {
      await api.updateCandidate(candidateId, payload);
      await Promise.all([this.refreshBoard(), this.refreshTalentPool()]);
      if (this.selectedCandidateId === candidateId) {
        await this.selectCandidate(candidateId);
      }
      this.showNotice("success", "Candidate profile updated.");
    } catch (e) {
      this.showNotice("error", `Failed to update candidate: ${String(e)}`);
      throw e;
    }
  }

  async deleteCandidate(candidateId: number) {
    try {
      await api.deleteCandidate(candidateId);
      await Promise.all([this.refreshBoard(), this.refreshTalentPool()]);
      if (this.selectedCandidateId === candidateId) {
        const nextId =
          this.boardCards[0]?.candidate_profile_id ?? this.talentPool[0]?.id ?? null;
        if (nextId !== null) {
          await this.selectCandidate(nextId);
        } else {
          this.selectedCandidateId = null;
          this.selectedDetails = null;
        }
      }
      this.showNotice("success", "Candidate deleted.");
    } catch (e) {
      this.showNotice("error", `Failed to delete candidate: ${String(e)}`);
    }
  }

  async updateApplicationRating(applicationId: number, rating: number | null) {
    try {
      await api.updateApplicationRating(applicationId, rating);
      await this.refreshBoard();
      if (this.selectedCandidateId !== null) {
        await this.selectCandidate(this.selectedCandidateId);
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
        await this.selectCandidate(this.selectedCandidateId);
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
    this.showNotice("success", `Client "${client.name}" created.`);
    return client;
  }

  async updateClient(clientId: number, payload: UpdateClient) {
    try {
      const client = await api.updateClient(clientId, payload);
      await this.refreshClients();
      if (this.selectedCandidateId !== null) {
        await this.selectCandidate(this.selectedCandidateId);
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
      await api.deleteClient(clientId);
      await Promise.all([this.refreshClients(), this.refreshTalentPool()]);
      if (this.selectedCandidateId !== null) {
        await this.selectCandidate(this.selectedCandidateId);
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
    this.showNotice("success", `Requisition "${job.title}" created.`);
    return job;
  }

  async updateJob(jobId: number, payload: UpdateJob) {
    try {
      const job = await api.updateJob(jobId, payload);
      await this.refreshJobs();
      if (this.selectedCandidateId !== null) {
        await this.selectCandidate(this.selectedCandidateId);
      }
      this.showNotice("success", `Requisition "${job.title}" updated.`);
      return job;
    } catch (e) {
      this.showNotice("error", `Failed to update requisition: ${String(e)}`);
      throw e;
    }
  }

  async deleteJob(jobId: number) {
    const targetTitle = this.jobs.find((j) => j.id === jobId)?.title;
    try {
      await api.deleteJob(jobId);
      if (this.selectedJobId === jobId) {
        this.selectedJobId = null;
      }
      await Promise.all([this.refreshJobs(), this.refreshTalentPool()]);
      if (this.selectedCandidateId !== null) {
        await this.selectCandidate(this.selectedCandidateId);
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

  private isSupportedResumeName(name: string): boolean {
    const lower = name.toLowerCase();
    return (
      lower.endsWith(".pdf") ||
      lower.endsWith(".docx") ||
      lower.endsWith(".doc") ||
      lower.endsWith(".zip")
    );
  }

  private isSingleIngestableName(name: string): boolean {
    const lower = name.toLowerCase();
    return lower.endsWith(".pdf") || lower.endsWith(".docx") || lower.endsWith(".doc");
  }

  private async handlePreviewResult(preview: PreviewIngestResult) {
    const editableItems: EditablePreviewItem[] = preview.items.map((item) => ({
      ...item,
      email: item.email ?? "",
      current_title: item.current_title ?? "",
      selected: item.status === "ready" || item.status === "missing_email",
      update_if_duplicate: false,
    }));

    if (this.skipReviewOnMultiIngest) {
      const autoCommit: CommitResumeItem[] = editableItems
        .filter((i) => i.selected && i.status !== "error")
        .map((i) => ({
          staged_path: i.staged_path,
          file_name: i.file_name,
          first_name: i.first_name.trim() || "Candidate",
          last_name: i.last_name.trim(),
          email: i.email?.trim() || null,
          phone: i.phone?.trim() || null,
          linkedin_url: i.linkedin_url?.trim() || null,
          current_title: i.current_title?.trim() || null,
          current_company: i.current_company?.trim() || null,
          tags: i.tags.trim() || null,
          update_if_duplicate: false,
        }));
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
    const supported = paths.filter((p) => this.isSupportedResumeName(p));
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
    try {
      const preview = await api.previewIngestResumes(supported);
      await this.handlePreviewResult(preview);
    } catch (e) {
      this.showNotice("error", `Resume preview failed: ${String(e)}`);
    } finally {
      this.ingesting = false;
    }
  }

  async handleResumeFileObjects(files: File[]) {
    const supported = files.filter((f) => this.isSupportedResumeName(f.name));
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
    try {
      const preview = await api.previewIngestResumeFiles(supported);
      await this.handlePreviewResult(preview);
    } catch (e) {
      this.showNotice("error", `Resume preview failed: ${String(e)}`);
    } finally {
      this.ingesting = false;
    }
  }

  async commitReviewedIngest(
    items: CommitResumeItem[],
    source: string | null,
    jobId: number | null
  ) {
    this.ingesting = true;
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
    }
  }

  async ingestResumes(paths: string[]): Promise<IngestBatchResult | null> {
    const resumePaths = paths.filter((p) => this.isSingleIngestableName(p));
    if (resumePaths.length === 0) {
      this.showNotice("info", "No supported resume files selected.");
      return null;
    }

    this.ingesting = true;
    try {
      const res = await api.ingestResumes(resumePaths);
      return await this.finalizeBatchIngest(res);
    } catch (e) {
      this.showNotice("error", `Resume ingestion failed: ${String(e)}`);
      return null;
    } finally {
      this.ingesting = false;
    }
  }

  async ingestResumeFiles(files: File[]): Promise<IngestBatchResult | null> {
    const resumeFiles = files.filter((f) => this.isSingleIngestableName(f.name));
    if (resumeFiles.length === 0) {
      this.showNotice("info", "No supported resume files selected.");
      return null;
    }

    this.ingesting = true;
    try {
      const res = await api.ingestResumeFiles(resumeFiles);
      return await this.finalizeBatchIngest(res);
    } catch (e) {
      this.showNotice("error", `Resume ingestion failed: ${String(e)}`);
      return null;
    } finally {
      this.ingesting = false;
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
}

export const ats = new AtsStore();
