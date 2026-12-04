//! The hot-swappable GeoIP reader.
//!
//! [`GeoDb`] is a cheap-to-clone handle around an immutable [`Snapshot`] behind an `ArcSwap`:
//! lookups take a lock-free guard on the current snapshot and never block, even while the
//! updater installs a newer database (readers keep using the snapshot they already hold).

use crate::error::{GeoError, Result};
use arc_swap::ArcSwap;
use maxminddb::{geoip2, Reader};
use serde::{Deserialize, Serialize};
use std::net::IpAddr;
use std::path::Path;
use std::sync::Arc;

/// One of the GeoLite2 databases.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Edition {
    Country,
    Asn,
    City,
}

impl Edition {
    pub const ALL: [Edition; 3] = [Edition::Country, Edition::Asn, Edition::City];

    /// Upstream database name, e.g. `GeoLite2-Country`.
    pub fn name(self) -> &'static str {
        match self {
            Edition::Country => "GeoLite2-Country",
            Edition::Asn => "GeoLite2-ASN",
            Edition::City => "GeoLite2-City",
        }
    }
    pub fn file_name(self) -> &'static str {
        match self {
            Edition::Country => "GeoLite2-Country.mmdb",
            Edition::Asn => "GeoLite2-ASN.mmdb",
            Edition::City => "GeoLite2-City.mmdb",
        }
    }
    /// Substring that `metadata.database_type` must contain.
    pub(crate) fn type_marker(self) -> &'static str {
        match self {
            Edition::Country => "country",
            Edition::Asn => "asn",
            Edition::City => "city",
        }
    }
    /// Hard cap on the download size (the real files are 3 / 9 / 50 MB; generous headroom).
    pub fn max_bytes(self) -> u64 {
        match self {
            Edition::Country => 32 * 1024 * 1024,
            Edition::Asn => 64 * 1024 * 1024,
            Edition::City => 256 * 1024 * 1024,
        }
    }
}

/// Facts about one loaded database file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DbInfo {
    pub edition: Edition,
    pub database_type: String,
    /// `metadata.build_epoch` (Unix seconds).
    pub build_epoch: u64,
    pub size: u64,
}

#[derive(Debug)]
pub struct Loaded {
    reader: Reader<Vec<u8>>,
    info: DbInfo,
}

impl Loaded {
    pub fn info(&self) -> &DbInfo {
        &self.info
    }
}

#[derive(Default)]
struct Snapshot {
    country: Option<Arc<Loaded>>,
    asn: Option<Arc<Loaded>>,
    city: Option<Arc<Loaded>>,
}

impl Snapshot {
    fn slot(&self, e: Edition) -> &Option<Arc<Loaded>> {
        match e {
            Edition::Country => &self.country,
            Edition::Asn => &self.asn,
            Edition::City => &self.city,
        }
    }
    fn with(&self, e: Edition, v: Option<Arc<Loaded>>) -> Snapshot {
        let mut s = Snapshot {
            country: self.country.clone(),
            asn: self.asn.clone(),
            city: self.city.clone(),
        };
        match e {
            Edition::Country => s.country = v,
            Edition::Asn => s.asn = v,
            Edition::City => s.city = v,
        }
        s
    }
}

/// Country resolved from the local database.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CountryInfo {
    /// ISO 3166-1 alpha-2, upper-case.
    pub code: String,
    pub name: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AsnInfo {
    pub number: u32,
    pub org: Option<String>,
}

/// Everything the local databases know about one IP. Fields are `None` when the corresponding
/// database is not installed or has no record: nothing is ever guessed.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GeoLookup {
    pub country: Option<CountryInfo>,
    pub city: Option<String>,
    pub asn: Option<AsnInfo>,
}

/// Cheap to clone, lock-free to read, atomically hot-swappable.
#[derive(Clone)]
pub struct GeoDb {
    cur: Arc<ArcSwap<Snapshot>>,
}

impl Default for GeoDb {
    fn default() -> Self {
        Self::empty()
    }
}

impl std::fmt::Debug for GeoDb {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GeoDb")
            .field("loaded", &self.info())
            .finish()
    }
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// 2010-01-01: no GeoLite2 database can be older.
const MIN_BUILD_EPOCH: u64 = 1_262_304_000;
/// 2026-01-01: a system clock earlier than this is wrong, not the database.
const MIN_SANE_CLOCK: u64 = 1_767_225_600;

