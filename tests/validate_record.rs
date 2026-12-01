#![cfg(unix)]
use std::ffi::OsStr;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::Command;

fn validator() -> PathBuf {
    let deps = std::env::current_exe().expect("test binary");
    let dir = deps.parent().and_then(Path::parent).expect("target dir");
    dir.join("examples")
        .join(format!("validate_record{}", std::env::consts::EXE_SUFFIX))
}

#[test]
fn a_record_under_a_non_unicode_directory_is_validated() {
    let root = std::env::temp_dir().join(format!("concordance-validate-{}", std::process::id()));
    let odd = root.join(OsStr::from_bytes(b"dir-\xff"));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).expect("create root");
    if let Err(e) = fs::create_dir(&odd) {
        fs::remove_dir_all(&root).ok();
        // Some filesystems refuse names that are not valid UTF-8 (EILSEQ).
        let illegal = match std::env::consts::OS {
            "linux" | "android" => Some(84),
            "macos" | "ios" => Some(92),
            "freebsd" | "dragonfly" => Some(86),
            _ => None,
        };
        if illegal.is_some() {
            assert_eq!(e.raw_os_error(), illegal, "create {}: {e}", odd.display());
        }
        return;
    }
    let claims = odd.join("claims");
    fs::create_dir(&claims).expect("create claims");
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    fs::copy(
        manifest.join("examples/records/claim.yaml"),
        claims.join("widget.release-checks-pass.yaml"),
    )
    .expect("copy claim");
    let output = Command::new(validator())
        .arg(claims.join("widget.release-checks-pass.yaml"))
        .output()
        .expect("run validator");
    fs::remove_dir_all(&root).ok();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{output:?}");
    assert!(
        stdout.contains("ok: ") && stdout.contains("claim widget.release-checks-pass"),
        "{stdout}"
    );
}
