use std::time::Duration;

use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::{Color, Modifier, Style, Stylize},
    text::{Line, Span},
    widgets::{
        Block, Clear, HighlightSpacing, List, ListItem, Paragraph, Row, Sparkline, Table, Wrap,
    },
};

use crate::{
    app::{App, Mode},
    input::TextInput,
    theme::{self, THEMES, Theme},
    torrent::{Snapshot, State},
};

pub fn render(frame: &mut Frame, app: &mut App) {
    let th = app.theme;
    frame.render_widget(Block::new().style(th.base()), frame.area());

    let [list, middle, status, footer] = Layout::vertical([
        Constraint::Percentage(40),
        Constraint::Min(8),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .areas(frame.area());

    render_table(frame, app, list);

    // La gráfica solo aparece si deja sitio de sobra al detalle.
    let (detail, graph) = if middle.width >= 90 {
        let [detail, graph] =
            Layout::horizontal([Constraint::Fill(1), Constraint::Percentage(32)]).areas(middle);
        (detail, Some(graph))
    } else {
        (middle, None)
    };
    let selected = app.table.selected().and_then(|i| app.torrents.items.get(i));
    render_detail(
        frame,
        th,
        selected.map(|t| (t.display_name(), &t.snapshot)),
        detail,
    );
    if let Some(area) = graph {
        render_speed(frame, app, area);
    }
    render_status(frame, app, status);
    render_footer(frame, th, app.mode, footer);

    match app.mode {
        Mode::Normal => {}
        Mode::AddMagnet => render_input_modal(
            frame,
            th,
            "Añadir magnet",
            "Pega un enlace magnet: y pulsa Enter",
            &app.input,
            app.modal_error.as_deref(),
        ),
        Mode::Settings => render_input_modal(
            frame,
            th,
            "Configuración",
            "Carpeta de descargas (solo para torrents nuevos)",
            &app.input,
            app.modal_error.as_deref(),
        ),
        Mode::FileBrowser => render_browser(frame, app),
        Mode::ConfirmDelete => render_confirm(frame, app),
        Mode::ConfirmOverwrite => render_conflict(frame, app),
        Mode::Themes => render_themes(frame, th),
    }

    if !app.truecolor {
        theme::reduce_colors(frame.buffer_mut());
    }
}

/// Panel con borde y título en los colores del tema.
fn panel(th: &Theme, title: impl Into<String>) -> Block<'static> {
    let title = Line::from(format!(" {} ", title.into()));
    Block::bordered()
        .border_type(th.border_type)
        .border_style(Style::new().fg(th.border))
        .title(title.style(Style::new().fg(th.title).add_modifier(Modifier::BOLD)))
        .style(th.base())
}

/// Dibuja un diálogo centrado y devuelve su interior.
fn modal(frame: &mut Frame, th: &Theme, title: &str, width: u16, height: u16) -> Rect {
    let area = centered(frame.area(), width, height);
    let block = panel(th, title).border_style(Style::new().fg(th.accent));
    let inner = block.inner(area);
    frame.render_widget(Clear, area);
    frame.render_widget(block, area);
    inner
}

/// Rectángulo centrado con ancho/alto máximos dentro de `area`.
fn centered(area: Rect, width: u16, height: u16) -> Rect {
    area.centered(
        Constraint::Length(width.min(area.width)),
        Constraint::Length(height.min(area.height)),
    )
}

fn state_color(th: &Theme, state: &State) -> Color {
    match state {
        State::Downloading => th.info,
        State::Completed => th.success,
        State::Error(_) => th.error,
        State::FetchingMetadata | State::Conflict { .. } | State::Checking | State::Paused => {
            th.warning
        }
    }
}

/// Estado abreviado para la tabla; el texto completo está en el detalle.
fn state_label(state: &State) -> &'static str {
    match state {
        State::FetchingMetadata => "Metadatos...",
        State::Conflict { .. } => "Ya existe",
        State::Checking => "Comprobando",
        State::Downloading => "Descargando",
        State::Completed => "Completado",
        State::Paused => "En pausa",
        State::Error(_) => "Error",
    }
}

fn state_text(state: &State) -> String {
    match state {
        State::FetchingMetadata => "Obteniendo metadatos...".into(),
        State::Conflict { count: 1, .. } => {
            "Ya existe un archivo con ese nombre (p para decidir)".into()
        }
        State::Conflict { count, .. } => {
            format!("Ya existen {count} archivos con esos nombres (p para decidir)")
        }
        State::Checking => "Comprobando archivos...".into(),
        State::Error(e) => format!("Error: {e}"),
        other => state_label(other).into(),
    }
}

