use hashlink::LruCache;
use rusqlite::{params, Connection, OptionalExtension};
use rustc_hash::FxHashMap;

#[derive(Debug, Clone)]
pub struct AppMeta {
    pub id: u32,
    pub display_name: String,
    pub icon_cache: Option<String>,
}

/// Lazily opens a single `BEGIN IMMEDIATE` transaction only on the first
/// dictionary cache miss in a frame, collapsing multiple dimension inserts into
/// one WAL commit while doing zero SQLite work when all lookups hit memory.
pub struct LazyDictTx<'a> {
    conn: &'a Connection,
    active: bool,
}

impl<'a> LazyDictTx<'a> {
    pub fn new(conn: &'a Connection) -> Self {
        Self {
            conn,
            active: false,
        }
    }

    fn conn_for_write(&mut self) -> Result<&Connection, String> {
        if !self.active {
            self.conn
                .execute_batch("BEGIN IMMEDIATE")
                .map_err(|e| e.to_string())?;
            self.active = true;
        }
        Ok(self.conn)
    }

    pub fn commit(mut self) -> Result<(), String> {
        if self.active {
            self.conn
                .execute_batch("COMMIT")
                .map_err(|e| e.to_string())?;
            self.active = false;
        }
        Ok(())
    }
}

impl Drop for LazyDictTx<'_> {
    fn drop(&mut self) {
        if self.active {
            let _ = self.conn.execute_batch("ROLLBACK");
        }
    }
}

// Retain only hot dictionary entries. An eviction never deletes persisted
// dimensions: saved views, old rollups and in-flight samples may still refer to them.
const DOMAIN_CAP: usize = 8192;
const PROCESS_CAP: usize = 64;

fn resolve_id(
    tx: &mut LazyDictTx<'_>,
    select: &str,
    lookup: impl rusqlite::Params,
    insert: &str,
    values: impl rusqlite::Params,
) -> Result<(u32, bool), String> {
    let id = tx
        .conn
        .prepare_cached(select)
        .and_then(|mut stmt| stmt.query_row(lookup, |r| r.get(0)).optional())
        .map_err(|e| e.to_string())?;
    if let Some(id) = id {
        return Ok((id, false));
    }
    // All dictionary mutations are serialized on the collector connection.
    let id = tx
        .conn_for_write()?
        .prepare_cached(insert)
        .and_then(|mut stmt| stmt.query_row(values, |r| r.get(0)))
        .map_err(|e| e.to_string())?;
    Ok((id, true))
}

pub struct DictCache {
    apps_by_key: FxHashMap<String, AppMeta>,
    processes_by_app_name: LruCache<u32, LruCache<String, u32>>,
    domains_by_name: LruCache<String, u32>,
    proxies_by_chain: LruCache<String, u32>,
    rules_by_full: LruCache<String, u32>,
    clients_by_ip: LruCache<String, u32>,
}

impl DictCache {
    pub fn load(conn: &Connection) -> Result<Self, String> {
        let mut cache = Self {
            apps_by_key: FxHashMap::default(),
            processes_by_app_name: LruCache::new(512),
            domains_by_name: LruCache::new(DOMAIN_CAP),
            proxies_by_chain: LruCache::new(2048),
            rules_by_full: LruCache::new(2048),
            clients_by_ip: LruCache::new(512),
        };

        {
            let mut stmt = conn
                .prepare("SELECT id, app_key, display_name, icon_cache FROM dim_apps")
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map([], |r| {
                    Ok((
                        r.get::<_, u32>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, Option<String>>(3)?,
                    ))
                })
                .map_err(|e| e.to_string())?;
            for row in rows.flatten() {
                cache.apps_by_key.insert(
                    row.1,
                    AppMeta {
                        id: row.0,
                        display_name: row.2,
                        icon_cache: row.3,
                    },
                );
            }
        }

        Ok(cache)
    }

    pub fn invalidate_domains(&mut self) {
        self.domains_by_name.clear();
    }

