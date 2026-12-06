use reqwest::Url;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedInviteLink {
    pub server_url: String,
    pub invite_code: String,
}

/// Format a shareable invite URL from a server base URL and invite code.
pub fn format_invite_link(server_url: &str, invite_code: &str) -> String {
    format!(
        "{}/join/{}",
        server_url.trim().trim_end_matches('/'),
        invite_code.trim()
    )
}

/// Parse an Alting invite link in any of these forms:
/// - `https://host[:port]/join/<CODE>`
/// - `https://host[:port]/?invite=<CODE>` (or `/join?code=<CODE>`)
/// - `alting://join?server=https://host[:port]&invite=<CODE>`
pub fn parse_invite_link(raw: &str) -> Option<ParsedInviteLink> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }

    let url = Url::parse(trimmed).ok()?;
    match url.scheme() {
        "http" | "https" => {
            let origin = origin_string(&url)?;

            // Check `/join/<CODE>` path first.
            let segments: Vec<&str> = url
                .path_segments()
                .map(|s| s.filter(|seg| !seg.is_empty()).collect())
                .unwrap_or_default();
            if segments.len() >= 2 && segments[0].eq_ignore_ascii_case("join") {
                let code = segments[1].trim();
                if !code.is_empty() {
                    return Some(ParsedInviteLink {
                        server_url: origin,
                        invite_code: code.to_string(),
                    });
                }
            }

            // Fallback: query param `?invite=<CODE>` or `?code=<CODE>`.
            for (k, v) in url.query_pairs() {
                if (k == "invite" || k == "code") && !v.trim().is_empty() {
                    return Some(ParsedInviteLink {
                        server_url: origin,
                        invite_code: v.trim().to_string(),
                    });
                }
            }
            None
        }
        "alting" => {
            let mut server: Option<String> = None;
            let mut code: Option<String> = None;
            for (k, v) in url.query_pairs() {
                if (k == "server" || k == "url") && !v.trim().is_empty() {
                    server = Some(v.trim().trim_end_matches('/').to_string());
                } else if (k == "invite" || k == "code") && !v.trim().is_empty() {
                    code = Some(v.trim().to_string());
                }
            }
            Some(ParsedInviteLink {
                server_url: server?,
                invite_code: code?,
            })
        }
        _ => None,
    }
}

fn origin_string(url: &Url) -> Option<String> {
    let host = url.host_str()?;
    let formatted_host = if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]")
    } else {
        host.to_string()
    };
    match url.port() {
        Some(port) => Some(format!("{}://{}:{}", url.scheme(), formatted_host, port)),
        None => Some(format!("{}://{}", url.scheme(), formatted_host)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_path_invite_links() {
        let parsed = parse_invite_link("https://chat.example.com/join/abc-123/").unwrap();
        assert_eq!(parsed.server_url, "https://chat.example.com");
        assert_eq!(parsed.invite_code, "abc-123");

        let with_port = parse_invite_link("http://127.0.0.1:8080/join/inv_999").unwrap();
        assert_eq!(with_port.server_url, "http://127.0.0.1:8080");
        assert_eq!(with_port.invite_code, "inv_999");
    }

    #[test]
    fn parses_query_and_scheme_invite_links() {
        let q = parse_invite_link("https://chat.example.com/?invite=xyz789").unwrap();
        assert_eq!(q.server_url, "https://chat.example.com");
        assert_eq!(q.invite_code, "xyz789");

        let custom = parse_invite_link(
            "alting://join?server=https%3A%2F%2Fchat.example.com&invite=tok42",
        )
        .unwrap();
        assert_eq!(custom.server_url, "https://chat.example.com");
        assert_eq!(custom.invite_code, "tok42");
    }

    #[test]
    fn rejects_plain_server_url_without_invite() {
        assert!(parse_invite_link("https://chat.example.com").is_none());
        assert!(parse_invite_link("not a url").is_none());
    }
}
