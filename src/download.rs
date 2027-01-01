use std::collections::BTreeMap;
use std::path::PathBuf;

use plugin_toolkit::contract::download::{
    CategoryRef, Download, DownloadCategory, DownloadDraft, DownloadHost, DownloadPaths,
    DownloadRemoval, DownloadState, QueueQuery,
};
use plugin_toolkit::contract::paging::Page;
use plugin_toolkit::contract::BoxFuture;
use plugin_toolkit::prelude::*;
use plugin_toolkit::serde_json;

use crate::instance::connect;
use crate::listen_port::WebUi;

#[derive(Debug, Deserialize)]
#[serde(crate = "plugin_toolkit::serde")]
struct Torrent {
    hash: String,
    name: String,
    state: String,
    #[serde(default)]
    category: String,
    #[serde(default)]
    size: u64,
    #[serde(default)]
    amount_left: u64,
    #[serde(default)]
    save_path: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(crate = "plugin_toolkit::serde")]
struct Category {
    #[serde(rename = "savePath", default)]
    save_path: String,
}

#[derive(Debug, Deserialize)]
#[serde(crate = "plugin_toolkit::serde")]
struct PathPrefs {
    save_path: String,
    #[serde(default)]
    temp_path: String,
    #[serde(default)]
    temp_path_enabled: bool,
}

pub fn state(raw: &str) -> DownloadState {
    match raw {
        "downloading" | "forcedDL" | "metaDL" | "forcedMetaDL" | "stalledDL" => {
            DownloadState::Downloading
        }
        "pausedDL" | "stoppedDL" => DownloadState::Paused,
        "checkingDL" | "checkingUP" | "checkingResumeData" | "moving" | "allocating" => {
            DownloadState::Processing
        }
        "uploading" | "forcedUP" | "stalledUP" | "queuedUP" => DownloadState::Seeding,
        "pausedUP" | "stoppedUP" => DownloadState::Completed,
        "error" | "missingFiles" => DownloadState::Failed,
        _ => DownloadState::Queued,
    }
}

fn to_download(t: Torrent) -> Download {
    let state = state(&t.state);
    Download {
        error: (state == DownloadState::Failed).then(|| t.state.clone()),
        download_id: t.hash,
        name: t.name,
        state,
        category: Some(t.category).filter(|c| !c.is_empty()),
        size_bytes: t.size,
        remaining_bytes: t.amount_left,
        save_path: t.save_path,
    }
}

fn btih(source: &str) -> Option<String> {
    source
        .split(['?', '&'])
        .find_map(|p| p.strip_prefix("xt=urn:btih:"))
        .map(str::to_ascii_lowercase)
}

pub async fn queue(ui: &WebUi, query: &QueueQuery) -> Result<Page<Download>> {
    let all: Vec<Torrent> = ui.get("/api/v2/torrents/info").await?;
    let needle = query.search.as_deref().map(str::to_lowercase);
    let hits = all
        .into_iter()
        .filter(|t| query.category.as_ref().is_none_or(|c| &t.category == c))
        .filter(|t| {
            needle
                .as_ref()
                .is_none_or(|n| t.name.to_lowercase().contains(n))
        })
        .map(to_download)
        .collect();
    Ok(Page::from_slice(hits, &query.page))
}

pub async fn add(ui: &WebUi, draft: DownloadDraft) -> Result<Download> {
    let mut form = vec![("urls".to_string(), draft.source.clone())];
    if let Some(c) = &draft.category {
        form.push(("category".into(), c.clone()));
    }
    if let Some(p) = &draft.save_path {
        form.push(("savepath".into(), p.clone()));
    }
    if draft.paused {
        form.push(("paused".into(), "true".into()));
        form.push(("stopped".into(), "true".into()));
    }
    ui.post_form("/api/v2/torrents/add", form).await?;
    Ok(Download {
        download_id: btih(&draft.source).unwrap_or_else(|| draft.source.clone()),
        name: draft.source,
        state: if draft.paused {
            DownloadState::Paused
        } else {
            DownloadState::Queued
        },
        category: draft.category,
        size_bytes: 0,
        remaining_bytes: 0,
        save_path: draft.save_path,
        error: None,
    })
}

