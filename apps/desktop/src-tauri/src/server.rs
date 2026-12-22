use crate::secrets::Keyring;
use anyhow::{Context, ensure};
use atlas_api::Mode;
use atlas_core::{Atlas, Options};
use std::future::IntoFuture;
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tauri::Url;
use tokio::net::TcpListener;
use tokio::sync::watch;
use tokio::task::JoinHandle;
use uuid::Uuid;

/// The server inside the app. Only the window knows its token.
pub struct Server {
    /// Signs the window in and leads to the page.
    pub address: Url,
    stop: watch::Sender<bool>,
    schedule: JoinHandle<()>,
    server: JoinHandle<std::io::Result<()>>,
}

impl Server {
    pub async fn start(web_dir: PathBuf, port_file: &Path) -> anyhow::Result<Self> {
        ensure!(web_dir.join("index.html").is_file(), "the app is incomplete: {} is missing", web_dir.display());
        let dir = Atlas::default_data_dir();
        let atlas = Atlas::open(Options { secrets: Arc::new(Keyring::default()), ..Options::new(&dir) })
            .with_context(|| format!("the installation in {} cannot be opened", dir.display()))?;
        let listener = listen(port_file).await?;
        let token = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
        let address = Url::parse(&format!("http://{}/open?token={token}", listener.local_addr()?))?;
        tracing::info!("installation {}", dir.display());

        let (stop, stopped) = watch::channel(false);
        let wait = |mut s: watch::Receiver<bool>| async move { drop(s.wait_for(|s| *s).await) };
        let schedule = tokio::spawn({
            let (atlas, stopped) = (atlas.clone(), stopped.clone());
            async move { atlas.run(wait(stopped)).await }
        });
        let routes = atlas_mcp::http_routes(atlas.clone());
        let router = atlas_api::Server::new(atlas, Mode::Local { token: Some(token) }, Some(web_dir)).service(routes);
        let server = tokio::spawn(axum::serve(listener, router).with_graceful_shutdown(wait(stopped)).into_future());
        Ok(Server { address, stop, schedule, server })
    }

    pub async fn stop(self) {
        tracing::info!("stopping");
        let _ = self.stop.send(true);
        let _ = self.schedule.await;
        // Event streams may outlive the window for a moment.
        let _ = tokio::time::timeout(Duration::from_secs(2), self.server).await;
        tracing::info!("stopped");
    }
}

/// The first start picks a free port at random; later ones return to it, because the page keeps
/// saved views and settings in browser storage, which belongs to an address with its port.
async fn listen(port_file: &Path) -> anyhow::Result<TcpListener> {
    let any = || TcpListener::bind((Ipv4Addr::LOCALHOST, 0));
    let earlier = std::fs::read_to_string(port_file).ok().and_then(|s| s.trim().parse::<u16>().ok()).filter(|p| *p >= 1024);
    if let Some(port) = earlier {
        return match TcpListener::bind((Ipv4Addr::LOCALHOST, port)).await {
            Ok(l) => Ok(l),
            Err(e) => {
                tracing::warn!("port {port}: {e}. Saved views are back once it is free and the app has been started again.");
                Ok(any().await?)
            }
        };
    }
    let listener = any().await?;
    std::fs::write(port_file, listener.local_addr()?.port().to_string()).with_context(|| port_file.display().to_string())?;
    Ok(listener)
}