    pub fn get_or_insert_process(
        &mut self,
        tx: &mut LazyDictTx<'_>,
        app_id: u32,
        process_name: &str,
    ) -> Result<u32, String> {
        if !self.processes_by_app_name.contains_key(&app_id) {
            self.processes_by_app_name
                .insert(app_id, LruCache::new(PROCESS_CAP));
        }
        let names = self
            .processes_by_app_name
            .get_mut(&app_id)
            .expect("inserted above");
        if let Some(&id) = names.get(process_name) {
            return Ok(id);
        }
        let (id, _) = resolve_id(
            tx,
            "SELECT id FROM dim_processes WHERE app_id=?1 AND process_name=?2",
            params![app_id, process_name],
            "INSERT INTO dim_processes (app_id,process_name) VALUES (?1,?2) RETURNING id",
            params![app_id, process_name],
        )?;
        names.insert(process_name.to_owned(), id);
        Ok(id)
    }

    pub fn get_or_insert_app(
        &mut self,
        tx: &mut LazyDictTx<'_>,
        app_key: &str,
        display_name: &str,
        bundle_id: Option<&str>,
        bundle_path: Option<&str>,
        icon_cache: Option<&str>,
    ) -> Result<AppMeta, String> {
        if let Some(meta) = self.apps_by_key.get(app_key) {
            return Ok(meta.clone());
        }
        let conn = tx.conn_for_write()?;
        {
            let mut stmt = conn
                .prepare_cached(
                    "INSERT OR IGNORE INTO dim_apps (app_key, display_name, bundle_id, bundle_path, icon_cache)
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                )
                .map_err(|e| e.to_string())?;
            stmt.execute(params![
                app_key,
                display_name,
                bundle_id,
                bundle_path,
                icon_cache
            ])
            .map_err(|e| e.to_string())?;
        }
        let id: u32 = {
            let mut stmt = conn
                .prepare_cached("SELECT id FROM dim_apps WHERE app_key = ?1")
                .map_err(|e| e.to_string())?;
            stmt.query_row(params![app_key], |r| r.get(0))
                .map_err(|e| e.to_string())?
        };
        let meta = AppMeta {
            id,
            display_name: display_name.to_string(),
            icon_cache: icon_cache.map(ToString::to_string),
        };
        self.apps_by_key.insert(app_key.to_string(), meta.clone());
        Ok(meta)
    }

    pub fn update_app_icon(
        &mut self,
        conn: &Connection,
        app_key: &str,
        icon_cache: &str,
    ) -> Result<Option<u32>, String> {
        conn.execute(
            "UPDATE dim_apps SET icon_cache = ?1 WHERE app_key = ?2",
            params![icon_cache, app_key],
        )
        .map_err(|e| e.to_string())?;
        if let Some(meta) = self.apps_by_key.get_mut(app_key) {
            meta.icon_cache = Some(icon_cache.to_string());
            return Ok(Some(meta.id));
        }
        Ok(None)
    }

    pub fn clear_all_icons(&mut self) {
        for meta in self.apps_by_key.values_mut() {
            meta.icon_cache = None;
        }
    }

    pub fn all_app_icons(&self) -> FxHashMap<u32, String> {
        let mut map = FxHashMap::default();
        for meta in self.apps_by_key.values() {
            if let Some(ref ic) = meta.icon_cache {
                map.insert(meta.id, ic.clone());
            }
        }
        map
    }

    pub fn get_or_insert_domain(
        &mut self,
        tx: &mut LazyDictTx<'_>,
        domain: &str,
        root_domain: &str,
        is_ip: bool,
    ) -> Result<u32, String> {
        if let Some(&id) = self.domains_by_name.get(domain) {
            return Ok(id);
        }

        let root_id = if domain != root_domain {
            self.get_or_insert_domain(tx, root_domain, root_domain, is_ip)?
        } else {
            0
        };
        let (id, inserted) = resolve_id(
            tx,
            "SELECT id FROM dim_domains WHERE domain=?1",
            [domain],
            "INSERT INTO dim_domains (domain,root_id,is_ip) VALUES (?1,?2,?3) RETURNING id",
            params![domain, root_id, is_ip],
        )?;
        if root_id == 0 && inserted {
            tx.conn
                .prepare_cached("UPDATE dim_domains SET root_id=?1 WHERE id=?1 AND root_id=0")
                .and_then(|mut stmt| stmt.execute([id]))
                .map_err(|e| e.to_string())?;
        }
        self.domains_by_name.insert(domain.to_owned(), id);
        Ok(id)
    }

