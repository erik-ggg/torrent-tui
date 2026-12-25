use std::path::{Path, PathBuf};

use ratatui::widgets::ListState;

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub name: String,
    pub is_dir: bool,
}

/// Explorador de archivos que solo muestra carpetas y archivos `.torrent`.
pub struct FileBrowser {
    /// Carpeta actual; vacía significa la lista de unidades (solo en Windows).
    pub dir: PathBuf,
    pub entries: Vec<Entry>,
    pub state: ListState,
    /// Error al leer la carpeta actual (se muestra en el modal).
    pub error: Option<String>,
}

impl FileBrowser {
    pub fn new(dir: PathBuf) -> Self {
        let mut b = Self {
            dir: PathBuf::new(),
            entries: Vec::new(),
            state: ListState::default(),
            error: None,
        };
        b.open(dir);
        b
    }

    /// Cambia de carpeta; si no se puede leer, se queda en la actual y guarda el error.
    fn open(&mut self, dir: PathBuf) {
        let listed = if dir.as_os_str().is_empty() {
            Ok(list_drives())
        } else {
            list_dir(&dir)
        };
        match listed {
            Ok(entries) => {
                self.dir = dir;
                self.state
                    .select(if entries.is_empty() { None } else { Some(0) });
                self.entries = entries;
                self.error = None;
            }
            Err(e) => self.error = Some(format!("no se pudo abrir {}: {e}", dir.display())),
        }
    }

    pub fn up(&mut self) {
        if let Some(i) = self.state.selected() {
            self.state.select(Some(i.saturating_sub(1)));
        }
    }

    pub fn down(&mut self) {
        if let Some(i) = self.state.selected() {
            self.state.select(Some((i + 1).min(self.entries.len() - 1)));
        }
    }

    /// Título del modal: la carpeta actual o "Unidades".
    pub fn title(&self) -> String {
        if self.dir.as_os_str().is_empty() {
            "Unidades".to_string()
        } else {
            self.dir.display().to_string()
        }
    }

    pub fn parent(&mut self) {
        let target = match self.dir.parent() {
            Some(p) => p.to_path_buf(),
            // En la raíz de una unidad de Windows subimos a la lista de unidades.
            None if cfg!(windows) && !self.dir.as_os_str().is_empty() => PathBuf::new(),
            None => return,
        };
        // Nombre de la carpeta de la que venimos (para una unidad, la propia ruta "C:\\").
        let from = self
            .dir
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.dir.display().to_string());
        self.open(target);
        // Dejamos seleccionada la carpeta de la que venimos.
        if let Some(i) = self.entries.iter().position(|e| e.name == from) {
            self.state.select(Some(i));
        }
    }

    /// Abre la carpeta seleccionada o devuelve la ruta del `.torrent` seleccionado.
    pub fn enter(&mut self) -> Option<PathBuf> {
        let entry = self.entries.get(self.state.selected()?)?.clone();
        let path = self.dir.join(&entry.name);
        if entry.is_dir {
            self.open(path);
            None
        } else {
            Some(path)
        }
    }
}

fn is_torrent(name: &str) -> bool {
    Path::new(name)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("torrent"))
}

/// Unidades disponibles ("C:\\", "D:\\"...). Fuera de Windows no hay.
#[cfg(windows)]
fn list_drives() -> Vec<Entry> {
    (b'A'..=b'Z')
        .map(|l| format!("{}:\\", l as char))
        .filter(|d| Path::new(d).exists())
        .map(|name| Entry { name, is_dir: true })
        .collect()
}

#[cfg(not(windows))]
fn list_drives() -> Vec<Entry> {
    Vec::new()
}

/// Lista carpetas y `.torrent` (sin ocultos), primero las carpetas y por nombre.
pub fn list_dir(dir: &Path) -> std::io::Result<Vec<Entry>> {
    let mut entries = Vec::new();
    for e in std::fs::read_dir(dir)? {
        let e = e?;
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        // `metadata` sigue enlaces simbólicos; los rotos se ignoran.
        let Ok(meta) = std::fs::metadata(e.path()) else {
            continue;
        };
        if meta.is_dir() || (meta.is_file() && is_torrent(&name)) {
            entries.push(Entry {
                name,
                is_dir: meta.is_dir(),
            });
        }
    }
    entries.sort_by_cached_key(|e| (!e.is_dir, e.name.to_lowercase()));
    Ok(entries)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_and_sorts() {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path();
        for f in ["b.torrent", "A.TORRENT", "notas.txt", ".oculto.torrent"] {
            std::fs::write(p.join(f), "").unwrap();
        }
        std::fs::create_dir(p.join("zeta")).unwrap();
        std::fs::create_dir(p.join(".hidden")).unwrap();
        std::fs::create_dir(p.join("alfa")).unwrap();

        let names: Vec<_> = list_dir(p).unwrap().into_iter().map(|e| e.name).collect();
        assert_eq!(names, ["alfa", "zeta", "A.TORRENT", "b.torrent"]);
    }

    #[test]
    fn navigation() {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path();
        std::fs::create_dir(p.join("sub")).unwrap();
        std::fs::write(p.join("sub").join("x.torrent"), "").unwrap();

        let mut b = FileBrowser::new(p.to_path_buf());
        assert_eq!(b.enter(), None); // entra en "sub"
        assert_eq!(b.dir, p.join("sub"));
        assert_eq!(b.enter(), Some(p.join("sub").join("x.torrent")));
        b.parent();
        assert_eq!(b.dir, p);
        assert_eq!(b.state.selected(), Some(0));
    }

    #[cfg(windows)]
    #[test]
    fn drives() {
        let mut b = FileBrowser::new(PathBuf::from("C:\\"));
        b.parent();
        assert_eq!(b.title(), "Unidades");
        let sel = b.state.selected().unwrap();
        assert_eq!(b.entries[sel].name, "C:\\");
        assert_eq!(b.enter(), None);
        assert_eq!(b.dir, PathBuf::from("C:\\"));
    }
}
