use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use task_stack_core::{
    JumpOptions, Provider, ProviderError, ProviderHealth, ProviderStatus, Target, TargetBadge,
};
use url::Url;

/// Maximum byte length allowed for a URL target.
pub const MAX_URL_LEN: usize = 8192;

/// Strictly validate that a URL uses `http` or `https`, has a host, and contains
/// no control characters (newlines/tabs/NULs that WHATWG URL parsing would strip).
///
/// Prevents passing local file paths, `file://` URLs, `.app`/`.command` bundles,
/// or leading `-` option flags to the OS URL opener (`open` / `xdg-open`).
pub fn validate_http_url(raw: &str) -> Result<Url, ProviderError> {
    if raw.chars().any(|c| c.is_control()) {
        return Err(ProviderError::InvalidTarget(
            "URL cannot contain control characters or newlines".to_string(),
        ));
    }
    let trimmed = raw.trim();
    if trimmed.len() > MAX_URL_LEN {
        return Err(ProviderError::InvalidTarget(format!(
            "URL exceeds {MAX_URL_LEN} bytes"
        )));
    }
    let lower = trimmed.to_ascii_lowercase();
    let rest = lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("http://"))
        .ok_or_else(|| {
            ProviderError::InvalidTarget("URL must start with http:// or https://".to_string())
        })?;
    if rest.is_empty() || rest.starts_with('/') {
        return Err(ProviderError::InvalidTarget(format!(
            "URL '{trimmed}' is missing a host"
        )));
    }
    let parsed = Url::parse(trimmed)
        .map_err(|e| ProviderError::InvalidTarget(format!("invalid URL '{trimmed}': {e}")))?;
    match parsed.scheme() {
        "http" | "https" if parsed.has_host() => Ok(parsed),
        scheme => Err(ProviderError::InvalidTarget(format!(
            "unsupported URL scheme '{scheme}': only http and https are allowed"
        ))),
    }
}

/// Abstraction over opening a validated URL in the default browser.
pub trait UrlOpener: Send + Sync {
    fn open(&self, url: &str) -> Result<(), std::io::Error>;
}

/// Production URL opener using the platform launcher.
#[derive(Default)]
pub struct SystemUrlOpener;

/// Maximum time to wait for the platform URL launcher to report immediate errors
/// before assuming it stayed attached to the browser process.
const LAUNCHER_WAIT: Duration = Duration::from_secs(3);

impl UrlOpener for SystemUrlOpener {
    fn open(&self, url: &str) -> Result<(), std::io::Error> {
        #[cfg(target_os = "macos")]
        let mut cmd = {
            let mut c = Command::new("open");
            c.arg("--").arg(url);
            c
        };

        #[cfg(target_os = "linux")]
        let mut cmd = {
            let mut c = Command::new("xdg-open");
            c.arg(url);
            c
        };

        #[cfg(target_os = "windows")]
        let mut cmd = {
            let mut c = Command::new("cmd");
            c.args(["/C", "start", "", url]);
            c
        };

        let mut child = cmd
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;

        let deadline = Instant::now() + LAUNCHER_WAIT;
        loop {
            if let Some(status) = child.try_wait()? {
                return if status.success() {
                    Ok(())
                } else {
                    Err(std::io::Error::other(format!(
                        "URL launcher exited with {status}"
                    )))
                };
            }
            if Instant::now() >= deadline {
                // On some Linux desktops `xdg-open` stays alive as long as the
                // browser does; do not kill the user's browser.
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

/// Safe HTTP/HTTPS URL jump provider.
pub struct UrlProvider<O: UrlOpener = SystemUrlOpener> {
    opener: O,
}

impl UrlProvider<SystemUrlOpener> {
    pub fn system() -> Self {
        Self {
            opener: SystemUrlOpener,
        }
    }
}

impl<O: UrlOpener> UrlProvider<O> {
    pub fn with_opener(opener: O) -> Self {
        Self { opener }
    }
}

impl<O: UrlOpener> Provider for UrlProvider<O> {
    fn id(&self) -> &'static str {
        "url"
    }

    fn name(&self) -> &'static str {
        "Web URL"
    }

    fn status(&self) -> ProviderStatus {
        ProviderStatus {
            health: ProviderHealth::Ready,
            summary: "ready".to_string(),
            message: None,
            setup_label: None,
        }
    }

    fn jump(&self, target: &Target, _opts: &JumpOptions) -> Result<(), ProviderError> {
        match target {
            Target::Url { url } => {
                let valid = validate_http_url(url)?;
                self.opener
                    .open(valid.as_str())
                    .map_err(|e| ProviderError::Failed(format!("failed to open URL: {e}")))
            }
            other => Err(ProviderError::InvalidTarget(format!(
                "URL provider cannot handle target for provider '{}'",
                other.provider_id()
            ))),
        }
    }

    fn describe(&self, target: &Target) -> TargetBadge {
        match target {
            Target::Url { url } => {
                let label = match Url::parse(url.trim()) {
                    Ok(parsed) => {
                        let host = parsed.host_str().unwrap_or(url.as_str());
                        let path = parsed.path();
                        if path.is_empty() || path == "/" {
                            host.to_string()
                        } else {
                            format!("{host}{path}")
                        }
                    }
                    Err(_) => url.clone(),
                };
                TargetBadge {
                    glyph: Some("↗".to_string()),
                    label,
                    tooltip: Some(url.clone()),
                }
            }
            other => task_stack_core::fallback_badge(other),
        }
    }
}
