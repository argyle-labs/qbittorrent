//! Converging qBittorrent settings over the WebUI API: the incomplete (temp)
//! path, per-consumer categories, and binding to the VPN interface. Every
//! writer is a dry run unless `execute` is set and re-reads to verify.

use std::collections::BTreeMap;

use plugin_toolkit::prelude::*;
use plugin_toolkit::serde_json;

use crate::listen_port::WebUi;
use crate::temp_path::{self, Category, TempPathPrefs};

#[orca_struct]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TempPathSync {
    pub target: String,
    pub temp_path: String,
    pub temp_path_enabled: bool,
    pub in_sync: bool,
    pub changed: bool,
    pub dry_run: bool,
}

/// Point incomplete downloads at `target`, which must itself pass the
/// placement check. The path is inside the client's filesystem, which this
/// plugin cannot see, so its existence is not checked here.
pub async fn sync_temp_path(
    ui: &WebUi,
    target: &str,
    network_prefixes: &[String],
    execute: bool,
) -> Result<TempPathSync> {
    let prefs: TempPathPrefs = ui.get("/api/v2/app/preferences").await?;
    let categories: BTreeMap<String, Category> = ui.get("/api/v2/torrents/categories").await?;
    let proposed = TempPathPrefs {
        save_path: prefs.save_path.clone(),
        temp_path: target.to_string(),
        temp_path_enabled: true,
    };
    let check = temp_path::assess(proposed, &BTreeMap::new(), network_prefixes);
    if !check.ok {
        bail!("refusing temp path {target}: {}", check.problems.join("; "));
    }
    for (name, c) in &categories {
        if !c.save_path.is_empty() && temp_path::under(target, &c.save_path) {
            bail!(
                "refusing temp path {target}: inside category '{name}' save path {}",
                c.save_path
            );
        }
    }
    let same = |p: &TempPathPrefs| {
        p.temp_path_enabled && temp_path::normalize(&p.temp_path) == temp_path::normalize(target)
    };
    let in_sync = same(&prefs);
    let changed = execute && !in_sync;
    if changed {
        let json = serde_json::json!({ "temp_path_enabled": true, "temp_path": target });
        ui.post_form(
            "/api/v2/app/setPreferences",
            vec![("json".into(), json.to_string())],
        )
        .await?;
        let after: TempPathPrefs = ui.get("/api/v2/app/preferences").await?;
        if !same(&after) {
            bail!(
                "qbittorrent did not take temp path {target}: temp_path={} enabled={}",
                after.temp_path,
                after.temp_path_enabled
            );
        }
    }
    Ok(TempPathSync {
        target: target.to_string(),
        temp_path: prefs.temp_path,
        temp_path_enabled: prefs.temp_path_enabled,
        in_sync,
        changed,
        dry_run: !execute,
    })
}

#[orca_struct]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CategorySpec {
    pub name: String,
    pub save_path: String,
}

#[orca_struct]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CategoriesSync {
    /// Declared categories that do not exist.
    pub create: Vec<CategorySpec>,
    /// Declared categories whose save path differs.
    pub update: Vec<CategorySpec>,
    /// Categories present on the client but not declared; never removed.
    pub undeclared: Vec<String>,
    pub changed: bool,
    pub dry_run: bool,
}

/// Plan for the declared categories. Each consumer needs its own category, so
/// duplicate names are refused. Names compare exactly, as qBittorrent keys its
/// category map: `Movies` and `movies` are two categories.
pub fn plan_categories(
    declared: &[CategorySpec],
    current: &BTreeMap<String, Category>,
) -> Result<(Vec<CategorySpec>, Vec<CategorySpec>, Vec<String>)> {
    let mut seen = std::collections::BTreeSet::new();
    for d in declared {
        if d.name.trim().is_empty() {
            bail!("category name is empty");
        }
        if !seen.insert(d.name.as_str()) {
            bail!("category '{}' declared twice", d.name);
        }
    }
    let norm = |p: &str| temp_path::normalize(p).map(|c| c.join("/"));
    let mut create = Vec::new();
    let mut update = Vec::new();
    for d in declared {
        match current.get(&d.name) {
            None => create.push(d.clone()),
            Some(c) if norm(&c.save_path) != norm(&d.save_path) => update.push(d.clone()),
            Some(_) => {}
        }
    }
    let undeclared = current
        .keys()
        .filter(|k| !declared.iter().any(|d| &d.name == *k))
        .cloned()
        .collect();
    Ok((create, update, undeclared))
}

