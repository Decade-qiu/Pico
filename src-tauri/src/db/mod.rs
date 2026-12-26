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

use rusqlite::{Connection, OpenFlags};
use std::fs;
use std::path::{Path, PathBuf};

pub fn default_db_path(app_data_dir: &Path) -> PathBuf {
    app_data_dir.join("data").join("local.db")
}

pub fn open_writer_connection(db_path: &Path) -> Result<Connection, String> {
    if let Some(parent) = db_path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let conn = Connection::open(db_path).map_err(|e| e.to_string())?;
    apply_writer_pragmas(&conn, -2000)?;
    migrations::run_migrations(&conn)?;
    Ok(conn)
}

pub fn open_reader_connection(db_path: &Path) -> Result<Connection, String> {
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let conn = Connection::open_with_flags(db_path, flags).map_err(|e| e.to_string())?;
    apply_reader_pragmas(&conn, -4000)?;
    Ok(conn)
}

fn apply_writer_pragmas(conn: &Connection, cache_kib: i32) -> Result<(), String> {
    let sql = format!(
        "PRAGMA journal_mode = WAL;
         PRAGMA synchronous = NORMAL;
         PRAGMA temp_store = MEMORY;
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