pub async fn remove(ui: &WebUi, removal: DownloadRemoval) -> Result<()> {
    ui.post_form(
        "/api/v2/torrents/delete",
        vec![
            ("hashes".into(), removal.download_id),
            ("deleteFiles".into(), removal.delete_data.to_string()),
        ],
    )
    .await
}

async fn categories_by_name(ui: &WebUi) -> Result<BTreeMap<String, Category>> {
    ui.get("/api/v2/torrents/categories").await
}

pub async fn categories(ui: &WebUi) -> Result<Vec<DownloadCategory>> {
    Ok(categories_by_name(ui)
        .await?
        .into_iter()
        .map(|(name, c)| DownloadCategory {
            name,
            save_path: Some(c.save_path).filter(|p| !p.is_empty()),
        })
        .collect())
}

pub async fn set_category(ui: &WebUi, category: DownloadCategory) -> Result<DownloadCategory> {
    let path = if categories_by_name(ui).await?.contains_key(&category.name) {
        "/api/v2/torrents/editCategory"
    } else {
        "/api/v2/torrents/createCategory"
    };
    ui.post_form(
        path,
        vec![
            ("category".into(), category.name.clone()),
            (
                "savePath".into(),
                category.save_path.clone().unwrap_or_default(),
            ),
        ],
    )
    .await?;
    Ok(category)
}

pub async fn delete_category(ui: &WebUi, category: CategoryRef) -> Result<()> {
    ui.post_form(
        "/api/v2/torrents/removeCategories",
        vec![("categories".into(), category.name)],
    )
    .await
}

pub async fn paths(ui: &WebUi) -> Result<DownloadPaths> {
    let p: PathPrefs = ui.get("/api/v2/app/preferences").await?;
    Ok(DownloadPaths {
        complete: PathBuf::from(p.save_path),
        incomplete: (p.temp_path_enabled && !p.temp_path.is_empty())
            .then(|| PathBuf::from(p.temp_path)),
    })
}

pub async fn set_paths(ui: &WebUi, want: DownloadPaths) -> Result<DownloadPaths> {
    let mut prefs = serde_json::json!({
        "save_path": want.complete,
        "temp_path_enabled": want.incomplete.is_some(),
    });
    if let Some(p) = &want.incomplete {
        prefs["temp_path"] = serde_json::json!(p);
    }
    ui.set_preferences(&prefs).await?;
    let got = paths(ui).await?;
    if got != want {
        bail!("qbittorrent did not take paths {want:?}: reads back {got:?}");
    }
    Ok(got)
}

#[derive(Debug, Clone, Copy)]
pub struct QbDownload;

impl DownloadHost for QbDownload {
    fn name(&self) -> &str {
        "qbittorrent"
    }

