//! File categories shared by local tables and provider downloads.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ContentKind {
    #[default]
    Mod,
    ResourcePack,
    Shader,
    DataPack,
}
impl ContentKind {
    pub fn folder(self) -> &'static str {
        match self {
            Self::Mod => "mods",
            Self::ResourcePack => "resourcepacks",
            Self::Shader => "shaderpacks",
            Self::DataPack => "datapacks",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Mod => "Mods",
            Self::ResourcePack => "Paquetes de recursos",
            Self::Shader => "Paquetes de shaders",
            Self::DataPack => "Data Packs",
        }
    }
    pub fn project_type(self) -> &'static str {
        match self {
            Self::Mod => "mod",
            Self::ResourcePack => "resourcepack",
            Self::Shader => "shader",
            Self::DataPack => "datapack",
        }
    }
    pub fn accepts(self, name: &str) -> bool {
        let lower = name.to_ascii_lowercase();
        let suffix = if self == Self::Mod { ".jar" } else { ".zip" };
        lower.ends_with(suffix) || lower.ends_with(&format!("{suffix}.disabled"))
    }
}
