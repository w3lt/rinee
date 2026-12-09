//! The releases on GitHub that rinee can update to.

use serde::Deserialize;

use super::version::{Channel, Version, parse_tag};

/// Where rinee is released.
pub const REPO: &str = "w3lt/rinee";

/// A published release of either channel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub tag: String,
    pub version: Version,
}

impl Release {
    pub fn channel(&self) -> Channel {
        self.version.channel()
    }

    /// The release's update manifest, which the release workflow writes.
    pub fn manifest_url(&self) -> String {
        format!("https://github.com/{REPO}/releases/download/{}/latest.json", self.tag)
    }

    /// The release's page, with its notes.
    pub fn notes_url(&self) -> String {
        format!("https://github.com/{REPO}/releases/tag/{}", self.tag)
    }
}

/// A release as GitHub's API lists it.
#[derive(Deserialize)]
struct Listed {
    tag_name: String,
    draft: bool,
    prerelease: bool,
}

impl Listed {
    /// The release, if published, its tag names a channel and its
    /// prerelease flag agrees with it (dev releases are prereleases, stable
    /// ones are not).
    fn release(self) -> Option<Release> {
        let (channel, version) = parse_tag(&self.tag_name)?;
        (!self.draft && self.prerelease == (channel == Channel::Dev)).then_some(Release { tag: self.tag_name, version })
    }
}

fn parse<T: serde::de::DeserializeOwned>(json: &[u8]) -> Result<T, String> {
    serde_json::from_slice(json).map_err(|e| format!("Unexpected answer from GitHub: {e}"))
}

/// The releases in a GitHub release list, in its order.
pub fn from_list(json: &[u8]) -> Result<Vec<Release>, String> {
    Ok(parse::<Vec<Listed>>(json)?.into_iter().filter_map(Listed::release).collect())
}

/// GitHub's latest release, if a stable one.
pub fn from_latest(json: &[u8]) -> Result<Vec<Release>, String> {
    let release = parse::<Listed>(json)?.release();
    Ok(release.into_iter().filter(|r| r.channel() == Channel::Stable).collect())
}

/// The newest release newer than `running`: of the stable channel only, or
/// of either with `include_dev`.
pub fn newest<'a>(releases: &'a [Release], running: &Version, include_dev: bool) -> Option<&'a Release> {
    releases
        .iter()
        .filter(|r| include_dev || r.channel() == Channel::Stable)
        .filter(|r| r.version > *running)
        .max_by(|a, b| a.version.cmp(&b.version))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &str) -> Version {
        Version::parse(s).unwrap()
    }

    const LIST: &str = r#"[
        {"tag_name": "v0.4.0-dev.1", "draft": true, "prerelease": true, "name": "a draft"},
        {"tag_name": "v0.3.1-dev.2", "draft": false, "prerelease": true},
        {"tag_name": "v0.3.1-dev.1", "draft": false, "prerelease": false},
        {"tag_name": "v0.3.0", "draft": false, "prerelease": true},
        {"tag_name": "nightly", "draft": false, "prerelease": true},
        {"tag_name": "v0.2.9", "draft": false, "prerelease": false},
        {"tag_name": "v0.2.9-dev.3", "draft": false, "prerelease": true}
    ]"#;

    #[test]
    fn keeps_published_releases_of_a_channel_flagged_as_their_channel() {
        let releases = from_list(LIST.as_bytes()).unwrap();
        let tags: Vec<&str> = releases.iter().map(|r| r.tag.as_str()).collect();
        // A draft, a dev tag not flagged prerelease, a stable tag flagged
        // prerelease and a tag of no channel are not releases.
        assert_eq!(tags, ["v0.3.1-dev.2", "v0.2.9", "v0.2.9-dev.3"]);
        assert_eq!(releases[0].version, v("0.3.1-dev.2"));
        assert_eq!(releases[0].channel(), Channel::Dev);
        assert_eq!(releases[1].channel(), Channel::Stable);
        assert!(from_list(b"{\"message\": \"Not Found\"}").is_err());
        assert!(from_list(b"not json").is_err());
    }

    #[test]
    fn keeps_the_latest_release_if_stable() {
        let latest =
            |json: &str| from_latest(json.as_bytes()).map(|r| r.iter().map(|r| r.tag.clone()).collect::<Vec<_>>());
        assert_eq!(
            latest(r#"{"tag_name": "v0.3.0", "draft": false, "prerelease": false}"#),
            Ok(vec!["v0.3.0".to_owned()])
        );
        // Only a stable release is the latest one: anything else is none.
        assert_eq!(latest(r#"{"tag_name": "v0.3.1-dev.1", "draft": false, "prerelease": false}"#), Ok(vec![]));
        assert_eq!(latest(r#"{"tag_name": "v0.3.1-dev.1", "draft": false, "prerelease": true}"#), Ok(vec![]));
        assert_eq!(latest(r#"{"tag_name": "nightly", "draft": false, "prerelease": false}"#), Ok(vec![]));
        assert!(latest("[]").is_err());
    }

    #[test]
    fn offers_the_newest_release_of_the_channels_taken() {
        let releases = from_list(LIST.as_bytes()).unwrap();
        let newest = |running: &str, dev: bool| newest(&releases, &v(running), dev).map(|r| r.tag.as_str());
        assert_eq!(newest("0.2.8", false), Some("v0.2.9"));
        assert_eq!(newest("0.2.8", true), Some("v0.3.1-dev.2"));
        assert_eq!(newest("0.2.9", false), None);
        assert_eq!(newest("0.3.1-dev.2", true), None);
        // A dev build with dev versions turned off waits for a newer stable
        // release rather than going back.
        assert_eq!(newest("0.3.1-dev.1", false), None);
        assert_eq!(newest("0.2.9-dev.1", false), Some("v0.2.9"));
    }

    #[test]
    fn points_at_the_tags_files() {
        let release = Release { tag: "v0.3.0-dev.1".to_owned(), version: v("0.3.0-dev.1") };
        assert_eq!(release.manifest_url(), "https://github.com/w3lt/rinee/releases/download/v0.3.0-dev.1/latest.json");
        assert_eq!(release.notes_url(), "https://github.com/w3lt/rinee/releases/tag/v0.3.0-dev.1");
    }
}