// Anchos fijos de las columnas Tamaño, Velocidad, ETA y Estado ("● " incluido).
const FIXED_COLS: [u16; 4] = [10, 12, 8, 14];
/// Ancho reservado tras la barra para el porcentaje (" 100.0%").
const PCT_WIDTH: u16 = 7;
const HIGHLIGHT: &str = "▶ ";

fn render_table(frame: &mut Frame, app: &mut App, area: Rect) {
    let th = app.theme;
    let speed = Line::from(format!(
        " ↓ {}/s ",
        fmt_bytes(app.torrents.total_speed() as u64)
    ))
    .style(Style::new().fg(th.info).add_modifier(Modifier::BOLD))
    .right_aligned();

    if app.torrents.items.is_empty() {
        let block = panel(th, "torrent-tui").title(speed);
        let inner = block.inner(area);
        frame.render_widget(block, area);
        let text = vec![
            Line::from("Sin torrents todavía".bold()),
            Line::default(),
            Line::from(vec![
                "o".fg(th.accent).bold(),
                " abrir un .torrent     ".fg(th.muted),
                "m".fg(th.accent).bold(),
                " pegar un magnet".fg(th.muted),
            ]),
        ];
        let area = inner.centered_vertically(Constraint::Length(3.min(inner.height)));
        frame.render_widget(Paragraph::new(text).centered(), area);
        return;
    }

    let block = panel(th, format!("torrent-tui ({})", app.torrents.items.len())).title(speed);
    let row_w = block
        .inner(area)
        .width
        .saturating_sub(HIGHLIGHT.chars().count() as u16);
    // El nombre se ajusta al más largo, sin quitarle a la barra más de la mitad del hueco.
    let free = row_w.saturating_sub(FIXED_COLS.iter().sum::<u16>() + 5);
    let longest = app
        .torrents
        .items
        .iter()
        .map(|t| t.display_name().chars().count())
        .max()
        .unwrap_or(0)
        .min(40) as u16;
    let name_w = longest.min(free / 2).max(12);
    let widths = [
        Constraint::Length(name_w),
        Constraint::Fill(1),
        Constraint::Length(FIXED_COLS[0]),
        Constraint::Length(FIXED_COLS[1]),
        Constraint::Length(FIXED_COLS[2]),
        Constraint::Length(FIXED_COLS[3]),
    ];
    // Calculamos el ancho real de la columna de progreso igual que lo hará la tabla.
    let cols = Layout::horizontal(widths)
        .spacing(1)
        .split(Rect::new(0, 0, row_w, 1));
    let bar_w = cols[1].width.saturating_sub(PCT_WIDTH);

    let selected = app.table.selected();
    let rows: Vec<Row> = app
        .torrents
        .items
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let s = &t.snapshot;
            let color = state_color(th, &s.state);
            let known = s.total > 0;
            let mut progress = progress_bar(th, &s.state, s.progress(), bar_w);
            progress.push(Span::raw(if known {
                format!("{:>7}", format!("{:.1}%", s.progress() * 100.0))
            } else {
                format!("{:>7}", "-")
            }));
            let speed = if s.speed > 0.0 {
                format!("{}/s", fmt_bytes(s.speed as u64))
            } else {
                "-".into()
            };
            let row = Row::new(vec![
                Line::raw(truncate(t.display_name(), name_w as usize)),
                Line::from(progress),
                Line::raw(if known {
                    fmt_bytes(s.total)
                } else {
                    "-".into()
                })
                .right_aligned(),
                Line::raw(speed).right_aligned(),
                Line::raw(s.eta.map_or_else(|| "-".into(), fmt_duration)).right_aligned(),
                Line::styled(
                    format!("● {}", state_label(&s.state)),
                    Style::new().fg(color),
                ),
            ]);
            // El fondo va en la fila, no en `row_highlight_style`, que taparía el de la barra.
            if selected == Some(i) {
                row.style(th.selected())
            } else {
                row
            }
        })
        .collect();

    let header = ["Nombre", "Progreso", "Tamaño", "Velocidad", "ETA", "Estado"];
    let header = Row::new(header.iter().enumerate().map(|(i, text)| {
        let line = Line::from(*text);
        if (2..5).contains(&i) {
            line.right_aligned()
        } else {
            line
        }
    }))
    .style(Style::new().fg(th.muted).add_modifier(Modifier::BOLD));
    let table = Table::new(rows, widths)
        .column_spacing(1)
        .header(header)
        .highlight_symbol(HIGHLIGHT.fg(th.accent))
        .highlight_spacing(HighlightSpacing::Always)
        .block(block);

    frame.render_stateful_widget(table, area, &mut app.table);
}