/// Well-known public addresses every real GeoLite2 database has data for.
const SANITY_IPS: [&str; 4] = ["8.8.8.8", "1.1.1.1", "9.9.9.9", "2001:4860:4860::8888"];

fn invalid(msg: impl Into<String>) -> GeoError {
    GeoError::Invalid(msg.into())
}

/// Open `bytes` as an mmdb and check it really is the expected edition. `full` additionally walks
/// the whole file (`Reader::verify`), which catches corruption inside the search tree.
pub fn validate(bytes: Vec<u8>, edition: Edition, full: bool) -> Result<Loaded> {
    let size = bytes.len() as u64;
    let reader = Reader::from_source(bytes).map_err(|e| invalid(e.to_string()))?;
    let md = reader.metadata();
    if !md
        .database_type
        .to_ascii_lowercase()
        .contains(edition.type_marker())
    {
        return Err(invalid(format!(
            "expected a {} database, found '{}'",
            edition.name(),
            md.database_type
        )));
    }
    if !(md.ip_version == 4 || md.ip_version == 6) || md.node_count == 0 {
        return Err(invalid("unsupported or empty search tree"));
    }
    // A far-future build date would make every later (real) update look "older" and block it, so
    // it is refused. The check is skipped when the system clock itself is implausible (before
    // 2026-01-01): a machine with a dead clock battery must still be able to install a real file.
    let now = now_secs();
    let clock_sane = now >= MIN_SANE_CLOCK;
    if md.build_epoch < MIN_BUILD_EPOCH || (clock_sane && md.build_epoch > now + 7 * 86_400) {
        return Err(invalid("implausible build date"));
    }
    let info = DbInfo {
        edition,
        database_type: md.database_type.clone(),
        build_epoch: md.build_epoch,
        size,
    };
    let loaded = Loaded { reader, info };
    // Sanity lookups: must not fail, and at least one well-known address must decode.
    let mut hits = 0;
    for ip in SANITY_IPS {
        let ip: IpAddr = ip.parse().expect("static ip");
        match loaded.decode_raw(ip, edition) {
            Ok(true) => hits += 1,
            Ok(false) => {}
            Err(e) => return Err(invalid(format!("lookup failed: {e}"))),
        }
    }
    if hits == 0 {
        return Err(invalid("no data for well-known addresses"));
    }
    if full {
        loaded
            .reader
            .verify()
            .map_err(|e| invalid(format!("integrity check failed: {e}")))?;
    }
    Ok(loaded)
}

impl Loaded {
    /// Does the record for `ip` exist and decode into the edition's schema?
    fn decode_raw(
        &self,
        ip: IpAddr,
        edition: Edition,
    ) -> std::result::Result<bool, maxminddb::MaxMindDbError> {
        let r = self.reader.lookup(ip)?;
        if !r.has_data() {
            return Ok(false);
        }
        Ok(match edition {
            Edition::Country => r.decode::<geoip2::Country>()?.is_some(),
            Edition::City => r.decode::<geoip2::City>()?.is_some(),
            Edition::Asn => r.decode::<geoip2::Asn>()?.is_some(),
        })
    }

    fn country(&self, ip: IpAddr) -> Option<CountryInfo> {
        let r = self.reader.lookup(ip).ok()?;
        match self.info.edition {
            Edition::Country => {
                let c = r.decode::<geoip2::Country>().ok()??;
                country_info(c.country.iso_code, c.country.names.english)
            }
            Edition::City => {
                let c = r.decode::<geoip2::City>().ok()??;
                country_info(c.country.iso_code, c.country.names.english)
            }
            Edition::Asn => None,
        }
    }

    fn city(&self, ip: IpAddr) -> Option<String> {
        let r = self.reader.lookup(ip).ok()?;
        let c = r.decode::<geoip2::City>().ok()??;
        c.city.names.english.map(str::to_owned)
    }

    fn asn(&self, ip: IpAddr) -> Option<AsnInfo> {
        let r = self.reader.lookup(ip).ok()?;
        let a = r.decode::<geoip2::Asn>().ok()??;
        Some(AsnInfo {
            number: a.autonomous_system_number?,
            org: a.autonomous_system_organization.map(str::to_owned),
        })
    }
}

