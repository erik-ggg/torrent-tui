use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

use anyhow::Result;
use ratatui::{
    DefaultTerminal,
    crossterm::{
        event::{
            self, DisableBracketedPaste, EnableBracketedPaste, Event, KeyCode, KeyEvent,
            KeyEventKind, KeyModifiers,
        },
        execute,
    },
    widgets::TableState,
};

use crate::{
    config::{self, Config},
    file_browser::FileBrowser,
    input::TextInput,
    torrent::{self, Torrents},
    ui,
};

const REFRESH: Duration = Duration::from_millis(500);
const INPUT_POLL: Duration = Duration::from_millis(50);
const STATUS_TTL: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Normal,
    AddMagnet,
    FileBrowser,
    Settings,
    ConfirmDelete,
    /// El torrent seleccionado sobrescribiría archivos que ya existen.
    ConfirmOverwrite,
}

/// Mensaje transitorio de la barra de estado.
pub struct Status {
    pub text: String,
    pub is_error: bool,
    since: Instant,
}

pub struct App {
    pub torrents: Torrents,
    pub table: TableState,
    pub mode: Mode,
    pub config: Config,
    /// Carpeta de descarga efectiva para los torrents nuevos.
    pub download_dir: PathBuf,
    /// Texto del modal activo (magnet o carpeta de descargas).
    pub input: TextInput,
    /// Error de validación mostrado dentro del modal.
    pub modal_error: Option<String>,
    pub browser: Option<FileBrowser>,
    /// Última carpeta usada en el explorador durante esta ejecución.
    last_browse_dir: Option<PathBuf>,
    pub status: Option<Status>,
    quit: bool,
}

/// Inicializa el terminal (con panic hook incluido) y lo restaura siempre al salir.
pub async fn run(torrents: Torrents, config: Config, download_dir: PathBuf) -> Result<()> {
    let mut terminal = ratatui::init();
    // El panic hook de ratatui no desactiva el pegado, así que lo encadenamos.
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = execute!(std::io::stdout(), DisableBracketedPaste);
        hook(info);
    }));
    let _ = execute!(std::io::stdout(), EnableBracketedPaste);

    let result = App::new(torrents, config, download_dir)
        .run(&mut terminal)
        .await;

    let _ = execute!(std::io::stdout(), DisableBracketedPaste);
    ratatui::restore();
    result
}

impl App {
    fn new(torrents: Torrents, config: Config, download_dir: PathBuf) -> Self {
        let mut app = Self {
            torrents,
            table: TableState::default(),
            mode: Mode::Normal,
            config,
            download_dir,
            input: TextInput::default(),
            modal_error: None,
            browser: None,
            last_browse_dir: None,
            status: None,
            quit: false,
        };
        app.sync_selection();
        app
    }

    async fn run(&mut self, terminal: &mut DefaultTerminal) -> Result<()> {
        let mut last_refresh = Instant::now();
        // Primera instantánea inmediata para no mostrar filas vacías.
        self.refresh().await;
        // Solo se redibuja cuando algo puede haber cambiado, para no gastar CPU en reposo.
        let mut dirty = true;
        while !self.quit {
            if dirty {
                terminal.draw(|f| ui::render(f, self))?;
                dirty = false;
            }

            // Procesa todos los eventos pendientes antes de redibujar: en Windows el
            // pegado llega como una tecla por carácter (sin bracketed paste) y
            // redibujar tras cada una hace que el texto aparezca muy despacio.
            while !self.quit && event::poll(Duration::ZERO)? {
                dirty = true;
                match event::read()? {
                    Event::Key(key) if key.kind == KeyEventKind::Press => {
                        self.on_key(key).await;
                    }
                    Event::Paste(text) => self.on_paste(&text),
                    _ => {}
                }
            }
            if dirty {
                continue;
            }
            tokio::time::sleep(INPUT_POLL).await;

            if last_refresh.elapsed() >= REFRESH {
                last_refresh = Instant::now();
                dirty = self.refresh().await;
            }
        }
        // Deja guardado lo que haya cambiado desde la última actualización.
        self.torrents.refresh().await;
        Ok(())
    }

