use crate::error::HubError;
use crate::hub::Hub;
use photos_client::ApiError;
use serde::Deserialize;
use std::time::Duration;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Update {
    pub version: String,
    pub page: String,
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    html_url: String,
}

const REPOSITORY: &str = "https://github.com/GooglePhotosUnlimitedDesktop/GPhotosUnlimitedDesktop";
const LATEST: &str = "https://api.github.com/repos/GooglePhotosUnlimitedDesktop/GPhotosUnlimitedDesktop/releases/latest";

fn numbers(version: &str) -> Option<[u64; 3]> {
    let mut parts = version.trim_start_matches('v').split('.').map(|part| part.parse().ok());
    let numbers = [parts.next()??, parts.next()??, parts.next()??];
    parts.next().is_none().then_some(numbers)
}

impl Hub {
    /// Asks GitHub for the latest release. Runs only when the user asks or
    /// enabled it, sends nothing about the user, and never downloads: the
    /// result links to the release page and its checksums.
    pub async fn check_for_update(&self, current: &str) -> Result<Option<Update>, HubError> {
        let failed = |_| HubError::Api(ApiError::Network("update check"));
        let client =
            reqwest::Client::builder().user_agent("desktop-update-check").timeout(Duration::from_secs(15)).build().map_err(failed)?;
        let response = client.get(LATEST).send().await.map_err(failed)?;
        if response.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(None);
        }
        let body = response.error_for_status().map_err(failed)?.bytes().await.map_err(failed)?;
        let release: Release = serde_json::from_slice(&body).map_err(|_| HubError::Refused("incompatible_answer"))?;
        let newer = numbers(&release.tag_name).zip(numbers(current)).is_some_and(|(latest, current)| latest > current);
        let trusted = release.html_url.starts_with(&format!("{REPOSITORY}/releases/"));
        Ok((newer && trusted).then_some(Update { version: release.tag_name, page: release.html_url }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_by_number() {
        assert!(numbers("v0.10.0") > numbers("0.9.9"));
        assert_eq!(numbers("nightly"), None);
        assert_eq!(numbers("1.2.3-beta"), None);
    }
}
