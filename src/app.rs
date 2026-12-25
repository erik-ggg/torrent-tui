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
        while !self.quit {
            terminal.draw(|f| ui::render(f, self))?;

            // Procesa todos los eventos pendientes antes de redibujar: en Windows el
            // pegado llega como una tecla por carácter (sin bracketed paste) y
            // redibujar tras cada una hace que el texto aparezca muy despacio.
            let mut handled = false;
            while !self.quit && event::poll(Duration::ZERO)? {
                handled = true;
                match event::read()? {
                    Event::Key(key) if key.kind == KeyEventKind::Press => {
                        self.on_key(key).await;
                    }
                    Event::Paste(text) => self.on_paste(&text),
                    _ => {}
                }
            }
            if handled {
                continue;
            }
            tokio::time::sleep(INPUT_POLL).await;

            if last_refresh.elapsed() >= REFRESH {
                last_refresh = Instant::now();
                self.refresh().await;
            }
        }
        Ok(())
    }

    async fn refresh(&mut self) {
        for notice in self.torrents.refresh().await {
            self.notify(notice, false);
        }
        self.sync_selection();
        if self
            .status
            .as_ref()
            .is_some_and(|s| s.since.elapsed() >= STATUS_TTL)
        {
            self.status = None;
        }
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
            KeyCode::Char('y' | 'Y') => {
                if let Some(i) = self.table.selected() {
                    match self.torrents.remove(i).await {
                        Ok(()) => self.notify("Torrent quitado de la lista", false),
                        Err(e) => self.notify(format!("Error al quitar el torrent: {e:#}"), true),
                    }
                }
                self.sync_selection();
                self.mode = Mode::Normal;
            }
            KeyCode::Char('n' | 'N') | KeyCode::Esc => self.mode = Mode::Normal,
            _ => {}
        }
    }

    fn add(&mut self, source: librqbit::AddTorrent<'static>, label: String) {
        if let Err(e) = self.torrents.add(source, label, self.download_dir.clone()) {
            self.notify(format!("No se pudo guardar el torrent: {e:#}"), true);
        }
        self.sync_selection();
    }
}
