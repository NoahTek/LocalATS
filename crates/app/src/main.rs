mod app_state;
mod views;

use anyhow::Result;
use gpui_kit::*;
use localats_core::db::Database;
use localats_core::models::{
    NewCandidateProfile, NewClient, NewJob, NewJobApplication,
};

use app_state::{AppState, AppTab};
use views::header::render_header;
use views::inspector_view::render_inspector_view;
use views::pipeline_view::render_pipeline_view;
use views::talent_pool_view::render_talent_pool_view;

pub struct AppView {
    pub state: AppState,
}

impl AppView {
    pub fn new(db: Database) -> Self {
        let state = AppState::new(db);
        Self { state }
    }
}

impl Render for AppView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let current_tab = self.state.current_tab;

        div()
            .w_full()
            .h_full()
            .bg(rgb(0x11111b))
            .flex()
            .flex_col()
            .child(render_header(&self.state, cx))
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_row()
                    .overflow_hidden()
                    .child(match current_tab {
                        AppTab::Pipeline => render_pipeline_view(&self.state, cx).into_any_element(),
                        AppTab::TalentPool => render_talent_pool_view(&self.state, cx).into_any_element(),
                        AppTab::Clients => render_talent_pool_view(&self.state, cx).into_any_element(),
                    })
                    .child(render_inspector_view(&self.state, cx)),
            )
    }
}