    /// Actualiza los torrents y devuelve si hay que redibujar.
    async fn refresh(&mut self) -> bool {
        // Antes de actualizar, para incluir los que se completen ahora.
        let mut dirty = self.torrents.is_active();
        let selected = self
            .table
            .selected()
            .and_then(|i| self.torrents.items.get(i))
            .map(|t| t.id().to_string());
        for notice in self.torrents.refresh().await {
            self.notify(notice, false);
            dirty = true;
        }
        self.keep_selection(selected);
        if self.mode == Mode::Normal
            && let Some(i) = self
                .torrents
                .items
                .iter()
                .position(|t| t.has_conflict() && !t.conflict_asked)
        {
            self.table.select(Some(i));
            self.ask_conflict(i);
        }
        if self
            .status
            .as_ref()
            .is_some_and(|s| s.since.elapsed() >= STATUS_TTL)
        {
            self.status = None;
            dirty = true;
        }
        dirty
    }

    /// Al actualizar pueden desaparecer filas (duplicados): la selección sigue al mismo torrent
    /// para que un diálogo de confirmación abierto no acabe actuando sobre otro.
    fn keep_selection(&mut self, id: Option<String>) {
        let index = id.and_then(|id| self.torrents.items.iter().position(|t| t.id() == id));
        if index.is_some() {
            self.table.select(index);
        } else {
            self.sync_selection();
            if matches!(self.mode, Mode::ConfirmDelete | Mode::ConfirmOverwrite) {
                self.mode = Mode::Normal;
            }
        }
    }

    fn ask_conflict(&mut self, idx: usize) {
        self.torrents.items[idx].conflict_asked = true;
        self.mode = Mode::ConfirmOverwrite;
    }

    fn notify(&mut self, text: impl Into<String>, is_error: bool) {
        self.status = Some(Status {
            text: text.into(),
            is_error,
            since: Instant::now(),
        });
    }

    /// Mantiene la selección dentro de la lista.
    fn sync_selection(&mut self) {
        let len = self.torrents.items.len();
        let sel = self.table.selected();
        self.table.select(match (len, sel) {
            (0, _) => None,
            (_, None) => Some(0),
            (n, Some(i)) => Some(i.min(n - 1)),
        });
    }

