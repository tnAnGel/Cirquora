//! Engine selection. Backends are cargo features: `arti` (default), `ctor` (default, needs an
//! installed `tor` binary at run time) and `mock-engine` (tests/dev only, never in release).

use cirquora_core::{EngineKind, Result};
use cirquora_engine::TorEngine;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Backend-specific knobs that do not live in `AppSettings`.
#[derive(Clone, Debug, Default)]
pub struct EngineOptions {
    /// Explicit path of the `tor` binary for the C Tor backend. When unset the backend uses
    /// `CIRQUORA_TOR_BIN`, then `PATH`. Deliberately NOT a persisted setting: a stored
    /// executable path settable over IPC would be a code-execution primitive.
    pub tor_bin: Option<PathBuf>,
}

/// Whether this build contains the backend for `kind` (cargo features `arti`, `ctor`,
/// `mock-engine`). Used to reject settings the build cannot honour.
pub fn engine_compiled_in(kind: EngineKind) -> bool {
    match kind {
        EngineKind::Mock => cfg!(feature = "mock-engine"),
        EngineKind::Arti => cfg!(feature = "arti"),
        EngineKind::CTor => cfg!(feature = "ctor"),
    }
}

pub fn make_engine(kind: EngineKind, data_dir: &Path) -> Result<Arc<dyn TorEngine>> {
    make_engine_with(kind, data_dir, &EngineOptions::default())
}

pub fn make_engine_with(
    kind: EngineKind,
    data_dir: &Path,
    opts: &EngineOptions,
) -> Result<Arc<dyn TorEngine>> {
    match kind {
        EngineKind::Mock => make_mock(),
        EngineKind::Arti => make_arti(data_dir),
        EngineKind::CTor => make_ctor(data_dir, opts),
    }
}

#[cfg(feature = "mock-engine")]
fn make_mock() -> Result<Arc<dyn TorEngine>> {
    use cirquora_engine::{MockBehavior, MockEngine};
    Ok(MockEngine::new(MockBehavior::default()))
}

#[cfg(not(feature = "mock-engine"))]
fn make_mock() -> Result<Arc<dyn TorEngine>> {
    Err(cirquora_core::CirquoraError::InvalidConfig(
        "the mock engine is not compiled into this build (cargo feature `mock-engine`, development only)"
            .into(),
    ))
}

#[cfg(feature = "arti")]
fn make_arti(data_dir: &Path) -> Result<Arc<dyn TorEngine>> {
    use cirquora_engine_arti::{ArtiConfig, ArtiEngine};
    let base = data_dir.join("arti");
    let cfg = ArtiConfig::new(base.join("state"), base.join("cache"));
    Ok(Arc::new(ArtiEngine::new(cfg)?))
}

#[cfg(not(feature = "arti"))]
fn make_arti(_data_dir: &Path) -> Result<Arc<dyn TorEngine>> {
    Err(cirquora_core::CirquoraError::InvalidConfig(
        "this build does not include the Arti backend (cargo feature `arti`)".into(),
    ))
}

/// A missing `tor` binary does NOT fail construction: the engine is created and `start()`
/// reports a clear, actionable error (surfaced as the engine's `Failed` state), so the daemon
/// and UI stay usable and the user can install tor / fix the path and retry.
#[cfg(feature = "ctor")]
fn make_ctor(data_dir: &Path, opts: &EngineOptions) -> Result<Arc<dyn TorEngine>> {
    use cirquora_engine_ctor::{discover::discover_from_env, CTorConfig, CTorEngine};
    let dir = data_dir.join("ctor");
    let dir = std::path::absolute(&dir).unwrap_or(dir);
    let mut cfg = CTorConfig::new(dir);
    cfg.tor_bin = opts.tor_bin.clone();
    if let Err(e) = discover_from_env(cfg.tor_bin.as_deref()) {
        tracing::warn!(
            error = %e,
            "C Tor backend selected but no usable tor binary was found; the engine will report \
             this error on start (install tor, add it to PATH, or set CIRQUORA_TOR_BIN / --tor-bin)"
        );
    }
    Ok(Arc::new(CTorEngine::new(cfg)?))
}

#[cfg(not(feature = "ctor"))]
fn make_ctor(_data_dir: &Path, _opts: &EngineOptions) -> Result<Arc<dyn TorEngine>> {
    Err(cirquora_core::CirquoraError::InvalidConfig(
        "this build does not include the C Tor backend (cargo feature `ctor`)".into(),
    ))
}
