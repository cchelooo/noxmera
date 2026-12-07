fn main() {
    println!("cargo:rerun-if-changed=../../assets/app/icon.ico");
    println!("cargo:rerun-if-changed=../../assets/app/icon-monochrome.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        windows_resources();
    }
}

fn windows_resources() {
    use std::{env, fs, path::PathBuf, process::Command};
    let root = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("../..");
    let output = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let resource = output.join("noxmera.rc");
    let compiled = output.join("noxmera.res");
    let icon = root.join("assets/app/icon.ico").canonicalize().unwrap();
    let monochrome = root
        .join("assets/app/icon-monochrome.ico")
        .canonicalize()
        .unwrap();
    let rc_path = |path: &std::path::Path| {
        // RC quoted paths use escaped backslashes (including verbatim prefixes).
        path.to_string_lossy().replace('\\', "\\\\")
    };
    fs::write(
        &resource,
        format!(
            "1 ICON \"{}\"\n2 ICON \"{}\"\n",
            rc_path(&icon),
            rc_path(&monochrome)
        ),
    )
    .unwrap();
    let arch = match env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("aarch64") => "arm64",
        _ => "x64",
    };
    // Use the SDK directly as Cargo's automatic MSVC discovery does not add RC
    // to PATH. Developer shells and the PowerShell scripts work as well.
    let sdk = env::var_os("WindowsSdkDir").map(PathBuf::from).or_else(|| {
        env::var_os("ProgramFiles(x86)")
            .map(|programs| PathBuf::from(programs).join("Windows Kits/10"))
    });
    let compiler = sdk
        .and_then(|sdk| {
            let mut versions = fs::read_dir(sdk.join("bin"))
                .ok()?
                .flatten()
                .filter_map(|entry| {
                    let version: Vec<u32> = entry
                        .file_name()
                        .to_str()?
                        .split('.')
                        .map(str::parse)
                        .collect::<Result<_, _>>()
                        .ok()?;
                    let compiler = entry.path().join(arch).join("rc.exe");
                    compiler.is_file().then_some((version, compiler))
                })
                .collect::<Vec<_>>();
            versions.sort_by(|a, b| a.0.cmp(&b.0));
            versions.pop().map(|(_, path)| path)
        })
        .unwrap_or_else(|| PathBuf::from("rc.exe"));
    let status = Command::new(compiler)
        .arg("/nologo")
        .arg("/fo")
        .arg(&compiled)
        .arg(resource)
        .status()
        .expect("Windows SDK rc.exe is required; run scripts/doctor-windows.ps1");
    assert!(status.success(), "Windows icon compilation failed");
    println!(
        "cargo:rustc-link-arg-bin=noxmera-native={}",
        compiled.display()
    );
}
