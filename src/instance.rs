use plugin_toolkit::anyhow::{anyhow, Result};
use plugin_toolkit::contract::config::OrcaEnv;
use plugin_toolkit::instances::{instances, InstanceConfig, PluginInstance};
use plugin_toolkit::prelude::*;
use plugin_toolkit::secrets::get_required;
use plugin_toolkit::tool_manifest::minimal_ctx;

use crate::listen_port::WebUi;

#[orca::object]
pub struct QbittorrentInstance {
    pub base_url: String,
    pub username: String,
}

impl InstanceConfig for QbittorrentInstance {
    const PLUGIN: &'static str = "qbittorrent";
}

fn select(name: Option<&str>) -> Result<PluginInstance<QbittorrentInstance>> {
    let mut ctx = minimal_ctx(OrcaEnv::default());
    ctx.set_plugin_principal(QbittorrentInstance::PLUGIN);
    instances::<QbittorrentInstance>(&ctx)?
        .into_iter()
        .filter(|i| i.enabled && name.is_none_or(|n| i.name == n))
        .min_by(|a, b| a.name.cmp(&b.name))
        .ok_or_else(|| match name {
            Some(n) => anyhow!("no enabled qbittorrent instance `{n}`"),
            None => anyhow!("no enabled qbittorrent instance"),
        })
}

pub async fn connect(name: Option<&str>) -> Result<WebUi> {
    let instance = select(name)?;
    let decl = instance
        .secrets
        .get("password")
        .ok_or_else(|| anyhow!("instance `{}` has no `password` secret", instance.name))?;
    let password = get_required(&decl.path.to_string())?;
    WebUi::login(
        &instance.config.base_url,
        &instance.config.username,
        password.expose_secret(),
    )
    .await
}
