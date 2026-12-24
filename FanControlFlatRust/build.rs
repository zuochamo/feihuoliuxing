use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=resources/app.rc");
    println!("cargo:rerun-if-changed=resources/app.ico");
    println!("cargo:rerun-if-changed=resources/icon_window.rgba");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=VERSION");

    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let version = std::fs::read_to_string(manifest.join("VERSION"))
        .map(|s| s.trim().to_string())
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| std::env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.0.0".to_string()));
    println!("cargo:rustc-env=FHLX_APP_VERSION={}", version);

    if !std::env::var("TARGET").unwrap_or_default().contains("windows") {
        return;
    }

    let obj = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("app_icon.o");
    let bundled = manifest.join("tools").join("windres.exe");
    let windres = if bundled.exists() {
        bundled
    } else {
        PathBuf::from("windres.exe")
    };

    let result = Command::new(&windres)
        .current_dir(manifest.join("resources"))
        .arg("--preprocessor=powershell.exe")
        .arg("--preprocessor-arg=-NoProfile")
        .arg("--preprocessor-arg=-ExecutionPolicy")
        .arg("--preprocessor-arg=Bypass")
        .arg("--preprocessor-arg=-File")
        .arg(format!(
            "--preprocessor-arg={}",
            manifest.join("tools").join("rc-preprocess.ps1").display()
        ))
        .args(["-c", "65001", "-i", "app.rc", "-O", "coff", "-F", "pe-x86-64", "-o"])
        .arg(&obj)
        .status();

    match result {
        Ok(s) if s.success() => println!("cargo:rustc-link-arg-bins={}", obj.display()),
        _ => println!("cargo:warning=windres not found; executable icon was not embedded"),
    }
}