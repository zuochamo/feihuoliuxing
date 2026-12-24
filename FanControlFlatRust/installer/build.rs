use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

fn read_version(path: &PathBuf) -> String {
    let text = fs::read_to_string(path).unwrap_or_default();
    for line in text.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("version") {
            if let Some(eq) = rest.find('=') {
                let v = rest[eq + 1..].trim().trim_matches('"');
                if !v.is_empty() {
                    return v.to_string();
                }
            }
        }
    }
    "0.0.0".to_string()
}

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let root = manifest_dir.parent().unwrap().to_path_buf();
    let cargo_toml = root.join("Cargo.toml");
    let version_file = root.join("VERSION");
    let version = fs::read_to_string(&version_file)
        .map(|s| s.trim().to_string())
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| read_version(&cargo_toml));
    println!("cargo:rustc-env=FHLX_APP_VERSION={}", version);
    println!("cargo:rerun-if-changed={}", cargo_toml.display());
    println!("cargo:rerun-if-changed={}", version_file.display());
    println!("cargo:rerun-if-env-changed=FHLX_PAYLOAD_EXE");

    let payload = env::var("FHLX_PAYLOAD_EXE")
        .map(PathBuf::from)
        .unwrap_or_else(|_| root.join("target").join("release").join("FeiHuoLiuXing.exe"));
    println!("cargo:rerun-if-changed={}", payload.display());

    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    let out_payload = out_dir.join("payload.exe");
    if !payload.is_file() {
        panic!(
            "找不到应用可执行文件 {}，请先构建 release 版本或设置 FHLX_PAYLOAD_EXE",
            payload.display()
        );
    }
    fs::copy(&payload, &out_payload).expect("复制应用可执行文件到安装程序失败");

    println!("cargo:rustc-env=FHLX_ROOT_DIR={}", root.display());

    let target = env::var("TARGET").unwrap_or_default();
    if target.contains("windows") {
        let parts: Vec<u32> = version
            .split('.')
            .map(|s| s.parse::<u32>().unwrap_or(0))
            .collect();
        let a = parts.first().copied().unwrap_or(0);
        let b = parts.get(1).copied().unwrap_or(0);
        let c = parts.get(2).copied().unwrap_or(0);
        let icon = root.join("resources").join("app.ico");
        let icon_line = if icon.is_file() {
            format!("1 ICON \"{}\"\n", icon.display().to_string().replace('\\', "/"))
        } else {
            String::new()
        };
        let rc = format!(
            "{icon_line}1 VERSIONINFO\nFILEVERSION {a},{b},{c},0\nPRODUCTVERSION {a},{b},{c},0\nFILEFLAGSMASK 0x3fL\nFILEFLAGS 0x0L\nFILEOS 0x40004L\nFILETYPE 0x1L\nFILESUBTYPE 0x0L\nBEGIN\n  BLOCK \"StringFileInfo\"\n  BEGIN\n    BLOCK \"080404b0\"\n    BEGIN\n      VALUE \"FileDescription\", \"FeiHuoLiuXing Setup\"\n      VALUE \"FileVersion\", \"{version}\"\n      VALUE \"ProductName\", \"FeiHuoLiuXing\"\n      VALUE \"ProductVersion\", \"{version}\"\n    END\n  END\n  BLOCK \"VarFileInfo\"\n  BEGIN\n    VALUE \"Translation\", 0x804, 1200\n  END\nEND\n"
        );
        let rc_path = out_dir.join("installer.rc");
        let obj_path = out_dir.join("installer.res.o");
        if fs::write(&rc_path, rc).is_ok() {
            let windres = root.join("tools").join("windres.exe");
            if windres.is_file() {
                let status = Command::new(&windres)
                    .current_dir(&out_dir)
                    .arg("--preprocessor=powershell.exe")
                    .arg("--preprocessor-arg=-NoProfile")
                    .arg("--preprocessor-arg=-ExecutionPolicy")
                    .arg("--preprocessor-arg=Bypass")
                    .arg("--preprocessor-arg=-File")
                    .arg(format!(
                        "--preprocessor-arg={}",
                        root.join("tools").join("rc-preprocess.ps1").display()
                    ))
                    .args(["-c", "65001", "-i", "installer.rc", "-O", "coff", "-F", "pe-x86-64", "-o"])
                    .arg(&obj_path)
                    .status();
                if let Ok(s) = status {
                    if s.success() && obj_path.is_file() {
                        println!("cargo:rustc-link-arg-bins={}", obj_path.display());
                    }
                }
            }
        }
    }
}
