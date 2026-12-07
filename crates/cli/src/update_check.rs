use std::cmp::Ordering;
use std::time::{Duration, Instant};

pub const CHECK_INTERVAL: Duration = Duration::from_secs(15 * 60);
pub const RECONNECT_DEBOUNCE: Duration = Duration::from_secs(60);
const CHECK_TIMEOUT: Duration = Duration::from_secs(4);
const LATEST_URL: &str = "https://github.com/jlugner/alting/releases/latest";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReleaseCheck {
    Newer(String),
    Current,
    Unavailable,
}

pub fn checks_disabled(value: Option<&str>) -> bool {
    value.is_some_and(|v| v.trim() == "1")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckReason {
    Scheduled,
    Reconnect,
}

pub fn should_check(reason: CheckReason, last: Option<Instant>, now: Instant) -> bool {
    match reason {
        CheckReason::Scheduled => true,
        CheckReason::Reconnect => last
            .is_none_or(|last| now.saturating_duration_since(last) >= RECONNECT_DEBOUNCE),
    }
}

pub fn update_available_hint(tag: &str) -> String {
    format!("update {tag} available, press U")
}

pub fn newer_release_tag(current: &str, latest_tag: &str) -> Option<String> {
    let current = parse_semver(current)?;
    let latest = parse_semver(latest_tag)?;
    if latest > current {
        Some(display_version(latest_tag))
    } else {
        None
    }
}

pub fn tag_from_latest_location(location: &str) -> Option<String> {
    const MARKER: &str = "/releases/tag/";
    let idx = location.find(MARKER)?;
    let rest = &location[idx + MARKER.len()..];
    let tag = rest.split(['?', '#', '/']).next().unwrap_or("");
    if tag.is_empty() {
        return None;
    }
    let display = display_version(tag);
    parse_semver(&display).is_some().then_some(display)
}

pub async fn check_release(current: &str) -> ReleaseCheck {
    let client = match reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(CHECK_TIMEOUT)
        .user_agent(concat!("alting/", env!("CARGO_PKG_VERSION")))
        .build()
    {
        Ok(client) => client,
        Err(_) => return ReleaseCheck::Unavailable,
    };
    let response = match client.get(LATEST_URL).send().await {
        Ok(response) => response,
        Err(_) => return ReleaseCheck::Unavailable,
    };
    let Some(location) = response
        .headers()
        .get(reqwest::header::LOCATION)
        .and_then(|value| value.to_str().ok())
    else {
        return ReleaseCheck::Unavailable;
    };
    let Some(tag) = tag_from_latest_location(location) else {
        return ReleaseCheck::Unavailable;
    };
    match newer_release_tag(current, &tag) {
        Some(tag) => ReleaseCheck::Newer(tag),
        None => ReleaseCheck::Current,
    }
}

fn display_version(tag: &str) -> String {
    let tag = tag.trim();
    if tag.starts_with('v') {
        tag.to_string()
    } else if let Some(rest) = tag.strip_prefix('V') {
        format!("v{rest}")
    } else {
        format!("v{tag}")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SemVer {
    major: u64,
    minor: u64,
    patch: u64,
    pre: Vec<PreIdent>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum PreIdent {
    Num(u64),
    Text(String),
}

fn parse_semver(raw: &str) -> Option<SemVer> {
    let raw = raw.trim();
    let raw = raw
        .strip_prefix('v')
        .or_else(|| raw.strip_prefix('V'))
        .unwrap_or(raw);
    let core_and_pre = raw.split_once('+').map(|(head, _)| head).unwrap_or(raw);
    let (core, pre) = match core_and_pre.split_once('-') {
        Some((core, pre)) => (core, Some(pre)),
        None => (core_and_pre, None),
    };
    let mut parts = core.split('.');
    let major = parse_numeric(parts.next()?)?;
    let minor = parse_numeric(parts.next()?)?;
    let patch = parse_numeric(parts.next()?)?;
    if parts.next().is_some() {
        return None;
    }
    let pre = match pre {
        None => Vec::new(),
        Some(pre) => pre
            .split('.')
            .map(|ident| {
                if ident.is_empty() {
                    return None;
                }
                if ident.chars().all(|c| c.is_ascii_digit()) {
                    parse_numeric(ident).map(PreIdent::Num)
                } else if ident.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
                    Some(PreIdent::Text(ident.to_string()))
                } else {
                    None
                }
            })
            .collect::<Option<Vec<_>>>()?,
    };
    Some(SemVer {
        major,
        minor,
        patch,
        pre,
    })
}

fn parse_numeric(value: &str) -> Option<u64> {
    if value.is_empty() || (value.len() > 1 && value.starts_with('0')) {
        return None;
    }
    if !value.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    value.parse().ok()
}

impl PartialOrd for SemVer {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for SemVer {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.major, self.minor, self.patch)
            .cmp(&(other.major, other.minor, other.patch))
            .then_with(|| cmp_pre(&self.pre, &other.pre))
    }
}

fn cmp_pre(left: &[PreIdent], right: &[PreIdent]) -> Ordering {
    if left.is_empty() && right.is_empty() {
        return Ordering::Equal;
    }
    if left.is_empty() {
        return Ordering::Greater;
    }
    if right.is_empty() {
        return Ordering::Less;
    }
    for (a, b) in left.iter().zip(right.iter()) {
        let ordering = match (a, b) {
            (PreIdent::Num(a), PreIdent::Num(b)) => a.cmp(b),
            (PreIdent::Text(a), PreIdent::Text(b)) => a.cmp(b),
            (PreIdent::Num(_), PreIdent::Text(_)) => Ordering::Less,
            (PreIdent::Text(_), PreIdent::Num(_)) => Ordering::Greater,
        };
        if ordering != Ordering::Equal {
            return ordering;
        }
    }
    left.len().cmp(&right.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newer_tag_when_latest_semver_is_greater() {
        assert_eq!(
            newer_release_tag("0.1.8", "v0.1.9"),
            Some("v0.1.9".to_string())
        );
        assert_eq!(
            newer_release_tag("0.1.8", "v0.2.0"),
            Some("v0.2.0".to_string())
        );
        assert_eq!(
            newer_release_tag("0.9.9", "v1.0.0"),
            Some("v1.0.0".to_string())
        );
        assert_eq!(
            newer_release_tag("v0.1.8", "0.1.9"),
            Some("v0.1.9".to_string())
        );
    }

    #[test]
    fn no_hint_when_current_or_older_or_unparseable() {
        assert_eq!(newer_release_tag("0.1.9", "v0.1.9"), None);
        assert_eq!(newer_release_tag("0.1.10", "v0.1.9"), None);
        assert_eq!(newer_release_tag("0.1.9+local", "v0.1.9"), None);
        assert_eq!(newer_release_tag("0.1.8", "not-a-version"), None);
        assert_eq!(newer_release_tag("nightly", "v0.1.9"), None);
        assert_eq!(newer_release_tag("0.1.08", "v0.1.9"), None);
    }

    #[test]
    fn prerelease_is_older_than_the_same_release() {
        assert_eq!(
            newer_release_tag("0.1.9-rc.1", "v0.1.9"),
            Some("v0.1.9".to_string())
        );
        assert_eq!(newer_release_tag("0.1.9", "v0.1.9-rc.1"), None);
        assert_eq!(
            newer_release_tag("0.1.9-rc.2", "v0.1.9-rc.10"),
            Some("v0.1.9-rc.10".to_string())
        );
        assert_eq!(
            newer_release_tag("1.0.0-alpha", "v1.0.0-alpha.1"),
            Some("v1.0.0-alpha.1".to_string())
        );
        assert_eq!(newer_release_tag("1.0.0-rc.1", "v1.0.0-beta.1"), None);
    }

    #[test]
    fn tag_comes_from_the_releases_redirect_location() {
        assert_eq!(
            tag_from_latest_location("https://github.com/jlugner/alting/releases/tag/v0.1.9"),
            Some("v0.1.9".to_string())
        );
        assert_eq!(
            tag_from_latest_location("/jlugner/alting/releases/tag/v0.1.10?foo=1"),
            Some("v0.1.10".to_string())
        );
        assert_eq!(
            tag_from_latest_location("https://github.com/jlugner/alting/releases/latest"),
            None
        );
        assert_eq!(
            tag_from_latest_location("https://github.com/jlugner/alting/releases/tag/nope"),
            None
        );
    }

    #[test]
    fn opt_out_is_only_the_documented_value() {
        assert!(checks_disabled(Some("1")));
        assert!(checks_disabled(Some(" 1 ")));
        assert!(!checks_disabled(None));
        assert!(!checks_disabled(Some("0")));
        assert!(!checks_disabled(Some("true")));
        assert!(!checks_disabled(Some("")));
    }

    #[test]
    fn scheduled_checks_run_on_the_quarter_hour() {
        assert_eq!(CHECK_INTERVAL, Duration::from_secs(15 * 60));
        assert_eq!(RECONNECT_DEBOUNCE, Duration::from_secs(60));
    }

    #[test]
    fn reconnect_checks_wait_a_full_minute() {
        let now = Instant::now();
        assert!(should_check(CheckReason::Scheduled, None, now));
        assert!(should_check(CheckReason::Scheduled, Some(now), now));
        assert!(should_check(CheckReason::Reconnect, None, now));
        assert!(!should_check(CheckReason::Reconnect, Some(now), now));
        assert!(!should_check(
            CheckReason::Reconnect,
            Some(now - Duration::from_secs(59)),
            now
        ));
        assert!(should_check(
            CheckReason::Reconnect,
            Some(now - Duration::from_secs(60)),
            now
        ));
    }

    #[test]
    fn hint_names_the_tag_and_the_update_key() {
        assert_eq!(
            update_available_hint("v0.1.9"),
            "update v0.1.9 available, press U"
        );
    }
}
