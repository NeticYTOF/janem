//! Whether a newer janem has been written since this one was built.
//!
//! Nothing publishes janem's version but the workspace manifest itself, so that is what is
//! asked for: a version bumped there is a version that exists, and no release has to be
//! tagged for it to be true. The question is asked once, in the background, and the answer
//! is nothing at all when there is no network to ask it over.

use std::time::Duration;

/// the manifest on the branch this client is built from
const MANIFEST: &str = "https://raw.githubusercontent.com/NeticYTOF/janem/main/Cargo.toml";

/// how long the question may take before it is given up on
const PATIENCE: Duration = Duration::from_secs(6);

/// the newest version written down, or nothing when it could not be read
pub async fn latest() -> Option<String> {
    let answer = reqwest::Client::builder()
        .timeout(PATIENCE)
        .user_agent(concat!("janem/", env!("CARGO_PKG_VERSION")))
        .build()
        .ok()?
        .get(MANIFEST)
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?
        .text()
        .await
        .ok()?;
    version_in(&answer)
}

/// the version under `[workspace.package]`, which is the one every crate here carries
pub fn version_in(manifest: &str) -> Option<String> {
    let mut workspace = false;
    for line in manifest.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            workspace = line == "[workspace.package]";
            continue;
        }
        if !workspace {
            continue;
        }
        if let Some(rest) = line.strip_prefix("version")
            && rest.starts_with(char::is_whitespace)
        {
            let value = rest.trim_start().strip_prefix('=')?.trim().trim_matches('"');
            return Some(value.to_owned()).filter(|found| parts(found).is_some());
        }
    }
    None
}

/// whether `latest` is a version after `running`
pub fn newer(running: &str, latest: &str) -> bool {
    match (parts(running), parts(latest)) {
        (Some(running), Some(latest)) => latest > running,
        _ => false,
    }
}

/// three numbers, which is all a version is here
fn parts(version: &str) -> Option<(u64, u64, u64)> {
    let mut numbers = version.split('.').map(|part| part.trim().parse::<u64>().ok());
    Some((numbers.next()??, numbers.next()??, numbers.next()??))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_version_is_the_one_the_workspace_carries() {
        let manifest = "[workspace]\nmembers = []\n\n[workspace.package]\nversion = \"0.2.0\"\nedition = \"2024\"\n\n[dependencies]\nversion = \"9.9.9\"\n";
        assert_eq!(version_in(manifest).as_deref(), Some("0.2.0"));
        assert_eq!(version_in("[package]\nversion = \"1.2.3\"\n"), None, "a crate's own version is not the workspace's");
        assert_eq!(version_in("version = \"1.2.3\"\n"), None, "nor is one before any heading");
    }

    #[test]
    fn a_version_after_this_one_is_the_one_to_say_is_out() {
        assert!(newer("0.1.0", "0.2.0"));
        assert!(newer("0.1.0", "0.1.1"));
        assert!(newer("0.9.0", "0.10.0"), "ten is after nine");
        assert!(!newer("0.2.0", "0.2.0"));
        assert!(!newer("0.2.0", "0.1.9"));
        assert!(!newer("0.1.0", "not a version"));
    }
}
