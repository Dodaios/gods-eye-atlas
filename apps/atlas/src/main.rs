use anyhow::{Context, bail, ensure};
use atlas_api::{Mode, Server};
use atlas_core::domain::{Role, Scope};
use atlas_core::{Atlas, NewApiKey, NewUser, Options, Viewer};
use clap::{Parser, Subcommand};
use std::io::{IsTerminal, Read};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// God's Eye Atlas: a map of public data that runs on your own machine.
#[derive(Parser)]
#[command(version)]
struct Args {
    /// Folder of the installation.
    #[arg(long, global = true, env = "ATLAS_DATA_DIR")]
    data_dir: Option<PathBuf>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Starts the server with the web application.
    Serve {
        #[arg(long, env = "ATLAS_ADDR", default_value = "127.0.0.1:8787")]
        addr: SocketAddr,
        /// Address people use to reach a shared server, such as https://atlas.example.org. Switches
        /// on accounts; needed for every address that other computers can reach.
        #[arg(long, env = "ATLAS_PUBLIC_URL")]
        public_url: Option<String>,
        /// Folder with the built web application.
        #[arg(long, env = "ATLAS_WEB_DIR")]
        web_dir: Option<PathBuf>,
        /// Never contacts the network, whatever is set in the interface.
        #[arg(long, env = "ATLAS_OFFLINE")]
        offline: bool,
    },
    /// People who can sign in to a shared server.
    #[command(subcommand)]
    Users(Users),
    /// API keys.
    #[command(subcommand)]
    Keys(Keys),
    /// Lists data sources, or fetches one now.
    Sources {
        #[arg(long, value_name = "ID")]
        refresh: Option<String>,
    },
    /// Imports a file through an approved integration.
    Import { integration: String, file: PathBuf },
    /// Writes the data of the public website as static files.
    Publish { dir: PathBuf },
    /// Writes a consistent copy of the database, also while the server runs.
    Backup { file: Option<PathBuf> },
    /// Puts a backup in place. The server must be stopped; the previous database is kept.
    Restore { file: PathBuf },
    /// Prints the OpenAPI description.
    Openapi,
    /// Asks a running server whether it answers; for container health checks.
    Health {
        #[arg(long, env = "ATLAS_ADDR", default_value = "127.0.0.1:8787")]
        addr: SocketAddr,
    },
}

#[derive(Subcommand)]
enum Users {
    /// Adds a person. The password is read from standard input.
    Add {
        name: String,
        #[arg(long, default_value = "viewer", value_parser = named::<Role>)]
        role: Role,
    },
    /// Sets a password, read from standard input, and ends all sessions of that person.
    Password {
        name: String,
    },
    Remove {
        name: String,
    },
    List,
}

#[derive(Subcommand)]
enum Keys {
    /// Creates a key and prints its secret once.
    Create {
        name: String,
        #[arg(long = "scope", required = true, value_parser = named::<Scope>)]
        scopes: Vec<Scope>,
        /// Source the key may read; repeat for several.
        #[arg(long = "source")]
        sources: Vec<String>,
        #[arg(long)]
        expires_in_days: Option<u32>,
        #[arg(long, default_value_t = 60)]
        requests_per_minute: u32,
    },
    Revoke {
        id: String,
    },
    List,
}

const ACTOR: &str = "command line";

fn named<T: serde::de::DeserializeOwned>(s: &str) -> Result<T, String> {
    serde_json::from_value(s.into()).map_err(|e| e.to_string())
}

fn password() -> anyhow::Result<String> {
    if std::io::stdin().is_terminal() {
        eprintln!("Password (at least 12 characters, visible while typing), then Enter:");
    }
    let mut line = String::new();
    std::io::stdin().read_line(&mut line)?;
    Ok(line.trim_end_matches(['\r', '\n']).to_owned())
}

/// Next to the program (release archive, container) or in a source checkout.
fn find_web_dir() -> Option<PathBuf> {
    let beside = std::env::current_exe().ok().and_then(|p| Some(p.parent()?.join("web")));
    let candidates = beside.into_iter().chain([PathBuf::from("web"), PathBuf::from("apps/web/dist")]);
    candidates.into_iter().find(|d| d.join("index.html").is_file())
}

