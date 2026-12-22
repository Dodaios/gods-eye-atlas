use anyhow::Context;
use atlas_core::{Atlas, Options};
use clap::Parser;
use rmcp::ServiceExt;
use std::path::PathBuf;

/// MCP server of God's Eye Atlas over standard input and output.
///
/// It reads the installation that the desktop app or `atlas serve` keeps up to date. All tools are
/// read-only.
#[derive(Parser)]
#[command(version)]
struct Args {
    /// Folder of the installation.
    #[arg(long, env = "ATLAS_DATA_DIR")]
    data_dir: Option<PathBuf>,
    /// The model behind this client runs on your own machines. Releases data that must not leave
    /// them.
    #[arg(long)]
    trusted_local_model: bool,
    /// Lets the client read research boards.
    #[arg(long)]
    share_boards: bool,
    /// Also fetches new data, if no other program does so already.
    #[arg(long)]
    refresh: bool,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    // Standard output belongs to the protocol.
    let filter = tracing_subscriber::EnvFilter::try_from_env("ATLAS_LOG").unwrap_or_else(|_| "warn,rmcp=error".into());
    tracing_subscriber::fmt().with_writer(std::io::stderr).with_env_filter(filter).init();
    let args = Args::parse();
    let dir = args.data_dir.unwrap_or_else(Atlas::default_data_dir);
    let atlas = Atlas::open(Options::new(&dir)).with_context(|| format!("the installation in {} cannot be opened", dir.display()))?;
    if args.refresh {
        let atlas = atlas.clone();
        tokio::spawn(async move { atlas.run(std::future::pending()).await });
    }
    let handler = atlas_mcp::AtlasMcp::for_operator(atlas, args.trusted_local_model, args.share_boards);
    handler.serve(rmcp::transport::stdio()).await?.waiting().await?;
    Ok(())
}
