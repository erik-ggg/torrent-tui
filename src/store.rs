use std::{
    fs::{File, OpenOptions, TryLockError},
    path::PathBuf,
};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::fsutil;

/// Torrent guardado entre ejecuciones.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    /// Identificador interno; también nombra la copia del .torrent.
    pub id: String,
    pub label: String,
    /// Carpeta de descarga elegida al añadirlo (sin la subcarpeta del torrent).
    pub dir: PathBuf,
    #[serde(default)]
    pub paused: bool,
    /// Ya se empezó a descargar: los archivos de su carpeta son suyos y se puede continuar.
    /// Si es falso y hay archivos con esos nombres, se pregunta antes de tocarlos.
    #[serde(default)]
    pub started: bool,
    /// Enlace magnet; si falta, se usa la copia `torrents/<id>.torrent`.
    pub magnet: Option<String>,
    /// Resumen final si ya se completó (no se vuelve a añadir a la sesión).
    pub completed: Option<Completed>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Completed {
    pub name: Option<String>,
    pub output: String,
    pub total: u64,
    #[serde(default)]
    pub files: Vec<CompletedFile>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CompletedFile {
    pub name: String,
    pub size: u64,
}

#[derive(Default, Serialize, Deserialize)]
struct StoreFile {
    #[serde(default)]
    torrent: Vec<Entry>,
}

/// Lista de torrents en `<dir>/torrents.toml` y copias de los .torrent en `<dir>/torrents/`.
pub struct Store {
    dir: PathBuf,
    /// Bloqueo del directorio mientras la aplicación está abierta (se libera al cerrarla).
    _lock: Option<File>,
}

impl Store {
    /// Abre el directorio de datos. Falla si otra instancia lo está usando, porque cada una
    /// sobrescribiría la lista de la otra.
    pub fn open(dir: PathBuf) -> Result<Self> {
        let copies = dir.join("torrents");
        std::fs::create_dir_all(&copies)
            .with_context(|| format!("no se pudo crear {}", copies.display()))?;
        let path = dir.join("lock");
        let file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)
            .with_context(|| format!("no se pudo abrir {}", path.display()))?;
        let lock = match file.try_lock() {
            Ok(()) => Some(file),
            Err(TryLockError::WouldBlock) => {
                bail!(
                    "torrent-tui ya está abierto en otra ventana ({})",
                    dir.display()
                )
            }
            // Hay sistemas de archivos sin bloqueos (algunas unidades de red): seguimos sin él.
            Err(TryLockError::Error(_)) => None,
        };
        let store = Self { dir, _lock: lock };
        // Los datos de versiones anteriores se crearon legibles para otros usuarios.
        fsutil::restrict(&copies, 0o700);
        fsutil::restrict(&store.list_path(), 0o600);
        Ok(store)
    }

    fn list_path(&self) -> PathBuf {
        self.dir.join("torrents.toml")
    }

    pub fn torrent_path(&self, id: &str) -> PathBuf {
        self.dir.join("torrents").join(format!("{id}.torrent"))
    }

    pub fn load(&self) -> Result<Vec<Entry>> {
        let path = self.list_path();
        match std::fs::read_to_string(&path) {
            Ok(text) => Ok(toml::from_str::<StoreFile>(&text)
                .with_context(|| format!("lista de torrents inválida en {}", path.display()))?
                .torrent),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(e) => Err(e).with_context(|| format!("no se pudo leer {}", path.display())),
        }
    }

    pub fn save(&self, entries: &[Entry]) -> Result<()> {
        let text = toml::to_string_pretty(&StoreFile {
            torrent: entries.to_vec(),
        })?;
        fsutil::write_private(&self.list_path(), text.as_bytes())
    }

    pub fn write_torrent(&self, id: &str, bytes: &[u8]) -> Result<()> {
        fsutil::write_private(&self.torrent_path(id), bytes)
    }

    pub fn read_torrent(&self, id: &str) -> Result<Vec<u8>> {
        let path = self.torrent_path(id);
        std::fs::read(&path).with_context(|| format!("no se pudo leer {}", path.display()))
    }

    pub fn remove_torrent(&self, id: &str) {
        let _ = std::fs::remove_file(self.torrent_path(id));
    }
}

