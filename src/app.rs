use std::{
    collections::VecDeque,
    path::PathBuf,
    time::{Duration, Instant},
};

use anyhow::{Context, Result};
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
    theme::{self, Theme},
    torrent::{self, Torrents},
    ui,
};

const REFRESH: Duration = Duration::from_millis(500);
const INPUT_POLL: Duration = Duration::from_millis(50);
const STATUS_TTL: Duration = Duration::from_secs(5);
/// Muestras guardadas para la gráfica de velocidad (una por actualización).
const SPEED_SAMPLES: usize = 240;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Normal,
    AddMagnet,
    FileBrowser,
    Settings,
    ConfirmDelete,
    /// El torrent seleccionado sobrescribiría archivos que ya existen.
    ConfirmOverwrite,
    Themes,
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
    pub theme: &'static Theme,
    /// Tema que había al abrir el selector, para volver a él al cancelar.
    previous_theme: &'static Theme,
    /// Si la terminal admite color de 24 bits.
    pub truecolor: bool,
    /// Velocidad total en las últimas actualizaciones, de la más antigua a la más reciente.
    pub speed_history: VecDeque<u64>,
    /// Dónde se guarda la configuración (None: no se encontró el directorio).
    config_path: Option<PathBuf>,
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

    let result = App::new(torrents, config, download_dir, config::config_path())
        .run(&mut terminal)
        .await;

    let _ = execute!(std::io::stdout(), DisableBracketedPaste);
    ratatui::restore();
    result
}

impl App {
    fn new(
        torrents: Torrents,
        config: Config,
        download_dir: PathBuf,
        config_path: Option<PathBuf>,
    ) -> Self {
        let theme = Theme::find(&config.theme);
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
            theme,
            previous_theme: theme,
            truecolor: theme::supports_truecolor(),
            speed_history: VecDeque::new(),
            config_path,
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
                dirty |= self.sample_speed();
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

    /// Apunta la velocidad actual y devuelve si la gráfica tiene algo que mostrar.
    fn sample_speed(&mut self) -> bool {
        if self.speed_history.len() == SPEED_SAMPLES {
            self.speed_history.pop_front();
        }
        self.speed_history
            .push_back(self.torrents.total_speed() as u64);
        // Al terminar las descargas la gráfica se vacía sola y se deja de redibujar.
        self.speed_history.iter().any(|v| *v > 0)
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
            Mode::Themes => self.key_themes(key.code),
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
            KeyCode::Char('t') => {
                self.previous_theme = self.theme;
                self.mode = Mode::Themes;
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
        self.save_config(config)?;
        // Aplica solo a los torrents nuevos (y sustituye a `-o` en esta ejecución).
        self.download_dir = dir;
        self.notify("Configuración guardada", false);
        Ok(())
    }

    fn save_config(&mut self, config: Config) -> Result<()> {
        let path = self
            .config_path
            .as_ref()
            .context("no se encontró el directorio de configuración")?;
        config.save_to(path)?;
        self.config = config;
        Ok(())
    }

    /// Selector de temas: al moverse se aplica el tema para verlo en directo.
    fn key_themes(&mut self, code: KeyCode) {
        match code {
            KeyCode::Up => self.theme = self.theme.step(-1),
            KeyCode::Down | KeyCode::Char('t') => self.theme = self.theme.step(1),
            KeyCode::Esc => {
                self.theme = self.previous_theme;
                self.mode = Mode::Normal;
            }
            KeyCode::Enter => {
                self.mode = Mode::Normal;
                let mut config = self.config.clone();
                config.theme = self.theme.id.to_string();
                match self.save_config(config) {
                    Ok(()) => self.notify(format!("Tema: {}", self.theme.name), false),
                    Err(e) => self.notify(format!("No se pudo guardar el tema: {e:#}"), true),
                }
            }
            _ => {}
        }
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
        let config_path = base.join("config").join("config.toml");
        let mut app = App::new(t, Config::default(), dl, Some(config_path));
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
            text.contains("Ya existe uno de sus archivos: informe.txt"),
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
    async fn theme_picker_previews_saves_and_cancels() {
        let tmp = tempfile::tempdir().unwrap();
        let mut app = app_with_conflict(tmp.path()).await;
        press(&mut app, KeyCode::Char('n')).await;
        let path = app.config_path.clone().unwrap();

        // Esc deshace la vista previa y no guarda nada.
        press(&mut app, KeyCode::Char('t')).await;
        press(&mut app, KeyCode::Down).await;
        assert_eq!(app.theme.id, "neon");
        assert!(screen(&mut app).contains("Neón"));
        press(&mut app, KeyCode::Esc).await;
        assert_eq!(app.theme.id, "clasico");
        assert!(!path.exists());

        // Enter lo guarda sin tocar el resto de la configuración.
        press(&mut app, KeyCode::Char('t')).await;
        press(&mut app, KeyCode::Down).await;
        press(&mut app, KeyCode::Enter).await;
        let saved = Config::load_from(&path).unwrap();
        assert_eq!(saved.theme, "neon");
        assert_eq!(saved.download_dir, Config::default().download_dir);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn every_theme_and_dialog_renders_at_any_size() {
        let tmp = tempfile::tempdir().unwrap();
        let mut app = app_with_conflict(tmp.path()).await;
        app.browser = Some(FileBrowser::new(tmp.path().to_path_buf()));
        app.modal_error = Some("error".into());
        app.speed_history = [0, 5_000_000, 1].into();
        for truecolor in [true, false] {
            app.truecolor = truecolor;
            for theme in &theme::THEMES {
                app.theme = theme;
                for mode in [
                    Mode::Normal,
                    Mode::AddMagnet,
                    Mode::FileBrowser,
                    Mode::Settings,
                    Mode::ConfirmDelete,
                    Mode::ConfirmOverwrite,
                    Mode::Themes,
                ] {
                    app.mode = mode;
                    for (w, h) in [(1, 1), (20, 5), (80, 24), (200, 60)] {
                        let mut terminal = Terminal::new(TestBackend::new(w, h)).unwrap();
                        terminal.draw(|f| ui::render(f, &mut app)).unwrap();
                        let rgb = |c| matches!(c, ratatui::style::Color::Rgb(..));
                        let buffer = terminal.backend().buffer();
                        let uses_rgb = buffer.content.iter().any(|c| rgb(c.fg) || rgb(c.bg));
                        assert!(truecolor || !uses_rgb, "{} {w}x{h}", theme.id);
                    }
                }
            }
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn footer_fits_in_80_columns() {
        let tmp = tempfile::tempdir().unwrap();
        let mut app = app_with_conflict(tmp.path()).await;
        for mode in [Mode::Normal, Mode::FileBrowser, Mode::ConfirmOverwrite] {
            app.mode = mode;
            let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
            terminal.draw(|f| ui::render(f, &mut app)).unwrap();
            let text = terminal.backend().to_string();
            let footer = text.lines().last().unwrap();
            let last = ["salir", "cancelar", "luego"];
            assert!(last.iter().any(|w| footer.contains(w)), "{footer}");
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn speed_graph_empties_and_stops_redrawing() {
        let tmp = tempfile::tempdir().unwrap();
        let mut app = app_with_conflict(tmp.path()).await;
        assert!(!app.sample_speed());
        app.speed_history.push_back(1000);
        for _ in 0..SPEED_SAMPLES - 1 {
            assert!(app.sample_speed());
        }
        assert!(!app.sample_speed());
        assert_eq!(app.speed_history.len(), SPEED_SAMPLES);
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
