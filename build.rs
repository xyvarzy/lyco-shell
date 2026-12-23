use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=lyco-shell.exe.manifest");
    println!("cargo:rerun-if-changed=assets/icons/lyco-shell.ico");
    println!("cargo:rerun-if-changed=assets/icons/lyco-tray.ico");
    println!("cargo:rerun-if-env-changed=LYCO_DEV_NO_UIACCESS");

    let profile = env::var("PROFILE").unwrap_or_default();
    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();

    if target_os != "windows" {
        return;
    }

    let manifest_dir =
        PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR not set"));
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR not set"));
    let icon_path = manifest_dir.join("assets").join("icons").join("lyco-shell.ico");
    let tray_icon_path = manifest_dir.join("assets").join("icons").join("lyco-tray.ico");
    let manifest_path = manifest_dir.join("lyco-shell.exe.manifest");

    let dev_no_uiaccess = env::var("LYCO_DEV_NO_UIACCESS").as_deref() == Ok("1");
    let include_manifest = !dev_no_uiaccess && profile == "release" && manifest_path.is_file();
    let include_icon = icon_path.is_file();
    let include_tray_icon = tray_icon_path.is_file();

    if !include_icon && !include_tray_icon && !include_manifest {
        return;
    }

    // Combine the application icon (ID 1), dedicated tray icon (ID 2), and the uiAccess manifest
    // (RT_MANIFEST = 24, ID 1) into a SINGLE `.rc` -> `.res` resource object so MSVC `link.exe`
    // never hits duplicate `.res` / `CVT1100` conflicts.
    let mut rc_contents = String::new();
    if include_icon {
        rc_contents.push_str(&format!("1 ICON \"{}\"\r\n", escape_rc_path(&icon_path)));
    }
    if include_tray_icon {
        rc_contents.push_str(&format!(
            "2 ICON \"{}\"\r\n",
            escape_rc_path(&tray_icon_path)
        ));
    }
    if include_manifest {
        rc_contents.push_str(&format!(
            "1 24 \"{}\"\r\n",
            escape_rc_path(&manifest_path)
        ));
    }

    let rc_path = out_dir.join("lyco-shell.rc");
    let res_path = out_dir.join("lyco-shell.res");
    fs::write(&rc_path, rc_contents).expect("failed to write generated lyco-shell.rc");

    let rc_exe = find_rc_exe().expect(
        "Could not locate Windows SDK `rc.exe` (checked PATH and Windows Kits 10). Install Windows 10/11 SDK.",
    );

    let status = Command::new(&rc_exe)
        .arg("/nologo")
        .arg("/fo")
        .arg(&res_path)
        .arg(&rc_path)
        .status()
        .unwrap_or_else(|err| panic!("failed to invoke {}: {err}", rc_exe.display()));

    if !status.success() {
        panic!(
            "rc.exe ({}) failed with exit code {:?}",
            rc_exe.display(),
            status.code()
        );
    }

    if include_manifest {
        // Disable MSVC's auto-generated default manifest so our `1 24` uiAccess manifest
        // inside `lyco-shell.res` is the sole embedded manifest.
        println!("cargo:rustc-link-arg-bins=/MANIFEST:NO");
    }
    println!("cargo:rustc-link-arg-bins={}", res_path.display());
}

fn escape_rc_path(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "\\\\")
}

fn find_rc_exe() -> Option<PathBuf> {
    if let Ok(output) = Command::new("where").arg("rc.exe").output() {
        if output.status.success() {
            if let Some(first_line) = String::from_utf8_lossy(&output.stdout).lines().next() {
                let candidate = PathBuf::from(first_line.trim());
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }

    let arch_subdir = match env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("x86") => "x86",
        Ok("aarch64") => "arm64",
        _ => "x64",
    };

    for root in [
        r"C:\Program Files (x86)\Windows Kits\10\bin",
        r"C:\Program Files\Windows Kits\10\bin",
    ] {
        let bin_dir = Path::new(root);
        let Ok(entries) = fs::read_dir(bin_dir) else {
            continue;
        };
        let mut versions: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect();
        versions.sort();
        for ver_dir in versions.into_iter().rev() {
            let candidate = ver_dir.join(arch_subdir).join("rc.exe");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    None
}
