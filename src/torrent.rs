use std::{
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};

use anyhow::{Context, Result, bail};
use librqbit::{
    AddTorrent, AddTorrentOptions, AddTorrentResponse, ManagedTorrent, Session, TorrentStatsState,
    api::TorrentIdOrHash,
};
use tokio::sync::Notify;

use crate::store::{self, Completed, CompletedFile, Entry, Store};

/// Estado de alto nivel mostrado en la UI.
#[derive(Clone, Debug, PartialEq)]
pub enum State {
    FetchingMetadata,
    /// Ya hay archivos con esos nombres y no son de este torrent (o no nos consta).
    Conflict {
        count: usize,
        first: String,
    },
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
    /// Hay archivos en disco que se sobrescribirían: espera la decisión del usuario.
    Conflict(Box<Resolved>),
    Ready(Arc<ManagedTorrent>),
    /// La sesión ya gestionaba este torrent (lleva su nombre).
    Duplicate(String),
    Failed(String),
    /// La fila se eliminó antes de terminar de añadirlo.
    Cancelled,
}

/// Torrent con los metadatos resueltos, listo para entrar en la sesión.
struct Resolved {
    info_hash: TorrentIdOrHash,
    name: Option<String>,
    /// Bytes del .torrent, para no resolver el magnet dos veces.
    source: AddTorrent<'static>,
    seen_peers: Vec<SocketAddr>,
    /// Carpeta final, incluida la subcarpeta de los torrents de varios archivos.
    output: PathBuf,
    /// Archivos del torrent que ya existen en `output`.
    existing: Vec<PathBuf>,
}

/// Punto de encuentro entre la fila de la lista y la tarea que añade el torrent.
struct Slot {
    added: Mutex<Added>,
    /// Interrumpe la búsqueda de metadatos cuando se quita la fila.
    cancel: Notify,
}

impl Slot {
    fn new(added: Added) -> Arc<Self> {
        Arc::new(Self {
            added: Mutex::new(added),
            cancel: Notify::new(),
        })
    }

    fn lock(&self) -> MutexGuard<'_, Added> {
        self.added.lock().unwrap()
    }

    /// Guarda el resultado, o lo devuelve si la fila se quitó mientras tanto.
    fn set(&self, new: Added) -> Option<Added> {
        let mut added = self.lock();
        if matches!(*added, Added::Cancelled) {
            Some(new)
        } else {
            *added = new;
            None
        }
    }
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
    /// Ya entró en la sesión alguna vez: los archivos de su carpeta son suyos.
    started: bool,
    slot: Arc<Slot>,
    /// Si ya se preguntó al usuario qué hacer con los archivos existentes.
    pub conflict_asked: bool,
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

/// Resuelve los metadatos y comprueba qué archivos del torrent ya existen en `dir`,
/// conservando la subcarpeta que librqbit usa para torrents de varios archivos.
async fn resolve(
    session: &Arc<Session>,
    root: &Path,
    source: AddTorrent<'static>,
    dir: &Path,
) -> Result<Resolved> {
    // Solo listamos: resuelve los metadatos (magnet) y nos da la subcarpeta por defecto.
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
    let output = dir.join(sub);
    let files: Vec<PathBuf> = info
        .info
        .iter_file_details()
        // Los archivos de relleno nunca se escriben en disco.
        .filter(|f| !f.attrs().padding)
        .map(|f| f.filename.to_pathbuf())
        .collect();
    let existing = tokio::task::spawn_blocking({
        let output = output.clone();
        move || {
            files
                .into_iter()
                // `symlink_metadata` detecta también los enlaces rotos.
                .filter(|f| output.join(f).symlink_metadata().is_ok())
                .collect()
        }
    })
    .await?;
    Ok(Resolved {
        info_hash: TorrentIdOrHash::Hash(info.info_hash),
        name: info.info.name().map(|n| n.into_owned()),
        source: AddTorrent::from_bytes(info.torrent_bytes),
        seen_peers: info.seen_peers,
        output,
        existing,
    })
}