/// Barra de progreso con bloques Unicode (resolución de 1/8 de carácter). Mientras descarga
/// usa el degradado del tema; en otro caso, el color del estado.
fn progress_bar(th: &Theme, state: &State, ratio: f64, width: u16) -> Vec<Span<'static>> {
    const PARTIAL: [&str; 8] = ["", "▏", "▎", "▍", "▌", "▋", "▊", "▉"];
    let width = width as usize;
    let eighths = (ratio.clamp(0.0, 1.0) * (width * 8) as f64).round() as usize;
    let (full, partial) = (eighths / 8, PARTIAL[eighths % 8]);
    let color = |i: usize| match state {
        State::Downloading => th.bar(i as f64 / width.saturating_sub(1).max(1) as f64),
        other => state_color(th, other),
    };
    let on_track = Style::new().bg(th.track);

    let mut spans = Vec::new();
    let mut start = 0;
    while start < full {
        // Un solo tramo por color: sin degradado, la barra entera.
        let end = (start + 1..full)
            .find(|i| color(*i) != color(start))
            .unwrap_or(full);
        spans.push(Span::styled(
            "█".repeat(end - start),
            on_track.fg(color(start)),
        ));
        start = end;
    }
    let mut used = full;
    if !partial.is_empty() {
        spans.push(Span::styled(partial, on_track.fg(color(full))));
        used += 1;
    }
    spans.push(Span::styled(" ".repeat(width - used), on_track));
    spans
}

/// Como `truncate`, pero quita el principio: de una ruta interesa el final.
fn truncate_start(s: &str, max: usize) -> String {
    let len = s.chars().count();
    if len <= max {
        s.to_string()
    } else {
        let tail: String = s.chars().skip(len + 1 - max.max(1)).collect();
        format!("…{tail}")
    }
}

/// Recorta a `max` caracteres añadiendo "…" si hace falta.
fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

fn render_detail(frame: &mut Frame, th: &Theme, sel: Option<(&str, &Snapshot)>, area: Rect) {
    let block = panel(th, "Detalle");
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let Some((name, s)) = sel else {
        return;
    };

    let label = |text: &'static str| Span::styled(text, Style::new().fg(th.muted));
    let width = inner.width as usize;
    let state = state_text(&s.state);
    // Los errores largos ocupan varias líneas; el resto de datos se recorta a una.
    let state_lines = ((state.chars().count() + 9).div_ceil(width.max(1)) as u16).clamp(1, 4);
    let [head, state_area, numbers, files] = Layout::vertical([
        Constraint::Length(2),
        Constraint::Length(state_lines),
        Constraint::Length(2),
        Constraint::Min(0),
    ])
    .areas(inner);

    let free = width.saturating_sub(9);
    frame.render_widget(
        Paragraph::new(vec![
            Line::from(vec![label("Nombre   "), truncate(name, free).bold()]),
            Line::from(vec![
                label("Carpeta  "),
                truncate_start(&s.output, free).into(),
            ]),
        ]),
        head,
    );
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            label("Estado   "),
            state.fg(state_color(th, &s.state)).bold(),
        ]))
        .wrap(Wrap { trim: false }),
        state_area,
    );
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            label("Bajado   "),
            format!("{} de {}", fmt_bytes(s.downloaded), fmt_bytes(s.total)).into(),
            label("   Faltan "),
            fmt_bytes(s.total.saturating_sub(s.downloaded)).into(),
            label("   Peers "),
            s.peers.to_string().into(),
        ])),
        numbers,
    );

    let widths = [
        Constraint::Fill(1),
        Constraint::Length(12),
        Constraint::Length(4),
        Constraint::Length(10),
    ];
    let name_w = Layout::horizontal(widths).spacing(1).split(files)[0].width as usize;
    let rows = s
        .files
        .iter()
        // Solo los que caben: un torrent puede tener decenas de miles.
        .take(files.height as usize)
        .map(|f| {
            let ratio = if f.size == 0 {
                1.0
            } else {
                f.downloaded as f64 / f.size as f64
            };
            // Un archivo ya bajado se ve como completado aunque el torrent siga en marcha.
            let state = if ratio >= 1.0 {
                &State::Completed
            } else {
                &s.state
            };
            Row::new(vec![
                Line::raw(truncate(&f.name, name_w)),
                Line::from(progress_bar(th, state, ratio, 12)),
                Line::raw(format!("{:.0}%", ratio * 100.0)).right_aligned(),
                Line::styled(fmt_bytes(f.size), Style::new().fg(th.muted)).right_aligned(),
            ])
        });
    frame.render_widget(Table::new(rows, widths).column_spacing(1), files);
}

