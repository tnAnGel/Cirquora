//! Navigation guard and the allow-listed external-link opener.
//!
//! The webview may only ever show the bundled app. Any other top-level navigation is blocked;
//! the single exception is an explicit, validated `https` URL from a small allow-list, which is
//! handed to the system browser (never loaded in the webview).

use tauri::Url;

/// Hosts the app may open in the system browser (https, default port, no credentials).
const EXTERNAL_HOSTS: &[&str] = &[
    "www.torproject.org",
    "torproject.org",
    "support.torproject.org",
    "gitlab.torproject.org",
    "github.com",
    // GeoLite2 attribution / license links (About).
    "www.maxmind.com",
    "creativecommons.org",
];

#[derive(Debug, PartialEq, Eq)]
pub enum Nav {
    /// The bundled app (or the dev server in debug builds).
    Allow,
    /// Not the app, but an allow-listed https URL: open it in the system browser instead.
    OpenExternal,
    Deny,
}

/// Origins the bundled frontend is served from: `tauri://localhost` (macOS/Linux),
/// `http(s)://tauri.localhost` (Windows/Android).
fn is_app_origin(u: &Url) -> bool {
    match u.scheme() {
        "tauri" => u.host_str() == Some("localhost"),
        "http" | "https" => u.host_str() == Some("tauri.localhost"),
        _ => false,
    }
}

fn is_dev_server(u: &Url) -> bool {
    u.scheme() == "http" && u.host_str() == Some("localhost") && u.port() == Some(1420)
}

pub fn external_allowed(u: &Url) -> bool {
    u.scheme() == "https"
        && u.username().is_empty()
        && u.password().is_none()
        && u.port().is_none()
        && u.host_str().is_some_and(|h| EXTERNAL_HOSTS.contains(&h))
}

/// `dev` = debug build (the Vite dev server origin is accepted).
pub fn classify(u: &Url, dev: bool) -> Nav {
    if is_app_origin(u) || u.as_str() == "about:blank" || (dev && is_dev_server(u)) {
        Nav::Allow
    } else if external_allowed(u) {
        Nav::OpenExternal
    } else {
        Nav::Deny
    }
}

/// Plugin that vetoes every navigation to a foreign origin.
pub fn guard<R: tauri::Runtime>() -> tauri::plugin::TauriPlugin<R> {
    use tauri_plugin_opener::OpenerExt;
    tauri::plugin::Builder::<R>::new("cirquora-nav-guard")
        .on_navigation(|webview, url| match classify(url, cfg!(debug_assertions)) {
            Nav::Allow => true,
            Nav::OpenExternal => {
                if let Err(e) = webview.opener().open_url(url.as_str(), None::<&str>) {
                    tracing::warn!(error = %e, "cannot open external link");
                }
                false
            }
            Nav::Deny => {
                tracing::warn!(
                    scheme = url.scheme(),
                    "blocked navigation to a foreign origin"
                );
                false
            }
        })
        .build()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(s: &str, dev: bool) -> Nav {
        classify(&Url::parse(s).unwrap(), dev)
    }

    #[test]
    fn app_origins_are_allowed() {
        assert_eq!(c("tauri://localhost/index.html", false), Nav::Allow);
        assert_eq!(c("http://tauri.localhost/", false), Nav::Allow);
        assert_eq!(c("https://tauri.localhost/x", false), Nav::Allow);
        assert_eq!(c("about:blank", false), Nav::Allow);
        assert_eq!(c("about:srcdoc", false), Nav::Deny);
    }

    #[test]
    fn dev_server_only_in_debug() {
        assert_eq!(c("http://localhost:1420/", true), Nav::Allow);
        assert_eq!(c("http://localhost:1420/", false), Nav::Deny);
        assert_eq!(c("http://localhost:8080/", true), Nav::Deny);
    }

    #[test]
    fn foreign_origins_are_denied() {
        for u in [
            "https://evil.example/",
            "http://example.com/",
            "tauri://evil/",
            "https://tauri.localhost.evil.example/",
            "http://torproject.org/",
            "https://user:pw@www.torproject.org/",
            "https://www.torproject.org:8443/",
            "https://www.torproject.org.evil.example/",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "data:text/html,hi",
            "ftp://www.torproject.org/",
        ] {
            assert!(!matches!(c(u, false), Nav::Allow), "{u}");
        }
    }

    #[test]
    fn allow_listed_https_goes_to_system_browser() {
        assert_eq!(c("https://www.torproject.org/", false), Nav::OpenExternal);
        assert_eq!(
            c("https://support.torproject.org/abuse/", false),
            Nav::OpenExternal
        );
        assert_eq!(c("https://evil.example/", false), Nav::Deny);
    }
}