/// Mete el torrent en la sesión. Sin `overwrite`, librqbit falla si algún archivo ya existe.
async fn start(
    session: Arc<Session>,
    slot: Arc<Slot>,
    torrent: Resolved,
    overwrite: bool,
    paused: bool,
) {
    if matches!(*slot.lock(), Added::Cancelled) {
        return;
    }
    let opts = AddTorrentOptions {
        overwrite,
        output_folder: Some(torrent.output.to_string_lossy().into_owned()),
        initial_peers: Some(torrent.seen_peers),
        paused,
        ..Default::default()
    };
    let result = match session.add_torrent(torrent.source, Some(opts)).await {
        Ok(AddTorrentResponse::Added(_, h)) => Added::Ready(h),
        Ok(AddTorrentResponse::AlreadyManaged(_, h)) => Added::Duplicate(name_of(&h)),
        Ok(AddTorrentResponse::ListOnly(_)) => Added::Failed("no se pudo añadir el torrent".into()),
        Err(e) => Added::Failed(format!("{e:#}")),
    };
    // Si mientras tanto se quitó la fila, lo sacamos de la sesión.
    if let Some(Added::Ready(h)) = slot.set(result) {
        let _ = session.delete(h.id().into(), false).await;
    }
}

fn name_of(handle: &ManagedTorrent) -> String {
    handle.name().unwrap_or_else(|| "(sin nombre)".into())
}

impl Torrent {
    fn poll(&mut self) -> Poll {
        let handle = match &*self.slot.lock() {
            Added::Ready(h) => h.clone(),
            Added::Conflict(r) => {
                if !matches!(self.snapshot.state, State::Conflict { .. }) {
                    self.snapshot.name.clone_from(&r.name);
                    self.snapshot.output = r.output.display().to_string();
                    self.snapshot.state = State::Conflict {
                        count: r.existing.len(),
                        first: r
                            .existing
                            .first()
                            .map(|f| f.display().to_string())
                            .unwrap_or_default(),
                    };
                }
                return Poll::Active;
            }
            Added::Duplicate(name) => return Poll::Duplicate(name.clone()),
            Added::Failed(msg) => {
                self.snapshot.state = State::Error(msg.clone());
                return Poll::Active;
            }
            Added::Pending | Added::Cancelled => return Poll::Active,
        };
        self.started = true;
        self.snapshot = self.build_snapshot(&handle);
        if self.snapshot.state == State::Completed {
            self.snapshot.speed = 0.0;
            self.snapshot.eta = None;
            return Poll::Completed(handle);
        }
        Poll::Active
    }

    fn build_snapshot(&mut self, handle: &ManagedTorrent) -> Snapshot {
        let mut snap = Snapshot {
            name: handle.name(),
            output: handle.output_folder().display().to_string(),
            state: State::FetchingMetadata,
            total: 0,
            downloaded: 0,
            speed: 0.0,
            eta: None,
            peers: 0,
            // Nombres y tamaños no cambian: se reutilizan en lugar de copiarlos cada vez.
            files: std::mem::take(&mut self.snapshot.files),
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

        if snap.files.is_empty() {
            let _ = handle.with_metadata(|meta| {
                snap.files = meta
                    .info
                    .iter_file_details()
                    .map(|f| FileSnapshot {
                        name: f.filename.to_string(),
                        size: f.len,
                        downloaded: 0,
                    })
                    .collect();
            });
        }
        for (file, downloaded) in snap.files.iter_mut().zip(&stats.file_progress) {
            file.downloaded = *downloaded;
        }
        snap
    }

    fn handle(&self) -> Option<Arc<ManagedTorrent>> {
        match &*self.slot.lock() {
            Added::Ready(h) => Some(h.clone()),
            _ => None,
        }
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn has_conflict(&self) -> bool {
        matches!(self.snapshot.state, State::Conflict { .. })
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
            started: self.started,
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
                    started: true,
                    slot: Slot::new(Added::Pending),
                    conflict_asked: false,
                    snapshot: completed_snapshot(completed),
                    finished: true,
                });
                continue;
            };
            match source {
                Ok(source) => self.spawn(source, entry),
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
                        started: entry.started,
                        slot: Slot::new(Added::Failed(format!("{e:#}"))),
                        conflict_asked: false,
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
        self.spawn(
            source,
            Entry {
                id,
                label,
                dir,
                paused: false,
                started: false,
                magnet,
                completed: None,
            },
        );
        self.save()
    }