    pub fn get_or_insert_proxy(
        &mut self,
        tx: &mut LazyDictTx<'_>,
        chain_full: &str,
        exit_node: &str,
        entry_group: &str,
        proxy_type: u8,
    ) -> Result<u32, String> {
        if let Some(&id) = self.proxies_by_chain.get(chain_full) {
            return Ok(id);
        }
        let (id, _) = resolve_id(
            tx,
            "SELECT id FROM dim_proxies WHERE chain_full=?1",
            [chain_full],
            "INSERT INTO dim_proxies (chain_full,exit_node,entry_group,proxy_type) VALUES (?,?,?,?) RETURNING id",
            params![chain_full, exit_node, entry_group, proxy_type],
        )?;
        self.proxies_by_chain.insert(chain_full.to_string(), id);
        Ok(id)
    }

    pub fn get_or_insert_rule(
        &mut self,
        tx: &mut LazyDictTx<'_>,
        rule_full: &str,
        rule_type: &str,
        rule_payload: &str,
    ) -> Result<u32, String> {
        if let Some(&id) = self.rules_by_full.get(rule_full) {
            return Ok(id);
        }
        let (id, _) = resolve_id(
            tx,
            "SELECT id FROM dim_rules WHERE rule_full=?1",
            [rule_full],
            "INSERT INTO dim_rules (rule_full,rule_type,rule_payload) VALUES (?,?,?) RETURNING id",
            params![rule_full, rule_type, rule_payload],
        )?;
        self.rules_by_full.insert(rule_full.to_string(), id);
        Ok(id)
    }

    pub fn get_or_insert_client(
        &mut self,
        tx: &mut LazyDictTx<'_>,
        source_ip: &str,
    ) -> Result<u32, String> {
        let ip = if source_ip.is_empty() {
            "127.0.0.1"
        } else {
            source_ip
        };
        if let Some(&id) = self.clients_by_ip.get(ip) {
            return Ok(id);
        }
        let (id, _) = resolve_id(
            tx,
            "SELECT id FROM dim_clients WHERE source_ip=?1",
            [ip],
            "INSERT INTO dim_clients (source_ip,alias) VALUES (?,?) RETURNING id",
            params![ip, ""],
        )?;
        self.clients_by_ip.insert(ip.to_string(), id);
        Ok(id)
    }
}

#[cfg(test)]
mod tests {
    use super::{DictCache, LazyDictTx};
    use crate::db::migrations::run_migrations;
    use rusqlite::Connection;

    #[test]
    fn lazy_tx_batches_misses_and_stays_inactive_on_hits() {
        let conn = Connection::open_in_memory().expect("open in-memory db");
        run_migrations(&conn).expect("migrations");
        let mut cache = DictCache::load(&conn).expect("load dict cache");

        // First frame: misses open a single transaction and commit cleanly
        let (app_id, proc_id, dom_id) = {
            let mut tx = LazyDictTx::new(&conn);
            assert!(!tx.active);
            let app = cache
                .get_or_insert_app(
                    &mut tx,
                    "/Applications/Safari.app",
                    "Safari",
                    None,
                    None,
                    None,
                )
                .expect("insert app");
            assert!(tx.active);
            let proc_id = cache
                .get_or_insert_process(&mut tx, app.id, "com.apple.WebKit.Networking")
                .expect("insert process");
            let dom_id = cache
                .get_or_insert_domain(&mut tx, "www.apple.com", "apple.com", false)
                .expect("insert domain");
            tx.commit().expect("commit dict tx");
            (app.id, proc_id, dom_id)
        };

        // Second frame: all hits never open a SQLite transaction
        {
            let mut tx = LazyDictTx::new(&conn);
            let app = cache
                .get_or_insert_app(
                    &mut tx,
                    "/Applications/Safari.app",
                    "Safari",
                    None,
                    None,
                    None,
                )
                .expect("cached app");
            assert_eq!(app.id, app_id);
            assert_eq!(
                cache
                    .get_or_insert_process(&mut tx, app_id, "com.apple.WebKit.Networking")
                    .expect("cached proc"),
                proc_id
            );
            assert_eq!(
                cache
                    .get_or_insert_domain(&mut tx, "www.apple.com", "apple.com", false)
                    .expect("cached dom"),
                dom_id
            );
            assert!(!tx.active);
            tx.commit().expect("noop commit");
        }

        // Reloading from SQLite sees all persisted records
        let mut reloaded = DictCache::load(&conn).expect("reload dict cache");
        assert!(reloaded
            .apps_by_key
            .contains_key("/Applications/Safari.app"));
        assert!(reloaded.domains_by_name.is_empty());
        let mut tx = LazyDictTx::new(&conn);
        assert_eq!(
            reloaded
                .get_or_insert_process(&mut tx, app_id, "com.apple.WebKit.Networking")
                .unwrap(),
            proc_id
        );
        assert_eq!(
            reloaded
                .get_or_insert_domain(&mut tx, "www.apple.com", "apple.com", false)
                .unwrap(),
            dom_id
        );
        assert!(!tx.active);
    }

