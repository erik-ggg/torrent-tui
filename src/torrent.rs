use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

use anyhow::{Context, Result, bail};
use librqbit::{
    AddTorrent, AddTorrentOptions, AddTorrentResponse, ManagedTorrent, Session, TorrentStatsState,
};

use crate::store::{self, Completed, CompletedFile, Entry, Store};

/// Estado de alto nivel mostrado en la UI.
#[derive(Clone, Debug, PartialEq)]
pub enum State {
    FetchingMetadata,
    Checking,
    Downloading,
    Completed,
    Paused,
    Error(String),
}

#[derive(Clone, Debug)]
pub struct FileSnapshot {
    pub name: String,
    pub size: u64,
    pub downloaded: u64,
}

/// Datos planos que consume la UI.
#[derive(Clone, Debug)]
pub struct Snapshot {
    /// Nombre real del torrent (cuando ya se conocen los metadatos).
    pub name: Option<String>,
    pub output: String,
    pub state: State,
    pub total: u64,
    pub downloaded: u64,
    /// Bytes por segundo.
    pub speed: f64,
    pub eta: Option<Duration>,
    pub peers: u32,
    pub files: Vec<FileSnapshot>,
}

impl Snapshot {
    pub fn progress(&self) -> f64 {
        if self.total == 0 {
            0.0
        } else {
            (self.downloaded as f64 / self.total as f64).clamp(0.0, 1.0)
        }
    }
}

/// Comprueba que el texto pegado es un enlace magnet y lo devuelve sin espacios sobrantes.
pub fn validate_magnet(input: &str) -> Result<&str, &'static str> {
    let s = input.trim();
    if s.starts_with("magnet:") && s.len() > "magnet:".len() {
        Ok(s)
    } else {
        Err("el enlace debe empezar por \"magnet:\"")
    }
}

/// Interpreta el argumento como ruta a .torrent o enlace magnet.
pub fn parse_source(arg: &str) -> Result<(AddTorrent<'static>, String)> {
    if arg.starts_with("magnet:") {
        let source = AddTorrent::from_url(arg.to_string());
        return Ok((source, magnet_label(arg)));
    }
    let path = Path::new(arg);
    if !path.is_file() {
        bail!("'{arg}' no es un enlace magnet ni un archivo .torrent existente");
    }
    from_file(path)
}

/// Lee un archivo .torrent y devuelve también un nombre provisional para la lista.
pub fn from_file(path: &Path) -> Result<(AddTorrent<'static>, String)> {
    let bytes =
        std::fs::read(path).with_context(|| format!("no se pudo leer {}", path.display()))?;
    let label = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string());
    Ok((AddTorrent::from_bytes(bytes), label))
}

/// Nombre provisional de un magnet: el parámetro `dn` si existe, o el propio enlace.
fn magnet_label(magnet: &str) -> String {
    magnet
        .split_once('?')
        .and_then(|(_, q)| q.split('&').find_map(|kv| kv.strip_prefix("dn=")))
        .map(percent_decode)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| magnet.to_string())
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < bytes.len()
                && bytes[i + 1].is_ascii_hexdigit()
                && bytes[i + 2].is_ascii_hexdigit() =>
            {
                out.push(u8::from_str_radix(&s[i + 1..i + 3], 16).unwrap());
                i += 2;
            }
            b => out.push(b),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Resultado de añadir el torrent (en un magnet puede tardar en resolver los metadatos).
enum Added {
    Pending,
    Ready(Arc<ManagedTorrent>),
    /// La sesión ya gestionaba este torrent (lleva su nombre).
    Duplicate(String),
    Failed(String),
    /// La fila se eliminó antes de terminar de añadirlo.
    Cancelled,
}

/// Un torrent de la lista: fila de la tabla más su estado en la sesión.
pub struct Torrent {
    /// Identificador en la lista guardada.
    id: String,
    /// Nombre provisional mientras no hay metadatos.
    label: String,
    /// Carpeta de descarga elegida al añadirlo.
    dir: PathBuf,
    /// Enlace magnet de origen (si no, hay una copia del .torrent en el almacén).
    magnet: Option<String>,
    /// Si el usuario lo dejó en pausa (se respeta al volver a abrir la app).
    paused: bool,
    added: Arc<Mutex<Added>>,
    /// Última instantánea; tras completarse se conserva la final.
    pub snapshot: Snapshot,
    /// Verdadero una vez que hemos sacado el torrent de la sesión.
    finished: bool,
}

/// Qué ha pasado al actualizar un torrent.
enum Poll {
    Active,
    Duplicate(String),
    Completed(Arc<ManagedTorrent>),
}

