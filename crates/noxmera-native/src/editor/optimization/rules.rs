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
pub(super) const NVIDIUM_PAIRS: [(&str, &str); 2] =
    [("acRsteF6", "tFcTKXDx"), ("8mVK1zbk", "bAZQdGpg")];

pub(super) fn vulkan_mod_release(minecraft: &str) -> Option<(&'static str, [u32; 3])> {
    match minecraft {
        "1.21.1" => Some(("2eqroDKD", [0, 18, 0])),
        "1.21.11" => Some(("hWKRTXbQ", [0, 14, 14])),
        "26.1.2" => Some(("CEmnv55N", [0, 18, 6])),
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
            "nvidium" => {
                fabric
                    && compatibility.minecraft == "26.3"
                    && loader_at_least(loader_version, [0, 18, 4])
            }
            "vulkanmod" => {
                fabric
                    && vulkan_mod_release(&compatibility.minecraft)
                        .is_some_and(|(_, minimum)| loader_at_least(loader_version, minimum))
            }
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
            for (nvidium_id, sodium_id) in NVIDIUM_PAIRS {
                if let Some(sodium) = sodium {
                    let Some(file) = api
                        .exact_mod_release(SODIUM_PROJECT, sodium_id, compatibility)
                        .await?
                        .and_then(|release| release.file)
                    else {
                        continue;
                    };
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
                let release = api
                    .exact_mod_release(candidate.project, nvidium_id, compatibility)
                    .await?;
                if release.as_ref().is_some_and(|release| {
                    release.required.iter().any(|dependency| {
                        dependency.version.as_deref() == Some(sodium_id)
                            && dependency.project.as_deref() == Some(SODIUM_PROJECT)
                    })
                }) {
                    return Ok(release);
                }
            }
            Ok(None)
        }
        Benefit::Vulkan => {
            let Some((version, _)) = vulkan_mod_release(&compatibility.minecraft) else {
                return Ok(None);
            };
            Ok(api
                .exact_mod_release(candidate.project, version, compatibility)
                .await?
                .filter(|release| release.required.is_empty()))
        }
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
        Self {
            memory: hardware.memory_gib().is_some_and(|ram| ram <= 8.0),
            ticks: hardware.cores.is_some_and(|cores| cores <= 4),
            // An adapter inventory does not tell us which GPU Minecraft uses.
            // Only offer a renderer when every reported adapter is recognizable.
            renderer: !hardware.gpus.is_empty()
                && hardware.gpus.iter().all(|gpu| {
                    let name = gpu.to_ascii_lowercase();
                    [
                        "geforce rtx",
                        "geforce gtx 10",
                        "geforce gtx 16",
                        "radeon rx",
                        "iris(r) xe",
                        "arc(tm)",
                        "intel arc",
                    ]
                    .iter()
                    .any(|model| name.contains(model))
                }),
            nvidia_terrain: hardware.gpus.iter().any(|gpu| {
                let name = gpu.to_ascii_lowercase();
                name.contains("geforce gtx 16") || name.contains("geforce rtx")
            }),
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
    Conflict(&'a str),
    Available(&'a Release),
}

impl Suggestion {
    pub(super) fn icon_project(&self) -> &str {
        self.release
            .as_ref()
            .map_or(self.candidate.project, |release| release.project.as_str())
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
            return Some(Status::Installed(file));
        }
        if let Some(file) = self.blocked_by.as_deref() {
            return Some(Status::Conflict(file));
        }
        let release = self.release.as_ref()?;
        if let Some(conflict) = self.candidate.conflict(installed) {
            return Some(Status::Conflict(conflict));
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
    existing_sodium: Option<&str>,
) -> bool {
    NVIDIUM_PAIRS.iter().any(|(nvidium, sodium)| {
        files.iter().any(|file| file.choice.version == *nvidium)
            && files.iter().any(|file| {
                file.choice.project == SODIUM_PROJECT
                    && file.choice.version == *sodium
                    && existing_sodium.is_none_or(|expected| {
                        file.installed
                            .as_ref()
                            .is_some_and(|file| file.file_name == expected)
                    })
            })
    })
}