    #[test]
    fn lazy_tx_commit_failure_rolls_back_and_leaves_connection_clean() {
        let conn = Connection::open_in_memory().expect("open in-memory db");
        conn.execute_batch("PRAGMA foreign_keys = ON;")
            .expect("enable fk");
        run_migrations(&conn).expect("migrations");
        // Create a temp table with a deferred FK so COMMIT itself fails deterministically
        conn.execute_batch(
            "CREATE TEMP TABLE _fk_parent (id INTEGER PRIMARY KEY);
             CREATE TEMP TABLE _fk_child (
                 pid INTEGER REFERENCES _fk_parent(id) DEFERRABLE INITIALLY DEFERRED
             );",
        )
        .expect("create deferred fk test tables");

        let mut cache = DictCache::load(&conn).expect("load dict cache");
        {
            let mut tx = LazyDictTx::new(&conn);
            let _ = cache
                .get_or_insert_domain(&mut tx, "sub.rollback.test", "rollback.test", false)
                .expect("stage domain inside tx");
            // Violate deferred FK so COMMIT fails
            conn.execute("INSERT INTO _fk_child (pid) VALUES (999)", [])
                .expect("insert deferred violation");
            let commit_res = tx.commit();
            assert!(commit_res.is_err(), "deferred FK must fail at COMMIT");
        }

        // Reloading DictCache must NOT contain the rolled-back domain IDs
        cache = DictCache::load(&conn).expect("reload dict cache after rollback");
        assert!(!cache.domains_by_name.contains_key("sub.rollback.test"));
        assert!(!cache.domains_by_name.contains_key("rollback.test"));

        // Subsequent transaction on the same connection must succeed (no wedged open tx!)
        let mut tx2 = LazyDictTx::new(&conn);
        let id = cache
            .get_or_insert_domain(&mut tx2, "sub.rollback.test", "rollback.test", false)
            .expect("re-insert after rollback");
        tx2.commit().expect("second commit succeeds");
        assert!(id > 0);
    }

    #[test]
    fn lru_eviction_bounds_memory_and_resolves_persisted_ids_without_writes() {
        let conn = Connection::open_in_memory().expect("open in-memory db");
        run_migrations(&conn).expect("migrations");
        let mut cache = DictCache::load(&conn).expect("load dict cache");

        let mut tx = LazyDictTx::new(&conn);
        let app = cache
            .get_or_insert_app(&mut tx, "Chrome", "Chrome", None, None, None)
            .unwrap();
        let mut first_id = 0;
        for i in 0..(super::PROCESS_CAP + 20) {
            let id = cache
                .get_or_insert_process(&mut tx, app.id, &format!("helper-{i}"))
                .unwrap();
            if i == 0 {
                first_id = id;
            }
        }
        tx.commit().unwrap();

        let proc_cache = cache.processes_by_app_name.get(&app.id).unwrap();
        assert_eq!(proc_cache.len(), super::PROCESS_CAP);
        assert!(
            !proc_cache.contains_key("helper-0"),
            "oldest process entry should be evicted from in-memory LRU"
        );

        // Re-querying an evicted entry resolves the exact persisted ID via SELECT only.
        let mut read_tx = LazyDictTx::new(&conn);
        let resolved = cache
            .get_or_insert_process(&mut read_tx, app.id, "helper-0")
            .unwrap();
        assert_eq!(resolved, first_id);
        assert!(
            !read_tx.active,
            "resolving an evicted persisted ID must not start a write transaction"
        );
    }
}