/// Añade el torrent a la sesión en la carpeta `dir`, conservando la subcarpeta que
/// librqbit usa para torrents de varios archivos.
async fn add(
    session: &Arc<Session>,
    root: &Path,
    source: AddTorrent<'static>,
    dir: &Path,
    paused: bool,
) -> Result<AddTorrentResponse> {
    // Primero solo listamos: resuelve los metadatos (magnet) y nos da la subcarpeta por defecto.
    let listed = session
        .add_torrent(
            source,
            Some(AddTorrentOptions {
                list_only: true,
                ..Default::default()
            }),
        )
        .await?;
    let AddTorrentResponse::ListOnly(info) = listed else {
        bail!("respuesta inesperada al leer los metadatos");
    };
    let sub = info
        .output_folder
        .strip_prefix(root)
        .unwrap_or(Path::new(""));
    let opts = AddTorrentOptions {
        overwrite: true,
        output_folder: Some(dir.join(sub).to_string_lossy().into_owned()),
        initial_peers: Some(info.seen_peers),
        paused,
        ..Default::default()
    };
    // Reutilizamos los bytes del .torrent para no resolver el magnet dos veces.
    session
        .add_torrent(AddTorrent::from_bytes(info.torrent_bytes), Some(opts))
        .await
}

impl Torrent {
    fn poll(&mut self) -> Poll {
        let handle = match &*self.added.lock().unwrap() {
            Added::Ready(h) => h.clone(),
            Added::Duplicate(name) => return Poll::Duplicate(name.clone()),
            Added::Failed(msg) => {
                self.snapshot.state = State::Error(msg.clone());
                return Poll::Active;
            }
            Added::Pending | Added::Cancelled => return Poll::Active,
        };
        self.snapshot = self.build_snapshot(&handle);
        if self.snapshot.state == State::Completed {
            self.snapshot.speed = 0.0;
            self.snapshot.eta = None;
            return Poll::Completed(handle);
        }
        Poll::Active
    }

    fn build_snapshot(&self, handle: &ManagedTorrent) -> Snapshot {
        let mut snap = Snapshot {
            name: handle.name(),
            output: handle.output_folder().display().to_string(),
            state: State::FetchingMetadata,
            total: 0,
            downloaded: 0,
            speed: 0.0,
            eta: None,
            peers: 0,
            files: Vec::new(),
        };

        let stats = handle.stats();
        snap.total = stats.total_bytes;
        snap.downloaded = stats.progress_bytes;
        snap.state = match (&stats.state, &stats.error) {
            (_, Some(e)) => State::Error(e.clone()),
            (TorrentStatsState::Error, None) => State::Error("error desconocido".into()),
            (_, None) if stats.finished => State::Completed,
            (TorrentStatsState::Initializing { .. }, _) => State::Checking,
            (TorrentStatsState::Live, _) => State::Downloading,
            (TorrentStatsState::Paused, _) => State::Paused,
        };
        if let Some(live) = &stats.live {
            snap.speed = live.download_speed.as_bytes() as f64;
            snap.eta = (snap.speed > 0.0).then(|| {
                Duration::from_secs_f64(
                    stats.total_bytes.saturating_sub(stats.progress_bytes) as f64 / snap.speed,
                )
            });
            snap.peers = live.snapshot.peer_stats.live;
        }

        let _ = handle.with_metadata(|meta| {
            snap.files = meta
                .info
                .iter_file_details()
                .enumerate()
                .map(|(i, f)| FileSnapshot {
                    name: f.filename.to_string(),
                    size: f.len,
                    downloaded: stats.file_progress.get(i).copied().unwrap_or(0),
                })
                .collect();
        });
        snap
    }

    fn handle(&self) -> Option<Arc<ManagedTorrent>> {
        match &*self.added.lock().unwrap() {
            Added::Ready(h) => Some(h.clone()),
            _ => None,
        }
    }

    /// Nombre a mostrar en la tabla: el real o, mientras tanto, el provisional.
    pub fn display_name(&self) -> &str {
        self.snapshot.name.as_deref().unwrap_or(&self.label)
    }

    fn entry(&self) -> Entry {
        let s = &self.snapshot;
        Entry {
            id: self.id.clone(),
            label: self.label.clone(),
            dir: self.dir.clone(),
            paused: self.paused,
            magnet: self.magnet.clone(),
            completed: self.finished.then(|| Completed {
                name: s.name.clone(),
                output: s.output.clone(),
                total: s.total,
                files: s
                    .files
                    .iter()
                    .map(|f| CompletedFile {
                        name: f.name.clone(),
                        size: f.size,
                    })
                    .collect(),
            }),
        }
    }
}

fn empty_snapshot(dir: &Path) -> Snapshot {
    Snapshot {
        name: None,
        output: dir.display().to_string(),
        state: State::FetchingMetadata,
        total: 0,
        downloaded: 0,
        speed: 0.0,
        eta: None,
        peers: 0,
        files: Vec::new(),
    }
}

