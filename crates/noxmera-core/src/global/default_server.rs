//! The default server of a Global instance: the shared server new copies list first.
use crate::{InstanceStore, game::GameLauncher};

/// Makes `address` one of the instance's servers so it can be published as the
/// default server: added first in the list when the instance does not have it.
/// Returns the address as the server list spells it.
pub fn add_default_server(
    store: &InstanceStore,
    name: &str,
    game: &GameLauncher,
    server_name: &str,
    address: &str,
) -> Result<String, String> {
    let (server_name, address) = (server_name.trim(), address.trim());
    crate::servers::validate(server_name, address)?;
    let _reservation = game.reserve_modification(name)?;
    let servers = crate::servers::ServerStore::new(store.clone(), name.into());
    let document = servers.load()?;
    if let Some(existing) = document
        .entries()
        .into_iter()
        .find(|entry| entry.address.trim().eq_ignore_ascii_case(address))
    {
        return Ok(existing.address.trim().into());
    }
    let document = servers.apply(
        &document,
        crate::servers::Change::Add {
            name: server_name.into(),
            address: address.into(),
        },
    )?;
    if let Some(added) = document.entries().last()
        && added.index > 0
    {
        servers.apply(
            &document,
            crate::servers::Change::Move {
                index: added.index,
                target: 0,
            },
        )?;
    }
    Ok(address.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_server_goes_first_once_and_keeps_an_existing_entry() {
        let root = tempfile::tempdir().unwrap();
        let store = InstanceStore::new(crate::LauncherPaths::new(root.path()));
        store
            .create(&crate::Instance::new("Pack".into(), "1.21.1".into()))
            .unwrap();
        let servers = crate::servers::ServerStore::new(store.clone(), "Pack".into());
        let document = servers.load().unwrap();
        servers
            .apply(
                &document,
                crate::servers::Change::Add {
                    name: "Mine".into(),
                    address: "mine.example.test".into(),
                },
            )
            .unwrap();
        let game = GameLauncher::default();
        assert_eq!(
            add_default_server(&store, "Pack", &game, " Friends ", "Play.Example.test ").unwrap(),
            "Play.Example.test"
        );
        // Already present (any case): nothing is added or moved.
        assert_eq!(
            add_default_server(&store, "Pack", &game, "Other", "play.example.test").unwrap(),
            "Play.Example.test"
        );
        let entries = servers.load().unwrap().entries();
        let listed: Vec<_> = entries
            .iter()
            .map(|entry| (entry.name.as_str(), entry.address.as_str()))
            .collect();
        assert_eq!(
            listed,
            [
                ("Friends", "Play.Example.test"),
                ("Mine", "mine.example.test")
            ]
        );
        assert!(add_default_server(&store, "Pack", &game, "Bad", "https://x").is_err());
    }
}
