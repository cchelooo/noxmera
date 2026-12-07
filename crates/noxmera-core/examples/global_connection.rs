//! Opt-in live check of the active launcher's Global login. Does not publish mods.
#[cfg(feature = "network")]
#[tokio::main]
async fn main() -> Result<(), String> {
    if !std::env::args().any(|argument| argument == "--check-live") {
        return Err("Pass --check-live to verify Global using the active Minecraft account".into());
    }
    let paths = noxmera_core::LauncherPaths::discover().map_err(str::to_owned)?;
    let store = noxmera_core::InstanceStore::new(paths);
    let settings = noxmera_core::global::ServiceSettings::load(&store)?;
    if settings.endpoint.trim_end_matches('/')
        != "https://noxmera-global.noxmera-launcher.workers.dev"
    {
        return Err(
            "The active launcher points to another Global service; live check stopped".into(),
        );
    }
    // Milliseconds per step, to locate where opening Global spends its time.
    let mut times = serde_json::Map::new();
    let mut started = std::time::Instant::now();
    let mut lap = |name: &str| {
        times.insert(name.into(), (started.elapsed().as_millis() as u64).into());
        started = std::time::Instant::now();
    };
    let client = noxmera_core::global::Client::connect(&store).await?;
    lap("connect");
    let status = client.status().await?;
    lap("status");
    let entries = client.catalog().await?;
    lap("catalog");
    let capabilities = client.capabilities().await?;
    lap("capabilities");
    let shared_content = client.content_supported().await?;
    lap("content_supported");
    let users = if capabilities.is_admin {
        Some(client.publishers().await?.len())
    } else {
        None
    };
    lap("publishers");
    let cached = noxmera_core::global::Client::connect(&store).await?;
    lap("connect_cached");
    cached.status().await?;
    lap("status_new_http_client");
    println!(
        "{}",
        serde_json::json!({"minecraft_name": client.identity.name, "is_publisher": status.publisher_uuid == client.identity.uuid, "catalog_entries": entries.len(), "endpoint": client.endpoint(), "can_publish":capabilities.can_publish,"can_manage_publishers":capabilities.is_admin,"legacy_service":capabilities.legacy,"registered_users":users,"shared_content":shared_content,"milliseconds":times})
    );
    Ok(())
}
#[cfg(not(feature = "network"))]
fn main() {
    eprintln!("This opt-in example requires --features network");
}
