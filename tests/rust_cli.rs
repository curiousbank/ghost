//! Release-entry-point checks; these use disposable files and a fake local node.
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::Path,
    process::{Command, Stdio},
};
use tempfile::tempdir;
const CLIENT: &str = env!("CARGO_BIN_EXE_ghost-rs");

fn fake(folder: &Path, name: &str, source: &str) {
    let p = folder.join(name);
    fs::write(&p, source).unwrap();
    fs::set_permissions(p, fs::Permissions::from_mode(0o700)).unwrap();
}

#[test]
fn native_setup_and_rpc_work_without_python() {
    let work = tempdir().unwrap();
    fake(
        work.path(),
        "ps",
        "#!/bin/sh\nprintf '%s\\n' /demo/maza-qt\n",
    );
    fake(
        work.path(),
        "maza-cli",
        "#!/bin/sh\nprintf '%s\\n' \"$@\"\n",
    );
    let result = Command::new(CLIENT)
        .arg("setup")
        .env("PATH", work.path())
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(result.status.success());
    assert!(String::from_utf8(result.stdout)
        .unwrap()
        .contains("Recognized running wallets: MAZA"));
    let result = Command::new(CLIENT)
        .args(["rpc", "getblockchaininfo"])
        .env("PATH", work.path())
        .output()
        .unwrap();
    assert!(result.status.success());
    assert_eq!(result.stdout, b"-rpcconnect=127.0.0.1\ngetblockchaininfo\n");
    assert!(!Command::new(CLIENT)
        .args(["rpc", "-rpcconnect=example.invalid", "help"])
        .env("PATH", work.path())
        .output()
        .unwrap()
        .status
        .success());
}

#[test]
fn shared_engine_handles_existing_journal_and_keeps_arguments() {
    let work = tempdir().unwrap();
    fs::write(
        work.path().join("handset-receipts.sqlite3"),
        b"fixture marker",
    )
    .unwrap();
    fake(work.path(),"python3","#!/bin/sh\n[ \"$1\" = -I ] && [ \"$2\" = -B ] && [ \"$3\" = -c ] || exit 4\nshift 4\nprintf '%s\\n' \"$@\"\n");
    for args in [
        &["handset", "--once", "--tor"][..],
        &["inbox", "--plan", "example", "--prepare", "leg"][..],
        &["handset", "--allow-inscription"][..],
    ] {
        let result = Command::new(CLIENT)
            .args(args)
            .current_dir(work.path())
            .env("PATH", work.path())
            .output()
            .unwrap();
        assert!(result.status.success());
        assert_eq!(
            String::from_utf8(result.stdout).unwrap(),
            args.join("\n") + "\n"
        );
    }
}

#[test]
fn bundled_engine_rejects_incomplete_spending_window_before_rpc() {
    let work = tempdir().unwrap();
    let result = Command::new(CLIENT)
        .args(["handset", "--allow-send", "1", "--once"])
        .current_dir(work.path())
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert!(String::from_utf8(result.stderr)
        .unwrap()
        .contains("Supply a source"));
    assert!(!work.path().join("handset-receipts.sqlite3").exists());
}