    /// Lanza la adición en segundo plano para que la UI pueda mostrar "obteniendo metadatos".
    fn spawn(&mut self, source: AddTorrent<'static>, entry: Entry) {
        let slot = Slot::new(Added::Pending);
        tokio::spawn({
            let session = self.session.clone();
            let root = self.root.clone();
            let slot = slot.clone();
            let dir = entry.dir.clone();
            let (started, paused) = (entry.started, entry.paused);
            async move {
                // Un magnet sin peers puede no resolverse nunca: al quitarlo dejamos de buscar.
                let resolved = tokio::select! {
                    r = resolve(&session, &root, source, &dir) => r,
                    () = slot.cancel.notified() => return,
                };
                let torrent = match resolved {
                    Ok(t) => t,
                    Err(e) => {
                        slot.set(Added::Failed(format!("{e:#}")));
                        return;
                    }
                };
                // Antes que los conflictos: los archivos de un duplicado siempre existen.
                if let Some(h) = session.get(torrent.info_hash) {
                    slot.set(Added::Duplicate(name_of(&h)));
                } else if !started && !torrent.existing.is_empty() {
                    slot.set(Added::Conflict(Box::new(torrent)));
                } else {
                    start(session, slot, torrent, started, paused).await;
                }
            }
        });
        self.items.push(Torrent {
            snapshot: empty_snapshot(&entry.dir),
            id: entry.id,
            label: entry.label,
            dir: entry.dir,
            magnet: entry.magnet,
            paused: entry.paused,
            started: entry.started,
            slot,
            conflict_asked: false,
            finished: false,
        });
    }

    /// El usuario acepta usar los archivos que ya existen: se conserva lo que coincida con el
    /// torrent y se sobrescribe el resto.
    pub fn accept_existing(&mut self, idx: usize) {
        let Some(item) = self.items.get_mut(idx) else {
            return;
        };
        let torrent = {
            let mut added = item.slot.lock();
            match std::mem::replace(&mut *added, Added::Pending) {
                Added::Conflict(t) => *t,
                other => {
                    *added = other;
                    return;
                }
            }
        };
        item.snapshot.state = State::Checking;
        tokio::spawn(start(
            self.session.clone(),
            item.slot.clone(),
            torrent,
            true,
            item.paused,
        ));
    }

    /// Verdadero si algún torrent puede cambiar sin intervención del usuario.
    pub fn is_active(&self) -> bool {
        self.items.iter().any(|t| !t.finished)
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
        // Copias de .torrent que sobran; se borran solo cuando la lista ya está guardada.
        let mut obsolete = Vec::new();
        let mut i = 0;
        while i < self.items.len() {
            let item = &mut self.items[i];
            if item.finished {
                i += 1;
                continue;
            }
            let was_started = item.started;
            let poll = item.poll();
            changed |= item.started != was_started;
            match poll {
                Poll::Active => {}
                Poll::Duplicate(name) => {
                    notices.push(format!("Ya estaba en la lista: {name}"));
                    let dup = self.items.remove(i);
                    obsolete.push(dup.id);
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
                    obsolete.push(item.id.clone());
                    changed = true;
                }
            }
            i += 1;
        }
        if changed {
            match self.save() {
                Ok(()) => obsolete.iter().for_each(|id| self.forget_torrent_file(id)),
                Err(e) => notices.push(format!("No se pudo guardar la lista: {e:#}")),
            }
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
        // Primero la lista: si no se puede guardar, la copia del .torrent sigue haciendo falta.
        // En cualquier caso hay que sacarlo de la sesión, o seguiría descargando sin verse.
        let saved = self.save();
        if saved.is_ok() {
            self.forget_torrent_file(&item.id);
        }
        if !item.finished {
            // Si aún se está añadiendo, la tarea se detiene o lo saca ella de la sesión.
            let previous = std::mem::replace(&mut *item.slot.lock(), Added::Cancelled);
            item.slot.cancel.notify_one();
            if let Added::Ready(h) = previous {
                self.session.delete(h.id().into(), false).await?;
            }
        }
        saved
    }

    /// Velocidad de descarga total en bytes por segundo.
    pub fn total_speed(&self) -> f64 {
        self.items.iter().map(|t| t.snapshot.speed).sum()
    }
}

/// Utilidades para probar con sesiones reales de librqbit, pero sin red.
#[cfg(test)]
pub mod testutil {
    use librqbit::{CreateTorrentOptions, SessionOptions, spawn_utils::BlockingSpawner};

    use super::*;