/// Identificador único basado en la hora actual.
pub fn new_id() -> String {
    use std::sync::atomic::{AtomicU32, Ordering};
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{nanos:x}-{}", COUNTER.fetch_add(1, Ordering::Relaxed))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Vec<Entry> {
        vec![
            Entry {
                id: "a-0".into(),
                label: "ubuntu.torrent".into(),
                dir: "/descargas".into(),
                paused: true,
                started: true,
                magnet: None,
                completed: None,
            },
            Entry {
                id: "b-1".into(),
                label: "Sintel".into(),
                dir: "/descargas".into(),
                paused: false,
                started: false,
                magnet: Some("magnet:?xt=urn:btih:abc".into()),
                completed: Some(Completed {
                    name: Some("Sintel".into()),
                    output: "/descargas/Sintel".into(),
                    total: 123,
                    files: vec![CompletedFile {
                        name: "Sintel.mp4".into(),
                        size: 100,
                    }],
                }),
            },
        ]
    }

    #[test]
    fn roundtrip() {
        let tmp = tempfile::tempdir().unwrap();
        let store = Store::open(tmp.path().join("datos")).unwrap();
        assert!(store.load().unwrap().is_empty());
        store.save(&sample()).unwrap();
        assert_eq!(store.load().unwrap(), sample());
        assert!(!tmp.path().join("datos/torrents.toml.tmp").exists());
    }

    #[test]
    fn torrent_files() {
        let tmp = tempfile::tempdir().unwrap();
        let store = Store::open(tmp.path().to_path_buf()).unwrap();
        store.write_torrent("x", b"d4:infoe").unwrap();
        assert_eq!(store.read_torrent("x").unwrap(), b"d4:infoe");
        store.remove_torrent("x");
        assert!(store.read_torrent("x").is_err());
    }

    #[test]
    fn second_instance_is_rejected() {
        let tmp = tempfile::tempdir().unwrap();
        let first = Store::open(tmp.path().to_path_buf()).unwrap();
        let err = Store::open(tmp.path().to_path_buf()).err().unwrap();
        assert!(err.to_string().contains("ya está abierto"));
        drop(first);
        assert!(Store::open(tmp.path().to_path_buf()).is_ok());
    }

    #[test]
    fn reads_lists_from_older_versions() {
        let tmp = tempfile::tempdir().unwrap();
        let old = "[[torrent]]\nid = \"a\"\nlabel = \"x\"\ndir = \"/d\"\npaused = false\n";
        std::fs::write(tmp.path().join("torrents.toml"), old).unwrap();
        let store = Store::open(tmp.path().to_path_buf()).unwrap();
        assert!(!store.load().unwrap()[0].started);
    }

    #[cfg(unix)]
    #[test]
    fn data_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        // Lista creada por una versión anterior, legible por todos.
        let list = tmp.path().join("torrents.toml");
        std::fs::write(&list, "").unwrap();
        std::fs::set_permissions(&list, std::fs::Permissions::from_mode(0o644)).unwrap();
        let mode = |p: PathBuf| p.metadata().unwrap().permissions().mode() & 0o777;

        let store = Store::open(tmp.path().to_path_buf()).unwrap();
        store.write_torrent("x", b"d4:infoe").unwrap();
        assert_eq!(mode(list.clone()), 0o600);
        assert_eq!(mode(tmp.path().join("torrents")), 0o700);
        assert_eq!(mode(store.torrent_path("x")), 0o600);
        store.save(&sample()).unwrap();
        assert_eq!(mode(list), 0o600);
    }

    #[test]
    fn ids_are_unique() {
        assert_ne!(new_id(), new_id());
    }
}
