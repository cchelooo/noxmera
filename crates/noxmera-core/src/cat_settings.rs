//! Decorative Cat Pack preferences. Custom names are identifiers, never paths.
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CatPack {
    #[default]
    Kitteh,
    Rory,
    RoryFlat,
    Teawie,
    Custom(String),
}
impl CatPack {
    pub const ALL: [Self; 4] = [Self::Kitteh, Self::Rory, Self::RoryFlat, Self::Teawie];

    pub fn key(&self) -> String {
        match self {
            Self::Kitteh => "kitteh".into(),
            Self::Rory => "rory".into(),
            Self::RoryFlat => "rory_flat".into(),
            Self::Teawie => "teawie".into(),
            Self::Custom(name) => format!("custom:{name}"),
        }
    }
    pub fn label(&self) -> &str {
        match self {
            Self::Kitteh => "Kitteh",
            Self::Rory => "Rory",
            Self::RoryFlat => "Rory Flat",
            Self::Teawie => "Teawie",
            Self::Custom(name) => name,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CatScale {
    /// Preserve proportions and shrink to fit, without enlarging the original.
    #[default]
    Fit,
    /// Preserve proportions and use the available space, including enlargement.
    Fill,
    Stretch,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CatSettings {
    pub enabled: bool,
    pub pack: CatPack,
    pub opacity: u8,
    pub scale: CatScale,
}
impl Default for CatSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            pack: CatPack::default(),
            opacity: 35,
            scale: CatScale::default(),
        }
    }
}
