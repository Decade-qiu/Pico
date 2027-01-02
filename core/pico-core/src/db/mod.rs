pub mod coverage;
pub mod dict_cache;
pub mod history;
pub mod migrations;
pub mod query;
pub mod rollup;
pub mod routing;
pub mod saved_views;
pub mod time_range;
pub mod writer;

use parking_lot::Mutex;
use rusqlite::{Connection, OpenFlags};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::Semaphore;

pub fn default_db_path(app_data_dir: &Path) -> PathBuf {
    app_data_dir.join("data").join("local.db")
}

/// Opens an isolated in-memory SQLite connection and runs migrations (used by C link probes).
pub fn open_in_memory_for_probe() -> Result<Connection, String> {
    let conn = Connection::open_in_memory().map_err(|e| e.to_string())?;
    migrations::run_migrations(&conn)?;
    Ok(conn)
}

pub fn open_writer_connection(db_path: &Path) -> Result<Connection, String> {
    if let Some(parent) = db_path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let conn = Connection::open(db_path).map_err(|e| e.to_string())?;
    apply_writer_pragmas(&conn, -2000)?;
    // Let SQLite spill large index builds to disk during upgrades.
    migrations::run_migrations(&conn)?;
    conn.execute_batch("PRAGMA temp_store = MEMORY;")
        .map_err(|e| e.to_string())?;
    Ok(conn)
}

// Acquire before entering the blocking pool. At most two read transactions
// and two 4 MiB page caches can coexist, regardless of IPC concurrency.
pub struct ReaderPool {
    path: PathBuf,
    permits: Arc<Semaphore>,
    idle: Mutex<Option<Vec<Connection>>>,
}

impl ReaderPool {
    pub fn new(path: PathBuf) -> Arc<Self> {
        Arc::new(Self {
            path,
            permits: Arc::new(Semaphore::new(2)),
            idle: Mutex::new(Some(Vec::new())),
        })
    }

    pub fn set_visible(&self, visible: bool) {
        let mut idle = self.idle.lock();
        if visible {
            idle.get_or_insert_with(Vec::new);
        } else {
            // Closing idle readers also releases statement caches. Readers
            // still running will be dropped on return while hidden.
            let readers = idle.take();
            drop(idle);
            drop(readers);
        }
    }

    pub async fn read<T: Send + 'static>(
        self: &Arc<Self>,
        query: impl FnOnce(&mut Connection) -> Result<T, String> + Send + 'static,
    ) -> Result<T, String> {
        let permit = self
            .permits
            .clone()
            .acquire_owned()
            .await
            .map_err(|e| e.to_string())?;
        let pool = self.clone();
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            let cached = pool.idle.lock().as_mut().and_then(Vec::pop);
            let mut conn = match cached {
                Some(conn) => conn,
                None => open_reader_connection(&pool.path)?,
            };
            let result = query(&mut conn);
            if conn.is_autocommit() {
                if let Some(idle) = pool.idle.lock().as_mut() {
                    idle.push(conn);
                }
            }
            result
        })
        .await
        .map_err(|e| e.to_string())?
    }
}

fn open_reader_connection(db_path: &Path) -> Result<Connection, String> {
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let conn = Connection::open_with_flags(db_path, flags).map_err(|e| e.to_string())?;
    apply_reader_pragmas(&conn, -4000)?;
    Ok(conn)
}

fn apply_writer_pragmas(conn: &Connection, cache_kib: i32) -> Result<(), String> {
    let sql = format!(
        "PRAGMA journal_mode = WAL;
         PRAGMA synchronous = NORMAL;
         PRAGMA temp_store = FILE;
         PRAGMA cache_size = {cache_kib};
         PRAGMA mmap_size = 0;
         PRAGMA foreign_keys = ON;
         PRAGMA busy_timeout = 3000;"
    );
    conn.execute_batch(&sql).map_err(|e| e.to_string())
}

fn apply_reader_pragmas(conn: &Connection, cache_kib: i32) -> Result<(), String> {
    let sql = format!(
        "PRAGMA temp_store = MEMORY;
         PRAGMA cache_size = {cache_kib};
         PRAGMA mmap_size = 0;
         PRAGMA busy_timeout = 3000;"
    );
    conn.execute_batch(&sql).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn readers_reuse_committed_snapshots_and_release_caches_while_hidden() {
        let dir = tempfile::tempdir().unwrap();
        let path = default_db_path(dir.path());
        let writer = open_writer_connection(&path).unwrap();
        let pool = ReaderPool::new(path);
        pool.read(|c| {
            assert!(c.execute("DELETE FROM dim_clients", []).is_err());
            c.execute_batch("PRAGMA cache_size = -321")
                .map_err(|e| e.to_string())
        })
        .await
        .unwrap();
        writer
            .execute(
                "INSERT INTO dim_clients(source_ip) VALUES ('192.0.2.1')",
                [],
            )
            .unwrap();
        let stats = |c: &mut Connection| {
            c.query_row(
                "SELECT (SELECT cache_size FROM pragma_cache_size),COUNT(*) FROM dim_clients",
                [],
                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)),
            )
            .map_err(|e| e.to_string())
        };
        assert_eq!(pool.read(stats).await.unwrap(), (-321, 2));
        pool.set_visible(false);
        assert!(pool.idle.lock().is_none());
        pool.read(stats).await.unwrap();
        assert!(pool.idle.lock().is_none());
        pool.set_visible(true);
        assert_eq!(pool.read(stats).await.unwrap(), (-4000, 2));
    }
}
