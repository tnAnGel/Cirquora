//! Cirquora GeoIP: resolve exit IPs to country / city / ASN **locally** from MaxMind GeoLite2.
//!
//! * [`GeoDb`]: cheap-to-clone, lock-free, hot-swappable reader.
//! * [`Updater`]: one conditional, bounded, validated, atomic update pass.
//! * [`GeoService`]: the self-running service (first-run download, 24 h checks, status, events).
//!
//! The databases are downloaded at runtime (never bundled) from the P3TERX mirror of GeoLite2,
//! © MaxMind, Inc. (CC BY-SA 4.0 / GeoLite2 EULA); see `docs/design-notes.md`.

mod countries;
mod db;
mod error;
mod http;
mod lock;
mod meta;
mod service;
mod updater;

#[cfg(any(test, feature = "testkit"))]
pub mod testkit;

pub use countries::{country_list, country_name};
pub use db::{validate, AsnInfo, CountryInfo, DbInfo, Edition, GeoDb, GeoLookup, Loaded};
pub use error::{GeoError, Result};
pub use http::{BoxIo, Dial, DirectDial, Io};
pub use meta::{EditionMeta, Meta};
pub use service::{
    version_string, Env, GeoEvent, GeoService, GeoSettings, GeoState, GeoStatus, ServiceConfig, Via,
};
pub use updater::{
    CheckReport, Source, Updater, UpdaterConfig, DEFAULT_BASE_URL, JSDELIVR_BASE_URL,
};

/// Attribution text required by the GeoLite2 license; shown in About and docs.
pub const ATTRIBUTION: &str =
    "This product includes GeoLite2 data created by MaxMind, available from https://www.maxmind.com.";

#[cfg(test)]
mod matrix;
#[cfg(test)]
mod tests;
