//! Which mods Optimizar instancia suggests: candidates per version and loader,
//! conflicts with what is installed, hardware priorities and the Nvidium pair.
use super::*;

pub(super) const CANDIDATES: &[Candidate] = &[
    Candidate {
        title: "FerriteCore",
        project: "ferrite-core",
        id: "ferritecore",
        benefit: Benefit::Memory,
    },
    Candidate {
        title: "Lithium",
        project: "lithium",
        id: "lithium",
        benefit: Benefit::Ticks,
    },
    Candidate {
        title: "ImmediatelyFast",
        project: "immediatelyfast",
        id: "immediatelyfast",
        benefit: Benefit::Draw,
    },
    Candidate {
        title: "Entity Culling",
        project: "entityculling",
        id: "entityculling",
        benefit: Benefit::Draw,
    },
    Candidate {
        title: "More Culling",
        project: "moreculling",
        id: "moreculling",
        benefit: Benefit::Culling,
    },
    Candidate {
        title: "Dynamic FPS",
        project: "dynamic-fps",
        id: "dynamic_fps",
        benefit: Benefit::Background,
    },
    Candidate {
        title: "ModernFix",
        project: "modernfix",
        id: "modernfix",
        benefit: Benefit::Startup,
    },
    Candidate {
        title: "VintageFix",
        project: "vintagefix",
        id: "vintagefix",
        benefit: Benefit::Startup,
    },
    Candidate {
        title: "ArchaicFix",
        project: "archaicfix",
        id: "archaicfix",
        benefit: Benefit::Startup,
    },
    Candidate {
        title: "Sodium",
        project: "sodium",
        id: "sodium",
        benefit: Benefit::Renderer,
    },
    Candidate {
        title: "Embeddium",
        project: "embeddium",
        id: "embeddium",
        benefit: Benefit::Renderer,
    },
    Candidate {
        title: "Nvidium",
        project: "nvidium",
        id: "nvidium",
        benefit: Benefit::NvidiaTerrain,
    },
    Candidate {
        title: "VulkanMod",
        project: "vulkanmod",
        id: "vulkanmod",
        benefit: Benefit::Vulkan,
    },
];

pub(super) const SODIUM_PROJECT: &str = "AANobbMI";
/// Nvidium builds newer than this many are not tried for a pair.
const NVIDIUM_TRIES: usize = 4;

/// Each Nvidium build names the one Sodium release it works with. A build that
/// pins nothing, or needs anything else, is not offered.
pub(super) fn pinned_sodium(nvidium: &Release) -> Option<&str> {
    match nvidium.required.as_slice() {
        [sodium] if sodium.project.as_deref() == Some(SODIUM_PROJECT) => sodium.version.as_deref(),
        _ => None,
    }
}

pub(super) fn loader_at_least(loader_version: Option<&str>, minimum: [u32; 3]) -> bool {
    let Some((major, rest)) = loader_version.and_then(|version| version.split_once('.')) else {
        return false;
    };
    let Some((minor, patch)) = rest.split_once('.') else {
        return false;
    };
    match (major.parse(), minor.parse(), patch.parse()) {
        (Ok(major), Ok(minor), Ok(patch)) => [major, minor, patch] >= minimum,
        _ => false,
    }
}

impl Candidate {
    pub(super) fn applies_to(
        self,
        compatibility: &Compatibility,
        loader_version: Option<&str>,
    ) -> bool {
        let fabric = compatibility.loader == "fabric";
        match self.id {
            "vintagefix" => compatibility.loader == "forge" && compatibility.minecraft == "1.12.2",
            "archaicfix" => compatibility.loader == "forge" && compatibility.minecraft == "1.7.10",
            "embeddium" => compatibility.loader == "forge",
            // Fabric names any other loader it needs when the game starts.
            "nvidium" => {
                fabric
                    && (compatibility.minecraft != "26.3"
                        || loader_at_least(loader_version, [0, 18, 4]))
            }
            "vulkanmod" => fabric,
            "dynamic_fps"
                if fabric && matches!(compatibility.minecraft.as_str(), "26.2" | "26.3") =>
            {
                loader_at_least(loader_version, [0, 18, 4])
            }
            _ => true,
        }
    }

