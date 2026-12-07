use super::*;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JavaProvider {
    Mojang,
    Temurin,
    Zulu,
    Semeru,
}
impl JavaProvider {
    pub const ALL: [Self; 4] = [Self::Mojang, Self::Temurin, Self::Zulu, Self::Semeru];
    pub fn key(self) -> &'static str {
        match self {
            Self::Mojang => "mojang",
            Self::Temurin => "temurin",
            Self::Zulu => "zulu",
            Self::Semeru => "semeru",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Mojang => "Mojang",
            Self::Temurin => "Adoptium Temurin",
            Self::Zulu => "Azul Zulu",
            Self::Semeru => "IBM Semeru Open",
        }
    }
}
#[derive(Clone, Debug)]
pub struct JavaRelease {
    pub version: String,
    pub name: String,
    pub package_type: String,
    pub size: u64,
    pub provider: JavaProvider,
    pub requirement: RuntimeRequirement,
    pub(super) source: ReleaseSource,
}
#[derive(Clone, Debug)]
pub(super) enum ReleaseSource {
    Archive(RuntimePackage),
    Mojang(mojang::MojangRelease),
}
impl JavaRelease {
    pub async fn install(
        self,
        paths: LauncherPaths,
        control: DownloadControl,
        progress: JavaProgressCallback,
    ) -> Result<JavaInstallation, String> {
        let mut cancellation = control.abort_on_drop();
        let result = match self.source {
            ReleaseSource::Archive(package) => {
                install_controlled(paths, self.requirement, package, control, progress).await
            }
            ReleaseSource::Mojang(release) => {
                mojang::install(paths, self.requirement, release, control, progress).await
            }
        };
        cancellation.finish();
        result
    }
}
pub async fn available_majors() -> Result<Vec<u32>, String> {
    #[derive(Deserialize)]
    struct Major {
        major_version: u32,
        #[serde(default)]
        early_access_only: bool,
    }
    let response: Response<Major> = crate::network::json(
        crate::network::client()
            .get("https://api.foojay.io/disco/v3.0/major_versions")
            .query(&[("ga", "true")])
            .timeout(Duration::from_secs(30)),
    )
    .await?;
    let mut majors: Vec<_> = response
        .result
        .into_iter()
        .filter(|v| !v.early_access_only && (8..=256).contains(&v.major_version))
        .map(|v| v.major_version)
        .collect();
    majors.extend([8, 16, 17, 21, 25]);
    majors.sort_unstable_by(|a, b| b.cmp(a));
    majors.dedup();
    majors.truncate(64);
    Ok(majors)
}
pub async fn available_releases(
    provider: JavaProvider,
    requirement: RuntimeRequirement,
) -> Result<Vec<JavaRelease>, String> {
    if !(8..=256).contains(&requirement.major) {
        return Err("Versión Java inválida".into());
    }
    if provider == JavaProvider::Mojang {
        return mojang::available(requirement).await;
    }
    let response: Response<RuntimePackage> =
        crate::network::json(release_request(provider, &requirement)?).await?;
    Ok(releases_from_packages(
        provider,
        requirement,
        response.result,
    ))
}

fn release_request(
    provider: JavaProvider,
    requirement: &RuntimeRequirement,
) -> Result<reqwest::RequestBuilder, String> {
    let arch = api_arch(&requirement.architecture)?;
    Ok(crate::network::client()
        .get("https://api.foojay.io/disco/v3.0/packages")
        .timeout(Duration::from_secs(30))
        .query(&[
            // A bare major with latest=available returns just its newest patch.
            // A half-open range includes every stable update in this branch.
            (
                "version",
                format!("{}..<{}", requirement.major, requirement.major + 1),
            ),
            ("distribution", provider.key().into()),
            ("architecture", arch.into()),
            ("operating_system", api_os().into()),
            ("archive_type", archive_type().into()),
            ("latest", "all_of_version".into()),
            ("directly_downloadable", "true".into()),
            ("javafx_bundled", "false".into()),
            ("package_type", "jre".into()),
            ("release_status", "ga".into()),
        ]))
}

fn releases_from_packages(
    provider: JavaProvider,
    requirement: RuntimeRequirement,
    packages: Vec<RuntimePackage>,
) -> Vec<JavaRelease> {
    // Keep a bounded list of stable portable JRE packages, without duplicate IDs.
    let mut seen = std::collections::HashSet::new();
    let mut packages: Vec<_> = packages
        .into_iter()
        .filter(|p| {
            p.distribution == provider.key()
                && validate_package(p, &requirement).is_ok()
                && seen.insert(p.id.clone())
        })
        .collect();
    // Newest update first, rather than the smallest archive. Equal full versions
    // choose one portable JRE deterministically, avoiding indistinguishable rows.
    packages.sort_by(|a, b| {
        version_order(&b.java_version, &a.java_version)
            .then(a.java_version.cmp(&b.java_version))
            .then(a.size.cmp(&b.size))
            .then(a.id.cmp(&b.id))
    });
    let mut versions = std::collections::HashSet::new();
    packages
        .into_iter()
        .filter(|p| versions.insert(p.java_version.clone()))
        .take(200)
        .map(|p| JavaRelease {
            version: p.java_version.clone(),
            name: provider.label().into(),
            package_type: p.package_type.clone(),
            size: p.size,
            provider,
            requirement: requirement.clone(),
            source: ReleaseSource::Archive(p),
        })
        .collect()
}

