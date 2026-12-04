//! Opening the database: pragmas, corruption recovery, upgrade backup, migrations.

use crate::{now_ms, se};
use cirquora_core::{CirquoraError, Result};
use serde::{Deserialize, Serialize};
use sqlx::migrate::Migrator;
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous};
use sqlx::{ConnectOptions, Connection, Row, SqliteConnection, SqlitePool};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

pub(crate) static MIGRATOR: Migrator = sqlx::migrate!("./migrations");

const POOL_MAX: u32 = 4;
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

/// What `Storage::open` had to do besides opening. Surfaced to the user/GUI; never silent.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecoveryReport {
    /// The previous database failed `PRAGMA integrity_check` / was not a database and was moved here.
    pub corrupt_db_moved_to: Option<PathBuf>,
    pub corruption_reason: Option<String>,
    /// Schema version before / after a successful upgrade (when an upgrade happened).
    pub upgraded_from: Option<i64>,
    pub upgraded_to: Option<i64>,
    /// The single automatic backup taken before upgrading (`<name>.bak`).
    pub backup_path: Option<PathBuf>,
    /// Ids that failed validation (pre-validation data) and were deterministically renamed.
    #[serde(default)]
    pub sanitized_ids: Vec<crate::ids_fix::IdRename>,
    /// Snapshot taken before renaming ids (`<name>.ids.bak`).
    #[serde(default)]
    pub ids_backup_path: Option<PathBuf>,
}

impl RecoveryReport {
    pub fn is_clean(&self) -> bool {
        self.corrupt_db_moved_to.is_none()
            && self.upgraded_from.is_none()
            && self.sanitized_ids.is_empty()
    }
}

/// Handle to the Cirquora database. Cheap to clone.
#[derive(Clone)]
pub struct Storage {
    pub(crate) pool: SqlitePool,
    pub(crate) path: Arc<PathBuf>,
    /// Serializes writers inside this process (SQLite has one writer anyway).
    pub(crate) write_lock: Arc<tokio::sync::Mutex<()>>,
    pub(crate) log_retention: Arc<AtomicU32>,
    pub(crate) appends_since_trim: Arc<AtomicU64>,
    pub(crate) report: Arc<RecoveryReport>,
}

fn options(path: &Path) -> SqliteConnectOptions {
    SqliteConnectOptions::new()
        .filename(path)
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal)
        .synchronous(SqliteSynchronous::Normal)
        .foreign_keys(true)
        .busy_timeout(BUSY_TIMEOUT)
}

/// True for SQLITE_CORRUPT (11) / SQLITE_NOTADB (26), including extended codes.
fn is_corruption(e: &sqlx::Error) -> bool {
    match e {
        sqlx::Error::Database(d) => d
            .code()
            .and_then(|c| c.parse::<i32>().ok())
            .is_some_and(|c| matches!(c & 0xff, 11 | 26)),
        _ => false,
    }
}

enum Check {
    Ok(SqliteConnection),
    Corrupt(String),
}

async fn check(path: &Path) -> Result<Check> {
    let mut conn = match options(path).connect().await {
        Ok(c) => c,
        Err(e) if is_corruption(&e) => return Ok(Check::Corrupt(e.to_string())),
        Err(e) => return Err(se(e)),
    };
    match sqlx::query("PRAGMA integrity_check")
        .fetch_all(&mut conn)
        .await
    {
        Ok(rows) => {
            let msgs: Vec<String> = rows
                .iter()
                .filter_map(|r| r.try_get::<String, _>(0).ok())
                .collect();
            if msgs.len() == 1 && msgs[0] == "ok" {
                Ok(Check::Ok(conn))
            } else {
                Ok(Check::Corrupt(msgs.join("; ")))
            }
        }
        Err(e) if is_corruption(&e) => Ok(Check::Corrupt(e.to_string())),
        Err(e) => Err(se(e)),
    }
}

fn suffixed(path: &Path, suffix: &str) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(suffix);
    PathBuf::from(s)
}