    pub(super) fn in_batch(self) -> bool {
        !matches!(self.benefit, Benefit::NvidiaTerrain | Benefit::Vulkan)
    }

    pub(super) fn matches(self, file: &str, ids: &[String]) -> bool {
        identifies(file, ids, self.id)
            || (self.id == "entityculling" && identifies(file, ids, "entity_culling"))
    }

    pub(super) fn conflict(self, installed: &InstalledModIds) -> Option<&str> {
        let alternatives: &[&str] = match self.benefit {
            Benefit::Renderer => &[
                "optifine",
                "optifabric",
                "sodium",
                "embeddium",
                "rubidium",
                "magnesium",
                "nothirium",
                "vulkanmod",
            ],
            Benefit::NvidiaTerrain => &["optifine", "optifabric", "vulkanmod"],
            Benefit::Draw | Benefit::Culling => &["vulkanmod"],
            Benefit::Background => &["optifabric", "smoothmenu"],
            _ if self.id == "vintagefix" => &["foamfix", "vanillafix"],
            _ => &[],
        };
        installed.iter().find_map(|(file, ids)| {
            (is_enabled(file)
                && (self.benefit == Benefit::Vulkan
                    || alternatives
                        .iter()
                        .any(|id| *id != self.id && identifies(file, ids, id))))
            .then_some(file.as_str())
        })
    }
}

/// Renderers with a maintained successor here: they can give way to it, disabled.
const RETIRED_RENDERERS: [&str; 4] = ["optifine", "optifabric", "rubidium", "magnesium"];

pub(super) fn installed_sodium(installed: &InstalledModIds) -> Option<&str> {
    installed
        .iter()
        .filter(|(file, ids)| identifies(file, ids, "sodium"))
        .min_by_key(|(file, _)| !is_enabled(file))
        .map(|(file, _)| file.as_str())
}

pub(super) enum MoreCullingSetup {
    Latest,
    OlderSodium,
    Blocked(String),
}

impl MoreCullingSetup {
    pub(super) fn for_versions(sodium: Option<&str>, fabric_api: Option<(&str, &str)>) -> Self {
        if let Some((file, version)) = fabric_api
            && fabric_version_matches("<=0.145.2", version) == Some(true)
        {
            return Self::Blocked(file.into());
        }
        if sodium
            .is_some_and(|version| fabric_version_matches("<=0.9.3-beta.1", version) == Some(true))
        {
            Self::OlderSodium
        } else {
            Self::Latest
        }
    }

    pub(super) fn from_installed(
        mods: &ModStore,
        installed: &InstalledModIds,
    ) -> Result<Self, String> {
        let sodium = installed_sodium(installed).filter(|file| is_enabled(file));
        let fabric_api = installed.iter().find_map(|(file, ids)| {
            (is_enabled(file) && identifies(file, ids, "fabric-api")).then_some(file.as_str())
        });
        let names: Vec<_> = sodium
            .into_iter()
            .chain(fabric_api)
            .map(str::to_owned)
            .collect();
        let page = mods.list_named_page(&names, 0)?;
        let version = |file: &str| {
            page.entries
                .iter()
                .find(|entry| entry.file_name == file)
                .map(|entry| entry.version.as_str())
        };
        Ok(Self::for_versions(
            sodium.and_then(version),
            fabric_api.and_then(|file| version(file).map(|version| (file, version))),
        ))
    }
}

