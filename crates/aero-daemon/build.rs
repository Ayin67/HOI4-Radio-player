//! Inject the Aero Music name, icon and version resource into Windows binaries.
//! No third-party build dependency: uses the Windows SDK rc.exe shipped with the
//! MSVC Build Tools environment used by scripts/cargo.ps1. No-op on other targets.
fn main() {
    println!("cargo:rerun-if-changed=resources/aero-daemon.rc");
    println!("cargo:rerun-if-changed=../../assets/aero.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") { return; }
    let manifest = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let res = out.join("aero-daemon.res");
    let rc_exe = find_rc();
    let status = std::process::Command::new(&rc_exe).args(["/nologo", "/fo"]).arg(&res).arg("resources/aero-daemon.rc").current_dir(&manifest).status();
    match status {
        Ok(s) if s.success() => { println!("cargo:rustc-link-arg-bins={}", res.display()); }
        Ok(s) => { println!("cargo:warning=rc.exe failed with {s}; building without embedded Windows resources"); }
        Err(e) => { println!("cargo:warning=rc.exe not found ({e}); building without embedded Windows resources"); }
    }
}

fn find_rc() -> std::path::PathBuf {
    if let Ok(p) = std::env::var("AERO_RC_EXE") { if std::path::Path::new(&p).exists() { return p.into(); } }
    let kits = std::path::Path::new(r"C:\Program Files (x86)\Windows Kits\10\bin");
    let mut best: Option<(Vec<u32>, std::path::PathBuf)> = None;
    if let Ok(rd) = std::fs::read_dir(kits) {
        for e in rd.flatten() {
            let p = e.path().join("x64").join("rc.exe");
            if p.exists() {
                let ver: Vec<u32> = e.file_name().to_string_lossy().split('.').filter_map(|x| x.parse().ok()).collect();
                if best.as_ref().map(|(v, _)| ver > *v).unwrap_or(true) { best = Some((ver, p)); }
            }
        }
    }
    best.map(|(_, p)| p).unwrap_or_else(|| "rc.exe".into())
}
