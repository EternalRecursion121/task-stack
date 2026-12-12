use std::borrow::Cow;

use serde::{Deserialize, Serialize};

use crate::error::ProviderError;
use crate::model::{Target, TargetBadge, Task, TaskView};
use crate::settings::JumpMode;

/// Coarse operational health of a provider.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ProviderHealth {
    Ready,
    NeedsSetup,
    Unavailable,
}

/// Current health/diagnostic report for a provider.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct ProviderStatus {
    pub health: ProviderHealth,
    pub summary: String,
    pub message: Option<String>,
    /// Label for an optional one-click remediation action (e.g. `"Enable server"`).
    pub setup_label: Option<String>,
}

/// Granularity for capturing the user's current context into a `Target`.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CaptureScope {
    /// Whole multi-monitor arrangement.
    Scene,
    /// Single focused workspace / context.
    Focused,
}

impl CaptureScope {
    pub fn as_str(self) -> &'static str {
        match self {
            CaptureScope::Scene => "scene",
            CaptureScope::Focused => "focused",
        }
    }
}

/// Metadata describing a capture scope offered by a provider.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct CaptureScopeInfo {
    pub scope: CaptureScope,
    pub label: Cow<'static, str>,
    pub hint: Cow<'static, str>,
}

/// Serializable description of a registered provider for UI shells.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct ProviderInfo {
    pub id: String,
    pub name: String,
    pub status: ProviderStatus,
    pub capture_scopes: Vec<CaptureScopeInfo>,
}

/// Output of capturing the current context from a provider.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct CaptureResult {
    pub target: Target,
    pub suggested_title: String,
    pub badge: TargetBadge,
}

/// Runtime options passed to `Provider::jump`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct JumpOptions {
    pub mode: JumpMode,
}

/// Backend integration that can capture targets, jump to them, and render badges.
pub trait Provider: Send + Sync {
    fn id(&self) -> &'static str;
    fn name(&self) -> &'static str;
    fn status(&self) -> ProviderStatus;

    fn setup(&self) -> Result<(), ProviderError> {
        Err(ProviderError::Unsupported(format!(
            "provider '{}' has no setup action",
            self.id()
        )))
    }

    fn capture_scopes(&self) -> &'static [CaptureScopeInfo] {
        &[]
    }

    fn capture(&self, _scope: CaptureScope) -> Result<CaptureResult, ProviderError> {
        Err(ProviderError::Unsupported(format!(
            "provider '{}' does not support capture",
            self.id()
        )))
    }

    fn jump(&self, target: &Target, opts: &JumpOptions) -> Result<(), ProviderError>;
    fn describe(&self, target: &Target) -> TargetBadge;
}

/// Ordered collection of registered providers.
#[derive(Default)]
pub struct ProviderRegistry {
    providers: Vec<Box<dyn Provider>>,
}

impl ProviderRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&mut self, provider: Box<dyn Provider>) {
        self.providers.push(provider);
    }

    pub fn get(&self, id: &str) -> Option<&dyn Provider> {
        self.providers
            .iter()
            .find(|p| p.id() == id)
            .map(|p| p.as_ref())
    }

    pub fn infos(&self) -> Vec<ProviderInfo> {
        self.providers
            .iter()
            .map(|p| ProviderInfo {
                id: p.id().to_string(),
                name: p.name().to_string(),
                status: p.status(),
                capture_scopes: p.capture_scopes().to_vec(),
            })
            .collect()
    }

    pub fn setup(&self, provider_id: &str) -> Result<(), ProviderError> {
        let provider = self
            .get(provider_id)
            .ok_or_else(|| ProviderError::UnknownProvider(provider_id.to_string()))?;
        provider.setup()
    }

    /// Capture from a specific provider, or from the first registered provider
    /// that advertises `scope` when `provider_id` is `None`.
    pub fn capture(
        &self,
        provider_id: Option<&str>,
        scope: CaptureScope,
    ) -> Result<CaptureResult, ProviderError> {
        let provider = match provider_id {
            Some(id) => self
                .get(id)
                .ok_or_else(|| ProviderError::UnknownProvider(id.to_string()))?,
            None => self
                .providers
                .iter()
                .find(|p| p.capture_scopes().iter().any(|s| s.scope == scope))
                .map(|p| p.as_ref())
                .ok_or_else(|| ProviderError::NoCaptureProvider(scope.as_str().to_string()))?,
        };
        provider.capture(scope)
    }

    pub fn jump(&self, target: &Target, opts: &JumpOptions) -> Result<(), ProviderError> {
        let id = target.provider_id();
        let provider = self
            .get(id)
            .ok_or_else(|| ProviderError::UnknownProvider(id.to_string()))?;
        provider.jump(target, opts)
    }

    pub fn describe(&self, target: &Target) -> TargetBadge {
        if let Some(provider) = self.get(target.provider_id()) {
            return provider.describe(target);
        }
        fallback_badge(target)
    }

    pub fn resolve_task(&self, task: Task) -> TaskView {
        let badge = task.target.as_ref().map(|t| self.describe(t));
        TaskView { task, badge }
    }

    pub fn resolve_tasks(&self, tasks: Vec<Task>) -> Vec<TaskView> {
        tasks.into_iter().map(|t| self.resolve_task(t)).collect()
    }
}

/// Generic badge used when a task references a target whose provider isn't registered.
pub fn fallback_badge(target: &Target) -> TargetBadge {
    match target {
        Target::AerospaceWorkspace { workspace } => TargetBadge {
            glyph: Some("▭".to_string()),
            label: workspace.clone(),
            tooltip: Some("Single workspace".to_string()),
        },
        Target::AerospaceScene { workspaces } => TargetBadge {
            glyph: Some(format!("⧉ {}", workspaces.len())),
            label: workspaces.join(" · "),
            tooltip: Some(format!(
                "Scene — {} workspace{}",
                workspaces.len(),
                if workspaces.len() == 1 { "" } else { "s" }
            )),
        },
        Target::AerospaceWindow { window_id } => TargetBadge {
            glyph: None,
            label: format!("window {window_id}"),
            tooltip: Some("AeroSpace window".to_string()),
        },
        Target::Url { url } => TargetBadge {
            glyph: Some("↗".to_string()),
            label: url.clone(),
            tooltip: Some("URL".to_string()),
        },
        Target::Custom { provider, .. } => TargetBadge {
            glyph: None,
            label: provider.clone(),
            tooltip: Some(format!("Provider '{provider}' not loaded")),
        },
    }
}