    pub async fn session(dir: &Path, trackers: bool) -> Arc<Session> {
        let opts = SessionOptions {
            dht: None,
            listen: None,
            disable_trackers: !trackers,
            disable_local_service_discovery: true,
            disable_upload: true,
            ..Default::default()
        };
        Session::new_with_opts(dir.to_path_buf(), opts)
            .await
            .unwrap()
    }

    /// Un .torrent de un solo archivo con ese nombre y contenido.
    pub async fn torrent_of(name: &str, content: &[u8]) -> AddTorrent<'static> {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join(name);
        std::fs::write(&path, content).unwrap();
        let created = librqbit::create_torrent(
            &path,
            CreateTorrentOptions::default(),
            &BlockingSpawner::new(1),
        )
        .await
        .unwrap();
        AddTorrent::from_bytes(created.as_bytes().unwrap())
    }

    /// Lista vacía que descarga en `<base>/dl` y guarda sus datos en `<base>/datos`.
    pub async fn torrents(base: &Path) -> Torrents {
        let dl = base.join("dl");
        std::fs::create_dir_all(&dl).unwrap();
        let store = Store::open(base.join("datos")).unwrap();
        Torrents::new(session(&dl, false).await, dl, Some(store))
    }

    /// Actualiza la lista hasta que se cumpla la condición y devuelve los avisos.
    pub async fn wait_until(t: &mut Torrents, done: impl Fn(&Torrents) -> bool) -> Vec<String> {
        let mut notices = Vec::new();
        for _ in 0..400 {
            notices.extend(t.refresh().await);
            if done(t) {
                return notices;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        let states: Vec<_> = t.items.iter().map(|i| &i.snapshot.state).collect();
        panic!("tiempo agotado; estados: {states:?}");
    }
}

#[cfg(test)]
mod tests {
    use super::{testutil::*, *};

    const MINE: &[u8] = b"documento del usuario, sin relacion con el torrent";

    fn in_state(state: State) -> impl Fn(&Torrents) -> bool {
        move |t| t.items.first().is_some_and(|i| i.snapshot.state == state)
    }

    fn in_conflict(t: &Torrents) -> bool {
        t.items.first().is_some_and(Torrent::has_conflict)
    }

    /// Añade un torrent cuyo archivo choca con uno que el usuario ya tenía.
    async fn conflicting(base: &Path) -> (Torrents, PathBuf) {
        let mut t = torrents(base).await;
        let dl = base.join("dl");
        let file = dl.join("informe.txt");
        std::fs::write(&file, MINE).unwrap();
        let source = torrent_of("informe.txt", b"HOLA!").await;
        t.add(source, "informe".into(), dl).unwrap();
        wait_until(&mut t, in_conflict).await;
        (t, file)
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn existing_files_are_not_touched_without_permission() {
        let tmp = tempfile::tempdir().unwrap();
        let (mut t, file) = conflicting(tmp.path()).await;
        let expected = State::Conflict {
            count: 1,
            first: "informe.txt".into(),
        };
        assert_eq!(t.items[0].snapshot.state, expected);
        assert_eq!(std::fs::read(&file).unwrap(), MINE);

        t.remove(0).await.unwrap();
        assert!(t.items.is_empty());
        assert_eq!(std::fs::read(&file).unwrap(), MINE);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn undecided_conflict_asks_again_after_restart() {
        let tmp = tempfile::tempdir().unwrap();
        let (t, file) = conflicting(tmp.path()).await;
        drop(t);

        let mut t = torrents(tmp.path()).await;
        t.restore().unwrap();
        wait_until(&mut t, in_conflict).await;
        assert_eq!(std::fs::read(&file).unwrap(), MINE);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn file_created_after_the_check_is_not_touched() {
        let tmp = tempfile::tempdir().unwrap();
        let dl = tmp.path();
        let session = session(dl, false).await;
        let source = torrent_of("informe.txt", b"HOLA!").await;
        let torrent = resolve(&session, dl, source, dl).await.unwrap();
        assert!(torrent.existing.is_empty());
        std::fs::write(dl.join("informe.txt"), MINE).unwrap();

        let slot = Slot::new(Added::Pending);
        start(session, slot.clone(), torrent, false, false).await;
        assert!(matches!(*slot.lock(), Added::Failed(_)));
        assert_eq!(std::fs::read(dl.join("informe.txt")).unwrap(), MINE);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn accepting_existing_files_starts_the_download() {
        let tmp = tempfile::tempdir().unwrap();
        let (mut t, file) = conflicting(tmp.path()).await;
        t.accept_existing(0);
        wait_until(&mut t, in_state(State::Downloading)).await;
        assert_eq!(std::fs::metadata(&file).unwrap().len(), 5);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn accepting_already_complete_files_keeps_them() {
        let tmp = tempfile::tempdir().unwrap();
        let mut t = torrents(tmp.path()).await;
        let dl = tmp.path().join("dl");
        std::fs::write(dl.join("a.txt"), "contenido").unwrap();
        let source = torrent_of("a.txt", b"contenido").await;
        t.add(source, "a".into(), dl.clone()).unwrap();
        wait_until(&mut t, in_conflict).await;
        t.accept_existing(0);
        wait_until(&mut t, in_state(State::Completed)).await;
        assert_eq!(std::fs::read(dl.join("a.txt")).unwrap(), b"contenido");
        assert_eq!(t.items[0].snapshot.files[0].downloaded, 9);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn started_torrent_resumes_without_asking() {
        let tmp = tempfile::tempdir().unwrap();
        let dl = tmp.path().join("dl");
        let mut t = torrents(tmp.path()).await;
        let source = torrent_of("nuevo.txt", b"HOLA!").await;
        t.add(source, "nuevo".into(), dl.clone()).unwrap();
        wait_until(&mut t, in_state(State::Downloading)).await;
        assert!(dl.join("nuevo.txt").exists());
        t.session.stop().await;
        drop(t);

        let mut t = torrents(tmp.path()).await;
        t.restore().unwrap();
        wait_until(&mut t, in_state(State::Downloading)).await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn duplicate_is_reported_instead_of_conflict() {
        let tmp = tempfile::tempdir().unwrap();
        let dl = tmp.path().join("dl");
        let mut t = torrents(tmp.path()).await;
        let mut notices = Vec::new();
        for _ in 0..2 {
            let source = torrent_of("nuevo.txt", b"HOLA!").await;
            t.add(source, "nuevo".into(), dl.clone()).unwrap();
            notices.extend(wait_until(&mut t, in_state(State::Downloading)).await);
        }
        notices.extend(wait_until(&mut t, |t| t.items.len() == 1).await);
        assert_eq!(notices, ["Ya estaba en la lista: nuevo.txt"]);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn removing_a_pending_magnet_stops_the_search() {
        let tmp = tempfile::tempdir().unwrap();
        // Tracker que acepta la conexión y nunca responde.
        let tracker = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = tracker.local_addr().unwrap().port();
        let hash = "0123456789abcdef0123456789abcdef01234567";
        let magnet =
            format!("magnet:?xt=urn:btih:{hash}&tr=http%3A%2F%2F127.0.0.1%3A{port}%2Fannounce");

        let dl = tmp.path().to_path_buf();
        let mut t = Torrents::new(session(&dl, true).await, dl.clone(), None);
        t.add(AddTorrent::from_url(magnet), "m".into(), dl).unwrap();
        let _connection = tokio::time::timeout(Duration::from_secs(5), tracker.accept())
            .await
            .expect("la búsqueda no llegó a empezar")
            .unwrap();

        let slot = t.items[0].slot.clone();
        assert_eq!(Arc::strong_count(&slot), 3); // fila, tarea y esta copia
        t.remove(0).await.unwrap();
        for _ in 0..80 {
            if Arc::strong_count(&slot) == 1 {
                return;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("la tarea sigue buscando tras quitar el torrent");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn failed_save_keeps_torrent_copy_but_stops_download() {
        let tmp = tempfile::tempdir().unwrap();
        let mut t = torrents(tmp.path()).await;
        let source = torrent_of("nuevo.txt", b"HOLA!").await;
        t.add(source, "nuevo".into(), tmp.path().join("dl"))
            .unwrap();
        wait_until(&mut t, in_state(State::Downloading)).await;
        let id = t.items[0].id.clone();

        // Con una carpeta en su lugar, la lista no se puede guardar.
        let list = tmp.path().join("datos").join("torrents.toml");
        std::fs::remove_file(&list).unwrap();
        std::fs::create_dir(&list).unwrap();

        assert!(t.remove(0).await.is_err());
        assert!(t.store.as_ref().unwrap().read_torrent(&id).is_ok());
        assert_eq!(t.session.with_torrents(|all| all.count()), 0);
    }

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