    async fn on_key(&mut self, key: KeyEvent) {
        if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
            self.quit = true;
            return;
        }
        match self.mode {
            Mode::Normal => self.key_normal(key.code).await,
            Mode::AddMagnet => self.key_add_magnet(key.code),
            Mode::FileBrowser => self.key_browser(key.code),
            Mode::Settings => self.key_settings(key.code),
            Mode::ConfirmDelete => self.key_confirm_delete(key.code).await,
            Mode::ConfirmOverwrite => self.key_confirm_overwrite(key.code).await,
        }
    }

    fn on_paste(&mut self, text: &str) {
        if matches!(self.mode, Mode::AddMagnet | Mode::Settings) {
            self.input.paste(text);
            self.modal_error = None;
        }
    }

    async fn key_normal(&mut self, code: KeyCode) {
        match code {
            KeyCode::Char('q') | KeyCode::Esc => self.quit = true,
            KeyCode::Up => self.table.select_previous(),
            KeyCode::Down => self.table.select_next(),
            KeyCode::Char('p')
                if let Some(i) = self.table.selected()
                    && self.torrents.items.get(i).is_some_and(|t| t.has_conflict()) =>
            {
                self.ask_conflict(i);
            }
            KeyCode::Char('p') => {
                if let Some(i) = self.table.selected()
                    && let Err(e) = self.torrents.toggle_pause(i).await
                {
                    self.notify(format!("No se pudo pausar/reanudar: {e:#}"), true);
                }
                self.refresh().await;
            }
            KeyCode::Char('d') if self.table.selected().is_some() => {
                self.mode = Mode::ConfirmDelete;
            }
            KeyCode::Char('m') => {
                self.input = TextInput::default();
                self.modal_error = None;
                self.mode = Mode::AddMagnet;
            }
            KeyCode::Char('o') => {
                let dir = self
                    .last_browse_dir
                    .clone()
                    .or_else(config::home_dir)
                    .unwrap_or_else(|| PathBuf::from("."));
                self.browser = Some(FileBrowser::new(dir));
                self.mode = Mode::FileBrowser;
            }
            KeyCode::Char('c') => {
                self.input = TextInput::with_text(self.config.download_dir.to_string_lossy());
                self.modal_error = None;
                self.mode = Mode::Settings;
            }
            _ => {}
        }
        // Las listas pueden haber cambiado de tamaño.
        self.sync_selection();
    }

    fn key_add_magnet(&mut self, code: KeyCode) {
        match code {
            KeyCode::Esc => self.mode = Mode::Normal,
            KeyCode::Enter => match torrent::validate_magnet(self.input.text()) {
                Ok(magnet) => {
                    match torrent::parse_source(magnet) {
                        Ok((source, label)) => self.add(source, label),
                        Err(e) => self.notify(format!("{e:#}"), true),
                    }
                    self.mode = Mode::Normal;
                }
                Err(e) => self.modal_error = Some(e.to_string()),
            },
            KeyCode::Backspace => self.input.backspace(),
            KeyCode::Char(c) => self.input.insert(c),
            _ => {}
        }
    }

    fn key_browser(&mut self, code: KeyCode) {
        let Some(browser) = self.browser.as_mut() else {
            self.mode = Mode::Normal;
            return;
        };
        let mut picked = None;
        match code {
            KeyCode::Esc => {
                self.close_browser();
                return;
            }
            KeyCode::Up => browser.up(),
            KeyCode::Down => browser.down(),
            KeyCode::Backspace | KeyCode::Left => browser.parent(),
            KeyCode::Enter => picked = browser.enter(),
            _ => {}
        }
        if let Some(path) = picked {
            self.close_browser();
            match torrent::from_file(&path) {
                Ok((source, label)) => self.add(source, label),
                Err(e) => self.notify(format!("{e:#}"), true),
            }
        }
    }

    fn close_browser(&mut self) {
        if let Some(b) = self.browser.take() {
            self.last_browse_dir = Some(b.dir);
        }
        self.mode = Mode::Normal;
    }

    fn key_settings(&mut self, code: KeyCode) {
        match code {
            KeyCode::Esc => self.mode = Mode::Normal,
            KeyCode::Enter => match self.save_settings() {
                Ok(()) => self.mode = Mode::Normal,
                Err(e) => self.modal_error = Some(format!("{e:#}")),
            },
            KeyCode::Backspace => {
                self.input.backspace();
                self.modal_error = None;
            }
            KeyCode::Char(c) => {
                self.input.insert(c);
                self.modal_error = None;
            }
            _ => {}
        }
    }

    /// Valida la carpeta, la crea si falta y guarda la configuración.
    fn save_settings(&mut self) -> Result<()> {
        let dir = config::prepare_dir(self.input.text())?;
        let mut config = self.config.clone();
        config.download_dir = dir.clone();
        config.save()?;
        self.config = config;
        // Aplica solo a los torrents nuevos (y sustituye a `-o` en esta ejecución).
        self.download_dir = dir;
        self.notify("Configuración guardada", false);
        Ok(())
    }

    async fn key_confirm_delete(&mut self, code: KeyCode) {
        match code {
            KeyCode::Char('y' | 'Y') => self.remove_selected().await,
            KeyCode::Char('n' | 'N') | KeyCode::Esc => self.mode = Mode::Normal,
            _ => {}
        }
    }

    async fn key_confirm_overwrite(&mut self, code: KeyCode) {
        match code {
            KeyCode::Char('y' | 'Y') => {
                if let Some(i) = self.table.selected() {
                    self.torrents.accept_existing(i);
                }
                self.mode = Mode::Normal;
            }
            KeyCode::Char('n' | 'N') => self.remove_selected().await,
            KeyCode::Esc => self.mode = Mode::Normal,
            _ => {}
        }
    }

    async fn remove_selected(&mut self) {
        if let Some(i) = self.table.selected() {
            match self.torrents.remove(i).await {
                Ok(()) => self.notify("Torrent quitado de la lista", false),
                Err(e) => self.notify(format!("Error al quitar el torrent: {e:#}"), true),
            }
        }
        self.sync_selection();
        self.mode = Mode::Normal;
    }

    fn add(&mut self, source: librqbit::AddTorrent<'static>, label: String) {
        if let Err(e) = self.torrents.add(source, label, self.download_dir.clone()) {
            self.notify(format!("No se pudo guardar el torrent: {e:#}"), true);
        }
        self.sync_selection();
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use ratatui::{Terminal, backend::TestBackend};

    use super::*;
    use crate::torrent::{
        State,
        testutil::{torrent_of, torrents, wait_until},
    };

    fn screen(app: &mut App) -> String {
        let mut terminal = Terminal::new(TestBackend::new(100, 30)).unwrap();
        terminal.draw(|f| ui::render(f, app)).unwrap();
        terminal.backend().to_string()
    }

    /// Aplicación con un torrent que choca con un archivo existente.
    async fn app_with_conflict(base: &Path) -> App {
        let mut t = torrents(base).await;
        let dl = base.join("dl");
        std::fs::write(dl.join("informe.txt"), "documento del usuario").unwrap();
        let source = torrent_of("informe.txt", b"HOLA!").await;
        t.add(source, "informe".into(), dl.clone()).unwrap();
        wait_until(&mut t, |t| t.items[0].has_conflict()).await;
        let mut app = App::new(t, Config::default(), dl);
        app.refresh().await;
        app
    }

    async fn press(app: &mut App, code: KeyCode) {
        app.on_key(KeyEvent::new(code, KeyModifiers::NONE)).await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn conflict_dialog_flow() {
        let tmp = tempfile::tempdir().unwrap();
        let mut app = app_with_conflict(tmp.path()).await;
        assert!(app.mode == Mode::ConfirmOverwrite);
        let text = screen(&mut app);
        assert!(
            text.contains("Ya existen 1 de sus archivos: informe.txt"),
            "{text}"
        );
        assert!(
            text.contains("[y] usarlos") && text.contains("[n] quitar"),
            "{text}"
        );

        // Esc lo deja para luego: no vuelve a preguntar solo, pero sí con `p`.
        press(&mut app, KeyCode::Esc).await;
        app.refresh().await;
        assert!(app.mode == Mode::Normal);
        press(&mut app, KeyCode::Char('p')).await;
        assert!(app.mode == Mode::ConfirmOverwrite);

        press(&mut app, KeyCode::Char('y')).await;
        assert!(app.mode == Mode::Normal);
        wait_until(&mut app.torrents, |t| {
            t.items[0].snapshot.state == State::Downloading
        })
        .await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn rejecting_conflict_removes_only_the_row() {
        let tmp = tempfile::tempdir().unwrap();
        let mut app = app_with_conflict(tmp.path()).await;
        press(&mut app, KeyCode::Char('n')).await;
        assert!(app.torrents.items.is_empty() && app.mode == Mode::Normal);
        let kept = std::fs::read(tmp.path().join("dl").join("informe.txt")).unwrap();
        assert_eq!(kept, b"documento del usuario");
        // Sin torrents activos ni avisos pendientes no hay nada que redibujar.
        app.status = None;
        assert!(!app.refresh().await);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn open_dialog_follows_its_torrent() {
        let tmp = tempfile::tempdir().unwrap();
        let mut app = app_with_conflict(tmp.path()).await;
        press(&mut app, KeyCode::Esc).await;
        press(&mut app, KeyCode::Char('d')).await;
        let id = app.torrents.items[0].id().to_string();

        // La fila cambia de sitio: la selección la sigue.
        let source = torrent_of("otro.txt", b"x").await;
        let dl = app.download_dir.clone();
        app.torrents.add(source, "otro".into(), dl).unwrap();
        app.torrents.items.swap(0, 1);
        app.keep_selection(Some(id.clone()));
        assert_eq!(app.table.selected(), Some(1));
        assert!(app.mode == Mode::ConfirmDelete);

        // La fila desaparece: el diálogo se cierra en vez de apuntar a otro torrent.
        app.torrents.items.remove(1);
        app.keep_selection(Some(id));
        assert!(app.mode == Mode::Normal);
    }
}