/// Gráfica con la velocidad total de los últimos segundos (la más reciente, a la derecha).
fn render_speed(frame: &mut Frame, app: &App, area: Rect) {
    let th = app.theme;
    let width = area.width.saturating_sub(2) as usize;
    let recent: Vec<u64> = app
        .speed_history
        .iter()
        .rev()
        .take(width)
        .rev()
        .copied()
        .collect();
    let max = recent.iter().copied().max().unwrap_or(0);
    let mut block = panel(th, "Velocidad");
    if max > 0 {
        let peak = Line::from(format!(" máx. {}/s ", fmt_bytes(max)));
        block = block.title_bottom(peak.fg(th.muted).right_aligned());
    }
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if max == 0 {
        let area = inner.centered_vertically(Constraint::Length(1.min(inner.height)));
        let idle = Paragraph::new("Sin actividad").fg(th.muted).centered();
        frame.render_widget(idle, area);
        return;
    }
    let samples = std::iter::repeat_n(0, width - recent.len()).chain(recent);
    frame.render_widget(Sparkline::default().data(samples).max(max), inner);
    // El degradado es vertical: cuanto más alta la barra, más cerca del segundo color.
    let buffer = frame.buffer_mut();
    for (row, y) in (inner.top()..inner.bottom()).rev().enumerate() {
        let color = th.bar(row as f64 / inner.height.saturating_sub(1).max(1) as f64);
        for x in inner.left()..inner.right() {
            buffer[(x, y)].set_fg(color);
        }
    }
}

