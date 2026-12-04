//! `geoip/meta.json`: the version tokens and timestamps of the installed databases.

use crate::db::Edition;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct EditionMeta {
    /// Server `ETag` of the installed file (a content hash on raw.githubusercontent.com).
    pub etag: Option<String>,
    /// Base URL that issued `etag` (a tag is only meaningful to the server that made it).
    pub origin: Option<String>,
    pub build_epoch: u64,
    pub size: u64,
    /// Unix seconds the file was installed.
    pub updated_at: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Meta {
    pub schema: u32,
    /// Unix seconds of the last successful contact with the server (304 included).
    pub last_checked: Option<i64>,
    /// Unix seconds of the last installed update.
    pub last_updated: Option<i64>,
    /// `tor` or `direct`: the path the last successful check used.
    pub source: Option<String>,
    pub editions: BTreeMap<String, EditionMeta>,
}

pub(crate) fn path(dir: &Path) -> PathBuf {
    dir.join("meta.json")
}

impl Meta {
    /// Missing or corrupt files yield an empty meta (the databases are re-validated anyway).
    pub fn load(dir: &Path) -> Meta {
        std::fs::read(path(dir))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, dir: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(dir)?;
        let tmp = dir.join("meta.json.part");
        let mut m = self.clone();
        m.schema = 1;
        std::fs::write(
            &tmp,
            serde_json::to_vec_pretty(&m).map_err(std::io::Error::other)?,
        )?;
        std::fs::rename(&tmp, path(dir))
    }

    pub fn edition(&self, e: Edition) -> Option<&EditionMeta> {
        self.editions.get(e.name())
    }
}
