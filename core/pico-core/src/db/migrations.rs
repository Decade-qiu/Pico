use rusqlite::Connection;

pub fn run_migrations(conn: &Connection) -> Result<(), String> {
    conn.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS meta_kv (
            key   TEXT PRIMARY KEY,
            value TEXT NOT NULL
        ) WITHOUT ROWID;

        CREATE TABLE IF NOT EXISTS dim_apps (
            id           INTEGER PRIMARY KEY AUTOINCREMENT,
            app_key      TEXT NOT NULL UNIQUE,
            display_name TEXT NOT NULL,
            bundle_id    TEXT,
            bundle_path  TEXT,
            icon_cache   TEXT
        );

        CREATE TABLE IF NOT EXISTS dim_domains (
            id      INTEGER PRIMARY KEY AUTOINCREMENT,
            domain  TEXT NOT NULL UNIQUE,
            root_id INTEGER NOT NULL,
            is_ip   INTEGER NOT NULL DEFAULT 0
        );
        CREATE INDEX IF NOT EXISTS idx_dim_domains_root_id ON dim_domains(root_id);

        CREATE TABLE IF NOT EXISTS dim_proxies (
            id          INTEGER PRIMARY KEY AUTOINCREMENT,
            chain_full  TEXT NOT NULL UNIQUE,
            exit_node   TEXT NOT NULL,
            entry_group TEXT NOT NULL,
            proxy_type  INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_dim_proxies_type_exit ON dim_proxies(proxy_type, exit_node);

        CREATE TABLE IF NOT EXISTS dim_rules (
            id           INTEGER PRIMARY KEY AUTOINCREMENT,
            rule_full    TEXT NOT NULL UNIQUE,
            rule_type    TEXT NOT NULL,
            rule_payload TEXT NOT NULL DEFAULT ''
        );
        CREATE INDEX IF NOT EXISTS idx_dim_rules_type ON dim_rules(rule_type);

        CREATE TABLE IF NOT EXISTS dim_clients (
            id        INTEGER PRIMARY KEY AUTOINCREMENT,
            source_ip TEXT NOT NULL UNIQUE,
            alias     TEXT NOT NULL DEFAULT ''
        );

        CREATE TABLE IF NOT EXISTS dim_processes (
            id           INTEGER PRIMARY KEY AUTOINCREMENT,
            app_id       INTEGER NOT NULL,
            process_name TEXT NOT NULL,
            UNIQUE(app_id, process_name)
        );
        CREATE INDEX IF NOT EXISTS idx_dim_processes_app_id ON dim_processes(app_id);

        CREATE TABLE IF NOT EXISTS stats_app_process_minute (
            bucket_ts  INTEGER NOT NULL,
            app_id     INTEGER NOT NULL,
            process_id INTEGER NOT NULL,
            proxy_type INTEGER NOT NULL,
            up_bytes   INTEGER NOT NULL DEFAULT 0,
            down_bytes INTEGER NOT NULL DEFAULT 0,
            conn_count INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY (bucket_ts, app_id, process_id, proxy_type)
        ) WITHOUT ROWID;

        CREATE TABLE IF NOT EXISTS stats_app_process_hour (
            bucket_ts  INTEGER NOT NULL,
            app_id     INTEGER NOT NULL,
            process_id INTEGER NOT NULL,
            proxy_type INTEGER NOT NULL,
            up_bytes   INTEGER NOT NULL DEFAULT 0,
            down_bytes INTEGER NOT NULL DEFAULT 0,
            conn_count INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY (bucket_ts, app_id, process_id, proxy_type)
        ) WITHOUT ROWID;

        CREATE TABLE IF NOT EXISTS stats_process_minute (
            bucket_ts  INTEGER NOT NULL,
            app_id     INTEGER NOT NULL,
            process_id INTEGER NOT NULL,
            domain_id  INTEGER NOT NULL,
            proxy_id   INTEGER NOT NULL,
            rule_id    INTEGER NOT NULL,
            client_id  INTEGER NOT NULL DEFAULT 1,
            protocol   INTEGER NOT NULL,
            up_bytes   INTEGER NOT NULL DEFAULT 0,
            down_bytes INTEGER NOT NULL DEFAULT 0,
            conn_count INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY (bucket_ts, app_id, process_id, domain_id, proxy_id, rule_id, client_id, protocol)
        ) WITHOUT ROWID;

        CREATE TABLE IF NOT EXISTS stats_process_hour (
            bucket_ts  INTEGER NOT NULL,
            app_id     INTEGER NOT NULL,
            process_id INTEGER NOT NULL,
            domain_id  INTEGER NOT NULL,
            proxy_id   INTEGER NOT NULL,
            rule_id    INTEGER NOT NULL,
            client_id  INTEGER NOT NULL DEFAULT 1,
            protocol   INTEGER NOT NULL,
            up_bytes   INTEGER NOT NULL DEFAULT 0,
            down_bytes INTEGER NOT NULL DEFAULT 0,
            conn_count INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY (bucket_ts, app_id, process_id, domain_id, proxy_id, rule_id, client_id, protocol)
        ) WITHOUT ROWID;

        CREATE TABLE IF NOT EXISTS stats_minute (
            bucket_ts  INTEGER NOT NULL,
            app_id     INTEGER NOT NULL,
            domain_id  INTEGER NOT NULL,
            proxy_id   INTEGER NOT NULL,
            rule_id    INTEGER NOT NULL,
            client_id  INTEGER NOT NULL DEFAULT 1,
            protocol   INTEGER NOT NULL,
            up_bytes   INTEGER NOT NULL DEFAULT 0,
            down_bytes INTEGER NOT NULL DEFAULT 0,
            conn_count INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY (bucket_ts, app_id, domain_id, proxy_id, rule_id, client_id, protocol)
        ) WITHOUT ROWID;

        -- WITHOUT ROWID appends the remaining primary key (bucket_ts first).
        -- Orphan checks can stop at the first retained row for each candidate.
        CREATE INDEX IF NOT EXISTS idx_minute_domain ON stats_minute(domain_id);
        CREATE INDEX IF NOT EXISTS idx_process_minute_domain ON stats_process_minute(domain_id);

        CREATE TABLE IF NOT EXISTS stats_hour (
            bucket_ts  INTEGER NOT NULL,
            app_id     INTEGER NOT NULL,
            domain_id  INTEGER NOT NULL,
            proxy_id   INTEGER NOT NULL,
            rule_id    INTEGER NOT NULL,
            client_id  INTEGER NOT NULL DEFAULT 1,
            protocol   INTEGER NOT NULL,
            up_bytes   INTEGER NOT NULL DEFAULT 0,
            down_bytes INTEGER NOT NULL DEFAULT 0,
            conn_count INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY (bucket_ts, app_id, domain_id, proxy_id, rule_id, client_id, protocol)
        ) WITHOUT ROWID;

        CREATE TABLE IF NOT EXISTS stats_day (
            bucket_ts  INTEGER NOT NULL,
            app_id     INTEGER NOT NULL,
            domain_id  INTEGER NOT NULL,
            proxy_id   INTEGER NOT NULL,
            rule_id    INTEGER NOT NULL,
            client_id  INTEGER NOT NULL DEFAULT 1,
            protocol   INTEGER NOT NULL,
            up_bytes   INTEGER NOT NULL DEFAULT 0,
            down_bytes INTEGER NOT NULL DEFAULT 0,
            conn_count INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY (bucket_ts, app_id, domain_id, proxy_id, rule_id, client_id, protocol)
        ) WITHOUT ROWID;

        CREATE TABLE IF NOT EXISTS sampling_sessions (
            id          INTEGER PRIMARY KEY AUTOINCREMENT,
            start_ts    INTEGER NOT NULL,
            end_ts      INTEGER NOT NULL,
            backend_url TEXT NOT NULL DEFAULT ''
        );
        CREATE INDEX IF NOT EXISTS idx_sampling_sessions_range ON sampling_sessions(start_ts, end_ts);

        CREATE TABLE IF NOT EXISTS coverage_segments (
            id       INTEGER PRIMARY KEY AUTOINCREMENT,
            start_ts INTEGER NOT NULL,
            end_ts   INTEGER NOT NULL,
            state    INTEGER NOT NULL,
            reason   TEXT NOT NULL DEFAULT ''
        );
        CREATE INDEX IF NOT EXISTS idx_coverage_segments_range ON coverage_segments(start_ts, end_ts);

        CREATE TABLE IF NOT EXISTS coverage_daily (
            day_ts           INTEGER PRIMARY KEY,
            active_sec       INTEGER NOT NULL DEFAULT 0,
            estimated_sec    INTEGER NOT NULL DEFAULT 0,
            paused_sec       INTEGER NOT NULL DEFAULT 0,
            disconnected_sec INTEGER NOT NULL DEFAULT 0,
            partial_sec      INTEGER NOT NULL DEFAULT 0,
            unknown_sec      INTEGER NOT NULL DEFAULT 0,
            quality_flag     TEXT NOT NULL DEFAULT 'unknown'
        ) WITHOUT ROWID;

        CREATE TABLE IF NOT EXISTS saved_views (
            id          TEXT PRIMARY KEY,
            name        TEXT NOT NULL,
            group_name  TEXT NOT NULL DEFAULT '',
            tags_json   TEXT NOT NULL DEFAULT '[]',
            pinned      INTEGER NOT NULL DEFAULT 1,
            config_json TEXT NOT NULL,
            created_at  INTEGER NOT NULL,
            updated_at  INTEGER NOT NULL
        ) WITHOUT ROWID;
        CREATE INDEX IF NOT EXISTS idx_saved_views_pinned_updated ON saved_views(pinned, updated_at DESC);

        INSERT OR IGNORE INTO dim_clients (id, source_ip, alias) VALUES (1, '127.0.0.1', '本机');
        INSERT INTO meta_kv (key, value) VALUES ('schema_version', '4')
        ON CONFLICT(key) DO UPDATE SET value = '4';
        ",
    )
    .map_err(|e| e.to_string())?;

    let now_ts = chrono::Utc::now().timestamp().to_string();
    conn.execute(
        "INSERT OR IGNORE INTO meta_kv (key, value) VALUES ('routing_semantics_v2_ts', ?1)",
        [now_ts],
    )
    .map_err(|e| e.to_string())?;

    Ok(())
}