pub(super) async fn optimization_release(
    candidate: Candidate,
    api: &CatalogApi,
    compatibility: &Compatibility,
    mods: &ModStore,
    installed: &InstalledModIds,
    more_culling: &MoreCullingSetup,
) -> Result<Option<Release>, String> {
    match candidate.benefit {
        Benefit::NvidiaTerrain => {
            let sodium = installed_sodium(installed);
            if sodium.is_some_and(|file| !is_enabled(file)) {
                return Ok(None);
            }
            // Its builds are betas, one per Minecraft version, each pinned to a Sodium
            // that must exist for this exact version too.
            let releases = api.mod_releases(candidate.project, compatibility).await?;
            for release in releases
                .iter()
                .filter(|release| release.file.is_some() && release.channel != "alpha")
                .take(NVIDIUM_TRIES)
            {
                let Some(sodium_id) = pinned_sodium(release) else {
                    continue;
                };
                let Some(file) = api
                    .exact_mod_release(SODIUM_PROJECT, sodium_id, compatibility)
                    .await?
                    .and_then(|release| release.file)
                else {
                    continue;
                };
                if let Some(sodium) = sodium {
                    let mods = mods.clone();
                    let active = tokio::task::spawn_blocking(move || {
                        mods.find_installed(&[(file.sha1, file.size)])
                    })
                    .await
                    .map_err(|error| error.to_string())??;
                    if !active.is_some_and(|file| file.file_name == sodium) {
                        continue;
                    }
                }
                return Ok(Some(release.clone()));
            }
            Ok(None)
        }
        // It replaces the renderer alone: a build that needs other mods is not offered.
        Benefit::Vulkan => Ok(api
            .stable_mod_release(candidate.project, compatibility)
            .await?
            .filter(|release| release.required.is_empty())),
        Benefit::Culling if matches!(more_culling, MoreCullingSetup::OlderSodium) => {
            api.exact_mod_release(candidate.project, "5jIORlSK", compatibility)
                .await
        }
        Benefit::Culling if matches!(more_culling, MoreCullingSetup::Blocked(_)) => Ok(None),
        _ => {
            api.stable_mod_release(candidate.project, compatibility)
                .await
        }
    }
}

/// A newer stable release of the candidate's installed, enabled file. Nvidium and
/// VulkanMod are each tried on their own, never updated in a batch.
pub(super) async fn newer_release(
    candidate: Candidate,
    api: &CatalogApi,
    compatibility: &Compatibility,
    mods: &ModStore,
    installed: &InstalledModIds,
) -> Result<Option<Release>, String> {
    let mut files = installed
        .iter()
        .filter(|(file, ids)| candidate.matches(file, ids));
    let (Some((file, _)), None) = (files.next(), files.next()) else {
        return Ok(None);
    };
    if !candidate.in_batch() || !is_enabled(file) {
        return Ok(None);
    }
    let (mods, file) = (mods.clone(), file.clone());
    let sha1 = tokio::task::spawn_blocking(move || mods.sha1(&file))
        .await
        .map_err(|error| error.to_string())??;
    api.newer_stable_release(candidate.project, compatibility, &sha1)
        .await
}

pub(super) fn identifies(file: &str, ids: &[String], id: &str) -> bool {
    ids.iter().any(|value| value.eq_ignore_ascii_case(id))
        || (ids.is_empty()
            && file
                .to_ascii_lowercase()
                .strip_prefix(id)
                .is_some_and(|tail| {
                    if matches!(tail, ".jar" | ".jar.disabled") {
                        return true;
                    }
                    tail.strip_prefix(['-', '_']).is_some_and(|suffix| {
                        suffix.starts_with(|ch: char| ch.is_ascii_digit())
                            || ["fabric-", "forge-", "neoforge-", "quilt-", "mc"]
                                .iter()
                                .any(|prefix| suffix.starts_with(prefix))
                    })
                }))
}

#[derive(Default)]
pub(super) struct Priorities {
    pub(super) memory: bool,
    pub(super) ticks: bool,
    pub(super) renderer: bool,
    pub(super) nvidia_terrain: bool,
}

