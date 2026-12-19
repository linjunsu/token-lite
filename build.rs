#[cfg(windows)]
use std::path::PathBuf;
#[cfg(windows)]
use std::process::Command;

#[cfg(windows)]
fn find_rc_exe() -> PathBuf {
    let kits_bin = PathBuf::from(r"C:\Program Files (x86)\Windows Kits\10\bin");
    if let Ok(rd) = std::fs::read_dir(&kits_bin) {
        let mut versions: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect();
        versions.sort();
        for dir in versions.into_iter().rev() {
            let cand = dir.join("x64").join("rc.exe");
            if cand.is_file() {
                return cand;
            }
        }
    }
    PathBuf::from("rc.exe")
}

fn main() {
    println!("cargo:rerun-if-changed=assets/token-lite.rc");
    println!("cargo:rerun-if-changed=assets/token-lite-v3.ico");
    println!("cargo:rerun-if-changed=assets/token-lite.manifest");
    #[cfg(windows)]
    {
        let out_dir = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
        let res_path = out_dir.join("app.res");
        let rc = find_rc_exe();
        let status = Command::new(&rc)
            .args([
                "/nologo",
                "/fo",
                res_path.to_str().expect("res path utf8"),
                "assets/token-lite.rc",
            ])
            .status()
            .unwrap_or_else(|e| panic!("failed to invoke {}: {e}", rc.display()));
        assert!(
            status.success(),
            "rc.exe ({}) failed to compile assets/token-lite.rc",
            rc.display()
        );
        println!("cargo:rustc-link-arg-bin=token-lite={}", res_path.display());
    }
}