fn version_order(a: &str, b: &str) -> std::cmp::Ordering {
    fn parts(value: &str) -> Vec<u64> {
        value
            .split(|ch: char| !ch.is_ascii_digit())
            .filter(|part| !part.is_empty())
            .map(|part| part.parse().unwrap_or(0))
            .collect()
    }
    fn compare(a: &str, b: &str) -> std::cmp::Ordering {
        let a = parts(a);
        let b = parts(b);
        (0..a.len().max(b.len()))
            .map(|index| a.get(index).unwrap_or(&0).cmp(b.get(index).unwrap_or(&0)))
            .find(|ordering| !ordering.is_eq())
            .unwrap_or(std::cmp::Ordering::Equal)
    }
    let a = a.strip_prefix("1.").unwrap_or(a);
    let b = b.strip_prefix("1.").unwrap_or(b);
    let (a, a_build) = a.split_once('+').unwrap_or((a, "0"));
    let (b, b_build) = b.split_once('+').unwrap_or((b, "0"));
    compare(a, b).then_with(|| compare(a_build, b_build))
}
pub(super) fn validate_package(p: &RuntimePackage, r: &RuntimeRequirement) -> Result<(), String> {
    if !PROVIDERS.iter().any(|(key, _)| *key == p.distribution)
        || p.id.len() != 32
        || !p.id.bytes().all(|b| b.is_ascii_hexdigit())
        || p.major_version != r.major
        || p.architecture != api_arch(&r.architecture)?
        || p.operating_system != api_os()
        || p.archive_type != archive_type()
        || p.javafx_bundled
        || p.package_type != "jre"
        || p.size == 0
        || p.size > MAX_ARCHIVE
        || (api_os() == "linux" && p.lib_c_type != "glibc")
        || p.java_version.len() > 128
        || major_version(&p.java_version) != Some(r.major)
    {
        return Err("Paquete Java incompatible".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn history_keeps_patch_releases_in_numeric_order_with_the_exact_package_identity() {
        let requirement = RuntimeRequirement {
            major: 25,
            architecture: "x86_64".into(),
        };
        let request = release_request(JavaProvider::Temurin, &requirement)
            .unwrap()
            .build()
            .unwrap();
        let query: std::collections::HashMap<_, _> = request.url().query_pairs().collect();
        assert_eq!(query["version"], "25..<26");
        assert_eq!(query["latest"], "all_of_version");
        let make = |id: char, version: &str, size: u64| -> RuntimePackage {
            serde_json::from_value(serde_json::json!({"id":id.to_string().repeat(32),"distribution":"temurin","java_version":version,"package_type":"jre","size":size,"architecture":"x64","operating_system":api_os(),"major_version":25,"archive_type":archive_type(),"lib_c_type":"glibc"})).unwrap()
        };
        let mut wrong = make('e', "26+1", 1);
        wrong.major_version = 26;
        let unknown_size: RuntimePackage = serde_json::from_value(serde_json::json!({"id":"f".repeat(32),"distribution":"temurin","java_version":"25.0.99+1","package_type":"jre","size":-1,"architecture":"x64","operating_system":api_os(),"major_version":25,"archive_type":archive_type(),"lib_c_type":"glibc"})).unwrap();
        let packages = vec![
            make('a', "25+36", 1),
            make('b', "25.0.9+10", 50),
            make('c', "25.0.10+2", 99),
            make('d', "25.0.10+2", 100),
            wrong,
            unknown_size,
        ];
        let releases = releases_from_packages(JavaProvider::Temurin, requirement, packages);
        assert_eq!(
            releases
                .iter()
                .map(|release| release.version.as_str())
                .collect::<Vec<_>>(),
            ["25.0.10+2", "25.0.9+10", "25+36"]
        );
        let ReleaseSource::Archive(package) = &releases[0].source else {
            panic!("Expected exact archive");
        };
        assert_eq!(package.id, "c".repeat(32));
        assert!(version_order("8.0.402+10", "1.8.0_392+8").is_gt());
        assert!(version_order("25.0.1+10", "25.0.1+9").is_gt());
    }
    #[test]
    fn catalog_rejects_wrong_architecture_sizes_types_and_untrusted_checksums() {
        let requirement = RuntimeRequirement {
            major: 21,
            architecture: "aarch64".into(),
        };
        let mut package:RuntimePackage=serde_json::from_value(serde_json::json!({"id":"a".repeat(32),"distribution":"semeru","java_version":"21.0.1","package_type":"jre","size":100,"architecture":"aarch64","operating_system":api_os(),"major_version":21,"archive_type":archive_type(),"lib_c_type":"glibc"})).unwrap();
        assert!(validate_package(&package, &requirement).is_ok());
        package.architecture = "x64".into();
        assert!(validate_package(&package, &requirement).is_err());
        package.architecture = "aarch64".into();
        package.size = MAX_ARCHIVE + 1;
        assert!(validate_package(&package, &requirement).is_err());
        package.size = 100;
        package.package_type = "jdk".into();
        assert!(validate_package(&package, &requirement).is_err());
        package.package_type = "msi".into();
        assert!(validate_package(&package, &requirement).is_err());
        assert!(validate_provider_url("https://github.com/ibmruntimes/semeru21-binaries/releases/download/version/java.tar.gz.sha256.txt","semeru").is_ok());
        assert!(validate_provider_url("https://github.com/other/java", "semeru").is_err());
        assert!(validate_provider_url("http://cdn.azul.com/zulu/java", "zulu").is_err());
    }
}
