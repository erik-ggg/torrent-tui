use std::time::Duration;

use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::{Color, Modifier, Style, Stylize},
    text::{Line, Span},
    widgets::{Block, Clear, HighlightSpacing, List, ListItem, Paragraph, Row, Table, Wrap},
};

use crate::{
    app::{App, Mode},
    input::TextInput,
    torrent::{Snapshot, State},
};

pub fn render(frame: &mut Frame, app: &mut App) {
    let [list, detail, status, footer] = Layout::vertical([
        Constraint::Percentage(40),
        Constraint::Min(8),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .areas(frame.area());

    render_table(frame, app, list);
    let selected = app.table.selected().and_then(|i| app.torrents.items.get(i));
    render_detail(
        frame,
        selected.map(|t| (t.display_name(), &t.snapshot)),
        detail,
    );
    render_status(frame, app, status);
    render_footer(frame, app.mode, footer);

    match app.mode {
        Mode::Normal => {}
        Mode::AddMagnet => render_input_modal(
            frame,
            " Añadir magnet ",
            "Pega un enlace magnet: y pulsa Enter",
            &app.input,
            app.modal_error.as_deref(),
        ),
        Mode::Settings => render_input_modal(
            frame,
            " Configuración ",
            "Carpeta de descargas (solo para torrents nuevos)",
            &app.input,
            app.modal_error.as_deref(),
        ),
        Mode::FileBrowser => render_browser(frame, app),
        Mode::ConfirmDelete => render_confirm(frame, app),
        Mode::ConfirmOverwrite => render_conflict(frame, app),
    }
}

fn state_style(state: &State) -> (String, Color) {
    match state {
        State::FetchingMetadata => ("Obteniendo metadatos...".to_string(), Color::Yellow),
        State::Conflict { count, .. } => (
            format!("Ya existen {count} archivos con esos nombres (p para decidir)"),
            Color::Yellow,
        ),
        State::Checking => ("Comprobando archivos...".to_string(), Color::Yellow),
        State::Downloading => ("Descargando".to_string(), Color::Cyan),
        State::Completed => ("Completado".to_string(), Color::Green),
        State::Paused => ("En pausa".to_string(), Color::Yellow),
        State::Error(e) => (format!("Error: {e}"), Color::Red),
    }
}

// Anchos fijos de las columnas Tamaño, Velocidad, ETA y Estado.
const FIXED_COLS: [u16; 4] = [11, 12, 8, 12];
/// Ancho reservado tras la barra para el porcentaje (" 100.0%").
const PCT_WIDTH: u16 = 7;
const HIGHLIGHT: &str = "▶ ";

fn render_table(frame: &mut Frame, app: &mut App, area: Rect) {
    if app.torrents.items.is_empty() {
        frame.render_widget(
            Paragraph::new(
                "Sin torrents. Pulsa 'o' para abrir un .torrent o 'm' para pegar un magnet.",
            )
            .dark_gray()
            .block(Block::bordered().title(" torrent-tui ")),
            area,
        );
        return;
    }

    // El nombre se ajusta al más largo (entre 12 y 40) y la barra se queda el resto.
    let name_w = app
        .torrents
        .items
        .iter()
        .map(|t| t.display_name().chars().count())
        .max()
        .unwrap_or(0)
        .clamp(12, 40) as u16;
    let widths = [
        Constraint::Length(name_w),
        Constraint::Fill(1),
        Constraint::Length(FIXED_COLS[0]),
        Constraint::Length(FIXED_COLS[1]),
        Constraint::Length(FIXED_COLS[2]),
        Constraint::Length(FIXED_COLS[3]),
    ];
    // Calculamos el ancho real de la columna de progreso igual que lo hará la tabla.
    let inner = Block::bordered().inner(area);
    let row_w = inner.width.saturating_sub(HIGHLIGHT.chars().count() as u16);
    let cols = Layout::horizontal(widths)
        .spacing(1)
        .split(Rect::new(0, 0, row_w, 1));
    let bar_w = cols[1].width.saturating_sub(PCT_WIDTH);

    let rows: Vec<Row> = app
        .torrents
        .items
        .iter()
        .map(|t| {
            let s = &t.snapshot;
            let (text, color) = state_style(&s.state);
            // En la tabla el estado va abreviado; el error completo está en el detalle.
            let text = match s.state {
                State::Error(_) => "Error".to_string(),
                State::FetchingMetadata => "Metadatos...".to_string(),
                State::Conflict { .. } => "Ya existe".to_string(),
                State::Checking => "Comprobando".to_string(),
                _ => text,
            };
            let known = s.total > 0;
            let eta = s.eta.map(fmt_duration).unwrap_or_else(|| "-".into());
            let mut progress = progress_bar(s.progress(), bar_w, color);
            progress.push_span(Span::raw(if known {
                format!("{:>7}", format!("{:.1}%", s.progress() * 100.0))
            } else {
                format!("{:>7}", "-")
            }));
            Row::new(vec![
                Line::raw(truncate(t.display_name(), name_w as usize)),
                progress,
                Line::raw(if known {
                    fmt_bytes(s.total)
                } else {
                    "-".into()
                }),
                Line::raw(format!("{}/s", fmt_bytes(s.speed as u64))),
                Line::raw(eta),
                Line::styled(text, Style::new().fg(color)),
            ])
        })
        .collect();

    let title = format!(" torrent-tui ({}) ", rows.len());
    let table = Table::new(rows, widths)
        .column_spacing(1)
        .header(
            Row::new(["Nombre", "Progreso", "Tamaño", "Velocidad", "ETA", "Estado"])
                .style(Style::new().add_modifier(Modifier::BOLD)),
        )
        // Sin invertir colores para que la barra se siga viendo en la fila seleccionada.
        .row_highlight_style(Style::new().add_modifier(Modifier::BOLD))
        .highlight_symbol(HIGHLIGHT)
        .highlight_spacing(HighlightSpacing::Always)
        .block(Block::bordered().title(title));

    frame.render_stateful_widget(table, area, &mut app.table);
}

/// Barra de progreso con bloques Unicode (resolución de 1/8 de carácter).
fn progress_bar(ratio: f64, width: u16, color: Color) -> Line<'static> {
    const PARTIAL: [&str; 8] = ["", "▏", "▎", "▍", "▌", "▋", "▊", "▉"];
    let width = width as usize;
    let eighths = (ratio.clamp(0.0, 1.0) * (width * 8) as f64).round() as usize;
    let full = eighths / 8;
    let partial = PARTIAL[eighths % 8];
    let empty = width - full - usize::from(!partial.is_empty());
    Line::from(vec![
        Span::styled(
            format!("{}{partial}", "█".repeat(full)),
            Style::new().fg(color),
        ),
        Span::styled("░".repeat(empty), Style::new().fg(Color::DarkGray)),
    ])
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

fn render_detail(frame: &mut Frame, sel: Option<(&str, &Snapshot)>, area: Rect) {
    let block = Block::bordered().title(" Detalle ");
    let Some((name, s)) = sel else {
        frame.render_widget(block, area);
        return;
    };
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let [info, files] = Layout::vertical([Constraint::Length(5), Constraint::Min(0)]).areas(inner);
    let (state_text, color) = state_style(&s.state);
    let remaining = s.total.saturating_sub(s.downloaded);
    frame.render_widget(
        Paragraph::new(vec![
            Line::from(vec!["Nombre:  ".bold(), name.into()]),
            Line::from(vec!["Carpeta: ".bold(), s.output.as_str().into()]),
            Line::from(vec![
                "Estado:  ".bold(),
                Span::styled(
                    state_text,
                    Style::new().fg(color).add_modifier(Modifier::BOLD),
                ),
            ]),
            Line::from(format!(
                "Peers: {}   Descargado: {} de {}   Restante: {}",
                s.peers,
                fmt_bytes(s.downloaded),
                fmt_bytes(s.total),
                fmt_bytes(remaining)
            )),
            Line::from("Archivos:".bold()),
        ])
        .wrap(Wrap { trim: false }),
        info,
    );

    let items: Vec<ListItem> = s
        .files
        .iter()
        // Solo los que caben: un torrent puede tener decenas de miles.
        .take(files.height as usize)
        .map(|f| {
            let pct = if f.size == 0 {
                100.0
            } else {
                f.downloaded as f64 * 100.0 / f.size as f64
            };
            ListItem::new(format!("{}  ({}, {pct:.0}%)", f.name, fmt_bytes(f.size)))
        })
        .collect();
    frame.render_widget(List::new(items), files);
}

fn render_status(frame: &mut Frame, app: &App, area: Rect) {
    let total = app.torrents.items.len();
    let active = app
        .torrents
        .items
        .iter()
        .filter(|t| t.snapshot.state == State::Downloading)
        .count();
    let mut spans = vec![Span::raw(format!(
        " Descarga: {}/s  |  Torrents: {total} ({active} activos)",
        fmt_bytes(app.torrents.total_speed() as u64)
    ))];
    if let Some(st) = &app.status {
        let color = if st.is_error {
            Color::Red
        } else {
            Color::Yellow
        };
        spans.push(Span::raw("  |  "));
        spans.push(Span::styled(st.text.clone(), Style::new().fg(color)));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn render_footer(frame: &mut Frame, mode: Mode, area: Rect) {
    let text = match mode {
        Mode::Normal => {
            " ↑/↓ seleccionar  p pausa/reanudar  d quitar  m magnet  o abrir .torrent  c config  q salir"
        }
        Mode::AddMagnet | Mode::Settings => " Enter aceptar  Esc cancelar",
        Mode::FileBrowser => {
            " ↑/↓ mover  Enter abrir/añadir  Backspace/← carpeta superior  Esc cancelar"
        }
        Mode::ConfirmDelete => " y confirmar  n/Esc cancelar",
        Mode::ConfirmOverwrite => " y usar esos archivos  n quitar de la lista  Esc decidir luego",
    };
    frame.render_widget(Paragraph::new(text).dark_gray(), area);
}

/// Rectángulo centrado con ancho/alto máximos dentro de `area`.
fn centered(area: Rect, width: u16, height: u16) -> Rect {
    area.centered(
        Constraint::Length(width.min(area.width)),
        Constraint::Length(height.min(area.height)),
    )
}

fn render_input_modal(
    frame: &mut Frame,
    title: &str,
    prompt: &str,
    input: &TextInput,
    error: Option<&str>,
) {
    let area = centered(frame.area(), 80, 6);
    frame.render_widget(Clear, area);
    let block = Block::bordered().title(title.to_string());
    let inner = block.inner(area);
    frame.render_widget(block, area);

    // Mostramos solo el final del texto si no cabe, dejando una celda para el cursor.
    let width = inner.width.saturating_sub(3) as usize;
    let chars: Vec<char> = input.text().chars().collect();
    let visible: String = chars[chars.len().saturating_sub(width)..].iter().collect();
    let mut lines = vec![
        Line::from(prompt.to_string()),
        Line::from(vec!["> ".bold(), visible.into(), "█".into()]),
    ];
    if let Some(e) = error {
        lines.push(Line::from(e.to_string().red()));
    }
    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
}

fn render_browser(frame: &mut Frame, app: &mut App) {
    let Some(browser) = app.browser.as_mut() else {
        return;
    };
    let area = centered(
        frame.area(),
        80,
        frame.area().height.saturating_sub(4).max(8),
    );
    frame.render_widget(Clear, area);
    let block = Block::bordered().title(format!(" Abrir .torrent: {} ", browser.title()));
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let [list, msg] = Layout::vertical([Constraint::Min(1), Constraint::Length(1)]).areas(inner);
    let items: Vec<ListItem> = browser
        .entries
        .iter()
        .map(|e| {
            if e.is_dir {
                ListItem::new(format!("{}/", e.name)).blue()
            } else {
                ListItem::new(e.name.clone())
            }
        })
        .collect();
    let widget = List::new(items).highlight_style(Style::new().add_modifier(Modifier::REVERSED));
    frame.render_stateful_widget(widget, list, &mut browser.state);
    if browser.entries.is_empty() {
        frame.render_widget(
            Paragraph::new("(sin carpetas ni .torrent)").dark_gray(),
            list,
        );
    }
    if let Some(e) = &browser.error {
        frame.render_widget(Paragraph::new(e.as_str()).red(), msg);
    }
}

fn render_confirm(frame: &mut Frame, app: &App) {
    let name = app
        .table
        .selected()
        .and_then(|i| app.torrents.items.get(i))
        .map(|t| t.display_name())
        .unwrap_or("");
    let area = centered(frame.area(), 70, 5);
    // Un nombre largo ocuparía varias líneas y taparía las opciones.
    let name = truncate(name, area.width.saturating_sub(24) as usize);
    frame.render_widget(Clear, area);
    frame.render_widget(
        Paragraph::new(vec![
            Line::from(format!("¿Quitar \"{name}\" de la lista?")),
            Line::from("Los archivos descargados no se borran."),
            Line::from("[y] sí   [n] no".bold()),
        ])
        .wrap(Wrap { trim: false })
        .block(Block::bordered().title(" Confirmar ")),
        area,
    );
}

fn render_conflict(frame: &mut Frame, app: &App) {
    let Some(t) = app.table.selected().and_then(|i| app.torrents.items.get(i)) else {
        return;
    };
    let State::Conflict { count, first } = &t.snapshot.state else {
        return;
    };
    let area = centered(frame.area(), 76, 9);
    let width = area.width.saturating_sub(2) as usize;
    let line = |text: String| Line::from(truncate(&text, width));
    frame.render_widget(Clear, area);
    frame.render_widget(
        Paragraph::new(vec![
            line(format!("Torrent: {}", t.display_name())),
            line(format!("Carpeta: {}", t.snapshot.output)),
            line(format!("Ya existen {count} de sus archivos: {first}")),
            Line::from("Si son de otra cosa, usarlos los sobrescribirá sin remedio.".red()),
            Line::default(),
            Line::from("[y] usarlos y continuar la descarga".bold()),
            Line::from("[n] quitar el torrent (no toca los archivos)   [Esc] luego".bold()),
        ])
        .block(Block::bordered().title(" Archivos existentes ")),
        area,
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
    if i == 0 {
        format!("{n} B")
    } else {
        format!("{v:.2} {}", UNITS[i])
    }
}

fn fmt_duration(d: Duration) -> String {
    let s = d.as_secs();
    format!("{:02}:{:02}:{:02}", s / 3600, s % 3600 / 60, s % 60)
}