fn seed_sample_data_if_empty(db: &Database) -> Result<()> {
    let clients = db.list_clients()?;
    if !clients.is_empty() {
        return Ok(());
    }

    println!("Seeding initial recruiter data for ITC Limited & Acme Corp...");

    // 1. Clients
    let itc = db.create_client(&NewClient {
        name: "ITC Limited".to_string(),
        website: Some("https://www.itcportal.com".to_string()),
        contact_name: Some("Ramesh Kumar".to_string()),
        contact_email: Some("ramesh.kumar@itc.in".to_string()),
        contact_phone: Some("+91 98765 43210".to_string()),
        fee_percentage: Some(15.0),
        notes: Some("Prefers FMCG and supply chain experience.".to_string()),
    })?;

    let acme = db.create_client(&NewClient {
        name: "Acme Corp".to_string(),
        website: Some("https://acme.example.com".to_string()),
        contact_name: Some("Jane Smith".to_string()),
        contact_email: Some("jane@acme.example.com".to_string()),
        contact_phone: Some("+91 98111 22334".to_string()),
        fee_percentage: Some(20.0),
        notes: Some("Fast 2-week turnaround on candidates.".to_string()),
    })?;

    // 2. Jobs
    let job1 = db.create_job(&NewJob {
        client_id: itc.id,
        title: "Marketing Manager".to_string(),
        department: Some("Marketing".to_string()),
        location: Some("Mumbai (On-site)".to_string()),
        employment_type: None,
        salary_min: Some(1800000.0),
        salary_max: Some(2400000.0),
        currency: Some("INR".to_string()),
        status: None,
        description: Some("Brand marketing and trade campaigns across retail FMCG channels.".to_string()),
    })?;

    let _job2 = db.create_job(&NewJob {
        client_id: acme.id,
        title: "Staff Backend Engineer".to_string(),
        department: Some("Core Engineering".to_string()),
        location: Some("Bangalore (Hybrid)".to_string()),
        employment_type: None,
        salary_min: Some(4000000.0),
        salary_max: Some(5500000.0),
        currency: Some("INR".to_string()),
        status: None,
        description: Some("High-throughput distributed systems in Rust and Go.".to_string()),
    })?;

    // 3. Candidates in Talent Pool
    let c1 = db.create_candidate_profile(&NewCandidateProfile {
        first_name: "Hardik".to_string(),
        last_name: "Sheth".to_string(),
        email: Some("hardiksh12@gmail.com".to_string()),
        phone: Some("+91 90330 42842".to_string()),
        linkedin_url: Some("https://linkedin.com/in/hardiksheth".to_string()),
        current_company: Some("Retail Brands Ltd".to_string()),
        current_title: Some("Senior Marketing Lead".to_string()),
        source: Some("naukri".to_string()),
        tags: Some("FMCG, Brand Strategy, ATL/BTL, Go-to-Market".to_string()),
        notes: Some("Excellent communicator, 7 years in FMCG brand management.".to_string()),
    })?;

    let c2 = db.create_candidate_profile(&NewCandidateProfile {
        first_name: "Ankit".to_string(),
        last_name: "Joshi".to_string(),
        email: Some("ajankijoshi@gmail.com".to_string()),
        phone: Some("+91 97171 05547".to_string()),
        linkedin_url: Some("https://linkedin.com/in/ankitjoshi".to_string()),
        current_company: Some("Consumer Goods Global".to_string()),
        current_title: Some("Assistant Brand Manager".to_string()),
        source: Some("direct".to_string()),
        tags: Some("Digital Marketing, Campaigns, Product Launches".to_string()),
        notes: Some("Looking for faster promotion track.".to_string()),
    })?;

    let c3 = db.create_candidate_profile(&NewCandidateProfile {
        first_name: "Manoj".to_string(),
        last_name: "Regar".to_string(),
        email: Some("manoj.moslpuria23@gmail.com".to_string()),
        phone: Some("+91 77372 09290".to_string()),
        linkedin_url: Some("https://linkedin.com/in/manojregar".to_string()),
        current_company: Some("Packaging Solutions".to_string()),
        current_title: Some("Regional Marketing Executive".to_string()),
        source: Some("naukri".to_string()),
        tags: Some("Trade Marketing, Vendor Operations, FMCG".to_string()),
        notes: Some("Currently based in Jaipur, open to Mumbai.".to_string()),
    })?;

    // Additional bench candidates
    let _c4 = db.create_candidate_profile(&NewCandidateProfile {
        first_name: "Saurabh".to_string(),
        last_name: "Bankar".to_string(),
        email: Some("bankarsaurabh1712@gmail.com".to_string()),
        phone: Some("+91 95185 05749".to_string()),
        linkedin_url: None,
        current_company: Some("Tech Cloud Corp".to_string()),
        current_title: Some("Backend Developer".to_string()),
        source: Some("bulk_sourcing".to_string()),
        tags: Some("Python, AWS, PostgreSQL, Docker".to_string()),
        notes: Some("Bulk ingested from Naukri_BankarSaurabh[2y_6m].pdf".to_string()),
    })?;

    let _c5 = db.create_candidate_profile(&NewCandidateProfile {
        first_name: "Balakumar".to_string(),
        last_name: "S.".to_string(),
        email: Some("balakumarsforce@gmail.com".to_string()),
        phone: Some("+91 82484 20367".to_string()),
        linkedin_url: None,
        current_company: Some("Enterprise Services".to_string()),
        current_title: Some("Salesforce Developer".to_string()),
        source: Some("bulk_sourcing".to_string()),
        tags: Some("Salesforce, Apex, Lightning, LWC".to_string()),
        notes: Some("Bulk ingested from Naukri_BalaKumar[5y_0m].doc".to_string()),
    })?;

    // 4. Submit candidates to Job 1 (Marketing Manager at ITC)
    let stages = db.list_stages_for_job(job1.id)?;
    let screening_stage = stages.iter().find(|s| s.name == "Screening").unwrap_or(&stages[0]);

    db.submit_candidate_to_job(&NewJobApplication {
        job_id: job1.id,
        candidate_profile_id: c1.id,
        current_stage_id: Some(screening_stage.id),
        stage_position: Some(0),
        rating: Some(5),
        status: Some("active".to_string()),
    })?;

    db.submit_candidate_to_job(&NewJobApplication {
        job_id: job1.id,
        candidate_profile_id: c2.id,
        current_stage_id: Some(screening_stage.id),
        stage_position: Some(1),
        rating: Some(4),
        status: Some("active".to_string()),
    })?;

    db.submit_candidate_to_job(&NewJobApplication {
        job_id: job1.id,
        candidate_profile_id: c3.id,
        current_stage_id: Some(screening_stage.id),
        stage_position: Some(2),
        rating: Some(3),
        status: Some("active".to_string()),
    })?;

    // Add sample notes
    db.add_note(c1.id, None, "Strong portfolio of retail FMCG campaigns at Retail Brands.")?;
    db.add_note(c2.id, None, "Scheduled for telephone screening on Wednesday.")?;

    println!("Seeding completed successfully.");
    Ok(())
}

fn main() -> Result<()> {
    println!("=== Starting LocalATS (GPUI Desktop Interface) ===");

    let db = Database::open_default()?;
    seed_sample_data_if_empty(&db)?;

    gpui_kit::application().run(move |cx| {
        gpui_kit::init(cx);

        let window_options = WindowOptions::default();

        let db_clone = db.clone();
        gpui_kit::open_window(window_options, cx, |_, cx| {
            cx.new(|_| {
                let mut app = AppView::new(db_clone);
                // Pre-select the first candidate so inspector has content
                if let Some(card) = app.state.board_cards.first() {
                    app.state.select_candidate(card.candidate_profile_id);
                }
                app
            })
        })
        .expect("Failed to open LocalATS GPUI window");
    });

    Ok(())
}
