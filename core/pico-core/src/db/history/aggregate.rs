//! Fold each fact into all requested dimensions before resolving display text.
//! Memory is bounded by distinct entities, routes and buckets, not fact rows.
use super::*;
use crate::db::query::{escape_like, normalized_keywords, FactSource, LIVE_RANK_LIMIT};
use rustc_hash::FxHashSet;

type Ranking = FxHashMap<String, DimAggRow>;

#[derive(Default)]
pub(crate) struct Period {
    pub totals: PeriodTotalsDto,
    pub points: BTreeMap<i64, (u64, u64)>,
    ranks: [Ranking; 4],
    pub(crate) deferred_domain_children: bool,
}

impl Period {
    pub(super) fn rank(&self, dim: DimensionKind) -> &Ranking {
        &self.ranks[dim as usize]
    }

    pub(super) fn take_rank(&mut self, dim: DimensionKind) -> Ranking {
        std::mem::take(&mut self.ranks[dim as usize])
    }

    pub(crate) fn live_ranks(self, filter: &TrafficFilter) -> [Vec<RankItem>; 4] {
        let denom = self.totals.active_total_bytes.max(1) as f64;
        let sorts = &filter.sorts;
        let mut orders = [&sorts.app, &sorts.domain, &sorts.proxy, &sorts.rule].into_iter();
        self.ranks.map(|rank| {
            let mut rows = rank.into_values().map(|row| row.into_rank(denom)).collect();
            crate::collector::second_ring::rank_and_limit(
                &mut rows,
                orders.next().unwrap().as_deref(),
                LIVE_RANK_LIMIT,
            );
            rows
        })
    }
}

impl DimAggRow {
    fn new(id: u32, key: String) -> Self {
        Self {
            id,
            stable_key: key.clone(),
            name: key.clone(),
            key,
            ..Default::default()
        }
    }

    pub(super) fn into_rank(self, denom: f64) -> RankItem {
        let total_bytes = self.total();
        RankItem {
            id: self.id,
            key: self.key,
            name: self.name,
            sub_label: self.sub_label,
            target_group: self.target_group,
            icon_cache: self.icon_cache,
            up_bytes: self.up_bytes,
            down_bytes: self.down_bytes,
            total_bytes,
            conn_count: self.conn_count,
            child_count: self.child_count,
            share: total_bytes as f64 / denom,
        }
    }
}

#[derive(Default, Clone, Copy)]
struct Counts {
    up: u64,
    down: u64,
    conns: u64,
}
impl Counts {
    fn add(&mut self, n: Self) {
        self.up += n.up;
        self.down += n.down;
        self.conns += n.conns;
    }
    fn apply(self, row: &mut DimAggRow) {
        row.up_bytes += self.up;
        row.down_bytes += self.down;
        row.conn_count += self.conns;
    }
}

pub(crate) struct OverviewQuery<'a> {
    pub conn: &'a Connection,
    pub domain_mode: &'a str,
    pub proxy_mode: &'a str,
    pub last_hourly: i64,
    pub last_daily: i64,
}

