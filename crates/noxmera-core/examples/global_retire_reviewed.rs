//! Explicit opt-in retirement of reviewed IDs using the active Minecraft owner.
//! Never selects instances automatically; each ID must be supplied on the CLI.
#[cfg(feature = "network")]
#[tokio::main]
async fn main() -> Result<(), String> {
    let arguments: Vec<_> = std::env::args().skip(1).collect();
    if arguments.first().map(String::as_str) != Some("--retire-reviewed") || arguments.len() < 2 {
        return Err(
            "Pass --retire-reviewed followed by the explicitly reviewed instance IDs".into(),
        );
    }
    let ids = &arguments[1..];
    for id in ids {
        noxmera_core::global::validate_hex(id, 32)?;
    }
    let paths = noxmera_core::LauncherPaths::discover().map_err(str::to_owned)?;
    let store = noxmera_core::InstanceStore::new(paths);
    if noxmera_core::global::ServiceSettings::load(&store)?
        .endpoint
        .trim_end_matches('/')
        != "https://noxmera-global.noxmera-launcher.workers.dev"
    {
        return Err("The active launcher points to another Global service".into());
    }
    let client = noxmera_core::global::Client::connect(&store).await?;
    if client.status().await?.publisher_uuid != client.identity.uuid {
        return Err("Use the original Minecraft owner for this maintenance operation".into());
    }
    for id in ids {
        client.unpublish(id).await?;
        println!(
            "{}",
            serde_json::json!({"instance_id":id,"retirement_acknowledged":true})
        );
    }
    Ok(())
}
#[cfg(not(feature = "network"))]
fn main() {
    eprintln!("This opt-in example requires --features network");
}
