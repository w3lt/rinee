//! The one request that finds rinee's releases: GitHub's latest one, or its
//! list of them.

use std::time::Duration;

use reqwest::StatusCode;
use reqwest::header::{ACCEPT, ETAG, IF_NONE_MATCH};

use super::release::{self, REPO, Release};

/// Which of GitHub's lists of rinee's releases a check reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Feed {
    /// The latest stable release, however many dev releases came after it.
    Stable,
    /// The newest releases of both channels, a hundred at most.
    All,
}

impl Feed {
    /// The feed with the releases the setting offers.
    pub fn of(include_dev: bool) -> Feed {
        if include_dev { Feed::All } else { Feed::Stable }
    }

    fn url(self) -> String {
        match self {
            Feed::Stable => format!("https://api.github.com/repos/{REPO}/releases/latest"),
            Feed::All => format!("https://api.github.com/repos/{REPO}/releases?per_page=100"),
        }
    }
}

/// What GitHub answered.
pub enum Answer {
    /// The list is the one the ETag was of.
    Unchanged,
    Changed {
        etag: Option<String>,
        releases: Vec<Release>,
    },
}

/// Asks GitHub for the releases `feed` has, as `user_agent` (GitHub
/// requires one), with the ETag of its last answer: an unchanged answer
/// doesn't count against the hourly limit of requests.
pub async fn fetch(feed: Feed, user_agent: &str, etag: Option<&str>) -> Result<Answer, String> {
    let client = reqwest::Client::builder()
        .user_agent(user_agent)
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(|e| e.to_string())?;
    let mut request = client
        .get(feed.url())
        .header(ACCEPT, "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28");
    if let Some(etag) = etag {
        request = request.header(IF_NONE_MATCH, etag);
    }
    let response = request.send().await.map_err(|e| format!("Cannot reach GitHub: {e}"))?;
    let status = response.status();
    let etag = response.headers().get(ETAG).and_then(|v| v.to_str().ok()).map(str::to_owned);
    let body = response.bytes().await.map_err(|e| format!("Cannot read GitHub's answer: {e}"))?;
    answer(feed, status, etag, &body)
}

/// What GitHub's response to `feed` says.
fn answer(feed: Feed, status: StatusCode, etag: Option<String>, body: &[u8]) -> Result<Answer, String> {
    match status {
        StatusCode::NOT_MODIFIED => Ok(Answer::Unchanged),
        // There is no latest release until a stable one is published.
        StatusCode::NOT_FOUND if feed == Feed::Stable => Ok(Answer::Changed { etag, releases: Vec::new() }),
        status if status.is_success() => {
            let releases = match feed {
                Feed::Stable => release::from_latest(body)?,
                Feed::All => release::from_list(body)?,
            };
            Ok(Answer::Changed { etag, releases })
        }
        StatusCode::FORBIDDEN | StatusCode::TOO_MANY_REQUESTS => {
            Err("GitHub refused the check for now (too many requests); try again later".to_owned())
        }
        status => Err(format!("GitHub answered {status}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_feed_the_setting_offers() {
        assert_eq!(Feed::of(false), Feed::Stable);
        assert_eq!(Feed::of(true), Feed::All);
        assert_eq!(Feed::Stable.url(), "https://api.github.com/repos/w3lt/rinee/releases/latest");
        assert_eq!(Feed::All.url(), "https://api.github.com/repos/w3lt/rinee/releases?per_page=100");
    }

    fn tags(answer: Result<Answer, String>) -> Result<Option<Vec<String>>, String> {
        answer.map(|a| match a {
            Answer::Unchanged => None,
            Answer::Changed { releases, .. } => Some(releases.into_iter().map(|r| r.tag).collect()),
        })
    }

    #[test]
    fn understands_github_s_answers() {
        let latest = br#"{"tag_name": "v0.3.0", "draft": false, "prerelease": false}"#;
        let list = br#"[{"tag_name": "v0.3.1-dev.1", "draft": false, "prerelease": true}]"#;
        assert_eq!(tags(answer(Feed::Stable, StatusCode::OK, None, latest)), Ok(Some(vec!["v0.3.0".to_owned()])));
        assert_eq!(tags(answer(Feed::All, StatusCode::OK, None, list)), Ok(Some(vec!["v0.3.1-dev.1".to_owned()])));
        assert_eq!(tags(answer(Feed::Stable, StatusCode::NOT_MODIFIED, None, b"")), Ok(None));
        // No stable release yet: none to offer.
        assert_eq!(tags(answer(Feed::Stable, StatusCode::NOT_FOUND, None, b"")), Ok(Some(vec![])));
        assert!(answer(Feed::All, StatusCode::NOT_FOUND, None, b"").is_err());
        let limited = tags(answer(Feed::All, StatusCode::TOO_MANY_REQUESTS, None, b""));
        assert!(limited.unwrap_err().contains("too many requests"));
    }
}