fn country_info(code: Option<&str>, name: Option<&str>) -> Option<CountryInfo> {
    let code = code?.to_ascii_uppercase();
    if code.len() != 2 || !code.bytes().all(|b| b.is_ascii_uppercase()) {
        return None;
    }
    let name = name
        .map(str::to_owned)
        .or_else(|| crate::countries::country_name(&code).map(str::to_owned));
    Some(CountryInfo { code, name })
}

impl GeoDb {
    pub fn empty() -> Self {
        Self {
            cur: Arc::new(ArcSwap::from_pointee(Snapshot::default())),
        }
    }

    /// Load whatever valid databases exist in `dir` (blocking file I/O; call from a blocking
    /// context). For each edition the current file is tried first, then the `.prev` fallback kept
    /// by the updater. Unreadable files are skipped, never fatal.
    pub fn load_dir(dir: &Path) -> Self {
        let db = Self::empty();
        for e in Edition::ALL {
            if let Some(l) = load_edition(dir, e) {
                db.install(l);
            }
        }
        db
    }

    /// Atomically publish a validated database. Readers in flight keep their snapshot.
    pub fn install(&self, loaded: Loaded) {
        let e = loaded.info.edition;
        let v = Some(Arc::new(loaded));
        self.cur.rcu(|s| Arc::new(s.with(e, v.clone())));
    }

    /// Drop one edition from memory (e.g. the user turned the City database off).
    pub fn remove(&self, e: Edition) {
        self.cur.rcu(|s| Arc::new(s.with(e, None)));
    }

    pub fn has(&self, e: Edition) -> bool {
        self.cur.load().slot(e).is_some()
    }

    /// Info of every installed database.
    pub fn info(&self) -> Vec<DbInfo> {
        let s = self.cur.load();
        Edition::ALL
            .iter()
            .filter_map(|e| s.slot(*e).as_ref().map(|l| l.info.clone()))
            .collect()
    }

    pub fn edition_info(&self, e: Edition) -> Option<DbInfo> {
        self.cur.load().slot(e).as_ref().map(|l| l.info.clone())
    }

    /// Build date of the primary (Country) database, falling back to any installed one.
    pub fn build_epoch(&self) -> Option<u64> {
        let s = self.cur.load();
        s.country
            .as_ref()
            .or(s.asn.as_ref())
            .or(s.city.as_ref())
            .map(|l| l.info.build_epoch)
    }

    /// True once at least the country (or city) database can answer country questions.
    pub fn can_resolve_country(&self) -> bool {
        let s = self.cur.load();
        s.country.is_some() || s.city.is_some()
    }

    pub fn lookup(&self, ip: IpAddr) -> GeoLookup {
        let s = self.cur.load();
        let country = s
            .country
            .as_ref()
            .and_then(|l| l.country(ip))
            .or_else(|| s.city.as_ref().and_then(|l| l.country(ip)));
        GeoLookup {
            country,
            city: s.city.as_ref().and_then(|l| l.city(ip)),
            asn: s.asn.as_ref().and_then(|l| l.asn(ip)),
        }
    }

    /// Country only (hot path of the exit probe).
    pub fn country_of(&self, ip: IpAddr) -> Option<CountryInfo> {
        self.lookup(ip).country
    }
}

/// Path helpers shared by the loader and the updater.
pub(crate) fn current_path(dir: &Path, e: Edition) -> std::path::PathBuf {
    dir.join(e.file_name())
}
pub(crate) fn prev_path(dir: &Path, e: Edition) -> std::path::PathBuf {
    dir.join(format!("{}.prev", e.file_name()))
}

pub(crate) fn load_edition(dir: &Path, e: Edition) -> Option<Loaded> {
    for p in [current_path(dir, e), prev_path(dir, e)] {
        let Ok(bytes) = std::fs::read(&p) else {
            continue;
        };
        match validate(bytes, e, false) {
            Ok(l) => return Some(l),
            Err(err) => {
                tracing::warn!(file = %p.display(), "ignoring unusable GeoIP database: {err}")
            }
        }
    }
    None
}