async fn stop_signal() {
    let interrupt = tokio::signal::ctrl_c();
    #[cfg(unix)]
    {
        let mut terminate = match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(s) => s,
            Err(e) => return tracing::error!("signals: {e}"),
        };
        tokio::select! { _ = interrupt => {}, _ = terminate.recv() => {} }
    }
    #[cfg(not(unix))]
    let _ = interrupt.await;
}

async fn serve(dir: &Path, addr: SocketAddr, public_url: Option<String>, web_dir: Option<PathBuf>, offline: bool) -> anyhow::Result<()> {
    let mode = match public_url {
        Some(u) => {
            ensure!(u.starts_with("https://") || u.starts_with("http://"), "the public address must start with https://");
            let on_this_machine = ["http://localhost", "http://127.0.0.1"].iter().any(|p| u.starts_with(p));
            if u.starts_with("http://") && !on_this_machine {
                tracing::warn!("{u} is not encrypted: passwords and keys can be read on the way. Put a proxy with HTTPS in front.");
            }
            Mode::SelfHosted { public_url: u.trim_end_matches('/').to_owned() }
        }
        None if addr.ip().is_loopback() => Mode::Local { token: None },
        None => bail!("{addr} can be reached by other computers, and without --public-url there are no accounts to protect it"),
    };
    let atlas = Atlas::open(Options { force_offline: offline, ..Options::new(dir) })?;
    if matches!(mode, Mode::SelfHosted { .. }) && atlas.users()?.is_empty() {
        tracing::warn!("nobody can sign in yet; add the first administrator with `atlas users add <name> --role admin`");
    }
    let web_dir = web_dir.or_else(find_web_dir);
    if web_dir.is_none() {
        tracing::warn!("the web application was not found; only the API is served");
    }
    let listener = tokio::net::TcpListener::bind(addr).await.with_context(|| format!("cannot listen on {addr}"))?;
    tracing::info!("installation {}", dir.display());
    tracing::info!("listening on http://{}", listener.local_addr()?);
    let (stop, stopped) = tokio::sync::watch::channel(false);
    let wait = |mut s: tokio::sync::watch::Receiver<bool>| async move { drop(s.wait_for(|s| *s).await) };
    let schedule = tokio::spawn({
        let (atlas, stopped) = (atlas.clone(), stopped.clone());
        async move { atlas.run(wait(stopped)).await }
    });
    let router = Server::new(atlas.clone(), mode, web_dir).service(atlas_mcp::http_routes(atlas));
    let server = tokio::spawn(axum::serve(listener, router).with_graceful_shutdown(wait(stopped)).into_future());
    stop_signal().await;
    tracing::info!("stopping");
    stop.send(true)?;
    schedule.await?;
    // Event streams stay open for as long as a page does; they are cut after a moment.
    let _ = tokio::time::timeout(Duration::from_secs(2), server).await;
    Ok(())
}