    fn list_queue(&self, query: QueueQuery) -> BoxFuture<'_, Result<Page<Download>>> {
        Box::pin(async move { queue(&connect(None).await?, &query).await })
    }

    fn add_download(&self, draft: DownloadDraft) -> BoxFuture<'_, Result<Download>> {
        Box::pin(async move { add(&connect(None).await?, draft).await })
    }

    fn remove_download(&self, removal: DownloadRemoval) -> BoxFuture<'_, Result<()>> {
        Box::pin(async move { remove(&connect(None).await?, removal).await })
    }

    fn list_categories(&self) -> BoxFuture<'_, Result<Vec<DownloadCategory>>> {
        Box::pin(async move { categories(&connect(None).await?).await })
    }

    fn set_category(&self, category: DownloadCategory) -> BoxFuture<'_, Result<DownloadCategory>> {
        Box::pin(async move { set_category(&connect(None).await?, category).await })
    }

    fn delete_category(&self, category: CategoryRef) -> BoxFuture<'_, Result<()>> {
        Box::pin(async move { delete_category(&connect(None).await?, category).await })
    }

    fn paths(&self) -> BoxFuture<'_, Result<DownloadPaths>> {
        Box::pin(async move { paths(&connect(None).await?).await })
    }

    fn set_paths(&self, want: DownloadPaths) -> BoxFuture<'_, Result<DownloadPaths>> {
        Box::pin(async move { set_paths(&connect(None).await?, want).await })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use plugin_toolkit::contract::paging::PageParams;
    use wiremock::matchers::{body_string_contains, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    async fn server() -> (MockServer, WebUi) {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/api/v2/auth/login"))
            .respond_with(ResponseTemplate::new(200).set_body_string("Ok."))
            .mount(&server)
            .await;
        let ui = WebUi::login(&server.uri(), "admin", "pw").await.unwrap();
        (server, ui)
    }

    async fn answer(server: &MockServer, verb: &str, at: &str, body: serde_json::Value) {
        Mock::given(method(verb))
            .and(path(at))
            .respond_with(ResponseTemplate::new(200).set_body_json(body))
            .mount(server)
            .await;
    }

    #[test]
    fn states_map_onto_the_seam() {
        assert_eq!(state("stalledDL"), DownloadState::Downloading);
        assert_eq!(state("stoppedDL"), DownloadState::Paused);
        assert_eq!(state("stalledUP"), DownloadState::Seeding);
        assert_eq!(state("missingFiles"), DownloadState::Failed);
        assert_eq!(state("queuedDL"), DownloadState::Queued);
    }

    #[test]
    fn magnets_yield_their_info_hash() {
        assert_eq!(btih("magnet:?dn=x&xt=urn:btih:ABC").as_deref(), Some("abc"));
        assert_eq!(btih("http://t.test/a.torrent"), None);
    }

    #[tokio::test]
    async fn queue_filters_by_category_and_search() {
        let (server, ui) = server().await;
        answer(
            &server,
            "GET",
            "/api/v2/torrents/info",
            serde_json::json!([
                {"hash": "a", "name": "Big Movie", "state": "error", "category": "radarr", "size": 10, "amount_left": 4},
                {"hash": "b", "name": "Big Show", "state": "uploading", "category": "sonarr"},
                {"hash": "c", "name": "Other", "state": "uploading", "category": "radarr"}
            ]),
        )
        .await;
        let q = QueueQuery {
            search: Some("big".into()),
            category: Some("radarr".into()),
            page: PageParams::default(),
        };
        let page = queue(&ui, &q).await.unwrap();
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.items[0].download_id, "a");
        assert_eq!(page.items[0].error.as_deref(), Some("error"));
        assert_eq!(page.items[0].remaining_bytes, 4);
    }

    #[tokio::test]
    async fn set_category_edits_existing_and_creates_missing() {
        let (server, ui) = server().await;
        answer(
            &server,
            "GET",
            "/api/v2/torrents/categories",
            serde_json::json!({"radarr": {"name": "radarr", "savePath": "/old"}}),
        )
        .await;
        for at in [
            "/api/v2/torrents/editCategory",
            "/api/v2/torrents/createCategory",
        ] {
            Mock::given(method("POST"))
                .and(path(at))
                .respond_with(ResponseTemplate::new(200))
                .expect(1)
                .mount(&server)
                .await;
        }
        for name in ["radarr", "sonarr"] {
            set_category(
                &ui,
                DownloadCategory {
                    name: name.into(),
                    save_path: Some("/data".into()),
                },
            )
            .await
            .unwrap();
        }
        let cats = categories(&ui).await.unwrap();
        assert_eq!(cats[0].save_path.as_deref(), Some("/old"));
    }

    #[tokio::test]
    async fn set_paths_writes_and_verifies() {
        let (server, ui) = server().await;
        Mock::given(method("POST"))
            .and(path("/api/v2/app/setPreferences"))
            .and(body_string_contains("temp_path_enabled"))
            .respond_with(ResponseTemplate::new(200))
            .mount(&server)
            .await;
        answer(
            &server,
            "GET",
            "/api/v2/app/preferences",
            serde_json::json!({"save_path": "/downloads", "temp_path": "/incomplete", "temp_path_enabled": true}),
        )
        .await;
        let want = DownloadPaths {
            complete: "/downloads".into(),
            incomplete: Some("/incomplete".into()),
        };
        assert_eq!(set_paths(&ui, want.clone()).await.unwrap(), want);
        let other = DownloadPaths {
            complete: "/elsewhere".into(),
            incomplete: None,
        };
        assert!(set_paths(&ui, other).await.is_err());
    }
}