fn render_status(frame: &mut Frame, app: &App, area: Rect) {
    let th = app.theme;
    let count = |wanted: State| {
        app.torrents
            .items
            .iter()
            .filter(|t| t.snapshot.state == wanted)
            .count()
    };
    let mut spans = vec![Span::raw(" ")];
    if let Some(st) = &app.status {
        let color = if st.is_error { th.error } else { th.accent };
        spans.push(Span::styled(
            st.text.clone(),
            Style::new().fg(color).add_modifier(Modifier::BOLD),
        ));
    } else {
        for (n, text, color) in [
            (count(State::Downloading), "descargando", th.info),
            (count(State::Paused), "en pausa", th.warning),
            (count(State::Completed), "completado", th.success),
        ] {
            if n == 0 {
                continue;
            }
            let plural = if text == "completado" && n > 1 {
                "s"
            } else {
                ""
            };
            spans.push(Span::styled("● ", Style::new().fg(color)));
            spans.push(Span::styled(
                format!("{n} {text}{plural}   "),
                Style::new().fg(th.muted),
            ));
        }
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn render_footer(frame: &mut Frame, th: &Theme, mode: Mode, area: Rect) {
    let keys: &[(&str, &str)] = match mode {
        Mode::Normal => &[
            ("↑↓", "mover"),
            ("o", "abrir"),
            ("m", "magnet"),
            ("p", "pausa"),
            ("d", "quitar"),
            ("t", "tema"),
            ("c", "carpeta"),
            ("q", "salir"),
        ],
        Mode::AddMagnet | Mode::Settings => &[("Enter", "aceptar"), ("Esc", "cancelar")],
        Mode::FileBrowser => &[
            ("↑↓", "mover"),
            ("Enter", "abrir/añadir"),
            ("←", "carpeta superior"),
            ("Esc", "cancelar"),
        ],
        Mode::ConfirmDelete => &[("y", "confirmar"), ("n/Esc", "cancelar")],
        Mode::ConfirmOverwrite => &[
            ("y", "usar esos archivos"),
            ("n", "quitar de la lista"),
            ("Esc", "decidir luego"),
        ],
        Mode::Themes => &[("↑↓", "probar"), ("Enter", "guardar"), ("Esc", "cancelar")],
    };
    let mut spans = vec![Span::raw(" ")];
    for (key, text) in keys {
        spans.push(key.fg(th.accent).bold());
        spans.push(Span::styled(
            format!(" {text}  "),
            Style::new().fg(th.muted),
        ));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn render_input_modal(
    frame: &mut Frame,
    th: &Theme,
    title: &str,
    prompt: &str,
    input: &TextInput,
    error: Option<&str>,
) {
    let inner = modal(frame, th, title, 80, 6);
    // Mostramos solo el final del texto si no cabe, dejando una celda para el cursor.
    let width = inner.width.saturating_sub(3) as usize;
    let chars: Vec<char> = input.text().chars().collect();
    let visible: String = chars[chars.len().saturating_sub(width)..].iter().collect();
    let mut lines = vec![
        Line::from(prompt.to_string().fg(th.muted)),
        Line::from(vec![
            "> ".fg(th.accent).bold(),
            visible.into(),
            "█".fg(th.accent),
        ]),
    ];
    if let Some(e) = error {
        lines.push(Line::from(e.to_string().fg(th.error)));
    }
    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
}

/// Estilo del elemento elegido en una lista (invertido si el tema no tiene color de fondo).
fn list_selection(th: &Theme) -> Style {
    if th.selection == Color::Reset {
        Style::new().add_modifier(Modifier::REVERSED)
    } else {
        th.selected()
    }
}

fn render_browser(frame: &mut Frame, app: &mut App) {
    let th = app.theme;
    let Some(browser) = app.browser.as_mut() else {
        return;
    };
    let height = frame.area().height.saturating_sub(4).max(8);
    let title = format!("Abrir .torrent: {}", browser.title());
    let inner = modal(frame, th, &title, 80, height);

    let [list, msg] = Layout::vertical([Constraint::Min(1), Constraint::Length(1)]).areas(inner);
    let items: Vec<ListItem> = browser
        .entries
        .iter()
        .map(|e| {
            if e.is_dir {
                ListItem::new(format!("{}/", e.name)).fg(th.info)
            } else {
                ListItem::new(e.name.clone())
            }
        })
        .collect();
    let widget = List::new(items).highlight_style(list_selection(th));
    frame.render_stateful_widget(widget, list, &mut browser.state);
    if browser.entries.is_empty() {
        frame.render_widget(
            Paragraph::new("(sin carpetas ni .torrent)").fg(th.muted),
            list,
        );
    }
    if let Some(e) = &browser.error {
        frame.render_widget(Paragraph::new(e.as_str()).fg(th.error), msg);
    }
}

/// Selector de temas: cada uno enseña una muestra de sus propios colores.
fn render_themes(frame: &mut Frame, current: &Theme) {
    let inner = modal(frame, current, "Temas", 46, THEMES.len() as u16 + 2);
    // En ventanas muy bajas se desplaza para que el tema actual siempre se vea.
    let index = THEMES.iter().position(|t| t.id == current.id).unwrap_or(0);
    let visible = inner.height as usize;
    let skip = (index + 1).saturating_sub(visible);
    let lines: Vec<Line> = THEMES
        .iter()
        .enumerate()
        .skip(skip)
        .take(visible)
        .map(|(i, t)| {
            let marker = if i == index { HIGHLIGHT } else { "  " };
            let mut spans = vec![
                marker.fg(current.accent),
                Span::raw(format!("{:<24}", t.name)),
                Span::styled(" ", Style::new().bg(t.bg)),
            ];
            let on_bg = Style::new().bg(t.bg);
            spans.extend((0..8).map(|c| Span::styled("█", on_bg.fg(t.bar(c as f64 / 7.0)))));
            spans.extend([t.success, t.warning, t.error].map(|c| Span::styled(" ●", on_bg.fg(c))));
            spans.push(Span::styled(" ", on_bg));
            let line = Line::from(spans);
            if i == index {
                line.style(current.selected())
            } else {
                line
            }
        })
        .collect();
    frame.render_widget(Paragraph::new(lines), inner);
}

/// Opciones de un diálogo: la tecla destacada y lo que hace.
fn option_line(th: &Theme, options: &[(&'static str, &'static str)]) -> Line<'static> {
    let mut spans = Vec::new();
    for (key, text) in options {
        spans.push(format!("[{key}]").fg(th.accent).bold());
        spans.push(format!(" {text}   ").bold());
    }
    Line::from(spans)
}

fn render_confirm(frame: &mut Frame, app: &App) {
    let th = app.theme;
    let name = app
        .table
        .selected()
        .and_then(|i| app.torrents.items.get(i))
        .map(|t| t.display_name())
        .unwrap_or("");
    let inner = modal(frame, th, "Confirmar", 70, 5);
    // Un nombre largo ocuparía varias líneas y taparía las opciones.
    let name = truncate(name, inner.width.saturating_sub(22) as usize);
    frame.render_widget(
        Paragraph::new(vec![
            Line::from(format!("¿Quitar \"{name}\" de la lista?")),
            Line::from("Los archivos descargados no se borran.".fg(th.muted)),
            option_line(th, &[("y", "sí"), ("n", "no")]),
        ]),
        inner,
    );
}

fn render_conflict(frame: &mut Frame, app: &App) {
    let th = app.theme;
    let Some(t) = app.table.selected().and_then(|i| app.torrents.items.get(i)) else {
        return;
    };
    let State::Conflict { count, first } = &t.snapshot.state else {
        return;
    };
    let inner = modal(frame, th, "Archivos existentes", 76, 9);
    let line = |text: String| Line::from(truncate(&text, inner.width as usize));
    let folder_w = inner.width.saturating_sub(9) as usize;
    let existing = if *count == 1 {
        format!("Ya existe uno de sus archivos: {first}")
    } else {
        format!("Ya existen {count} de sus archivos, por ejemplo: {first}")
    };
    frame.render_widget(
        Paragraph::new(vec![
            line(format!("Torrent: {}", t.display_name())),
            Line::from(format!(
                "Carpeta: {}",
                truncate_start(&t.snapshot.output, folder_w)
            )),
            line(existing),
            Line::from("Si son de otra cosa, usarlos los sobrescribirá sin remedio.".fg(th.error)),
            Line::default(),
            option_line(th, &[("y", "usarlos y continuar la descarga")]),
            option_line(
                th,
                &[
                    ("n", "quitar el torrent (no toca los archivos)"),
                    ("Esc", "luego"),
                ],
            ),
        ]),
        inner,
    );
}

fn fmt_bytes(n: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut v = n as f64;
    let mut i = 0;
    while v >= 1024.0 && i < UNITS.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    match i {
        0 => format!("{n} B"),
        // Un decimal menos desde 1000 para no desbordar la columna.
        _ if v >= 1000.0 => format!("{v:.1} {}", UNITS[i]),
        _ => format!("{v:.2} {}", UNITS[i]),
    }
}

fn fmt_duration(d: Duration) -> String {
    let s = d.as_secs();
    let hours = s / 3600;
    if hours < 100 {
        format!("{hours:02}:{:02}:{:02}", s % 3600 / 60, s % 60)
    } else if hours < 1000 * 24 {
        format!("{}d {:02}h", hours / 24, hours % 24)
    } else {
        "∞".into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn width(spans: &[Span]) -> usize {
        spans.iter().map(Span::width).sum()
    }

    #[test]
    fn bar_always_fills_its_width() {
        for th in &THEMES {
            for w in [0, 1, 7, 40] {
                for ratio in [0.0, 0.003, 0.5, 0.999, 1.0, 7.0] {
                    let bar = progress_bar(th, &State::Downloading, ratio, w);
                    assert_eq!(width(&bar), w as usize, "{} {w} {ratio}", th.id);
                }
            }
        }
    }

    #[test]
    fn truncation_keeps_the_useful_end() {
        assert_eq!(truncate("abcdef", 4), "abc…");
        assert_eq!(truncate_start("/a/b/peli", 6), "…/peli");
        assert_eq!(truncate_start("/a", 6), "/a");
        assert_eq!(truncate_start("/a/b/peli", 0), "…");
    }

    #[test]
    fn columns_fit_their_content() {
        for n in [0, 1023, 1024 * 1023, 1024 * 1000, u64::MAX / 1024 / 1024] {
            assert!(fmt_bytes(n).len() <= FIXED_COLS[0] as usize, "{n}");
        }
        assert_eq!(fmt_duration(Duration::from_secs(3661)), "01:01:01");
        assert_eq!(fmt_duration(Duration::from_secs(101 * 3600)), "4d 05h");
        for secs in [0, 359_999, 360_000, 86_399_999, u64::MAX] {
            assert!(fmt_duration(Duration::from_secs(secs)).chars().count() <= 8);
        }
    }
}
