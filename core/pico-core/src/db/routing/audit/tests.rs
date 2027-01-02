use super::*;
use crate::db::{
    migrations::run_migrations,
    time_range::{resolve_time_plan, CompareConfig},
};

fn fixture() -> (Connection, ResolvedTimePlan, RoutingAuditRequest) {
    let conn = Connection::open_in_memory().unwrap();
    run_migrations(&conn).unwrap();
    conn.execute_batch(
        "INSERT INTO dim_apps(id,app_key,display_name) VALUES (1,'unknown','Unknown'),(2,'test','Example App');
         INSERT INTO dim_proxies VALUES (1,'Group > Exit','Exit','Group',1),(2,'DIRECT','DIRECT','DIRECT',0),(3,'Unknown','Unknown','',3);
         INSERT INTO dim_rules VALUES (1,'Match','Match','');
         INSERT INTO dim_domains VALUES (1,'example.org',1,0);
         INSERT INTO dim_domains VALUES (2,'tiny.test',2,0);
         INSERT INTO dim_domains VALUES (3,'zero.test',3,0);
         INSERT INTO stats_minute VALUES (3600,2,2,1,1,1,1,0,9999,1),(3600,2,2,2,1,1,1,0,1,1),(3600,2,3,1,1,1,1,0,0,1);
         CREATE TEMP TABLE ids AS WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<112) SELECT i FROM n;
         INSERT INTO dim_domains SELECT 1000+i,'192.0.2.'||i,1000+i,1 FROM ids;
         INSERT INTO dim_domains SELECT 2000+i,'s'||i||'.example.org',1,0 FROM ids;
         INSERT INTO dim_rules SELECT 100+i,'Domain '||i,'Domain','' FROM ids;
         INSERT INTO stats_minute SELECT 3600,1,1000+i,1,1,1,1,0,CASE WHEN i=1 THEN 10240 ELSE 1 END,1 FROM ids;
         INSERT INTO stats_minute SELECT 3600,2,1000+i,3,1,1,2,0,1,1 FROM ids;
         INSERT INTO stats_minute SELECT 3600,2,2000+i,1,100+i,1,1,0,19,1 FROM ids;
         INSERT INTO stats_minute SELECT 3600,2,2000+i,2,100+i,1,1,0,1,1 FROM ids;"
    ).unwrap();
    let intent = RangeIntent::Explicit {
        start_ts: 3600,
        end_ts: 7200,
    };
    let plan =
        resolve_time_plan(&intent, None, &CompareConfig::default(), Some(7200), 7, 90).unwrap();
    let request = RoutingAuditRequest {
        audit_tab: "ip_and_unknown".into(),
        intent,
        zoom: None,
        anchor_ts: Some(7200),
        filter: HistoryDimensionFilter {
            traffic_scope: Some("proxy".into()),
            ..Default::default()
        },
        hide_private_ips: true,
        group_by_network: false,
        search: String::new(),
        min_bytes: 0,
        min_mix_percent: 0,
        offset: 0,
        limit: 50,
    };
    (conn, plan, request)
}

#[test]
fn page_labels_preserve_chain_ties_and_case_insensitive_search() {
    let (mut conn, plan, mut req) = fixture();
    conn.execute_batch(
        "UPDATE dim_apps SET icon_cache='example.png' WHERE id=2;
        INSERT INTO dim_proxies VALUES(4,'Alpha > Next','Next','Alpha',1);
        INSERT INTO stats_minute VALUES (3600,2,2,4,1,1,1,0,9999,1);",
    )
    .unwrap();
    req.audit_tab = "match_fallback".into();
    for search in ["", "ExAmPle App", "GrOuP > ExIt"] {
        req.search = search.into();
        let page = query_routing_audit_with_plan(&mut conn, &plan, &req).unwrap();
        let item = page
            .match_items
            .iter()
            .find(|r| r.domain == "tiny.test")
            .unwrap();
        assert_eq!(item.top_app_icon.as_deref(), Some("example.png"));
        assert_eq!(item.top_app_key, "test");
        assert_eq!(item.top_chain, "Alpha > Next");
        assert_eq!(item.top_exit, "Next");
        assert_eq!(item.match_bytes, 19998);
    }
}

#[test]
fn thresholds_are_opt_in_and_applied_before_paging() {
    let (mut conn, plan, mut req) = fixture();
    let mut list =
        |req: &RoutingAuditRequest| query_routing_audit_with_plan(&mut conn, &plan, req).unwrap();
    let all = list(&req);
    assert_eq!(all.total_count, 112);
    assert_eq!(
        all.ip_unknown
            .unwrap()
            .unknown_routing
            .unwrap()
            .target_count,
        112
    );
    req.min_bytes = 10240;
    let filtered = list(&req);
    assert_eq!(filtered.total_count, 1);
    let ip = filtered.ip_unknown.unwrap();
    assert_eq!(ip.unknown_app.unwrap().target_count, 1);
    assert!(ip.unknown_routing.is_none());
    req.audit_tab = "match_fallback".into();
    assert_eq!(list(&req).total_count, 1);
    req.min_bytes = 0;
    assert_eq!(list(&req).total_count, 113);
    req.audit_tab = "split_route".into();
    let mix = list(&req);
    assert_eq!(mix.total_count, 2);
    assert_eq!(mix.split_items[1].minor_bytes, 1);
    req.min_mix_percent = 5;
    assert_eq!(list(&req).total_count, 1);
    req.min_mix_percent = 6;
    assert_eq!(list(&req).total_count, 0);
    req.min_mix_percent = 0;
    req.min_bytes = 112;
    assert_eq!(list(&req).total_count, 1);
    req.min_bytes = 113;
    assert_eq!(list(&req).total_count, 0);
}

