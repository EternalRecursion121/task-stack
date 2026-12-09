use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::io::{ErrorKind, Read};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use task_stack_core::{
    CaptureResult, CaptureScope, CaptureScopeInfo, JumpMode, JumpOptions, Provider, ProviderError,
    ProviderHealth, ProviderStatus, Target, TargetBadge,
};

const DISABLED_MARKER: &str = "server is disabled";
/// Default timeout for any single `aerospace` CLI invocation.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(5);
/// Maximum workspaces permitted in a single scene (protects against DoS from hostile DB rows).
pub const MAX_SCENE_WORKSPACES: usize = 32;
/// Maximum byte length of a workspace name.
pub const MAX_WORKSPACE_NAME_LEN: usize = 256;
/// Maximum bytes read from a single subprocess stdout or stderr stream (1 MiB).
const MAX_OUTPUT_BYTES: u64 = 1_048_576;

static CAPTURE_SCOPES: [CaptureScopeInfo; 2] = [
    CaptureScopeInfo {
        scope: CaptureScope::Scene,
        label: Cow::Borrowed("All monitors"),
        hint: Cow::Borrowed("Every monitor's visible workspace"),
    },
    CaptureScopeInfo {
        scope: CaptureScope::Focused,
        label: Cow::Borrowed("Focused workspace"),
        hint: Cow::Borrowed("Focused monitor's workspace only"),
    },
];

/// Validate an AeroSpace workspace name before passing it as a CLI argument.
/// Rejects empty names, leading `-` (CLI flag injection), ASCII/Unicode control
/// characters (including NUL and newlines), and overly long strings.
pub fn validate_workspace_name(name: &str) -> Result<&str, ProviderError> {
    if name.is_empty() || name.trim().is_empty() {
        return Err(ProviderError::InvalidTarget(
            "workspace name cannot be empty".to_string(),
        ));
    }
    if name.len() > MAX_WORKSPACE_NAME_LEN {
        return Err(ProviderError::InvalidTarget(format!(
            "workspace name exceeds {MAX_WORKSPACE_NAME_LEN} bytes"
        )));
    }
    if name.starts_with('-') {
        return Err(ProviderError::InvalidTarget(format!(
            "workspace name '{name}' cannot start with '-'"
        )));
    }
    if name.chars().any(|c| c.is_control()) {
        return Err(ProviderError::InvalidTarget(
            "workspace name cannot contain control characters".to_string(),
        ));
    }
    Ok(name)
}

/// Validate an AeroSpace window ID before passing it to `--window-id`.
/// AeroSpace window IDs are strictly positive 64-bit integers; reject `0`,
/// overflow values, flags, control chars, and non-digits.
pub fn validate_window_id(id: &str) -> Result<&str, ProviderError> {
    let valid = !id.is_empty()
        && id.chars().all(|c| c.is_ascii_digit())
        && id.parse::<u64>().ok().is_some_and(|n| n > 0);
    if !valid {
        return Err(ProviderError::InvalidTarget(format!(
            "invalid AeroSpace window id '{id}'"
        )));
    }
    Ok(id)
}

/// Output returned by running an external `aerospace` CLI invocation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CmdOutput {
    pub success: bool,
    pub stdout: String,
    pub stderr: String,
}

/// Abstraction over process execution so AeroSpace logic can be unit-tested
/// without requiring macOS or AeroSpace installed.
pub trait CommandRunner: Send + Sync {
    fn run(&self, args: &[&str]) -> Result<CmdOutput, std::io::Error>;
}

/// Production runner that shells out to the `aerospace` CLI with a strict timeout
/// and bounded stdout/stderr capture.
pub struct SystemAerospaceRunner {
    timeout: Duration,
    /// When `None`, prefer known Homebrew locations before `PATH`. When `Some`,
    /// invoke the exact command/path (useful for deterministic `PATH` tests).
    binary: Option<PathBuf>,
}

impl Default for SystemAerospaceRunner {
    fn default() -> Self {
        Self {
            timeout: DEFAULT_TIMEOUT,
            binary: None,
        }
    }
}

impl SystemAerospaceRunner {
    pub fn with_timeout(timeout: Duration) -> Self {
        Self {
            timeout,
            binary: None,
        }
    }

    /// Resolve `aerospace` strictly via `PATH`, bypassing Homebrew hardcoded paths.
    pub fn with_path_lookup(timeout: Duration) -> Self {
        Self {
            timeout,
            binary: Some(PathBuf::from("aerospace")),
        }
    }
}

