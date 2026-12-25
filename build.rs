use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-changed=assets/icon-256.png");
    println!("cargo:rerun-if-changed=assets/icon-64.png");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let ico_path = manifest_dir.join("assets").join("icon.ico");
    if !ico_path.exists() {
        return;
    }

    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    let rc_path = out_dir.join("steamfolio.rc");
    let obj_path = out_dir.join("steamfolio_res.o");

    let ico_escaped = ico_path.to_string_lossy().replace('\\', "\\\\");
    let rc_content = format!(
        "1 ICON \"{}\"\n\
         1 VERSIONINFO\n\
         FILEVERSION 1,0,0,0\n\
         PRODUCTVERSION 1,0,0,0\n\
         BEGIN\n\
           BLOCK \"StringFileInfo\"\n\
           BEGIN\n\
             BLOCK \"080404b0\"\n\
             BEGIN\n\
               VALUE \"FileDescription\", \"SteamFolio - Steam Game Library Auto-Categorizer & MCP Server\"\n\
               VALUE \"ProductName\", \"SteamFolio\"\n\
               VALUE \"FileVersion\", \"1.0.0\"\n\
             END\n\
           END\n\
           BLOCK \"VarFileInfo\"\n\
           BEGIN\n\
             VALUE \"Translation\", 0x0804, 1200\n\
           END\n\
         END\n",
        ico_escaped
    );
    fs::write(&rc_path, rc_content).expect("write rc file");

    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    let windres_candidates: &[&str] = if target_env == "gnu" {
        &["x86_64-w64-mingw32-windres", "windres"]
    } else {
        &["llvm-rc", "rc.exe", "x86_64-w64-mingw32-windres"]
    };

    for tool in windres_candidates {
        let mut cmd = Command::new(tool);
        if *tool == "llvm-rc" || *tool == "rc.exe" {
            let res_path = out_dir.join("steamfolio_res.res");
            cmd.arg("/FO").arg(&res_path).arg(&rc_path);
            if cmd.status().map(|s| s.success()).unwrap_or(false) {
                println!("cargo:rustc-link-arg-bin=steamfolio={}", res_path.display());
                return;
            }
        } else {
            cmd.args(["-O", "coff"])
                .arg(&rc_path)
                .arg(&obj_path);
            if cmd.status().map(|s| s.success()).unwrap_or(false) {
                println!("cargo:rustc-link-arg-bin=steamfolio={}", obj_path.display());
                return;
            }
        }
    }
}
