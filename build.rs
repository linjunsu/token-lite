use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=assets/token-lite.rc");
    println!("cargo:rerun-if-changed=assets/token-lite-v3.ico");
    println!("cargo:rerun-if-changed=assets/token-lite.manifest");
    #[cfg(windows)]
    {
        let out_dir = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
        let res_path = out_dir.join("app.res");
        let rc_candidates = [
            r"C:\Program Files (x86)\Windows Kits\10\bin\10.0.22621.0\x64\rc.exe",
            "rc.exe",
        ];
        if let Some(rc) = rc_candidates
            .iter()
            .find(|p| **p == "rc.exe" || PathBuf::from(p).is_file())
        {
            let status = Command::new(rc)
                .args([
                    "/nologo",
                    "/fo",
                    res_path.to_str().expect("res path utf8"),
                    "assets/token-lite.rc",
                ])
                .status();
            if status.is_ok_and(|s| s.success()) {
                println!("cargo:rustc-link-arg-bin=token-lite={}", res_path.display());
            } else {
                println!("cargo:warning=rc.exe failed to compile icon resource");
            }
        }
    }
}