/// Read-only `-wal`/`-shm` files left by an earlier failed start on a read-only database keep
/// failing every later start ("attempt to write a readonly database") even after the database
/// itself is writable again, because SQLite gives sidecars the permissions of the main file.
/// If the main file is writable, restore owner-write on sidecars that belong to us; a sidecar we
/// cannot fix (foreign owner, chmod refused) is reported with the exact recovery step.
/// A read-only main file is deliberate and left alone. Symlinked sidecars are never touched.
#[cfg(unix)]
fn repair_readonly_sidecars(path: &Path) -> Result<()> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let Ok(main) = std::fs::metadata(path) else {
        return Ok(());
    };
    if main.mode() & 0o200 == 0 {
        return Ok(());
    }
    for side in ["-wal", "-shm"] {
        let p = suffixed(path, side);
        let Ok(m) = std::fs::symlink_metadata(&p) else {
            continue;
        };
        if !m.file_type().is_file() || m.mode() & 0o200 != 0 {
            continue;
        }
        let fix = if m.uid() == main.uid() {
            std::fs::set_permissions(
                &p,
                std::fs::Permissions::from_mode((m.mode() & 0o777) | 0o600),
            )
            .map_err(|e| e.to_string())
        } else {
            Err(format!(
                "owned by uid {}, not by the database owner",
                m.uid()
            ))
        };
        match fix {
            Ok(()) => {
                tracing::warn!(file = %p.display(), "restored write permission on a read-only database sidecar (left by an earlier failed start)")
            }
            Err(why) => {
                return Err(CirquoraError::Storage(format!(
                    "{} is read-only ({why}) while the database is writable; SQLite cannot start. \
                     Fix its permissions (chmod u+w) or stop all Cirquora processes and remove the \
                     -wal/-shm files if the database was cleanly closed",
                    p.display()
                )))
            }
        }
    }
    Ok(())
}

/// Turn SQLITE_READONLY (8) into an actionable message.
fn readonly_hint(path: &Path, e: CirquoraError) -> CirquoraError {
    let t = e.to_string();
    if t.contains("readonly database") || t.contains("code: 8)") {
        CirquoraError::Storage(format!(
            "the database {} is read-only (file, directory or its -wal/-shm files are not \
             writable by this user): {t}",
            path.display()
        ))
    } else {
        e
    }
}

/// Move the DB (and WAL/SHM sidecars) aside; never deletes data.
fn move_aside(path: &Path) -> Result<PathBuf> {
    let tag = format!(".corrupt-{}", now_ms());
    let dest = suffixed(path, &tag);
    std::fs::rename(path, &dest)?;
    for side in ["-wal", "-shm"] {
        let src = suffixed(path, side);
        // A sidecar may vanish between listing and renaming: sqlite deletes the WAL/SHM when the
        // (asynchronously dropped) probe connection closes. That is not an error.
        match std::fs::rename(&src, suffixed(&dest, side)) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
    }
    Ok(dest)
}

async fn applied_version(conn: &mut SqliteConnection) -> Result<i64> {
    let exists: Option<String> = sqlx::query_scalar(
        "SELECT name FROM sqlite_master WHERE type='table' AND name='_sqlx_migrations'",
    )
    .fetch_optional(&mut *conn)
    .await
    .map_err(se)?;
    if exists.is_none() {
        return Ok(0);
    }
    sqlx::query_scalar::<_, Option<i64>>("SELECT MAX(version) FROM _sqlx_migrations WHERE success")
        .fetch_one(&mut *conn)
        .await
        .map(|v| v.unwrap_or(0))
        .map_err(se)
}

fn latest_version() -> i64 {
    MIGRATOR.iter().map(|m| m.version).max().unwrap_or(0)
}

impl Storage {
    /// Best-effort, read-only look at the stored settings WITHOUT opening the database for real:
    /// no migration, no corruption recovery, no backup, nothing written. Used at start-up to pick
    /// the engine / check limits before the manager (which owns recovery and its user-visible
    /// report) opens the database. `None` when the file is missing, unreadable or corrupt.
    pub async fn peek_settings(path: impl AsRef<Path>) -> Option<cirquora_core::AppSettings> {
        let path = path.as_ref();
        if !path.is_file() {
            return None;
        }
        let mut c = SqliteConnectOptions::new()
            .filename(path)
            .read_only(true)
            .busy_timeout(BUSY_TIMEOUT)
            .connect()
            .await
            .ok()?;
        let row: Option<String> =
            sqlx::query_scalar("SELECT value_json FROM settings WHERE key = 'app_settings'")
                .fetch_optional(&mut c)
                .await
                .ok()?;
        let _ = c.close().await;
        serde_json::from_str(&row?).ok()
    }

