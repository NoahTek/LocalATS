use anyhow::Result;
use local_ats::db::Database;
use local_ats::models::NewClient;

fn main() -> Result<()> {
    println!("=== LocalATS Core Diagnostics ===");

    let db = Database::open_default()?;
    println!("Database initialized successfully with WAL mode and FTS5 search.");

    let clients = db.list_clients()?;
    println!("Found {} active clients.", clients.len());

    if clients.is_empty() {
        println!("Seeding initial sample client...");
        let new_client = NewClient {
            name: "ITC Limited".to_string(),
            website: Some("https://www.itcportal.com".to_string()),
            contact_name: Some("Ramesh Kumar".to_string()),
            contact_email: Some("ramesh.kumar@itc.in".to_string()),
            contact_phone: Some("+91 98765 43210".to_string()),
            fee_percentage: Some(15.0),
            notes: Some("Prefers candidates with FMCG or enterprise supply chain experience.".to_string()),
        };
        let client = db.create_client(&new_client)?;
        println!("Created sample client: {} (ID: {})", client.name, client.id);
    }

    println!("LocalATS core engine ready.");
    Ok(())
}