/// Instantánea de un torrent ya completado en una ejecución anterior.
fn completed_snapshot(c: Completed) -> Snapshot {
    Snapshot {
        name: c.name,
        output: c.output,
        state: State::Completed,
        total: c.total,
        downloaded: c.total,
        speed: 0.0,
        eta: None,
        peers: 0,
        files: c
            .files
            .into_iter()
            .map(|f| FileSnapshot {
                name: f.name,
                size: f.size,
                downloaded: f.size,
            })
            .collect(),
    }
}

/// Lista de torrents sobre una única sesión de librqbit.
pub struct Torrents {
    session: Arc<Session>,
    /// Carpeta por defecto de la sesión (referencia para calcular subcarpetas).
    root: PathBuf,
    /// Dónde se guarda la lista entre ejecuciones (None: no se guarda).
    store: Option<Store>,
    pub items: Vec<Torrent>,
}

impl Torrents {
    pub fn new(session: Arc<Session>, root: PathBuf, store: Option<Store>) -> Self {
        Self {
            session,
            root,
            store,
            items: Vec::new(),
        }
    }

    /// Recupera los torrents de ejecuciones anteriores. Los pendientes vuelven a la sesión
    /// (librqbit comprueba lo ya descargado y continúa); los completados solo se muestran.
    pub fn restore(&mut self) -> Result<()> {
        let Some(store) = &self.store else {
            return Ok(());
        };
        // Leemos todo antes de añadir: `spawn` necesita `&mut self`.
        let loaded: Vec<_> = store
            .load()?
            .into_iter()
            .map(|entry| {
                let source = match (&entry.completed, &entry.magnet) {
                    (Some(_), _) => None,
                    (None, Some(m)) => Some(Ok(AddTorrent::from_url(m.clone()))),
                    (None, None) => Some(store.read_torrent(&entry.id).map(AddTorrent::from_bytes)),
                };
                (entry, source)
            })
            .collect();
        for (entry, source) in loaded {
            let Some(source) = source else {
                let completed = entry
                    .completed
                    .expect("solo los completados no tienen fuente");
                self.items.push(Torrent {
                    id: entry.id,
                    label: entry.label,
                    dir: entry.dir,
                    magnet: entry.magnet,
                    paused: false,
                    added: Arc::new(Mutex::new(Added::Pending)),
                    snapshot: completed_snapshot(completed),
                    finished: true,
                });
                continue;
            };
            match source {
                Ok(source) => self.spawn(
                    source,
                    entry.id,
                    entry.label,
                    entry.dir,
                    entry.magnet,
                    entry.paused,
                ),
                // Sin la copia del .torrent no podemos continuar: se muestra el error en su fila.
                Err(e) => {
                    let mut snapshot = empty_snapshot(&entry.dir);
                    snapshot.state = State::Error(format!("{e:#}"));
                    self.items.push(Torrent {
                        id: entry.id,
                        label: entry.label,
                        dir: entry.dir,
                        magnet: None,
                        paused: entry.paused,
                        added: Arc::new(Mutex::new(Added::Failed(format!("{e:#}")))),
                        snapshot,
                        finished: false,
                    });
                }
            }
        }
        Ok(())
    }

    /// Añade un torrent nuevo y lo guarda en la lista persistente.
    pub fn add(&mut self, source: AddTorrent<'static>, label: String, dir: PathBuf) -> Result<()> {
        let id = store::new_id();
        let magnet = match &source {
            AddTorrent::Url(url) => Some(url.to_string()),
            AddTorrent::TorrentFileBytes(bytes) => {
                if let Some(store) = &self.store {
                    store.write_torrent(&id, bytes)?;
                }
                None
            }
        };
        self.spawn(source, id, label, dir, magnet, false);
        self.save()
    }

    /// Lanza la adición en segundo plano para que la UI pueda mostrar "obteniendo metadatos".
    fn spawn(
        &mut self,
        source: AddTorrent<'static>,
        id: String,
        label: String,
        dir: PathBuf,
        magnet: Option<String>,
        paused: bool,
    ) {
        let added = Arc::new(Mutex::new(Added::Pending));
        tokio::spawn({
            let session = self.session.clone();
            let root = self.root.clone();
            let added = added.clone();
            let dir = dir.clone();
            async move {
                let result = match add(&session, &root, source, &dir, paused).await {
                    Ok(AddTorrentResponse::Added(_, h)) => Added::Ready(h),
                    Ok(AddTorrentResponse::AlreadyManaged(_, h)) => {
                        Added::Duplicate(h.name().unwrap_or_else(|| "(sin nombre)".into()))
                    }
                    Ok(AddTorrentResponse::ListOnly(_)) => {
                        Added::Failed("no se pudo añadir el torrent".into())
                    }
                    Err(e) => Added::Failed(format!("{e:#}")),
                };
                // Si mientras tanto se eliminó la fila, lo sacamos de la sesión.
                let orphan = {
                    let mut guard = added.lock().unwrap();
                    if matches!(*guard, Added::Cancelled) {
                        match result {
                            Added::Ready(h) => Some(h),
                            _ => None,
                        }
                    } else {
                        *guard = result;
                        None
                    }
                };
                if let Some(h) = orphan {
                    let _ = session.delete(h.id().into(), false).await;
                }
            }
        });
        let snapshot = empty_snapshot(&dir);
        self.items.push(Torrent {
            id,
            label,
            dir,
            magnet,
            paused,
            added,
            snapshot,
            finished: false,
        });
    }

