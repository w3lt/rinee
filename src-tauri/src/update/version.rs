//! The versions rinee releases have, and the channel each belongs to.
//!
//! Only three forms are versions: `X.Y.Z` (stable), `X.Y.Z-dev` and
//! `X.Y.Z-dev.N` (dev), numbers without leading zeros. They order as
//! semantic versions do: `0.3.0-dev < 0.3.0-dev.1 < 0.3.0`.

use std::fmt;

/// Which releases a version belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Channel {
    /// `vX.Y.Z`, from the `stable` branch.
    Stable,
    /// `vX.Y.Z-dev` and `vX.Y.Z-dev.N`, from `main`.
    Dev,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version {
    major: u64,
    minor: u64,
    patch: u64,
    stage: Stage,
}

/// Where a version is on the way to its release, in that order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Stage {
    /// `-dev`
    Dev,
    /// `-dev.N`
    DevBuild(u64),
    Release,
}

impl Version {
    pub fn parse(text: &str) -> Option<Version> {
        let (core, stage) = match text.split_once('-') {
            None => (text, Stage::Release),
            Some((core, "dev")) => (core, Stage::Dev),
            Some((core, pre)) => (core, Stage::DevBuild(number(pre.strip_prefix("dev.")?)?)),
        };
        let mut parts = core.split('.');
        let mut next = || number(parts.next()?);
        let version = Version { major: next()?, minor: next()?, patch: next()?, stage };
        parts.next().is_none().then_some(version)
    }

    pub fn channel(&self) -> Channel {
        match self.stage {
            Stage::Release => Channel::Stable,
            Stage::Dev | Stage::DevBuild(_) => Channel::Dev,
        }
    }
}

/// A number as semantic versions write it: digits, no leading zero.
fn number(text: &str) -> Option<u64> {
    let digits = !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    if !digits || (text.len() > 1 && text.starts_with('0')) {
        return None;
    }
    text.parse().ok()
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)?;
        match self.stage {
            Stage::Dev => write!(f, "-dev"),
            Stage::DevBuild(n) => write!(f, "-dev.{n}"),
            Stage::Release => Ok(()),
        }
    }
}

impl serde::Serialize for Version {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

/// The channel and version a release tag (`v` and a version) names.
pub fn parse_tag(tag: &str) -> Option<(Channel, Version)> {
    let version = Version::parse(tag.strip_prefix('v')?)?;
    Some((version.channel(), version))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &str) -> Version {
        Version::parse(s).unwrap_or_else(|| panic!("{s} is a version"))
    }

    #[test]
    fn orders_dev_versions_before_their_release() {
        let order = ["0.2.9", "0.3.0-dev", "0.3.0-dev.1", "0.3.0-dev.2", "0.3.0-dev.10", "0.3.0", "0.3.1-dev", "1.0.0"];
        for pair in order.windows(2) {
            assert!(v(pair[0]) < v(pair[1]), "{} < {}", pair[0], pair[1]);
        }
        assert_eq!(v("0.3.0-dev.1"), v("0.3.0-dev.1"));
    }

    #[test]
    fn reads_only_the_three_forms() {
        for bad in [
            "",
            "1",
            "1.2",
            "1.2.3.4",
            "01.2.3",
            "1.02.3",
            "1.2.03",
            "1.2.3-beta",
            "1.2.3-dev.",
            "1.2.3-dev.x",
            "1.2.3-dev.01",
            "1.2.3-dev.1.2",
            "1.2.3+build",
            "-1.2.3",
            "1.2.3 ",
            "v1.2.3",
        ] {
            assert_eq!(Version::parse(bad), None, "{bad:?}");
        }
        assert_eq!(v("0.0.0").to_string(), "0.0.0");
        assert_eq!(v("1.20.3-dev").to_string(), "1.20.3-dev");
        assert_eq!(v("1.2.3-dev.0").to_string(), "1.2.3-dev.0");
    }

    #[test]
    fn a_tag_names_its_channel() {
        assert_eq!(parse_tag("v0.3.0"), Some((Channel::Stable, v("0.3.0"))));
        assert_eq!(parse_tag("v0.3.0-dev"), Some((Channel::Dev, v("0.3.0-dev"))));
        assert_eq!(parse_tag("v0.3.0-dev.4"), Some((Channel::Dev, v("0.3.0-dev.4"))));
        for bad in ["0.3.0", "V0.3.0", "v0.3", "v0.3.0-rc.1", "release-0.3.0"] {
            assert_eq!(parse_tag(bad), None, "{bad:?}");
        }
    }
}
