use anyhow::Result;
use localats_core::db::Database;
use localats_core::models::NewClient;

fn main() -> Result<()> {
    println!("=== LocalATS Desktop App Launcher ===");

    let db = Database::open_default()?;
    println!("LocalATS core database initialized successfully (WAL mode + FTS5).");

    let clients = db.list_clients()?;
    println!("Active clients: {}", clients.len());

    if clients.is_empty() {
        let new_client = NewClient {
            name: "ITC Limited".to_string(),
            website: Some("https://www.itcportal.com".to_string()),
            contact_name: Some("Ramesh Kumar".to_string()),
            contact_email: Some("ramesh.kumar@itc.in".to_string()),
            contact_phone: Some("+91 98765 43210".to_string()),
            fee_percentage: Some(15.0),
            notes: Some("Prefers FMCG and supply chain experience.".to_string()),
        };
        let client = db.create_client(&new_client)?;
        println!("Created default client: {} (ID: {})", client.name, client.id);
    }

    println!("Ready for GPUI desktop interface.");
    Ok(())
}