/// Resolve the `aerospace` executable.
///
/// A bundled macOS app (and dev servers launched from a GUI like Cursor) inherit
/// only the minimal launchd PATH — `/usr/bin:/bin:/usr/sbin:/sbin` — which omits
/// Homebrew, where `aerospace` lives. Prefer known Homebrew locations and fall
/// back to a bare `aerospace` (PATH lookup) when neither exists.
fn aerospace_bin() -> &'static str {
    const CANDIDATES: [&str; 2] = ["/opt/homebrew/bin/aerospace", "/usr/local/bin/aerospace"];
    CANDIDATES
        .into_iter()
        .find(|p| std::path::Path::new(p).exists())
        .unwrap_or("aerospace")
}

struct PipeCapture {
    buf: Arc<Mutex<Vec<u8>>>,
    done: mpsc::Receiver<()>,
}

fn spawn_bounded_reader<R: Read + Send + 'static>(mut reader: R) -> PipeCapture {
    let buf = Arc::new(Mutex::new(Vec::new()));
    let buf_clone = Arc::clone(&buf);
    let (tx, rx) = mpsc::sync_channel(1);
    std::thread::spawn(move || {
        let mut chunk = [0u8; 4096];
        let mut total: u64 = 0;
        loop {
            match reader.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if total < MAX_OUTPUT_BYTES {
                        let keep = ((MAX_OUTPUT_BYTES - total) as usize).min(n);
                        if let Ok(mut guard) = buf_clone.lock() {
                            guard.extend_from_slice(&chunk[..keep]);
                        }
                        total += keep as u64;
                    }
                }
            }
        }
        let _ = tx.try_send(());
    });
    PipeCapture { buf, done: rx }
}

impl PipeCapture {
    fn collect_until(self, deadline: Instant) -> Vec<u8> {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if !remaining.is_zero() {
            let _ = self.done.recv_timeout(remaining);
        }
        self.buf
            .lock()
            .map(|guard| guard.clone())
            .unwrap_or_default()
    }
}

impl CommandRunner for SystemAerospaceRunner {
    fn run(&self, args: &[&str]) -> Result<CmdOutput, std::io::Error> {
        let bin: Cow<'_, std::path::Path> = match &self.binary {
            Some(p) => Cow::Borrowed(p.as_path()),
            None => Cow::Borrowed(std::path::Path::new(aerospace_bin())),
        };
        let mut child = Command::new(bin.as_os_str())
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;

        let stdout_cap = child.stdout.take().map(spawn_bounded_reader);
        let stderr_cap = child.stderr.take().map(spawn_bounded_reader);

        let deadline = Instant::now() + self.timeout;
        let status = loop {
            if let Some(status) = child.try_wait()? {
                break status;
            }
            if Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                return Err(std::io::Error::new(
                    ErrorKind::TimedOut,
                    format!(
                        "aerospace command timed out after {}ms",
                        self.timeout.as_millis()
                    ),
                ));
            }
            std::thread::sleep(Duration::from_millis(10));
        };

        // Drain pipe readers strictly within the same overall deadline so a
        // helper child that inherited stdout/stderr cannot hang past timeout.
        let stdout_bytes = stdout_cap
            .map(|c| c.collect_until(deadline))
            .unwrap_or_default();
        let stderr_bytes = stderr_cap
            .map(|c| c.collect_until(deadline))
            .unwrap_or_default();

        Ok(CmdOutput {
            success: status.success(),
            stdout: String::from_utf8_lossy(&stdout_bytes).to_string(),
            stderr: String::from_utf8_lossy(&stderr_bytes).to_string(),
        })
    }
}

/// AeroSpace tiling window manager provider.
pub struct AerospaceProvider<R: CommandRunner = SystemAerospaceRunner> {
    runner: R,
}

impl AerospaceProvider<SystemAerospaceRunner> {
    pub fn system() -> Self {
        Self {
            runner: SystemAerospaceRunner::default(),
        }
    }

    pub fn system_with_timeout(timeout: Duration) -> Self {
        Self {
            runner: SystemAerospaceRunner::with_timeout(timeout),
        }
    }

    pub fn system_with_path_lookup(timeout: Duration) -> Self {
        Self {
            runner: SystemAerospaceRunner::with_path_lookup(timeout),
        }
    }
}

impl<R: CommandRunner> AerospaceProvider<R> {
    pub fn with_runner(runner: R) -> Self {
        Self { runner }
    }

