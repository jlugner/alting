use std::sync::{Arc, RwLock};
use std::time::Duration;

use alting_protocol::ServerFrame;

use crate::AppState;

pub const DEFAULT_RELEASE_URL: &str = "https://github.com/jlugner/alting/releases/latest";
pub const RELEASE_CHECK_INTERVAL: Duration = Duration::from_secs(5 * 60);
pub const RELEASE_CHECK_TIMEOUT: Duration = Duration::from_secs(4);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseCheckConfig {
    pub enabled: bool,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReleaseNotice {
    Unchanged,
    Advertise(String),
}

pub fn release_check_config(enabled: Option<&str>, url: Option<&str>) -> ReleaseCheckConfig {
    let enabled = !enabled.is_some_and(|value| value.trim() == "0");
    let url = url
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(DEFAULT_RELEASE_URL)
        .to_string();
    ReleaseCheckConfig { enabled, url }
}

pub fn tag_from_latest_location(location: &str) -> Option<String> {
    const MARKER: &str = "/releases/tag/";
    let idx = location.find(MARKER)?;
    let rest = &location[idx + MARKER.len()..];
    let tag = rest.split(['?', '#', '/']).next().unwrap_or("");
    if tag.is_empty() {
        None
    } else {
        Some(tag.to_string())
    }
}

pub fn notice_for_change(previous: Option<&str>, observed: Option<&str>) -> ReleaseNotice {
    match observed {
        Some(tag) if previous != Some(tag) => ReleaseNotice::Advertise(tag.to_string()),
        _ => ReleaseNotice::Unchanged,
    }
}

pub fn apply_observation(cache: &RwLock<Option<String>>, observed: Option<String>) -> ReleaseNotice {
    let Ok(mut guard) = cache.write() else {
        return ReleaseNotice::Unchanged;
    };
    let notice = notice_for_change(guard.as_deref(), observed.as_deref());
    if let ReleaseNotice::Advertise(tag) = &notice {
        *guard = Some(tag.clone());
    }
    notice
}

pub fn spawn(state: AppState) {
    let config = release_check_config(
        std::env::var("ALTING_RELEASE_CHECK").ok().as_deref(),
        std::env::var("ALTING_RELEASE_CHECK_URL").ok().as_deref(),
    );
    if !config.enabled {
        return;
    }
    let cache = Arc::clone(&state.client_release);
    let hub = state.hub.clone();
    tokio::spawn(async move {
        let Ok(client) = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(RELEASE_CHECK_TIMEOUT)
            .build()
        else {
            return;
        };
        let mut interval = tokio::time::interval(RELEASE_CHECK_INTERVAL);
        loop {
            interval.tick().await;
            let observed = fetch_latest_tag(&client, &config.url).await;
            if let ReleaseNotice::Advertise(tag) = apply_observation(&cache, observed) {
                hub.publish_client_release(tag);
            }
        }
    });
}

pub fn client_release_frame(wants_push: bool, tag: &str) -> Option<ServerFrame> {
    wants_push.then(|| ServerFrame::ClientReleaseAvailable {
        tag: tag.to_string(),
    })
}

async fn fetch_latest_tag(client: &reqwest::Client, url: &str) -> Option<String> {
    let response = client.get(url).send().await.ok()?;
    let location = response
        .headers()
        .get(reqwest::header::LOCATION)
        .and_then(|value| value.to_str().ok())?;
    tag_from_latest_location(location)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_check_can_be_disabled_and_pointed_at_another_url() {
        assert!(!release_check_config(Some("0"), None).enabled);
        assert!(release_check_config(None, None).enabled);
        assert!(release_check_config(Some("1"), None).enabled);
        assert_eq!(
            release_check_config(None, Some(" https://example.test/latest ")).url,
            "https://example.test/latest"
        );
        assert_eq!(
            release_check_config(None, Some("  ")).url,
            DEFAULT_RELEASE_URL
        );
        assert_eq!(RELEASE_CHECK_INTERVAL, Duration::from_secs(5 * 60));
        assert_eq!(RELEASE_CHECK_TIMEOUT, Duration::from_secs(4));
    }

    #[test]
    fn tag_comes_from_the_releases_redirect_location() {
        assert_eq!(
            tag_from_latest_location("https://github.com/jlugner/alting/releases/tag/v0.1.12"),
            Some("v0.1.12".to_string())
        );
        assert_eq!(
            tag_from_latest_location("/jlugner/alting/releases/tag/v0.1.12?foo=1"),
            Some("v0.1.12".to_string())
        );
        assert_eq!(
            tag_from_latest_location("https://github.com/jlugner/alting/releases/latest"),
            None
        );
    }

    #[test]
    fn changed_tag_is_advertised_and_errors_keep_the_cache() {
        let cache = RwLock::new(None);
        assert_eq!(
            apply_observation(&cache, Some("v0.1.11".to_string())),
            ReleaseNotice::Advertise("v0.1.11".to_string())
        );
        assert_eq!(cache.read().unwrap().as_deref(), Some("v0.1.11"));

        assert_eq!(
            apply_observation(&cache, None),
            ReleaseNotice::Unchanged
        );
        assert_eq!(cache.read().unwrap().as_deref(), Some("v0.1.11"));

        assert_eq!(
            apply_observation(&cache, Some("v0.1.11".to_string())),
            ReleaseNotice::Unchanged
        );

        assert_eq!(
            apply_observation(&cache, Some("v0.1.12".to_string())),
            ReleaseNotice::Advertise("v0.1.12".to_string())
        );
        assert_eq!(cache.read().unwrap().as_deref(), Some("v0.1.12"));
    }

    #[test]
    fn release_frame_goes_only_to_capable_connections() {
        assert_eq!(client_release_frame(false, "v0.1.12"), None);
        assert_eq!(
            client_release_frame(true, "v0.1.12"),
            Some(ServerFrame::ClientReleaseAvailable {
                tag: "v0.1.12".to_string(),
            })
        );
    }
}
