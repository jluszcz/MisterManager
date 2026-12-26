//! `mm backup` end to end, against scratch paths and an AWS environment that
//! can reach nothing.

mod scratch;

use scratch::{mm, scratch};
use std::process::Command;

/// A mistyped `--db` must not become a freshly created, seeded database that
/// is uploaded as a restore point and stamped as the latest backup.
#[test]
fn backing_up_a_database_path_that_does_not_exist_creates_nothing() {
    let dir = scratch("missing_db");
    std::fs::write(dir.join("config.toml"), "[backup]\nbucket = \"a-bucket\"\n").unwrap();
    let db = dir.join("money.db");

    let output = mm(&dir).args(["backup", "--force"]).output().unwrap();

    assert!(!output.status.success());
    assert!(!db.exists(), "mm backup created {}", db.display());
    assert!(!dir.join("state").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_help_names_the_default_database_and_config_paths() {
    let output = Command::new(env!("CARGO_BIN_EXE_mm"))
        .arg("--help")
        .output()
        .unwrap();
    let help = String::from_utf8_lossy(&output.stdout);
    assert!(
        help.contains("~/.local/share/mistermanager/money.db"),
        "{help}"
    );
    assert!(
        help.contains("~/.config/mistermanager/config.toml"),
        "{help}"
    );
}

/// With `--db` given, the default data directory is never computed, so it is
/// never created.
#[test]
fn a_db_flag_does_not_create_the_default_data_directory() {
    let dir = scratch("db_flag_home");
    let output = mm(&dir).args(["backup", "--status"]).output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!dir.join("home/.local/share/mistermanager").exists());
    let _ = std::fs::remove_dir_all(&dir);
}