    fn exec(&self, args: &[&str]) -> Result<String, ProviderError> {
        match self.runner.run(args) {
            Ok(out) => {
                if out.success {
                    Ok(out.stdout)
                } else if out.stderr.contains(DISABLED_MARKER)
                    || out.stdout.contains(DISABLED_MARKER)
                {
                    Err(ProviderError::Failed(
                        "AeroSpace server is disabled. Run `aerospace enable on`.".to_string(),
                    ))
                } else {
                    let msg = if out.stderr.trim().is_empty() {
                        "aerospace command failed".to_string()
                    } else {
                        out.stderr.trim().to_string()
                    };
                    Err(ProviderError::Failed(msg))
                }
            }
            Err(e) if e.kind() == ErrorKind::NotFound => Err(ProviderError::Unavailable(
                "AeroSpace is not installed.".to_string(),
            )),
            Err(e) if e.kind() == ErrorKind::TimedOut => Err(ProviderError::Failed(e.to_string())),
            Err(e) => Err(ProviderError::Failed(format!(
                "failed to run aerospace: {e}"
            ))),
        }
    }

    pub fn list_workspaces(&self) -> Result<Vec<String>, ProviderError> {
        let out = self.exec(&["list-workspaces", "--all"])?;
        Ok(out
            .lines()
            .map(|l| l.trim().to_string())
            .filter(|l| !l.is_empty())
            .collect())
    }

    pub fn focused_workspace(&self) -> Result<String, ProviderError> {
        let out = self.exec(&["list-workspaces", "--focused"])?;
        let ws = out.trim().to_string();
        validate_workspace_name(&ws)?;
        Ok(ws)
    }

    /// Capture the current multi-monitor arrangement: the visible workspace on every
    /// monitor. The focused workspace is moved to the end so that replaying the
    /// scene leaves keyboard focus where it was.
    pub fn visible_scene(&self) -> Result<Vec<String>, ProviderError> {
        let out = self.exec(&["list-workspaces", "--monitor", "all", "--visible"])?;
        let mut names: Vec<String> = out
            .lines()
            .map(|l| l.trim().to_string())
            .filter(|l| validate_workspace_name(l).is_ok())
            .collect();

        // Dedupe (one workspace per monitor) while preserving order.
        let mut seen = HashSet::new();
        names.retain(|n| seen.insert(n.clone()));
        names.truncate(MAX_SCENE_WORKSPACES);

        // Replay in an order that ends on the previously-focused workspace.
        if let Ok(focused) = self.focused_workspace() {
            if let Some(pos) = names.iter().position(|n| n == &focused) {
                let f = names.remove(pos);
                names.push(f);
            }
        }
        Ok(names)
    }

    fn workspace_monitors(&self) -> Result<HashMap<String, String>, ProviderError> {
        let out = self.exec(&[
            "list-workspaces",
            "--all",
            "--format",
            "%{workspace}|%{monitor-id}",
        ])?;
        let mut map = HashMap::new();
        for line in out.lines() {
            if let Some((ws, mon)) = line.trim().split_once('|') {
                let ws = ws.trim();
                let mon = mon.trim();
                if !ws.is_empty() && !mon.is_empty() {
                    map.insert(ws.to_string(), mon.to_string());
                }
            }
        }
        Ok(map)
    }

    /// Restore a scene by focusing each workspace in turn.
    ///
    /// Rejects empty scenes, oversized scenes (> `MAX_SCENE_WORKSPACES`), and
    /// any invalid workspace names (e.g. leading `-` flag injection) before
    /// spawning any subprocess.
    pub fn focus_scene(&self, names: &[String]) -> Result<(), ProviderError> {
        if names.is_empty() {
            return Err(ProviderError::InvalidTarget("empty scene".to_string()));
        }
        if names.len() > MAX_SCENE_WORKSPACES {
            return Err(ProviderError::InvalidTarget(format!(
                "scene has {} workspaces (max {MAX_SCENE_WORKSPACES})",
                names.len()
            )));
        }
        for name in names {
            validate_workspace_name(name)?;
        }

        let plan = collapse_scene_by_monitor(names, self.workspace_monitors().ok().as_ref());

        // Best-effort replay every workspace in `plan`, but surface any partial
        // failure rather than letting a later success overwrite an earlier error.
        let mut errors = Vec::new();
        for name in &plan {
            if let Err(err) = self.exec(&["workspace", name]) {
                errors.push(format!("{name}: {err}"));
            }
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(ProviderError::Failed(errors.join("; ")))
        }
    }
}

