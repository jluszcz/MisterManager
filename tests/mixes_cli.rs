//! `mm mixes` end to end, as far as it goes without a contact to send SEC.
//! What it does past that point needs the network, so the decisions around
//! the request are unit tests in `src/bin/mm.rs`.

mod scratch;

use scratch::{mm, scratch};

/// The run names no ticker and the database holds none, so even one that got
/// past the missing contact would have nothing to ask SEC for.
#[test]
fn refreshing_mixes_with_no_contact_configured_says_what_to_add_and_where() {
    let dir = scratch("no_sec_contact");
    let config = dir.join("config.toml");
    std::fs::write(&config, "").unwrap();

    let output = mm(&dir).arg("mixes").output().unwrap();

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success());
    assert!(
        stderr.contains("add a [sec] section with a contact line"),
        "{stderr}"
    );
    assert!(stderr.contains(config.to_str().unwrap()), "{stderr}");
    let _ = std::fs::remove_dir_all(&dir);
}