impl Priorities {
    pub(super) fn from_hardware(hardware: Option<&Hardware>) -> Self {
        let Some(hardware) = hardware else {
            return Self::default();
        };
        let graphics = crate::hardware::gpu::summary(&hardware.gpus, &hardware.cpus);
        Self {
            // Windows reports a little under the installed RAM. Mojang asks for 12 GB
            // when the graphics take theirs from it.
            memory: hardware
                .memory_gib()
                .is_some_and(|ram| ram < 8.5 || (graphics.shares_memory && ram < 12.5)),
            ticks: crate::hardware::cpu::weak_for_ticks(&hardware.cpus, hardware.cores),
            // The adapter list does not say which one Minecraft uses: offer a renderer
            // only when every dedicated card (or, without one, every integrated chip)
            // supports it.
            renderer: graphics.renderer,
            nvidia_terrain: graphics.mesh_terrain,
        }
    }

    pub(super) fn rank(&self, benefit: Benefit) -> u8 {
        match benefit {
            Benefit::Memory | Benefit::Startup if self.memory => 0,
            Benefit::Ticks if self.ticks => 1,
            Benefit::Renderer if self.renderer => 2,
            _ => 3,
        }
    }
}

pub(super) enum Status<'a> {
    Installed(&'a str),
    /// Installed, with a newer stable release.
    Outdated(&'a str, &'a Release),
    /// Files that can be disabled to use this one instead.
    Rival(Vec<&'a str>, &'a Release),
    Conflict(&'a str),
    Available(&'a Release),
}

impl Suggestion {
    pub(super) fn icon_project(&self) -> &str {
        self.release
            .as_ref()
            .map_or(self.candidate.project, |release| release.project.as_str())
    }

    /// Every enabled file in this renderer's way, when all of them are retired ones.
    fn rivals<'a>(&self, installed: &'a InstalledModIds) -> Vec<&'a str> {
        if self.candidate.benefit != Benefit::Renderer {
            return Vec::new();
        }
        let mut rivals = Vec::new();
        for entry in installed {
            let alone = std::slice::from_ref(entry).to_vec();
            if self.candidate.conflict(&alone).is_none() {
                continue;
            }
            if !RETIRED_RENDERERS
                .iter()
                .any(|id| identifies(&entry.0, &entry.1, id))
            {
                return Vec::new();
            }
            rivals.push(entry.0.as_str());
        }
        rivals
    }

    pub(super) fn status<'a>(
        &'a self,
        installed: &'a InstalledModIds,
        priorities: &Priorities,
    ) -> Option<Status<'a>> {
        if let Some((file, _)) = installed
            .iter()
            .filter(|(file, ids)| self.candidate.matches(file, ids))
            .min_by_key(|(file, _)| !is_enabled(file))
        {
            return Some(match &self.update {
                Some(release) if is_enabled(file) => Status::Outdated(file, release),
                _ => Status::Installed(file),
            });
        }
        if let Some(file) = self.blocked_by.as_deref() {
            return Some(Status::Conflict(file));
        }
        let release = self.release.as_ref()?;
        let conflict = self.candidate.conflict(installed);
        if let Some(conflict) = conflict
            && !priorities.renderer
        {
            return Some(Status::Conflict(conflict));
        }
        if let Some(conflict) = conflict {
            let rivals = self.rivals(installed);
            return Some(if rivals.is_empty() {
                Status::Conflict(conflict)
            } else {
                Status::Rival(rivals, release)
            });
        }
        let eligible = match self.candidate.benefit {
            Benefit::Renderer => priorities.renderer,
            Benefit::NvidiaTerrain => priorities.nvidia_terrain,
            _ => true,
        };
        eligible.then_some(Status::Available(release))
    }
}

pub(super) fn valid_nvidium_plan(
    files: &[mod_catalog::PlannedMod],
    nvidium: &Release,
    existing_sodium: Option<&str>,
) -> bool {
    pinned_sodium(nvidium).is_some_and(|sodium| {
        files.iter().any(|file| file.choice.version == nvidium.id)
            && files.iter().any(|file| {
                file.choice.project == SODIUM_PROJECT
                    && file.choice.version == sodium
                    && existing_sodium.is_none_or(|expected| {
                        file.installed
                            .as_ref()
                            .is_some_and(|file| file.file_name == expected)
                    })
            })
    })
}
