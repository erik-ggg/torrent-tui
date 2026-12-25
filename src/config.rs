use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use directories::{ProjectDirs, UserDirs};
use serde::{Deserialize, Serialize};

use crate::fsutil;

/// Variable de entorno para cambiar el directorio de configuración (útil en pruebas).
const CONFIG_DIR_ENV: &str = "TORRENT_TUI_CONFIG_DIR";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Carpeta donde se guardan las descargas nuevas.
    pub download_dir: PathBuf,
    /// Tema de la interfaz (los nombres están en `theme.rs`; uno desconocido se ignora).
    pub theme: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            download_dir: default_download_dir(),
            theme: crate::theme::THEMES[0].id.to_string(),
        }
    }
}

fn default_download_dir() -> PathBuf {
    UserDirs::new()
        .and_then(|d| d.download_dir().map(Path::to_path_buf))
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Ruta del archivo `config.toml` en el directorio de configuración del sistema.
pub fn config_path() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os(CONFIG_DIR_ENV) {
        return Some(PathBuf::from(dir).join("config.toml"));
    }
    ProjectDirs::from("", "", "torrent-tui").map(|d| d.config_dir().join("config.toml"))
}

/// Directorio de datos (lista de torrents guardada). Respeta la misma variable de entorno.
pub fn data_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os(CONFIG_DIR_ENV) {
        return Some(PathBuf::from(dir));
    }
    ProjectDirs::from("", "", "torrent-tui").map(|d| d.data_dir().to_path_buf())
}

impl Config {
    /// Carga la configuración; si no existe el archivo devuelve los valores por defecto.
    pub fn load() -> Result<Self> {
        match config_path() {
            Some(path) => Self::load_from(&path),
            None => Ok(Self::default()),
        }
    }

    pub fn load_from(path: &Path) -> Result<Self> {
        match std::fs::read_to_string(path) {
            Ok(text) => toml::from_str(&text)
                .with_context(|| format!("configuración inválida en {}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e).with_context(|| format!("no se pudo leer {}", path.display())),
        }
    }

    pub fn save_to(&self, path: &Path) -> Result<()> {
        let text = toml::to_string_pretty(self)?;
        fsutil::write_private(path, text.as_bytes())
    }
}

pub fn home_dir() -> Option<PathBuf> {
    UserDirs::new().map(|d| d.home_dir().to_path_buf())
}

/// Expande un `~` inicial con el directorio personal dado (`~/` y, en Windows, `~\`).
pub fn expand_tilde_with(input: &str, home: Option<&Path>) -> PathBuf {
    let input = input.trim();
    let rest = input
        .strip_prefix("~/")
        .or_else(|| input.strip_prefix("~\\").filter(|_| cfg!(windows)));
    match (input, rest, home) {
        ("~", _, Some(h)) => h.to_path_buf(),
        (_, Some(rest), Some(h)) => h.join(rest),
        _ => PathBuf::from(input),
    }
}

/// Convierte el texto escrito por el usuario en una ruta absoluta y crea la carpeta si falta.
pub fn prepare_dir(input: &str) -> Result<PathBuf> {
    if input.trim().is_empty() {
        anyhow::bail!("la ruta está vacía");
    }
    let path = expand_tilde_with(input, home_dir().as_deref());
    std::fs::create_dir_all(&path)
        .with_context(|| format!("no se pudo crear {}", path.display()))?;
    std::path::absolute(&path).with_context(|| format!("ruta inválida: {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("sub").join("config.toml");
        let cfg = Config {
            download_dir: PathBuf::from("/algun/sitio"),
            theme: "neon".into(),
        };
        cfg.save_to(&path).unwrap();
        assert_eq!(Config::load_from(&path).unwrap(), cfg);
    }

    #[test]
    fn missing_file_gives_default() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = Config::load_from(&tmp.path().join("no.toml")).unwrap();
        assert_eq!(cfg, Config::default());
    }

    #[test]
    fn file_without_theme_keeps_working() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("config.toml");
        std::fs::write(&path, "download_dir = \"/d\"\n").unwrap();
        let cfg = Config::load_from(&path).unwrap();
        assert_eq!(cfg.download_dir, PathBuf::from("/d"));
        assert_eq!(cfg.theme, Config::default().theme);
    }

    #[test]
    fn invalid_file_is_error() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("config.toml");
        std::fs::write(&path, "download_dir = [").unwrap();
        assert!(Config::load_from(&path).is_err());
    }

    #[test]
    fn tilde_expansion() {
        let home = Path::new("/home/u");
        assert_eq!(expand_tilde_with("~", Some(home)), PathBuf::from("/home/u"));
        assert_eq!(
            expand_tilde_with(" ~/Descargas ", Some(home)),
            PathBuf::from("/home/u/Descargas")
        );
        assert_eq!(
            expand_tilde_with("/a/~/b", Some(home)),
            PathBuf::from("/a/~/b")
        );
        assert_eq!(expand_tilde_with("~x", Some(home)), PathBuf::from("~x"));
        assert_eq!(expand_tilde_with("~/a", None), PathBuf::from("~/a"));
        // `\` solo separa rutas en Windows; en Unix es un carácter válido del nombre.
        let expected = if cfg!(windows) {
            home.join("Descargas")
        } else {
            PathBuf::from("~\\Descargas")
        };
        assert_eq!(expand_tilde_with("~\\Descargas", Some(home)), expected);
    }

    #[test]
    fn prepare_dir_creates() {
        let tmp = tempfile::tempdir().unwrap();
        let target = tmp.path().join("a").join("b");
        let got = prepare_dir(target.to_str().unwrap()).unwrap();
        assert!(got.is_dir());
        assert!(prepare_dir("  ").is_err());
    }
}
