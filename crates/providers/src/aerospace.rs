use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::process::Command;

use task_stack_core::{
    CaptureResult, CaptureScope, CaptureScopeInfo, JumpMode, JumpOptions, Provider, ProviderError,
    ProviderHealth, ProviderStatus, Target, TargetBadge,
};

const DISABLED_MARKER: &str = "server is disabled";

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

/// Production runner that shells out to the `aerospace` CLI.
#[derive(Default)]
pub struct SystemAerospaceRunner;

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

impl CommandRunner for SystemAerospaceRunner {
    fn run(&self, args: &[&str]) -> Result<CmdOutput, std::io::Error> {
        let out = Command::new(aerospace_bin()).args(args).output()?;
        Ok(CmdOutput {
            success: out.status.success(),
            stdout: String::from_utf8_lossy(&out.stdout).to_string(),
            stderr: String::from_utf8_lossy(&out.stderr).to_string(),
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
            runner: SystemAerospaceRunner,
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
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err(ProviderError::Unavailable(
                "AeroSpace is not installed.".to_string(),
            )),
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
        if ws.is_empty() {
            return Err(ProviderError::Failed(
                "no focused AeroSpace workspace".to_string(),
            ));
        }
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
            .filter(|l| !l.is_empty())
            .collect();

        // Dedupe (one workspace per monitor) while preserving order.
        let mut seen = HashSet::new();
        names.retain(|n| seen.insert(n.clone()));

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
                map.insert(ws.trim().to_string(), mon.trim().to_string());
            }
        }
        Ok(map)
    }

    /// Restore a scene by focusing each workspace in turn.
    ///
    /// Before replaying, the scene is collapsed by the workspaces' *current*
    /// monitor: only the last workspace targeting each monitor survives. On fewer
    /// monitors (e.g. a laptop unplugged from external displays) workspaces that
    /// now share a screen collapse to a single focus instead of flickering through
    /// each, and focus still lands on the captured-focused space since it is last.
    pub fn focus_scene(&self, names: &[String]) -> Result<(), ProviderError> {
        if names.is_empty() {
            return Err(ProviderError::InvalidTarget("empty scene".to_string()));
        }
        let plan = collapse_scene_by_monitor(names, self.workspace_monitors().ok().as_ref());

        let mut last = Ok(());
        for name in &plan {
            last = self.exec(&["workspace", name]).map(|_| ());
        }
        last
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
                let cmd = match opts.mode {
                    JumpMode::Summon => "summon-workspace",
                    JumpMode::Workspace => "workspace",
                };
                self.exec(&[cmd, workspace]).map(|_| ())
            }
            Target::AerospaceScene { workspaces } => self.focus_scene(workspaces),
            Target::AerospaceWindow { window_id } => {
                self.exec(&["focus", "--window-id", window_id]).map(|_| ())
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
