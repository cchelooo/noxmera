//! Shared instances: reviewed revisions, selected content and per-instance access.
mod certificate;
pub(crate) use certificate::profile_quota_wait;
mod client;
mod content;
mod default_server;
#[cfg(test)]
mod http_test;
mod local;
mod model;
mod noise;
pub(crate) use noise::normalized as normalized_text;
mod operations;
mod pack;
mod preferences;
mod selection;
mod share;
#[cfg(test)]
mod tests;
pub use client::{Client, ServiceSettings, ServiceStatus, clock_skew};
pub use content::{SharedContent, SharedServer};
pub use default_server::add_default_server;
pub use local::{Binding, Snapshot, binding, recover_instance, snapshot, stop_following};
pub(crate) use local::{load_binding as binding_at, save_binding as save_binding_at};
pub use model::*;
pub use operations::{
    catalog_artwork, download_artwork, install, publish, publish_reviewed, publish_selected,
    reapply_personal_sync, refresh, refresh_with_client, settle_noise, unpublish, update,
};
pub use preferences::{hidden_instances, set_instance_hidden};
pub use selection::{
    ChangeCategory, ChangeKind, LOADER, PublishChange, PublishReview, loader_change,
    publish_changes, read_publish_exclusions,
};
pub use share::{
    SHARE_BYTES, ShareLink, SharePreview, ShareStatus, install_share, my_share, preview_share,
    rename_shared_instance, share_instance, shared_instance, stop_sharing,
};
