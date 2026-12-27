#![allow(dead_code)]

use std::net::{Ipv4Addr, SocketAddr, TcpListener};
use std::path::Path;

use rookery::{AppState, config::Config};
use tempfile::TempDir;

pub fn config(data_dir: &Path) -> Config {
    Config {
        listen: SocketAddr::from((Ipv4Addr::LOCALHOST, 0)),
        data_dir: data_dir.to_owned(),
        tls_cert: None,
        tls_key: None,
    }
}

pub struct TestServer {
    pub dir: TempDir,
    pub address: SocketAddr,
    pub http: reqwest::Client,
    task: tokio::task::JoinHandle<()>,
}

impl TestServer {
    pub async fn start() -> TestServer {
        Self::start_in(tempfile::tempdir().unwrap()).await
    }

    async fn start_in(dir: TempDir) -> TestServer {
        let state = AppState::open(config(dir.path())).await.unwrap();
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let address = listener.local_addr().unwrap();
        let task = tokio::spawn(async move {
            rookery::serve(state, listener).await.unwrap();
        });
        let http = reqwest::Client::builder()
            .no_proxy()
            .tls_danger_accept_invalid_certs(true)
            .tls_info(true)
            .build()
            .unwrap();
        TestServer {
            dir,
            address,
            http,
            task,
        }
    }

    pub async fn restart(self) -> TestServer {
        self.task.abort();
        let _ = self.task.await;
        Self::start_in(self.dir).await
    }

    pub fn url(&self, path: &str) -> String {
        format!("https://{}{path}", self.address)
    }

    pub async fn get(&self, path: &str) -> reqwest::Response {
        self.http.get(self.url(path)).send().await.unwrap()
    }

    pub async fn certificate(&self) -> Vec<u8> {
        let response = self.get("/api/health").await;
        let info = response
            .extensions()
            .get::<reqwest::tls::TlsInfo>()
            .unwrap();
        info.peer_certificate().unwrap().to_vec()
    }
}
