#![allow(clippy::disallowed_types)]

pub mod download;
pub mod instance;
pub mod listen_port;
pub mod tools;

use plugin_toolkit::service::{Runtime, ServiceBackend};

#[derive(Debug, Clone)]
pub struct QbittorrentBackend {
    provider: &'static str,
}

impl QbittorrentBackend {
    pub fn new(provider: &'static str) -> Self {
        Self { provider }
    }
}

impl ServiceBackend for QbittorrentBackend {
    fn provider(&self) -> &str {
        self.provider
    }

    fn runtimes(&self) -> Vec<Runtime> {
        vec![Runtime::Docker, Runtime::Podman, Runtime::Lxc, Runtime::Vm]
    }

    fn default_port(&self) -> u16 {
        8080
    }

    fn data_paths(&self) -> Vec<String> {
        vec!["/config".to_string()]
    }
}