impl OverviewQuery<'_> {
    // Use only *complete* rolled hours. The first and last partial hours,
    // including any unrolled backlog, must still be read at minute precision.
    // 7d - 1h covers rolling 7d, exact 7d, and 167h spring-forward DST weeks
    // while staying strictly in the 1h chart-bucket regime (span > 24h).
    fn interior(
        &self,
        filter: &TrafficFilter,
        tier: QueryTier,
    ) -> rusqlite::Result<Option<(i64, i64)>> {
        let start = filter.start_ts;
        let end = filter.end_ts;
        let lo = start + (-start).rem_euclid(3600);
        let hi = (end - end.rem_euclid(3600)).min(self.last_hourly);
        if tier != QueryTier::Minute
            || self.domain_mode != "root"
            || end - start < 7 * 86400 - 3600
            || hi <= lo
        {
            return Ok(None);
        }
        for d in filter.include_domains.iter().chain(&filter.exclude_domains) {
            if self
                .conn
                .prepare_cached(
                    "SELECT EXISTS(SELECT 1 FROM dim_domains WHERE domain=? AND id!=root_id)",
                )?
                .query_row([d], |r| r.get::<_, bool>(0))?
            {
                return Ok(None);
            }
        }
        // Hourly rollups collapse subdomains to root_id; if any keyword matches a subdomain
        // whose root domain does not itself match, stay on exact minute facts.
        let mut all_kws = normalized_keywords(&filter.include_keywords);
        for kw in normalized_keywords(&filter.exclude_keywords) {
            if !all_kws.contains(&kw) {
                all_kws.push(kw);
            }
        }
        for kw in &all_kws {
            let pat = format!("%{}%", escape_like(kw));
            if self
                .conn
                .prepare_cached(
                    "SELECT EXISTS(
                        SELECT 1 FROM dim_domains d
                        JOIN dim_domains dr ON dr.id = d.root_id
                        WHERE d.id != d.root_id
                          AND LOWER(d.domain) LIKE ?1 ESCAPE '\\'
                          AND LOWER(dr.domain) NOT LIKE ?1 ESCAPE '\\'
                    )",
                )?
                .query_row([&pat], |r| r.get::<_, bool>(0))?
            {
                return Ok(None);
            }
        }
        Ok(Some((lo, hi)))
    }

    fn source(
        &self,
        filter: &TrafficFilter,
        tier: QueryTier,
        table: &str,
        interior: Option<(i64, i64)>,
    ) -> FactSource {
        if let Some((lo, hi)) = interior {
            return FactSource {
                // The paired minute/hour schemas have identical column order.
                sql: format!("(SELECT * FROM {table}_minute WHERE bucket_ts < {lo}
                         UNION ALL SELECT * FROM {table}_hour WHERE bucket_ts >= {lo} AND bucket_ts < {hi}
                         UNION ALL SELECT * FROM {table}_minute WHERE bucket_ts >= {hi}) f"),
                effective_start_ts: filter.start_ts - filter.start_ts.rem_euclid(60),
                effective_end_ts: filter.end_ts,
            };
        }
        if table == "stats_app_process" {
            build_app_proc_source(
                tier,
                filter.start_ts,
                filter.end_ts,
                self.last_hourly,
                None,
                "f",
                "bucket_ts,app_id,process_id,proxy_type",
            )
        } else {
            build_fact_source(
                tier,
                filter.start_ts,
                filter.end_ts,
                self.last_hourly,
                self.last_daily,
                table == "stats_process",
            )
        }
    }

    pub(crate) fn period(
        &self,
        filter: &TrafficFilter,
        tier: QueryTier,
        children: bool,
    ) -> Result<Period, String> {
        self.scan(filter, tier, children, None)
            .map_err(|e| e.to_string())
    }

    pub(super) fn scan(
        &self,
        filter: &TrafficFilter,
        tier: QueryTier,
        children: bool,
        only: Option<DimensionKind>,
    ) -> rusqlite::Result<Period> {
        let mut result = Period::default();
        let mut apps = FxHashMap::<u32, Counts>::default();
        let mut domains = FxHashMap::<u32, Counts>::default();
        let mut proxies = FxHashMap::<u32, Counts>::default();
        let mut rules = FxHashMap::<u32, (Counts, FxHashSet<u32>)>::default();
        let want = |dim| only.is_none_or(|d| d == dim);
        let interior = self.interior(filter, tier)?;
        let source = self.source(
            filter,
            tier,
            if filter.has_process_filter() {
                "stats_process"
            } else {
                "stats"
            },
            interior,
        );
        let (conditions, args) = build_where(
            filter,
            source.effective_start_ts,
            source.effective_end_ts,
            false,
        );
        let joins = filter.domain_joins();
        let scope = filter.effective_scope();
        let sql = format!("SELECT f.bucket_ts, f.app_id, f.domain_id, f.proxy_id, f.rule_id, p.proxy_type,
                                  f.up_bytes, f.down_bytes, f.conn_count
                           FROM {} JOIN dim_proxies p ON p.id=f.proxy_id {joins} WHERE {conditions}",source.sql);
        {
            let mut stmt = self.conn.prepare_cached(&sql)?;
            let mut rows = stmt.query(params_from_iter(args))?;
            while let Some(r) = rows.next()? {
                let kind = r.get::<_, u8>(5)?;
                let n = Counts {
                    up: r.get(6)?,
                    down: r.get(7)?,
                    conns: r.get(8)?,
                };
                let t = &mut result.totals;
                match kind {
                    0 => {
                        t.direct_up += n.up;
                        t.direct_down += n.down;
                    }
                    1 => {
                        t.proxy_up += n.up;
                        t.proxy_down += n.down;
                    }
                    2 => {
                        t.reject_up += n.up;
                        t.reject_down += n.down;
                    }
                    _ => {}
                }
                if !scope.includes(kind) {
                    continue;
                }
                t.total_conns += n.conns;
                t.active_total_bytes += n.up + n.down;
                if only.is_none() {
                    let point = result.points.entry(r.get(0)?).or_default();
                    point.0 += n.down;
                    point.1 += n.up;
                }
                if want(DimensionKind::App) {
                    apps.entry(r.get(1)?).or_default().add(n);
                }
                if want(DimensionKind::Domain) {
                    domains.entry(r.get(2)?).or_default().add(n);
                }
                if want(DimensionKind::Proxy) {
                    proxies.entry(r.get(3)?).or_default().add(n);
                }
                if want(DimensionKind::Rule) {
                    let rule = rules.entry(r.get(4)?).or_default();
                    rule.0.add(n);
                    rule.1.insert(r.get(3)?);
                }
            }
        }
        let [app_rows, domain_rows, proxy_rows, rule_rows] = &mut result.ranks;
        if !apps.is_empty() {
            let mut processes = if children && tier != QueryTier::Day {
                self.processes(filter, tier, interior)?
            } else {
                FxHashMap::default()
            };
            let mut stmt = self.conn.prepare_cached(
                "SELECT app_key,display_name,icon_cache FROM dim_apps WHERE id=?",
            )?;
            for (id, n) in apps {
                let mut item = stmt.query_row([id], |r| {
                    let mut item = DimAggRow::new(id, r.get(0)?);
                    item.name = r.get(1)?;
                    item.icon_cache = r.get(2)?;
                    Ok(item)
                })?;
                if let Some((count, name)) = processes.remove(&id) {
                    if count > 1 || !name.eq_ignore_ascii_case(&item.name) {
                        item.child_count = count;
                    }
                }
                n.apply(&mut item);
                app_rows.insert(item.key.clone(), item);
            }
        }
        if !domains.is_empty() {
            let full = self.domain_mode == "full";
            let sql = if full {
                "SELECT id,domain FROM dim_domains WHERE id=?"
            } else {
                "SELECT dr.id,dr.domain FROM dim_domains d
                 JOIN dim_domains dr ON dr.id=d.root_id WHERE d.id=?"
            };
            let mut stmt = self.conn.prepare_cached(sql)?;
            let defer_children = children && !full && interior.is_some();
            for (&id, n) in &domains {
                let (root, key) =
                    stmt.query_row([id], |r| Ok((r.get::<_, u32>(0)?, r.get::<_, String>(1)?)))?;
                let item = domain_rows
                    .entry(key.clone())
                    .or_insert_with(|| DimAggRow::new(root, key));
                if children && !full && !defer_children {
                    // Count distinct full IDs, including the root if it also has traffic.
                    item.child_count += 1;
                }
                n.apply(item);
            }
            if defer_children {
                result.deferred_domain_children = true;
            } else if children && !full {
                // A single root with no distinct subdomain isn't expandable.
                for item in domain_rows.values_mut().filter(|v| v.child_count == 1) {
                    if domains.contains_key(&item.id) {
                        item.child_count = 0;
                    }
                }
            }
        }
        let mut groups = FxHashMap::default();
        if !proxies.is_empty() || !rules.is_empty() {
            let mut stmt = self.conn.prepare_cached(
                "SELECT exit_node,entry_group,proxy_type FROM dim_proxies WHERE id=?",
            )?;
            let mut types = FxHashMap::default();
            for id in proxies
                .keys()
                .copied()
                .chain(rules.values().flat_map(|v| v.1.iter().copied()))
            {
                if groups.contains_key(&id) {
                    continue;
                }
                let (exit, group, kind) = stmt.query_row([id], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, u8>(2)?,
                    ))
                })?;
                if let Some(n) = proxies.get(&id) {
                    let key = if self.proxy_mode == "group" {
                        group.clone()
                    } else {
                        exit
                    };
                    let item = proxy_rows
                        .entry(key.clone())
                        .or_insert_with(|| DimAggRow::new(id, key));
                    item.id = item.id.min(id);
                    n.apply(item);
                    let first = types.entry(item.key.clone()).or_insert(kind);
                    if *first != kind {
                        *first = u8::MAX;
                    }
                    item.sub_label = if *first == kind {
                        match kind {
                            0 => Some("DIRECT".into()),
                            2 => Some("REJECT".into()),
                            3 => Some("UNKNOWN".into()),
                            _ => None,
                        }
                    } else {
                        None
                    };
                }
                groups.insert(id, group);
            }
        }
        if !rules.is_empty() {
            let mut stmt = self
                .conn
                .prepare_cached("SELECT rule_full,rule_type FROM dim_rules WHERE id=?")?;
            for (id, (n, ids)) in rules {
                let mut item = stmt.query_row([id], |r| {
                    let mut item = DimAggRow::new(id, r.get(0)?);
                    item.sub_label = Some(r.get(1)?);
                    Ok(item)
                })?;
                n.apply(&mut item);
                let mut names: Vec<_> = ids
                    .iter()
                    .map(|id| groups[id].trim())
                    .filter(|v| !v.is_empty())
                    .collect();
                names.sort_unstable();
                names.dedup();
                item.target_group = (!names.is_empty()).then(|| names.join(" · "));
                rule_rows.insert(item.key.clone(), item);
            }
        }
        Ok(result)
    }

    // Process counts live in a separate fact table. Use the smaller app/process
    // summary unless another dimension requires the full process facts.
    fn processes(
        &self,
        filter: &TrafficFilter,
        tier: QueryTier,
        interior: Option<(i64, i64)>,
    ) -> rusqlite::Result<FxHashMap<u32, (u64, String)>> {
        let detailed = filter.has_non_app_dim_filter();
        let src = self.source(
            filter,
            tier,
            if detailed {
                "stats_process"
            } else {
                "stats_app_process"
            },
            interior,
        );
        let (conditions, args) =
            build_where(filter, src.effective_start_ts, src.effective_end_ts, true);
        let joins = if detailed {
            format!(
                "JOIN dim_proxies p ON p.id=f.proxy_id {}",
                filter.domain_joins()
            )
        } else {
            String::new()
        };
        let conditions = if detailed {
            conditions
        } else {
            conditions.replace("p.proxy_type", "f.proxy_type")
        };
        let sql = format!(
            "SELECT f.app_id,COUNT(DISTINCT f.process_id),MIN(dp.process_name)
            FROM {} {joins} JOIN dim_processes dp ON dp.id=f.process_id
            WHERE {conditions} GROUP BY f.app_id",
            src.sql
        );
        let mut stmt = self.conn.prepare_cached(&sql)?;
        let mut rows = stmt.query(params_from_iter(args))?;
        let mut map = FxHashMap::default();
        while let Some(row) = rows.next()? {
            map.insert(row.get(0)?, (row.get(1)?, row.get(2)?));
        }
        Ok(map)
    }

    // Hourly facts collapse domains. Probe only the paginated top root domains
    // via indexed EXISTS queries instead of probing every domain in the window.
    pub(crate) fn restore_domain_children<'a>(
        &self,
        filter: &TrafficFilter,
        items: impl IntoIterator<Item = (u32, &'a mut u64)>,
    ) -> Result<(), String> {
        let mut iter = items.into_iter().peekable();
        if iter.peek().is_none() {
            return Ok(());
        }
        let table = if filter.has_process_filter() {
            "stats_process_minute"
        } else {
            "stats_minute"
        };
        let (conditions, args) = build_where(
            filter,
            filter.start_ts - filter.start_ts.rem_euclid(60),
            filter.end_ts,
            true,
        );
        let sql = format!(
            "SELECT COUNT(*),COALESCE(MAX(d.id!=d.root_id),0)
            FROM dim_domains d JOIN dim_domains dr ON dr.id=d.root_id WHERE d.root_id=? AND EXISTS(
                SELECT 1 FROM {table} f JOIN dim_proxies p ON p.id=f.proxy_id
                WHERE f.domain_id=d.id AND {conditions})"
        );
        let mut stmt = self.conn.prepare_cached(&sql).map_err(|e| e.to_string())?;
        for (root_id, child_count) in iter {
            let params =
                std::iter::once(SqlValue::Integer(root_id.into())).chain(args.iter().cloned());
            let (count, different) = stmt
                .query_row(params_from_iter(params), |r| {
                    Ok((r.get(0)?, r.get::<_, bool>(1)?))
                })
                .map_err(|e| e.to_string())?;
            *child_count = if different { count } else { 0 };
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rolling_week_keeps_partial_hours_and_exact_children() {
        let mut conn = Connection::open_in_memory().unwrap();
        crate::db::migrations::run_migrations(&conn).unwrap();
        let start = 3600 + 1200;
        let end = start + 7 * 86400;
        conn.execute_batch(&format!("
            INSERT INTO dim_apps(id,app_key,display_name) VALUES(1,'app','App');
            INSERT INTO dim_processes VALUES (1,1,'App'),(2,1,'Worker');
            INSERT INTO dim_domains VALUES(1,'example.org',1,0),(2,'sub.example.org',1,0);
            INSERT INTO dim_proxies VALUES(1,'Group > Exit','Exit','Group',1),(2,'DIRECT','DIRECT','Group',0);
            INSERT INTO dim_rules VALUES(1,'MATCH','MATCH','');
            INSERT INTO stats_minute VALUES
                (3600,1,1,1,1,1,1,0,900,1),
                ({start},1,1,1,1,1,1,0,10,1),
                (7260,1,2,2,1,1,1,0,20,1),
                ({end}-60,1,1,1,1,1,1,0,40,1),
                ({end},1,1,1,1,1,1,0,800,1);
            INSERT INTO stats_app_process_minute SELECT bucket_ts,app_id,domain_id,proxy_id%2,up_bytes,down_bytes,conn_count FROM stats_minute;
            INSERT INTO stats_process_minute SELECT bucket_ts,app_id,domain_id,domain_id,proxy_id,rule_id,client_id,protocol,up_bytes,down_bytes,conn_count FROM stats_minute;
        ")).unwrap();
        // Roll beyond both ends to exercise the two minute-only edges.
        crate::db::rollup::run_periodic_rollup_and_gc(
            &mut conn,
            end + 3600,
            30,
            90,
            &Default::default(),
        )
        .unwrap();
        let query = OverviewQuery {
            conn: &conn,
            domain_mode: "root",
            proxy_mode: "group",
            last_hourly: read_meta_i64(&conn, "last_hourly_rollup_ts"),
            last_daily: 0,
        };
        let mut f = HistoryDimensionFilter::default().to_traffic_filter(start, end);
        // Verify hour-interior splice activates for rolling 7d, exact 7d, and 167h DST weeks.
        assert_eq!(
            query.interior(&f, QueryTier::Minute).unwrap(),
            Some((7200, end - end.rem_euclid(3600)))
        );
        let dst_week =
            HistoryDimensionFilter::default().to_traffic_filter(start, start + 7 * 86400 - 3600);
        assert!(query
            .interior(&dst_week, QueryTier::Minute)
            .unwrap()
            .is_some());

        let run = |filter: &TrafficFilter| {
            let mut period = query.period(filter, QueryTier::Minute, true).unwrap();
            let deferred = period.deferred_domain_children;
            if deferred {
                let dom_rank = &mut period.ranks[DimensionKind::Domain as usize];
                assert!(
                    dom_rank.values().all(|r| r.child_count == 0),
                    "scan must defer per-domain child probes until after top-N paging"
                );
                query
                    .restore_domain_children(
                        filter,
                        dom_rank.values_mut().map(|r| (r.id, &mut r.child_count)),
                    )
                    .unwrap();
            }
            (period, deferred)
        };
        let (week, used_interior) = run(&f);
        assert!(
            used_interior,
            "7d root-domain scan must use stats_hour interior"
        );
        assert_eq!(week.totals.active_total_bytes, 70);
        assert_eq!(week.totals.total_conns, 3);
        assert_eq!(week.points[&7200].0, 20);
        assert_eq!(week.rank(DimensionKind::App)["app"].child_count, 2);
        assert_eq!(
            week.rank(DimensionKind::Domain)["example.org"].child_count,
            2
        );
        assert_eq!(week.rank(DimensionKind::Proxy)["Group"].sub_label, None);
        f.include_domains.push("example.org".into());
        let (root_only, root_interior) = run(&f);
        assert!(root_interior);
        assert_eq!(root_only.totals.active_total_bytes, 70);
        f.include_domains[0] = "sub.example.org".into();
        let (sub, sub_interior) = run(&f);
        assert!(
            !sub_interior,
            "subdomain filter must stay on full minute scan"
        );
        assert_eq!(sub.totals.active_total_bytes, 20);
        assert_eq!(sub.points[&7260].0, 20);
        assert_eq!(
            sub.rank(DimensionKind::Domain)["example.org"].child_count,
            1
        );
        f.include_domains.clear();
        f.include_processes.push(2);
        let (worker, worker_interior) = run(&f);
        assert!(worker_interior);
        assert_eq!(worker.totals.active_total_bytes, 20);
        assert_eq!(worker.rank(DimensionKind::App)["app"].child_count, 1);
        f.include_processes.clear();
        f.traffic_scope = Some("proxy".into());
        let (proxy, proxy_interior) = run(&f);
        assert!(proxy_interior);
        assert_eq!(proxy.totals.active_total_bytes, 50);
        assert_eq!(proxy.totals.direct_down, 20);
        assert_eq!(
            proxy.rank(DimensionKind::Domain)["example.org"].child_count,
            0
        );
        assert_eq!(proxy.rank(DimensionKind::App)["app"].child_count, 0);

        // Verify query_overview_snapshot_at restores child_count on paginated top_domains too.
        let full_filter = HistoryDimensionFilter::default().to_traffic_filter(start, end);
        let snap = crate::db::query::query_overview_snapshot_at(
            &mut conn,
            &full_filter,
            "root",
            "group",
            30,
            90,
            end,
        )
        .unwrap();
        assert_eq!(snap.top_domains.len(), 1);
        assert_eq!(snap.top_domains[0].name, "example.org");
        assert_eq!(snap.top_domains[0].child_count, 2);
    }

    #[test]
    fn keyword_filter_bypasses_hour_interior_when_subdomain_differs_from_root() {
        let mut conn = Connection::open_in_memory().unwrap();
        crate::db::migrations::run_migrations(&conn).unwrap();
        let start = 3600 + 1200;
        let end = start + 7 * 86400;
        conn.execute_batch(
            "
            INSERT INTO dim_apps(id,app_key,display_name) VALUES(1,'app','App');
            INSERT INTO dim_domains VALUES
                (1,'example.org',1,0),
                (2,'google.example.org',1,0),
                (3,'ads.example.org',1,0);
            INSERT INTO dim_proxies VALUES(1,'Group > Exit','Exit','Group',1);
            INSERT INTO dim_rules VALUES(1,'MATCH','MATCH','');
            INSERT INTO stats_minute VALUES
                (7260,1,1,1,1,1,1,0,100,1),
                (7260,1,2,1,1,1,1,0,25,1),
                (7260,1,3,1,1,1,1,0,15,1);
            ",
        )
        .unwrap();
        crate::db::rollup::run_periodic_rollup_and_gc(
            &mut conn,
            end + 3600,
            30,
            90,
            &Default::default(),
        )
        .unwrap();
        let query = OverviewQuery {
            conn: &conn,
            domain_mode: "root",
            proxy_mode: "exit",
            last_hourly: read_meta_i64(&conn, "last_hourly_rollup_ts"),
            last_daily: 0,
        };

        // Keyword matching root ("example") can still use fast stats_hour interior.
        let mut f_root_kw = HistoryDimensionFilter::default().to_traffic_filter(start, end);
        f_root_kw.include_keywords = vec!["example".into()];
        assert!(query
            .interior(&f_root_kw, QueryTier::Minute)
            .unwrap()
            .is_some());
        let p_root = query.period(&f_root_kw, QueryTier::Minute, false).unwrap();
        assert_eq!(p_root.totals.active_total_bytes, 140);

        // Keyword matching only subdomain ("google" in google.example.org) must bypass stats_hour.
        let mut f_sub_kw = HistoryDimensionFilter::default().to_traffic_filter(start, end);
        f_sub_kw.include_keywords = vec!["google".into()];
        assert!(query
            .interior(&f_sub_kw, QueryTier::Minute)
            .unwrap()
            .is_none());
        let p_sub = query.period(&f_sub_kw, QueryTier::Minute, false).unwrap();
        assert_eq!(p_sub.totals.active_total_bytes, 25);

        // Exclude keyword matching only subdomain ("ads" in ads.example.org) must bypass stats_hour.
        let mut f_ex_sub = HistoryDimensionFilter::default().to_traffic_filter(start, end);
        f_ex_sub.exclude_keywords = vec!["ads".into()];
        assert!(query
            .interior(&f_ex_sub, QueryTier::Minute)
            .unwrap()
            .is_none());
        let p_ex = query.period(&f_ex_sub, QueryTier::Minute, false).unwrap();
        assert_eq!(p_ex.totals.active_total_bytes, 125);
    }
}