    /// Open (creating if needed) the database at `path`. See [`RecoveryReport`] via
    /// [`Storage::recovery_report`] for any corruption recovery or upgrade backup performed.
    pub async fn open(path: impl AsRef<Path>) -> Result<Storage> {
        let path = path.as_ref().to_path_buf();
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)?;
        }
        let mut report = RecoveryReport::default();

        #[cfg(unix)]
        repair_readonly_sidecars(&path)?;
        let existing = path.exists()
            && std::fs::metadata(&path)
                .map(|m| m.len() > 0)
                .unwrap_or(false);
        if existing {
            let mut conn = match check(&path).await? {
                Check::Ok(c) => Some(c),
                Check::Corrupt(reason) => {
                    let dest = move_aside(&path)?;
                    tracing::error!(?dest, %reason, "database corrupt; moved aside, creating fresh DB");
                    report.corrupt_db_moved_to = Some(dest);
                    report.corruption_reason = Some(reason);
                    None
                }
            };
            if let Some(c) = conn.as_mut() {
                let from = applied_version(c).await?;
                let to = latest_version();
                if from > to {
                    return Err(CirquoraError::Storage(format!(
                        "database schema v{from} is newer than this build supports (v{to}); \
                         refusing to open to avoid data loss"
                    )));
                }
                if from > 0 && from < to {
                    let bak = suffixed(&path, ".bak");
                    let _ = std::fs::remove_file(&bak);
                    // VACUUM INTO yields a consistent snapshot including WAL contents.
                    sqlx::query("VACUUM INTO ?")
                        .bind(bak.to_string_lossy().to_string())
                        .execute(&mut *c)
                        .await
                        .map_err(se)?;
                    report.upgraded_from = Some(from);
                    report.upgraded_to = Some(to);
                    report.backup_path = Some(bak);
                }
            }
            if let Some(c) = conn {
                let _ = c.close().await;
            }
        }

        let pool = SqlitePoolOptions::new()
            .max_connections(POOL_MAX)
            .acquire_timeout(Duration::from_secs(15))
            .connect_with(options(&path))
            .await
            .map_err(|e| readonly_hint(&path, se(e)))?;
        MIGRATOR.run(&pool).await.map_err(|e| {
            readonly_hint(
                &path,
                CirquoraError::Storage(format!("migration failed: {e}")),
            )
        })?;
        crate::ids_fix::sanitize_ids(&pool, &path, &mut report).await?;
        if report.corrupt_db_moved_to.is_some() {
            report.upgraded_from = None;
            report.upgraded_to = None;
        }

        let st = Storage {
            pool,
            path: Arc::new(path),
            write_lock: Arc::new(tokio::sync::Mutex::new(())),
            log_retention: Arc::new(AtomicU32::new(
                cirquora_core::Limits::default().log_retention_rows,
            )),
            appends_since_trim: Arc::new(AtomicU64::new(0)),
            report: Arc::new(report),
        };
        let settings = st.settings().await.unwrap_or_default();
        st.log_retention
            .store(settings.limits.log_retention_rows, Ordering::Relaxed);
        st.trim_activity().await?;
        st.prune_traffic(crate::traffic::TRAFFIC_RETENTION_DAYS)
            .await?;
        Ok(st)
    }

    pub fn recovery_report(&self) -> &RecoveryReport {
        &self.report
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Flush WAL and close all connections.
    pub async fn close(&self) {
        let _ = sqlx::query("PRAGMA wal_checkpoint(TRUNCATE)")
            .execute(&self.pool)
            .await;
        self.pool.close().await;
    }

    /// Current schema (migration) version.
    pub async fn schema_version(&self) -> Result<i64> {
        let mut c = self.pool.acquire().await.map_err(se)?;
        applied_version(&mut c).await
    }

    /// Begin a write transaction (`BEGIN IMMEDIATE`) while holding the in-process write lock.
    pub(crate) async fn write_tx(
        &self,
    ) -> Result<(
        tokio::sync::OwnedMutexGuard<()>,
        sqlx::Transaction<'static, sqlx::Sqlite>,
    )> {
        let guard = self.write_lock.clone().lock_owned().await;
        let tx = self.pool.begin_with("BEGIN IMMEDIATE").await.map_err(se)?;
        Ok((guard, tx))
    }
}
