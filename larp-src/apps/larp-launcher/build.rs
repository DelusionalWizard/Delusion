//! Embeds the Windows `.ico` resource into `larp-launcher.exe`.

use std::path::{Path, PathBuf};
use std::process::Command;

fn find_rc() -> Option<PathBuf> {
    if let Some(rc) = std::env::var_os("RC").filter(|v| !v.is_empty()) {
        let p = PathBuf::from(rc);
        if p.is_file() {
            return Some(p);
        }
    }
    if let Some(dxc) = std::env::var_os("DXC").filter(|v| !v.is_empty())
        && let Some(dir) = Path::new(&dxc).parent()
    {
        let sibling = dir.join("rc.exe");
        if sibling.is_file() {
            return Some(sibling);
        }
    }
    for root in [
        r"C:\Program Files (x86)\Windows Kits\10\bin",
        r"C:\Program Files\Windows Kits\10\bin",
        r"D:\Windows Kits\10\bin",
    ] {
        let mut found: Vec<PathBuf> = std::fs::read_dir(root)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path().join("x64").join("rc.exe"))
            .filter(|p| p.is_file())
            .collect();
        found.sort();
        if let Some(newest) = found.pop() {
            return Some(newest);
        }
    }
    None
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/app.rc");
    println!("cargo:rerun-if-changed=assets/app_icon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows")
        || std::env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("msvc")
    {
        return;
    }
    let out_dir = PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR"));
    let res_path = out_dir.join("app_icon.res");
    let rc_exe = find_rc().unwrap_or_else(|| PathBuf::from("rc.exe"));
    let status = Command::new(&rc_exe)
        .args(["/nologo", "/fo"])
        .arg(&res_path)
        .arg("assets/app.rc")
        .status();
    match status {
        Ok(st) if st.success() => {
            println!("cargo:rustc-link-arg-bins={}", res_path.display());
        }
        Ok(st) => {
            panic!("rc.exe ({}) failed with exit code {:?}", rc_exe.display(), st.code());
        }
        Err(err) => {
            println!("cargo:warning=rc.exe ({}) did not start: {err}; skipping .ico embed", rc_exe.display());
        }
    }
}