    /// Guarda la lista actual en disco.
    fn save(&self) -> Result<()> {
        match &self.store {
            Some(store) => store.save(&self.items.iter().map(Torrent::entry).collect::<Vec<_>>()),
            None => Ok(()),
        }
    }

    fn forget_torrent_file(&self, id: &str) {
        if let Some(store) = &self.store {
            store.remove_torrent(id);
        }
    }

    /// Actualiza las instantáneas, retira de la sesión los torrents completados (sin seeding)
    /// y devuelve avisos para mostrar al usuario.
    pub async fn refresh(&mut self) -> Vec<String> {
        let mut notices = Vec::new();
        let mut changed = false;
        let mut i = 0;
        while i < self.items.len() {
            let item = &mut self.items[i];
            if item.finished {
                i += 1;
                continue;
            }
            match item.poll() {
                Poll::Active => {}
                Poll::Duplicate(name) => {
                    notices.push(format!("Ya estaba en la lista: {name}"));
                    let dup = self.items.remove(i);
                    self.forget_torrent_file(&dup.id);
                    changed = true;
                    continue;
                }
                Poll::Completed(handle) => {
                    item.finished = true;
                    if let Err(e) = self.session.delete(handle.id().into(), false).await {
                        item.snapshot.state =
                            State::Error(format!("error al detener el torrent: {e:#}"));
                    }
                    // Ya no hace falta la copia del .torrent: queda solo el resumen.
                    let id = item.id.clone();
                    self.forget_torrent_file(&id);
                    changed = true;
                }
            }
            i += 1;
        }
        if changed && let Err(e) = self.save() {
            notices.push(format!("No se pudo guardar la lista: {e:#}"));
        }
        notices
    }

    /// Pausa o reanuda el torrent `idx`.
    pub async fn toggle_pause(&mut self, idx: usize) -> Result<()> {
        let Some(item) = self.items.get(idx) else {
            return Ok(());
        };
        let Some(handle) = item.handle().filter(|_| !item.finished) else {
            return Ok(());
        };
        let paused = match item.snapshot.state {
            State::Paused => {
                self.session.unpause(&handle).await?;
                false
            }
            State::Downloading => {
                self.session.pause(&handle).await?;
                true
            }
            _ => return Ok(()),
        };
        self.items[idx].paused = paused;
        self.save()
    }

    /// Quita el torrent de la lista y de la sesión (sin borrar archivos).
    pub async fn remove(&mut self, idx: usize) -> Result<()> {
        if idx >= self.items.len() {
            return Ok(());
        }
        let item = self.items.remove(idx);
        self.forget_torrent_file(&item.id);
        self.save()?;
        if item.finished {
            return Ok(());
        }
        // Si aún se está añadiendo, lo marcamos para que la tarea lo saque de la sesión.
        let ready = {
            let mut added = item.added.lock().unwrap();
            match &*added {
                Added::Pending => {
                    *added = Added::Cancelled;
                    None
                }
                Added::Ready(h) => Some(h.id()),
                _ => None,
            }
        };
        if let Some(id) = ready {
            self.session.delete(id.into(), false).await?;
        }
        Ok(())
    }

    /// Velocidad de descarga total en bytes por segundo.
    pub fn total_speed(&self) -> f64 {
        self.items.iter().map(|t| t.snapshot.speed).sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn magnet_validation() {
        assert_eq!(
            validate_magnet("  magnet:?xt=urn:btih:abc \n"),
            Ok("magnet:?xt=urn:btih:abc")
        );
        assert!(validate_magnet("http://x").is_err());
        assert!(validate_magnet("magnet:").is_err());
        assert!(validate_magnet("").is_err());
    }

    #[test]
    fn labels() {
        assert_eq!(
            magnet_label("magnet:?xt=urn:btih:abc&dn=Big+Buck%20Bunny"),
            "Big Buck Bunny"
        );
        assert_eq!(
            magnet_label("magnet:?xt=urn:btih:abc"),
            "magnet:?xt=urn:btih:abc"
        );
    }
}
