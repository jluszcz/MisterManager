//! What the tests that run the `mm` binary share: a directory of their own,
//! and a command that can reach nothing outside it.

use jluszcz_finance_utils::testing::unreachable_aws;
use std::path::{Path, PathBuf};
use std::process::Command;

/// A fresh directory for one test. `label` tells apart the tests that run at
/// once in one process.
pub fn scratch(label: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("mistermanager_cli_{label}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("home")).unwrap();
    dir
}

/// `mm` on `dir`'s `money.db` and `config.toml`, neither of which this
/// creates, with its home and XDG directories inside `dir` too.
///
/// `--db` already keeps a run off the backup schedule; the AWS environment is
/// for the runs that ask for a backup, and for a regression in that rule.
pub fn mm(dir: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_mm"));
    cmd.arg("--db")
        .arg(dir.join("money.db"))
        .arg("--config")
        .arg(dir.join("config.toml"))
        .env("HOME", dir.join("home"))
        .env("XDG_CONFIG_HOME", dir.join("config"))
        .env("XDG_STATE_HOME", dir.join("state"))
        .env("XDG_DATA_HOME", dir.join("data"));
    unreachable_aws(&mut cmd);
    cmd
}
