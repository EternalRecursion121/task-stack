pub mod aerospace;
pub mod url;

pub use aerospace::{
    collapse_scene_by_monitor, AerospaceProvider, CmdOutput, CommandRunner, SystemAerospaceRunner,
};
pub use url::{validate_http_url, SystemUrlOpener, UrlOpener, UrlProvider};

use task_stack_core::ProviderRegistry;

/// Build a `ProviderRegistry` with the default built-in providers.
/// AeroSpace is registered first so it acts as the default capture provider.
pub fn default_registry() -> ProviderRegistry {
    let mut registry = ProviderRegistry::new();
    registry.register(Box::new(AerospaceProvider::system()));
    registry.register(Box::new(UrlProvider::system()));
    registry
}
