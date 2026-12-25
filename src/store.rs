use std::path::PathBuf;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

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
}

impl Store {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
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
        std::fs::create_dir_all(&self.dir)
            .with_context(|| format!("no se pudo crear {}", self.dir.display()))?;
        let text = toml::to_string_pretty(&StoreFile {
            torrent: entries.to_vec(),
        })?;
        // Escritura atómica para no dejar la lista a medias si algo falla.
        let path = self.list_path();
        let tmp = path.with_extension("toml.tmp");
        std::fs::write(&tmp, text)
            .with_context(|| format!("no se pudo escribir {}", tmp.display()))?;
        std::fs::rename(&tmp, &path)
            .with_context(|| format!("no se pudo escribir {}", path.display()))
    }

    pub fn write_torrent(&self, id: &str, bytes: &[u8]) -> Result<()> {
        let path = self.torrent_path(id);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("no se pudo crear {}", parent.display()))?;
        }
        std::fs::write(&path, bytes)
            .with_context(|| format!("no se pudo escribir {}", path.display()))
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
                magnet: None,
                completed: None,
            },
            Entry {
                id: "b-1".into(),
                label: "Sintel".into(),
                dir: "/descargas".into(),
                paused: false,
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
        let store = Store::new(tmp.path().join("datos"));
        assert!(store.load().unwrap().is_empty());
        store.save(&sample()).unwrap();
        assert_eq!(store.load().unwrap(), sample());
        assert!(!tmp.path().join("datos/torrents.toml.tmp").exists());
    }

    #[test]
    fn torrent_files() {
        let tmp = tempfile::tempdir().unwrap();
        let store = Store::new(tmp.path().to_path_buf());
        store.write_torrent("x", b"d4:infoe").unwrap();
        assert_eq!(store.read_torrent("x").unwrap(), b"d4:infoe");
        store.remove_torrent("x");
        assert!(store.read_torrent("x").is_err());
    }

    #[test]
    fn ids_are_unique() {
        assert_ne!(new_id(), new_id());
    }
}