/// Pure scene-collapse planner: given a scene ordered with focused workspace last
/// and an optional current `workspace -> monitor_id` map, keep only the final
/// workspace per monitor. Unknown workspaces get their own bucket so they are
/// not dropped.
pub fn collapse_scene_by_monitor(
    names: &[String],
    monitor_map: Option<&HashMap<String, String>>,
) -> Vec<String> {
    let Some(map) = monitor_map else {
        return names.to_vec();
    };
    let mut order: Vec<(String, String)> = Vec::new();
    for name in names {
        let mon = map.get(name).cloned().unwrap_or_else(|| format!("?{name}"));
        order.retain(|(m, _)| m != &mon);
        order.push((mon, name.clone()));
    }
    order.into_iter().map(|(_, n)| n).collect()
}

impl<R: CommandRunner> Provider for AerospaceProvider<R> {
    fn id(&self) -> &'static str {
        "aerospace"
    }

    fn name(&self) -> &'static str {
        "AeroSpace"
    }

    fn status(&self) -> ProviderStatus {
        match self.exec(&["list-workspaces", "--focused"]) {
            Ok(_) => ProviderStatus {
                health: ProviderHealth::Ready,
                summary: "connected".to_string(),
                message: None,
                setup_label: None,
            },
            Err(ProviderError::Unavailable(msg)) => ProviderStatus {
                health: ProviderHealth::Unavailable,
                summary: "not installed".to_string(),
                message: Some(msg),
                setup_label: None,
            },
            Err(ProviderError::Failed(msg)) if msg.contains(DISABLED_MARKER) => ProviderStatus {
                health: ProviderHealth::NeedsSetup,
                summary: "server disabled".to_string(),
                message: Some(msg),
                setup_label: Some("Enable server".to_string()),
            },
            Err(err) => ProviderStatus {
                health: ProviderHealth::Unavailable,
                summary: "unavailable".to_string(),
                message: Some(err.to_string()),
                setup_label: None,
            },
        }
    }

    fn setup(&self) -> Result<(), ProviderError> {
        self.exec(&["enable", "on"]).map(|_| ())
    }

    fn capture_scopes(&self) -> &'static [CaptureScopeInfo] {
        &CAPTURE_SCOPES
    }

    fn capture(&self, scope: CaptureScope) -> Result<CaptureResult, ProviderError> {
        match scope {
            CaptureScope::Scene => {
                let workspaces = self.visible_scene()?;
                if workspaces.is_empty() {
                    return Err(ProviderError::Failed(
                        "no visible AeroSpace workspaces".to_string(),
                    ));
                }
                let suggested_title = workspaces.join(" · ");
                let target = Target::AerospaceScene { workspaces };
                let badge = self.describe(&target);
                Ok(CaptureResult {
                    target,
                    suggested_title,
                    badge,
                })
            }
            CaptureScope::Focused => {
                let workspace = self.focused_workspace()?;
                let suggested_title = workspace.clone();
                let target = Target::AerospaceWorkspace { workspace };
                let badge = self.describe(&target);
                Ok(CaptureResult {
                    target,
                    suggested_title,
                    badge,
                })
            }
        }
    }

    fn jump(&self, target: &Target, opts: &JumpOptions) -> Result<(), ProviderError> {
        match target {
            Target::AerospaceWorkspace { workspace } => {
                let ws = validate_workspace_name(workspace)?;
                let cmd = match opts.mode {
                    JumpMode::Summon => "summon-workspace",
                    JumpMode::Workspace => "workspace",
                };
                self.exec(&[cmd, ws]).map(|_| ())
            }
            Target::AerospaceScene { workspaces } => self.focus_scene(workspaces),
            Target::AerospaceWindow { window_id } => {
                let wid = validate_window_id(window_id)?;
                self.exec(&["focus", "--window-id", wid]).map(|_| ())
            }
            other => Err(ProviderError::InvalidTarget(format!(
                "AeroSpace cannot handle target for provider '{}'",
                other.provider_id()
            ))),
        }
    }

    fn describe(&self, target: &Target) -> TargetBadge {
        match target {
            Target::AerospaceScene { workspaces } => {
                let n = workspaces.len();
                TargetBadge {
                    glyph: Some(format!("⧉ {n}")),
                    label: workspaces.join(" · "),
                    tooltip: Some(format!(
                        "Scene — {n} workspace{} across monitors",
                        if n == 1 { "" } else { "s" }
                    )),
                }
            }
            Target::AerospaceWorkspace { workspace } => TargetBadge {
                glyph: Some("▭".to_string()),
                label: workspace.clone(),
                tooltip: Some("Single workspace (focused monitor only)".to_string()),
            },
            Target::AerospaceWindow { window_id } => TargetBadge {
                glyph: None,
                label: format!("window {window_id}"),
                tooltip: Some("AeroSpace window".to_string()),
            },
            other => task_stack_core::fallback_badge(other),
        }
    }
}
