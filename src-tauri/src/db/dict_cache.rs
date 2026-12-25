use rusqlite::{params, Connection};
use rustc_hash::FxHashMap;

#[derive(Debug, Clone)]
pub struct AppMeta {
    pub id: u32,
    pub display_name: String,
    pub icon_cache: Option<String>,
}

pub struct DictCache {
    apps_by_key: FxHashMap<String, AppMeta>,
    processes_by_app_name: FxHashMap<(u32, String), u32>,
    domains_by_name: FxHashMap<String, u32>,
    proxies_by_chain: FxHashMap<String, u32>,
    rules_by_full: FxHashMap<String, u32>,
    clients_by_ip: FxHashMap<String, u32>,
}

impl DictCache {
    pub fn load(conn: &Connection) -> Result<Self, String> {
        let mut cache = Self {
            apps_by_key: FxHashMap::default(),
            processes_by_app_name: FxHashMap::default(),
            domains_by_name: FxHashMap::default(),
            proxies_by_chain: FxHashMap::default(),
            rules_by_full: FxHashMap::default(),
            clients_by_ip: FxHashMap::default(),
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

        {
            let mut stmt = conn
                .prepare("SELECT id, domain FROM dim_domains")
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map([], |r| Ok((r.get::<_, u32>(0)?, r.get::<_, String>(1)?)))
                .map_err(|e| e.to_string())?;
            for row in rows.flatten() {
                cache.domains_by_name.insert(row.1, row.0);
            }
        }

        {
            let mut stmt = conn
                .prepare("SELECT id, chain_full FROM dim_proxies")
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map([], |r| Ok((r.get::<_, u32>(0)?, r.get::<_, String>(1)?)))
                .map_err(|e| e.to_string())?;
            for row in rows.flatten() {
                cache.proxies_by_chain.insert(row.1, row.0);
            }
        }

        {
            let mut stmt = conn
                .prepare("SELECT id, rule_full FROM dim_rules")
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map([], |r| Ok((r.get::<_, u32>(0)?, r.get::<_, String>(1)?)))
                .map_err(|e| e.to_string())?;
            for row in rows.flatten() {
                cache.rules_by_full.insert(row.1, row.0);
            }
        }

        {
            let mut stmt = conn
                .prepare("SELECT id, source_ip FROM dim_clients")
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map([], |r| Ok((r.get::<_, u32>(0)?, r.get::<_, String>(1)?)))
                .map_err(|e| e.to_string())?;
            for row in rows.flatten() {
                cache.clients_by_ip.insert(row.1, row.0);
            }
        }

        {
            let mut stmt = conn
                .prepare("SELECT id, app_id, process_name FROM dim_processes")
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map([], |r| {
                    Ok((
                        r.get::<_, u32>(0)?,
                        r.get::<_, u32>(1)?,
                        r.get::<_, String>(2)?,
                    ))
                })
                .map_err(|e| e.to_string())?;
            for row in rows.flatten() {
                cache.processes_by_app_name.insert((row.1, row.2), row.0);
            }
        }

        Ok(cache)
    }

    pub fn get_or_insert_process(
        &mut self,
        conn: &Connection,
        app_id: u32,
        process_name: &str,
    ) -> Result<u32, String> {
        let key = (app_id, process_name.to_string());
        if let Some(&id) = self.processes_by_app_name.get(&key) {
            return Ok(id);
        }
        conn.execute(
            "INSERT OR IGNORE INTO dim_processes (app_id, process_name) VALUES (?1, ?2)",
            params![app_id, process_name],
        )
        .map_err(|e| e.to_string())?;
        let id: u32 = conn
            .query_row(
                "SELECT id FROM dim_processes WHERE app_id = ?1 AND process_name = ?2",
                params![app_id, process_name],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())?;
        self.processes_by_app_name.insert(key, id);
        Ok(id)
    }

    pub fn get_or_insert_app(
        &mut self,
        conn: &Connection,
        app_key: &str,
        display_name: &str,
        bundle_id: Option<&str>,
        bundle_path: Option<&str>,
        icon_cache: Option<&str>,
    ) -> Result<AppMeta, String> {
        if let Some(meta) = self.apps_by_key.get(app_key) {
            return Ok(meta.clone());
        }
        conn.execute(
            "INSERT OR IGNORE INTO dim_apps (app_key, display_name, bundle_id, bundle_path, icon_cache)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![app_key, display_name, bundle_id, bundle_path, icon_cache],
        )
        .map_err(|e| e.to_string())?;
        let id: u32 = conn
            .query_row(
                "SELECT id FROM dim_apps WHERE app_key = ?1",
                params![app_key],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())?;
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
        conn: &Connection,
        domain: &str,
        root_domain: &str,
        is_ip: bool,
    ) -> Result<u32, String> {
        if let Some(&id) = self.domains_by_name.get(domain) {
            return Ok(id);
        }

        // Ensure root domain exists first so root_id is always a valid self-reference
        let root_id = if let Some(&rid) = self.domains_by_name.get(root_domain) {
            rid
        } else {
            conn.execute(
                "INSERT OR IGNORE INTO dim_domains (domain, root_id, is_ip) VALUES (?1, 0, ?2)",
                params![root_domain, i32::from(is_ip)],
            )
            .map_err(|e| e.to_string())?;
            let rid: u32 = conn
                .query_row(
                    "SELECT id FROM dim_domains WHERE domain = ?1",
                    params![root_domain],
                    |r| r.get(0),
                )
                .map_err(|e| e.to_string())?;
            conn.execute(
                "UPDATE dim_domains SET root_id = ?1 WHERE id = ?1 AND root_id = 0",
                params![rid],
            )
            .map_err(|e| e.to_string())?;
            self.domains_by_name.insert(root_domain.to_string(), rid);
            rid
        };

        if domain == root_domain {
            return Ok(root_id);
        }

        conn.execute(
            "INSERT OR IGNORE INTO dim_domains (domain, root_id, is_ip) VALUES (?1, ?2, ?3)",
            params![domain, root_id, i32::from(is_ip)],
        )
        .map_err(|e| e.to_string())?;
        let id: u32 = conn
            .query_row(
                "SELECT id FROM dim_domains WHERE domain = ?1",
                params![domain],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())?;
        self.domains_by_name.insert(domain.to_string(), id);
        Ok(id)
    }

    pub fn get_or_insert_proxy(
        &mut self,
        conn: &Connection,
        chain_full: &str,
        exit_node: &str,
        entry_group: &str,
        proxy_type: u8,
    ) -> Result<u32, String> {
        if let Some(&id) = self.proxies_by_chain.get(chain_full) {
            return Ok(id);
        }
        conn.execute(
            "INSERT OR IGNORE INTO dim_proxies (chain_full, exit_node, entry_group, proxy_type)
             VALUES (?1, ?2, ?3, ?4)",
            params![chain_full, exit_node, entry_group, i32::from(proxy_type)],
        )
        .map_err(|e| e.to_string())?;
        let id: u32 = conn
            .query_row(
                "SELECT id FROM dim_proxies WHERE chain_full = ?1",
                params![chain_full],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())?;
        self.proxies_by_chain.insert(chain_full.to_string(), id);
        Ok(id)
    }

    pub fn get_or_insert_rule(
        &mut self,
        conn: &Connection,
        rule_full: &str,
        rule_type: &str,
        rule_payload: &str,
    ) -> Result<u32, String> {
        if let Some(&id) = self.rules_by_full.get(rule_full) {
            return Ok(id);
        }
        conn.execute(
            "INSERT OR IGNORE INTO dim_rules (rule_full, rule_type, rule_payload)
             VALUES (?1, ?2, ?3)",
            params![rule_full, rule_type, rule_payload],
        )
        .map_err(|e| e.to_string())?;
        let id: u32 = conn
            .query_row(
                "SELECT id FROM dim_rules WHERE rule_full = ?1",
                params![rule_full],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())?;
        self.rules_by_full.insert(rule_full.to_string(), id);
        Ok(id)
    }

    pub fn get_or_insert_client(
        &mut self,
        conn: &Connection,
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
        conn.execute(
            "INSERT OR IGNORE INTO dim_clients (source_ip, alias) VALUES (?1, '')",
            params![ip],
        )
        .map_err(|e| e.to_string())?;
        let id: u32 = conn
            .query_row(
                "SELECT id FROM dim_clients WHERE source_ip = ?1",
                params![ip],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())?;
        self.clients_by_ip.insert(ip.to_string(), id);
        Ok(id)
    }
}
