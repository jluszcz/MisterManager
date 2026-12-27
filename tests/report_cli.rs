//! `mm report` end to end, against scratch paths.

mod scratch;

use scratch::{mm, scratch};

/// `--dir` says where the page goes, which is all the config would have
/// supplied, so a config that does not parse does not stop the run.
#[test]
fn a_report_given_its_directory_is_written_despite_a_broken_config() {
    let dir = scratch("broken_config");
    std::fs::write(dir.join("config.toml"), "[report\n").unwrap();
    let out = dir.join("out");
    let output = mm(&dir)
        .args(["report", "--dir", out.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(out.join("Money.html").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

/// Nothing outside the TUI installs the mask, so a page written under
/// `--demo` would carry the real figures.
#[cfg(feature = "demo")]
#[test]
fn a_report_under_demo_is_refused_and_writes_no_page() {
    let dir = scratch("demo_report");
    let out = dir.join("out");
    let output = mm(&dir)
        .args(["--demo", "report", "--dir", out.to_str().unwrap()])
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success());
    assert!(
        stderr.contains("--demo cannot be honoured here"),
        "{stderr}"
    );
    assert!(!out.exists(), "mm --demo report wrote {}", out.display());
    let _ = std::fs::remove_dir_all(&dir);
}