/// A plain HTTP request by hand spares the container a second program.
fn health(addr: SocketAddr) -> anyhow::Result<()> {
    use std::io::Write;
    let port = addr.port();
    let mut s = std::net::TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], port)), Duration::from_secs(3))?;
    s.set_read_timeout(Some(Duration::from_secs(3)))?;
    write!(s, "GET /api/v1/health HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n")?;
    let mut answer = String::new();
    s.read_to_string(&mut answer)?;
    ensure!(answer.starts_with("HTTP/1.1 200"), "{}", answer.lines().next().unwrap_or("no answer"));
    Ok(())
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let filter = tracing_subscriber::EnvFilter::try_from_env("ATLAS_LOG").unwrap_or_else(|_| "info".into());
    tracing_subscriber::fmt().with_writer(std::io::stderr).with_env_filter(filter).init();
    let args = Args::parse();
    let dir = args.data_dir.unwrap_or_else(Atlas::default_data_dir);
    let open = || Atlas::open(Options::new(&dir)).with_context(|| format!("the installation in {} cannot be opened", dir.display()));
    match args.command {
        Command::Serve { addr, public_url, web_dir, offline } => serve(&dir, addr, public_url, web_dir, offline).await?,
        Command::Users(Users::Add { name, role }) => {
            let u = open()?.create_user(NewUser { name, password: password()?, role }, ACTOR)?;
            println!("{} can sign in now.", u.name);
        }
        Command::Users(Users::Password { name }) => open()?.set_password(&name, &password()?, ACTOR)?,
        Command::Users(Users::Remove { name }) => {
            let atlas = open()?;
            let user = atlas.users()?.into_iter().find(|u| u.name == name).with_context(|| format!("{name} does not exist"))?;
            atlas.delete_user(&user.id, ACTOR)?;
        }
        Command::Users(Users::List) => {
            for u in open()?.users()? {
                let role = serde_json::to_value(u.role)?;
                println!("{}\t{}\tsince {}", u.name, role.as_str().unwrap_or_default(), u.created_at.format("%Y-%m-%d"));
            }
        }
        Command::Keys(Keys::Create { name, scopes, sources, expires_in_days, requests_per_minute }) => {
            let k = open()?.create_api_key(NewApiKey { name, scopes, source_ids: sources, requests_per_minute, expires_in_days }, ACTOR)?;
            eprintln!("Key {} created. The secret is shown only now:", k.item.id);
            println!("{}", k.secret);
        }
        Command::Keys(Keys::Revoke { id }) => drop(open()?.revoke_api_key(&id, ACTOR)?),
        Command::Keys(Keys::List) => {
            for k in open()?.api_keys()? {
                let state = if k.revoked_at.is_some() { "revoked" } else { "active" };
                println!("{}\t{}\t{}…\t{state}\t{} source(s)", k.id, k.name, k.prefix, k.source_ids.len());
            }
        }
        Command::Sources { refresh } => {
            let atlas = open()?;
            if let Some(id) = refresh {
                println!("{}", serde_json::to_string_pretty(&atlas.refresh(&id).await?)?);
            }
            for s in atlas.sources(&Viewer::OPERATOR)? {
                let error = s.status.last_error.map(|e| format!("\t{e}")).unwrap_or_default();
                println!(
                    "{}\t{}\t{} records{error}",
                    s.descriptor.id,
                    serde_json::to_value(s.status.state)?.as_str().unwrap_or_default(),
                    s.status.record_count
                );
            }
        }
        Command::Import { integration, file } => {
            let body = std::fs::read(&file).with_context(|| file.display().to_string())?;
            println!("{}", serde_json::to_string_pretty(&open()?.import_file(&integration, &body, ACTOR)?)?);
        }
        Command::Publish { dir } => println!("{}", serde_json::to_string_pretty(&open()?.publish(&dir)?)?),
        Command::Backup { file } => println!("{}", open()?.backup(file.as_deref(), ACTOR)?.display()),
        Command::Restore { file } => {
            atlas_core::storage::private_dir(&dir)?;
            let lock = std::fs::File::options().create(true).truncate(false).write(true).open(dir.join("atlas.lock"));
            if let Ok(l) = &lock {
                ensure!(l.try_lock().is_ok(), "the server is running; stop it first");
            }
            let r = atlas_core::storage::restore(&file, &dir.join("atlas.db"))?;
            println!("Restored into {}. Everybody has to sign in again.", dir.display());
            if r.same_installation {
                println!("Accounts, approvals and settings that changed since the backup stay as they are now.");
            } else {
                println!(
                    "Nothing could be compared with this installation: the accounts of the backup are back, also those deleted since. Check them."
                );
            }
            if let Some(why) = &r.replaced_was_damaged {
                println!("The database that was here before is damaged: {why}");
            }
            if r.keys_ended > 0 {
                println!("{} API key(s) ended, because nothing shows that they are still meant to work. Create new ones.", r.keys_ended);
            }
            if r.missions_paused > 0 {
                println!("{} mission(s) are paused until somebody resumes them.", r.missions_paused);
            }
            if let Some(kept) = r.kept {
                println!("The previous database is kept as {}.", kept.display());
            }
        }
        Command::Openapi => println!("{}", serde_json::to_string_pretty(&atlas_api::openapi())?),
        Command::Health { addr } => health(addr)?,
    }
    Ok(())
}