pub async fn sync_categories(
    ui: &WebUi,
    declared: &[CategorySpec],
    execute: bool,
) -> Result<CategoriesSync> {
    let current: BTreeMap<String, Category> = ui.get("/api/v2/torrents/categories").await?;
    let (create, update, undeclared) = plan_categories(declared, &current)?;
    let changed = execute && !(create.is_empty() && update.is_empty());
    if changed {
        for (path, specs) in [
            ("/api/v2/torrents/createCategory", &create),
            ("/api/v2/torrents/editCategory", &update),
        ] {
            for c in specs {
                ui.post_form(
                    path,
                    vec![
                        ("category".into(), c.name.clone()),
                        ("savePath".into(), c.save_path.clone()),
                    ],
                )
                .await?;
            }
        }
        let after: BTreeMap<String, Category> = ui.get("/api/v2/torrents/categories").await?;
        let (c2, u2, _) = plan_categories(declared, &after)?;
        if !(c2.is_empty() && u2.is_empty()) {
            bail!("qbittorrent did not converge categories: missing {c2:?}, drifted {u2:?}");
        }
    }
    Ok(CategoriesSync {
        create,
        update,
        undeclared,
        changed,
        dry_run: !execute,
    })
}

#[derive(Debug, Deserialize)]
#[serde(crate = "plugin_toolkit::serde")]
struct NetworkPrefs {
    #[serde(default)]
    current_network_interface: String,
    #[serde(default)]
    current_interface_address: String,
}

#[orca_struct]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VpnBinding {
    /// Interface qBittorrent is bound to; empty means every interface.
    pub interface: String,
    pub interface_address: String,
    /// Whether torrent traffic can only leave through the VPN interface.
    pub ok: bool,
    pub problem: Option<String>,
}

const VPN_PREFIXES: &[&str] = &["tun", "wg", "tap", "ppp", "proton", "nordlynx", "mullvad"];

/// Binding to the VPN interface is the client-side kill switch: when the tunnel
/// drops, libtorrent has no interface to send on instead of falling back to
/// the default route.
pub fn assess_binding(interface: &str, address: &str, expected: Option<&str>) -> VpnBinding {
    let problem = if interface.is_empty() {
        Some(
            "bound to any interface: traffic falls back to the default route if the VPN drops"
                .to_string(),
        )
    } else if let Some(want) = expected.filter(|w| *w != interface) {
        Some(format!("bound to {interface}, expected {want}"))
    } else if expected.is_none() && !VPN_PREFIXES.iter().any(|p| interface.starts_with(p)) {
        Some(format!("bound to {interface}, which does not look like a VPN interface; pass expected_interface"))
    } else {
        None
    };
    VpnBinding {
        interface: interface.to_string(),
        interface_address: address.to_string(),
        ok: problem.is_none(),
        problem,
    }
}