#[test]
fn every_detail_page_is_reachable_without_duplicate_ties() {
    let (mut conn, plan, mut req) = fixture();
    req.group_by_network = true;
    let group = query_routing_audit_with_plan(&mut conn, &plan, &req).unwrap();
    assert_eq!(group.ip_unknown.unwrap().ip_groups[0].ip_count, 112);
    let domain = "example.org".to_owned();
    for kind in [
        AuditDetail::UnknownApp,
        AuditDetail::UnknownRouting,
        AuditDetail::IpMembers {
            prefix: "192.0.2.0/24".into(),
        },
        AuditDetail::SplitPaths {
            domain: domain.clone(),
            side: AuditSide::Proxy,
        },
        AuditDetail::SplitPaths {
            domain: domain.clone(),
            side: AuditSide::Direct,
        },
        AuditDetail::SplitDomains {
            domain,
            side: AuditSide::Proxy,
        },
    ] {
        req.audit_tab = if matches!(
            kind,
            AuditDetail::SplitPaths { .. } | AuditDetail::SplitDomains { .. }
        ) {
            "split_route"
        } else {
            "ip_and_unknown"
        }
        .into();
        req.limit = 10;
        let mut keys = Vec::new();
        for offset in (0..=120).step_by(10) {
            req.offset = offset;
            let out = query_audit_detail_with_plan(&mut conn, &plan, &req, &kind).unwrap();
            assert_eq!(out.total_count, 112);
            assert_eq!(
                out.members.len() + out.paths.len() + out.targets.len(),
                112usize.saturating_sub(offset as usize).min(10)
            );
            keys.extend(out.paths.into_iter().map(|row| row.rule_full));
            keys.extend(out.targets.into_iter().map(|row| row.domain));
            keys.extend(out.members.into_iter().map(|row| row.ip));
        }
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), 112);
    }
    req.audit_tab = "ip_and_unknown".into();
    req.offset = 0;
    req.min_bytes = 10240;
    let filtered =
        query_audit_detail_with_plan(&mut conn, &plan, &req, &AuditDetail::UnknownApp).unwrap();
    assert_eq!(filtered.total_count, 1);
    let network = query_audit_detail_with_plan(
        &mut conn,
        &plan,
        &req,
        &AuditDetail::IpMembers {
            prefix: "192.0.2.0/24".into(),
        },
    )
    .unwrap();
    assert_eq!(network.total_count, 112);
}

