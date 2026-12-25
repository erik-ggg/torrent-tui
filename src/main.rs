mod app;
mod config;
mod file_browser;
mod fsutil;
mod input;
mod store;
mod theme;
mod torrent;
mod ui;

use std::{path::PathBuf, sync::Arc};

use anyhow::{Context, Result};
use clap::Parser;
use librqbit::{Session, SessionOptions};

use crate::{config::Config, store::Store, torrent::Torrents};

/// Descarga torrents mostrando el progreso en una TUI (sin subida).
#[derive(Parser)]
#[command(version, about)]
struct Cli {
    /// Rutas a archivos .torrent o enlaces magnet: (opcional; también se pueden añadir desde la interfaz)
    sources: Vec<String>,

    /// Directorio de salida para esta ejecución (no se guarda en la configuración)
    #[arg(short, long)]
    output: Option<PathBuf>,
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();

    // Validamos las fuentes antes de tocar el disco o entrar en la TUI.
    let sources = cli
        .sources
        .iter()
        .map(|s| torrent::parse_source(s))
        .collect::<Result<Vec<_>>>()?;

    let config = Config::load()?;
    let download_dir = match &cli.output {
        Some(dir) => config::prepare_dir(&dir.to_string_lossy())?,
        None => config::prepare_dir(&config.download_dir.to_string_lossy())?,
    };

    // Antes de abrir la sesión: falla si ya hay otra instancia usando la misma lista.
    let store = config::data_dir().map(Store::open).transpose()?;
    let session = create_session(download_dir.clone()).await?;
    let mut torrents = Torrents::new(session, download_dir.clone(), store);
    // Primero los de la ejecución anterior; los repetidos por CLI se avisarán como duplicados.
    torrents.restore()?;
    for (source, label) in sources {
        torrents.add(source, label, download_dir.clone())?;
    }

    app::run(torrents, config, download_dir).await
}

/// Sesión solo de descarga: sin persistencia, sin API HTTP, sin subida.
async fn create_session(output: PathBuf) -> Result<Arc<Session>> {
    let mut opts = SessionOptions {
        // No guardar estado de sesión en disco.
        persistence: None,
        fastresume: false,
        // Sin socket de escucha: solo conexiones salientes.
        listen: None,
        // Feature `disable-upload`: no se anuncian piezas ni se atienden peticiones.
        disable_upload: true,
        ..Default::default()
    };
    // Tampoco guardar el estado del DHT.
    if let Some(dht) = opts.dht.as_mut() {
        dht.persistence = None;
    }
    // Cinturón y tirantes: limitar la subida al mínimo.
    opts.ratelimits.upload_bps = std::num::NonZeroU32::new(1);

    Session::new_with_opts(output, opts)
        .await
        .context("error creando la sesión")
}
