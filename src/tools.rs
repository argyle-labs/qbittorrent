use plugin_toolkit::prelude::*;

use crate::instance::connect;
use crate::listen_port::{self, ListenPortStatus, ListenPortSync, Mode};

#[orca::object(args)]
pub struct ListenPortStatusArgs {
    #[orca(description = "qbittorrent instance name; omitted, the first enabled instance.")]
    #[arg(long)]
    #[orca(default)]
    pub name: Option<String>,
    #[orca(
        description = "Which port `expected_port` is compared with: `announce` (reported to trackers) or `listen`."
    )]
    #[arg(long, value_enum, default_value_t = Mode::Announce)]
    #[orca(default)]
    pub mode: Mode,
    #[orca(description = "Port the selected mode should carry. Omitted, `matches` is absent.")]
    #[arg(long)]
    #[orca(default)]
    pub expected_port: Option<u16>,
}

#[orca::tool(
    id = "01a267fc-38a0-7b51-b114-d5d1dde87de9",
    domain = "qbittorrent",
    verb = "listen_port.status",
    role = "any",
    description = "Read qBittorrent's listen and announce ports, libtorrent version, connection status, and whether the selected mode's port matches `expected_port`."
)]
async fn qbittorrent_listen_port_status(
    args: ListenPortStatusArgs,
    _ctx: &ToolCtx,
) -> Result<ListenPortStatus> {
    let ui = connect(args.name.as_deref()).await?;
    listen_port::status(&ui, args.mode, args.expected_port).await
}

#[orca::object(args)]
pub struct ListenPortSyncArgs {
    #[orca(description = "qbittorrent instance name; omitted, the first enabled instance.")]
    #[arg(long)]
    #[orca(default)]
    pub name: Option<String>,
    #[orca(
        description = "`announce` sets the port reported to trackers; `listen` sets the listen port."
    )]
    #[arg(long, value_enum, default_value_t = Mode::Announce)]
    #[orca(default)]
    pub mode: Mode,
    #[orca(
        description = "Target port, normally the VPN forwarded port. Exclusive with `port_file`."
    )]
    #[arg(long)]
    #[orca(default)]
    pub port: Option<u16>,
    #[orca(
        description = "File holding the port, read on the host running this plugin, e.g. gluetun's `forwarded_port`. Exclusive with `port`."
    )]
    #[arg(long)]
    #[orca(default)]
    pub port_file: Option<String>,
    #[orca(description = "Report drift and change nothing.")]
    #[arg(long)]
    #[orca(default)]
    pub dry_run: bool,
}

#[orca::tool(
    id = "01a267fc-38a0-7e65-aa56-43a94744e1e2",
    domain = "qbittorrent",
    verb = "listen_port.sync",
    role = "admin",
    description = "Converge the announce or listen port on a target; `random_port` counts as drift. Idempotent; writes only on drift."
)]
async fn qbittorrent_listen_port_sync(
    args: ListenPortSyncArgs,
    ctx: &ToolCtx,
) -> Result<ListenPortSync> {
    require_admin("qbittorrent.listen_port.sync", ctx)?;
    let target = listen_port::target_port(args.port, args.port_file.as_deref())?;
    let ui = connect(args.name.as_deref()).await?;
    listen_port::sync(&ui, args.mode, target, args.dry_run).await
}
