use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() -> Result<(), slint_build::CompileError> {
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_windows_icon();
    }

    #[cfg(feature = "dev-mcp")]
    {
        let config = slint_build::CompilerConfiguration::new().with_debug_info(true);
        slint_build::compile_with_config("ui/main.slint", config)
    }

    #[cfg(not(feature = "dev-mcp"))]
    {
        slint_build::compile("ui/main.slint")
    }
}

fn embed_windows_icon() {
    let Ok(manifest_dir) = env::var("CARGO_MANIFEST_DIR") else {
        return;
    };
    let Ok(out_dir) = env::var("OUT_DIR") else {
        return;
    };

    let assets_dir = Path::new(&manifest_dir).join("../../assets");
    let windows_dir = assets_dir.join("windows");
    let rc_path = windows_dir.join("luft.rc");
    let ico_path = assets_dir.join("icons/luft.ico");

    println!("cargo:rerun-if-changed={}", rc_path.display());
    println!("cargo:rerun-if-changed={}", ico_path.display());

    if !rc_path.is_file() || !ico_path.is_file() {
        println!(
            "cargo:warning=Windows icon resource files missing ({} / {}); skipping icon embedding.",
            rc_path.display(),
            ico_path.display()
        );
        return;
    }

    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    let target_arch = env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();

    let compiled = if target_env == "gnu" {
        compile_gnu_resource(&windows_dir, &rc_path, Path::new(&out_dir), &target_arch)
    } else {
        compile_msvc_resource(&windows_dir, &rc_path, Path::new(&out_dir), &target_arch)
    };

    match compiled {
        Some(path) => {
            println!("cargo:rustc-link-arg-bin=luft={}", path.display());
        }
        None => {
            println!(
                "cargo:warning=No Windows resource compiler (rc.exe / llvm-rc / windres) found; luft.exe will not embed the Explorer icon."
            );
        }
    }
}

fn compile_msvc_resource(
    windows_dir: &Path,
    rc_path: &Path,
    out_dir: &Path,
    target_arch: &str,
) -> Option<PathBuf> {
    let res_path = out_dir.join("luft.res");
    let mut candidates: Vec<PathBuf> = vec![PathBuf::from("rc.exe"), PathBuf::from("llvm-rc")];
    if let Some(sdk_rc) = find_windows_sdk_rc(target_arch) {
        candidates.push(sdk_rc);
    }

    for tool in candidates {
        let status = Command::new(&tool)
            .current_dir(windows_dir)
            .arg("/fo")
            .arg(&res_path)
            .arg(rc_path)
            .status();
        if status.is_ok_and(|s| s.success()) && res_path.is_file() {
            return Some(res_path);
        }
    }
    None
}

fn compile_gnu_resource(
    windows_dir: &Path,
    rc_path: &Path,
    out_dir: &Path,
    target_arch: &str,
) -> Option<PathBuf> {
    let obj_path = out_dir.join("luft-icon.o");
    let prefixed = match target_arch {
        "x86_64" => "x86_64-w64-mingw32-windres",
        "x86" => "i686-w64-mingw32-windres",
        "aarch64" => "aarch64-w64-mingw32-windres",
        _ => "windres",
    };

    for tool in [prefixed, "windres", "llvm-windres"] {
        let status = Command::new(tool)
            .current_dir(windows_dir)
            .arg(rc_path)
            .arg("-O")
            .arg("coff")
            .arg("-o")
            .arg(&obj_path)
            .status();
        if status.is_ok_and(|s| s.success()) && obj_path.is_file() {
            return Some(obj_path);
        }
    }
    None
}

fn find_windows_sdk_rc(target_arch: &str) -> Option<PathBuf> {
    let arch_dir = match target_arch {
        "x86_64" => "x64",
        "x86" => "x86",
        "aarch64" => "arm64",
        _ => "x64",
    };

    for env_var in ["ProgramFiles(x86)", "ProgramFiles"] {
        let Ok(base) = env::var(env_var) else {
            continue;
        };
        let kits_bin = Path::new(&base).join("Windows Kits/10/bin");
        let Ok(entries) = fs::read_dir(&kits_bin) else {
            continue;
        };
        let mut versions: Vec<PathBuf> = entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.is_dir())
            .collect();
        versions.sort();
        for version_dir in versions.into_iter().rev() {
            let candidate = version_dir.join(arch_dir).join("rc.exe");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}