#[test]
fn live_ring_audit_supports_opt_in_thresholds_and_detail_paging() {
    use crate::collector::second_ring::{SecondDelta, SecondMeta};
    use std::sync::Arc;

    let now = 1_750_000_000;
    let intent = RangeIntent::Rolling {
        preset: "1m".into(),
    };
    let plan =
        resolve_time_plan(&intent, None, &CompareConfig::default(), Some(now), 7, 90).unwrap();
    let mut ring = SecondRingBuffer::default();
    let mut deltas = Vec::new();
    for i in 1..=25u32 {
        let mk = |app_id: u32,
                  app_key: &str,
                  domain: String,
                  root: String,
                  is_ip: bool,
                  proxy_type: u8,
                  rule: String,
                  down_bytes: u64| SecondDelta {
            meta: Arc::new(SecondMeta {
                app_id,
                app_key: app_key.into(),
                app_name: if app_id == 1 { "Unknown" } else { "App" }.into(),
                process_id: 1,
                process_name: "app".into(),
                domain_id: i,
                domain,
                root_domain: root,
                is_ip,
                proxy_id: u32::from(proxy_type) + 1,
                exit_node: if proxy_type == PROXY_TYPE_DIRECT {
                    "DIRECT"
                } else {
                    "Node"
                }
                .into(),
                entry_group: if proxy_type == PROXY_TYPE_DIRECT {
                    "DIRECT"
                } else {
                    "Group"
                }
                .into(),
                chain_full: if proxy_type == PROXY_TYPE_DIRECT {
                    "DIRECT"
                } else {
                    "Group > Node"
                }
                .into(),
                proxy_type,
                rule_id: i,
                rule_full: rule,
                rule_type: "DOMAIN".into(),
                protocol: 1,
            }),
            up_bytes: 0,
            down_bytes,
            conn_count: 1,
        };
        let ip = format!("198.51.100.{i}");
        deltas.push(mk(
            1,
            "unknown",
            ip.clone(),
            ip,
            true,
            PROXY_TYPE_PROXY,
            "MATCH".into(),
            10,
        ));
        deltas.push(mk(
            2,
            "app",
            format!("sub{i}.split.test"),
            "split.test".into(),
            false,
            PROXY_TYPE_PROXY,
            format!("DOMAIN,sub{i}.split.test"),
            99,
        ));
        deltas.push(mk(
            2,
            "app",
            format!("sub{i}.split.test"),
            "split.test".into(),
            false,
            PROXY_TYPE_DIRECT,
            format!("RULE,dir{i}"),
            1,
        ));
    }
    ring.push_frame(now - 1, deltas);

    let mut req = RoutingAuditRequest {
        audit_tab: "ip_and_unknown".into(),
        intent,
        zoom: None,
        anchor_ts: Some(now),
        filter: HistoryDimensionFilter {
            traffic_scope: Some("proxy".into()),
            ..Default::default()
        },
        hide_private_ips: true,
        group_by_network: true,
        search: String::new(),
        min_bytes: 0,
        min_mix_percent: 0,
        offset: 0,
        limit: 10,
    };
    let icons = FxHashMap::default();
    let list = routing_audit_from_ring(&ring, &icons, &plan, &req).unwrap();
    let ip_data = list.ip_unknown.unwrap();
    assert_eq!(ip_data.ip_groups.len(), 1);
    assert_eq!(ip_data.ip_groups[0].ip_count, 25);
    assert_eq!(ip_data.unknown_app.unwrap().target_count, 25);

    let members = audit_detail_from_ring(
        &ring,
        &icons,
        &plan,
        &req,
        &AuditDetail::IpMembers {
            prefix: "198.51.100.0/24".into(),
        },
    )
    .unwrap();
    assert_eq!(members.total_count, 25);
    assert_eq!(members.members.len(), 10);

    req.audit_tab = "split_route".into();
    let split = routing_audit_from_ring(&ring, &icons, &plan, &req).unwrap();
    assert_eq!(split.total_count, 1);
    assert_eq!(split.split_items[0].entry_groups, vec!["Group"]);
    req.min_mix_percent = 5;
    assert_eq!(
        routing_audit_from_ring(&ring, &icons, &plan, &req)
            .unwrap()
            .total_count,
        0
    );
    req.min_mix_percent = 1;
    assert_eq!(
        routing_audit_from_ring(&ring, &icons, &plan, &req)
            .unwrap()
            .total_count,
        1
    );
    let paths = audit_detail_from_ring(
        &ring,
        &icons,
        &plan,
        &req,
        &AuditDetail::SplitPaths {
            domain: "split.test".into(),
            side: AuditSide::Proxy,
        },
    )
    .unwrap();
    assert_eq!(paths.total_count, 25);
    assert_eq!(paths.paths.len(), 10);
    let subdomains = audit_detail_from_ring(
        &ring,
        &icons,
        &plan,
        &req,
        &AuditDetail::SplitDomains {
            domain: "split.test".into(),
            side: AuditSide::Direct,
        },
    )
    .unwrap();
    assert_eq!(subdomains.total_count, 25);
    assert_eq!(subdomains.targets.len(), 10);
}

#[test]
#[ignore = "synthetic audit page timing, run explicitly"]
fn audit_page_timing() {
    let (mut conn, plan, mut req) = fixture();
    conn.execute_batch(
        "CREATE TEMP TABLE samples AS WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<5000) SELECT i FROM n;
         INSERT INTO dim_domains SELECT 3000+i,'site'||i||'.example',3000+i,0 FROM samples;
         INSERT INTO stats_minute SELECT 3600+60*(j.i-1),2,3000+s.i,1,1,1,1,0,s.i,1 FROM samples s JOIN ids j ON j.i<=10;
         INSERT INTO stats_minute SELECT 3600+60*(j.i-1),2,3000+s.i,2,1,1,1,0,1,1 FROM samples s JOIN ids j ON j.i<=10;"
    ).unwrap();
    for tab in ["ip_and_unknown", "match_fallback", "split_route"] {
        req.audit_tab = tab.into();
        let start = std::time::Instant::now();
        let out = query_routing_audit_with_plan(&mut conn, &plan, &req).unwrap();
        eprintln!(
            "{tab}: {:?}, {} rows, {} bytes",
            start.elapsed(),
            out.total_count,
            serde_json::to_vec(&out).unwrap().len()
        );
    }
    let start = std::time::Instant::now();
    let detail = query_audit_detail_with_plan(
        &mut conn,
        &plan,
        &req,
        &AuditDetail::SplitPaths {
            domain: "example.org".into(),
            side: AuditSide::Direct,
        },
    )
    .unwrap();
    eprintln!(
        "paths: {:?}, {} rows, {} bytes",
        start.elapsed(),
        detail.total_count,
        serde_json::to_vec(&detail).unwrap().len()
    );
}
