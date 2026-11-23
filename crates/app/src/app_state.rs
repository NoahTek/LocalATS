use localats_core::db::Database;
use localats_core::models::{
    CandidateBoardCard, CandidateNote, CandidateProfile, CandidateResume, Client, Job, PipelineStage,
    SubmissionDetail,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppTab {
    Pipeline,
    TalentPool,
    Clients,
}

impl Default for AppTab {
    fn default() -> Self {
        AppTab::Pipeline
    }
}

pub struct AppState {
    pub db: Database,
    pub current_tab: AppTab,

    // Selections
    pub selected_client_id: Option<i64>,
    pub selected_job_id: Option<i64>,
    pub selected_candidate_id: Option<i64>,

    // Search
    pub search_query: String,

    // Cached data for current view
    pub clients: Vec<Client>,
    pub jobs: Vec<Job>,
    pub stages: Vec<PipelineStage>,
    pub board_cards: Vec<CandidateBoardCard>,
    pub talent_pool: Vec<CandidateProfile>,

    // Selected candidate details
    pub selected_candidate: Option<CandidateProfile>,
    pub selected_candidate_submissions: Vec<SubmissionDetail>,
    pub selected_candidate_notes: Vec<CandidateNote>,
    pub selected_candidate_resumes: Vec<CandidateResume>,
}

impl AppState {
    pub fn new(db: Database) -> Self {
        let mut state = Self {
            db,
            current_tab: AppTab::Pipeline,
            selected_client_id: None,
            selected_job_id: None,
            selected_candidate_id: None,
            search_query: String::new(),
            clients: Vec::new(),
            jobs: Vec::new(),
            stages: Vec::new(),
            board_cards: Vec::new(),
            talent_pool: Vec::new(),
            selected_candidate: None,
            selected_candidate_submissions: Vec::new(),
            selected_candidate_notes: Vec::new(),
            selected_candidate_resumes: Vec::new(),
        };

        state.refresh_clients();
        state.refresh_talent_pool();
        state
    }

    pub fn refresh_clients(&mut self) {
        if let Ok(clients) = self.db.list_clients() {
            if self.selected_client_id.is_none() && !clients.is_empty() {
                self.selected_client_id = Some(clients[0].id);
            }
            self.clients = clients;
        }
        self.refresh_jobs();
    }

    pub fn refresh_jobs(&mut self) {
        if let Ok(jobs) = self.db.list_jobs(self.selected_client_id) {
            if (self.selected_job_id.is_none() || !jobs.iter().any(|j| Some(j.id) == self.selected_job_id))
                && !jobs.is_empty()
            {
                self.selected_job_id = Some(jobs[0].id);
            }
            self.jobs = jobs;
        } else {
            self.jobs.clear();
            self.selected_job_id = None;
        }
        self.refresh_board();
    }

    pub fn refresh_board(&mut self) {
        if let Some(job_id) = self.selected_job_id {
            self.stages = self.db.list_stages_for_job(job_id).unwrap_or_default();
            self.board_cards = self.db.list_board_cards_for_job(job_id).unwrap_or_default();
        } else {
            self.stages.clear();
            self.board_cards.clear();
        }
    }

    pub fn refresh_talent_pool(&mut self) {
        if !self.search_query.trim().is_empty() {
            self.talent_pool = self
                .db
                .search_candidates_fts(&self.search_query, 50)
                .unwrap_or_default();
        } else {
            self.talent_pool = self.db.list_candidate_profiles(None).unwrap_or_default();
        }
    }

    pub fn select_candidate(&mut self, candidate_id: i64) {
        self.selected_candidate_id = Some(candidate_id);
        self.selected_candidate = self.db.get_candidate_profile(candidate_id).unwrap_or(None);
        self.selected_candidate_submissions = self
            .db
            .list_submissions_for_candidate(candidate_id)
            .unwrap_or_default();
        self.selected_candidate_notes = self
            .db
            .list_notes_for_candidate(candidate_id)
            .unwrap_or_default();
        self.selected_candidate_resumes = self
            .db
            .list_resumes_for_candidate(candidate_id)
            .unwrap_or_default();
    }
}