pub async fn vpn_binding(ui: &WebUi, expected: Option<&str>) -> Result<VpnBinding> {
    let p: NetworkPrefs = ui.get("/api/v2/app/preferences").await?;
    Ok(assess_binding(
        &p.current_network_interface,
        &p.current_interface_address,
        expected,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use plugin_toolkit::serde_json::{json, Value};
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    async fn server(prefs: Value, cats: Value) -> MockServer {
        let s = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/api/v2/auth/login"))
            .respond_with(
                ResponseTemplate::new(200)
                    .insert_header("set-cookie", "SID=t; HttpOnly; path=/")
                    .set_body_string("Ok."),
            )
            .mount(&s)
            .await;
        Mock::given(method("GET"))
            .and(path("/api/v2/app/preferences"))
            .respond_with(ResponseTemplate::new(200).set_body_json(prefs))
            .mount(&s)
            .await;
        Mock::given(method("GET"))
            .and(path("/api/v2/torrents/categories"))
            .respond_with(ResponseTemplate::new(200).set_body_json(cats))
            .mount(&s)
            .await;
        for p in [
            "/api/v2/app/setPreferences",
            "/api/v2/torrents/createCategory",
            "/api/v2/torrents/editCategory",
        ] {
            Mock::given(method("POST"))
                .and(path(p))
                .respond_with(ResponseTemplate::new(200))
                .mount(&s)
                .await;
        }
        s
    }

    async fn posts(s: &MockServer) -> Vec<String> {
        s.received_requests()
            .await
            .unwrap()
            .into_iter()
            .filter(|r| r.method.as_str() == "POST" && r.url.path() != "/api/v2/auth/login")
            .map(|r| r.url.path().to_string())
            .collect()
    }

    #[test]
    fn category_names_compare_exactly() {
        let spec = |n: &str| CategorySpec {
            name: n.into(),
            save_path: format!("/d/{n}"),
        };
        let mut current = BTreeMap::new();
        current.insert(
            "movies".to_string(),
            Category {
                save_path: "/d/movies".into(),
                download_path: None,
            },
        );
        let (create, update, undeclared) =
            plan_categories(&[spec("Movies"), spec("movies")], &current).unwrap();
        assert_eq!(
            create.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(),
            ["Movies"]
        );
        assert!(update.is_empty() && undeclared.is_empty());
        assert!(plan_categories(&[spec("tv"), spec("tv")], &current).is_err());
    }

    #[tokio::test]
    async fn temp_path_dry_run_reports_drift_and_writes_nothing() {
        let s = server(
            json!({"save_path": "/downloads", "temp_path": "", "temp_path_enabled": false}),
            json!({}),
        )
        .await;
        let ui = WebUi::login(&s.uri(), "a", "p").await.unwrap();
        let r = sync_temp_path(&ui, "/incomplete", &["/downloads".into()], false)
            .await
            .unwrap();
        assert!(!r.in_sync && !r.changed && r.dry_run);
        assert!(posts(&s).await.is_empty());
    }

    #[tokio::test]
    async fn temp_path_refuses_an_unsafe_target() {
        let s = server(
            json!({"save_path": "/downloads", "temp_path": "", "temp_path_enabled": false}),
            json!({"tv": {"name": "tv", "savePath": "/media/tv"}, "m": {"name": "m", "savePath": "movies"}}),
        )
        .await;
        let ui = WebUi::login(&s.uri(), "a", "p").await.unwrap();
        for target in ["/downloads/inc", "/media/tv/inc", "/downloads/movies/inc"] {
            assert!(
                sync_temp_path(&ui, target, &[], true).await.is_err(),
                "{target}"
            );
        }
        assert!(posts(&s).await.is_empty());
    }

    #[tokio::test]
    async fn temp_path_execute_fails_when_the_write_does_not_take() {
        let s = server(
            json!({"save_path": "/downloads", "temp_path": "", "temp_path_enabled": false}),
            json!({}),
        )
        .await;
        let ui = WebUi::login(&s.uri(), "a", "p").await.unwrap();
        let err = sync_temp_path(&ui, "/incomplete", &[], true)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("did not take"), "{err}");
        assert_eq!(posts(&s).await, vec!["/api/v2/app/setPreferences"]);
    }

    #[tokio::test]
    async fn temp_path_in_sync_execute_writes_nothing() {
        let s = server(
            json!({"save_path": "/downloads", "temp_path": "/incomplete/", "temp_path_enabled": true}),
            json!({}),
        )
        .await;
        let ui = WebUi::login(&s.uri(), "a", "p").await.unwrap();
        let r = sync_temp_path(&ui, "/incomplete", &[], true).await.unwrap();
        assert!(r.in_sync && !r.changed);
        assert!(posts(&s).await.is_empty());
    }

    fn spec(n: &str, p: &str) -> CategorySpec {
        CategorySpec {
            name: n.into(),
            save_path: p.into(),
        }
    }

    #[test]
    fn category_plan_creates_updates_and_reports_undeclared() {
        let cur: BTreeMap<String, Category> = serde_json::from_value(json!({
            "radarr": {"name": "radarr", "savePath": "/data/movies/"},
            "sonarr": {"name": "sonarr", "savePath": "/data/old"},
            "manual": {"name": "manual", "savePath": "/data/x"}
        }))
        .unwrap();
        let (c, u, x) = plan_categories(
            &[
                spec("radarr", "/data/movies"),
                spec("sonarr", "/data/tv"),
                spec("radarr-4k", "/data/4k"),
            ],
            &cur,
        )
        .unwrap();
        assert_eq!(c, vec![spec("radarr-4k", "/data/4k")]);
        assert_eq!(u, vec![spec("sonarr", "/data/tv")]);
        assert_eq!(x, vec!["manual".to_string()]);
    }

    #[test]
    fn duplicate_category_declarations_are_refused() {
        assert!(plan_categories(
            &[spec("radarr", "/a"), spec("radarr", "/b")],
            &BTreeMap::new()
        )
        .is_err());
    }

    #[tokio::test]
    async fn categories_dry_run_writes_nothing() {
        let s = server(json!({}), json!({})).await;
        let ui = WebUi::login(&s.uri(), "a", "p").await.unwrap();
        let r = sync_categories(&ui, &[spec("radarr", "/m")], false)
            .await
            .unwrap();
        assert_eq!(r.create.len(), 1);
        assert!(!r.changed);
        assert!(posts(&s).await.is_empty());
    }

    #[test]
    fn vpn_binding_requires_a_vpn_interface() {
        assert!(!assess_binding("", "", None).ok);
        assert!(assess_binding("tun0", "", None).ok);
        assert!(assess_binding("wg0", "", Some("wg0")).ok);
        assert!(!assess_binding("eth0", "", None).ok);
        assert!(!assess_binding("tun0", "", Some("wg0")).ok);
        assert!(assess_binding("eth1", "", Some("eth1")).ok);
    }

    #[tokio::test]
    async fn vpn_binding_reads_preferences() {
        let s = server(
            json!({"current_network_interface": "tun0", "current_interface_address": ""}),
            json!({}),
        )
        .await;
        let ui = WebUi::login(&s.uri(), "a", "p").await.unwrap();
        assert!(vpn_binding(&ui, None).await.unwrap().ok);
    }
}
