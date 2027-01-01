plugin_toolkit::instrument::bootstrap!();
use plugin_toolkit::plugin::PluginServer;

#[allow(unused_imports)]
use qbittorrent::tools as _;

fn main() -> plugin_toolkit::anyhow::Result<()> {
    PluginServer::named("qbittorrent", plugin_toolkit::plugin_version!())
        .service(qbittorrent::QbittorrentBackend::new("qbittorrent"))
        .download(qbittorrent::download::QbDownload)
        .instance_config::<qbittorrent::instance::QbittorrentInstance>()
        .tools(["qbittorrent."])
        .serve()
}
