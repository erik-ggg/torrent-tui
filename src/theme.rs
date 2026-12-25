use ratatui::{
    buffer::Buffer,
    style::{Color, Modifier, Style},
    widgets::BorderType,
};

/// Colores de la interfaz. `Color::Reset` significa "el de la terminal".
#[derive(Debug, PartialEq)]
pub struct Theme {
    /// Nombre en `config.toml`.
    pub id: &'static str,
    pub name: &'static str,
    pub bg: Color,
    pub fg: Color,
    /// Textos secundarios.
    pub muted: Color,
    pub border: Color,
    pub title: Color,
    /// Teclas, marcador de selección y bordes de los diálogos.
    pub accent: Color,
    /// Fondo de la fila seleccionada.
    pub selection: Color,
    pub info: Color,
    pub success: Color,
    pub warning: Color,
    pub error: Color,
    /// Parte vacía de las barras de progreso.
    pub track: Color,
    /// Degradado de las barras y de la gráfica (sin él, se usa `info`).
    pub gradient: Option<(Color, Color)>,
    pub border_type: BorderType,
}

const fn rgb(hex: u32) -> Color {
    Color::Rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

/// Temas disponibles; el primero es el predeterminado.
pub static THEMES: [Theme; 9] = [
    Theme {
        id: "clasico",
        name: "Clásico (tu terminal)",
        bg: Color::Reset,
        fg: Color::Reset,
        muted: Color::DarkGray,
        border: Color::Reset,
        title: Color::Reset,
        accent: Color::Cyan,
        selection: Color::Reset,
        info: Color::Cyan,
        success: Color::Green,
        warning: Color::Yellow,
        error: Color::Red,
        track: Color::DarkGray,
        gradient: None,
        border_type: BorderType::Plain,
    },
    Theme {
        id: "neon",
        name: "Neón",
        bg: rgb(0x0a0118),
        fg: rgb(0xf5e9ff),
        muted: rgb(0xa58ad0),
        border: rgb(0xb026ff),
        title: rgb(0xff2bd6),
        accent: rgb(0x00f0ff),
        selection: rgb(0x34105c),
        info: rgb(0x00f0ff),
        success: rgb(0x39ff14),
        warning: rgb(0xffe600),
        error: rgb(0xff5277),
        track: rgb(0x2a1245),
        gradient: Some((rgb(0xff2bd6), rgb(0x00f0ff))),
        border_type: BorderType::Rounded,
    },
    Theme {
        id: "tokyo-night",
        name: "Tokyo Night",
        bg: rgb(0x1a1b26),
        fg: rgb(0xc0caf5),
        muted: rgb(0x8c95c4),
        border: rgb(0x565f89),
        title: rgb(0x7aa2f7),
        accent: rgb(0xbb9af7),
        selection: rgb(0x2f3549),
        info: rgb(0x7dcfff),
        success: rgb(0x9ece6a),
        warning: rgb(0xe0af68),
        error: rgb(0xf7768e),
        track: rgb(0x292e42),
        gradient: Some((rgb(0x7aa2f7), rgb(0xbb9af7))),
        border_type: BorderType::Rounded,
    },
    Theme {
        id: "dracula",
        name: "Dracula",
        bg: rgb(0x282a36),
        fg: rgb(0xf8f8f2),
        muted: rgb(0xa0a9d0),
        border: rgb(0x6272a4),
        title: rgb(0xff79c6),
        accent: rgb(0xbd93f9),
        selection: rgb(0x44475a),
        info: rgb(0x8be9fd),
        success: rgb(0x50fa7b),
        warning: rgb(0xf1fa8c),
        error: rgb(0xff7b7b),
        track: rgb(0x3b3e50),
        gradient: Some((rgb(0xbd93f9), rgb(0xff79c6))),
        border_type: BorderType::Rounded,
    },
    Theme {
        id: "catppuccin",
        name: "Catppuccin Mocha",
        bg: rgb(0x1e1e2e),
        fg: rgb(0xcdd6f4),
        muted: rgb(0x9399b2),
        border: rgb(0x585b70),
        title: rgb(0xcba6f7),
        accent: rgb(0xf5c2e7),
        selection: rgb(0x393b50),
        info: rgb(0x89b4fa),
        success: rgb(0xa6e3a1),
        warning: rgb(0xf9e2af),
        error: rgb(0xf38ba8),
        track: rgb(0x313244),
        gradient: Some((rgb(0x89b4fa), rgb(0xf5c2e7))),
        border_type: BorderType::Rounded,
    },
    Theme {
        id: "nord",
        name: "Nord",
        bg: rgb(0x2e3440),
        fg: rgb(0xeceff4),
        muted: rgb(0xa7b1c5),
        border: rgb(0x5c6880),
        title: rgb(0x8fbcbb),
        accent: rgb(0x88c0d0),
        selection: rgb(0x434c5e),
        info: rgb(0x8fb6d9),
        success: rgb(0xa3be8c),
        warning: rgb(0xebcb8b),
        error: rgb(0xe8919a),
        track: rgb(0x3f4758),
        gradient: Some((rgb(0x5e81ac), rgb(0x88c0d0))),
        border_type: BorderType::Rounded,
    },
    Theme {
        id: "gruvbox",
        name: "Gruvbox",
        bg: rgb(0x282828),
        fg: rgb(0xebdbb2),
        muted: rgb(0xa89984),
        border: rgb(0x7c6f64),
        title: rgb(0xfabd2f),
        accent: rgb(0xfe8019),
        selection: rgb(0x45403d),
        info: rgb(0x83a598),
        success: rgb(0xb8bb26),
        warning: rgb(0xfabd2f),
        error: rgb(0xff6b57),
        track: rgb(0x3c3836),
        gradient: Some((rgb(0xfe8019), rgb(0xfabd2f))),
        border_type: BorderType::Rounded,
    },
    Theme {
        id: "matrix",
        name: "Matrix",
        bg: rgb(0x000a02),
        fg: rgb(0xa8ffb8),
        muted: rgb(0x4fb368),
        border: rgb(0x0f7a2b),
        title: rgb(0x00ff41),
        accent: rgb(0x00ff41),
        selection: rgb(0x0a3d1a),
        info: rgb(0x00ff41),
        success: rgb(0xb6ff00),
        warning: rgb(0xe5ff5a),
        error: rgb(0xff6f66),
        track: rgb(0x0b2b14),
        gradient: Some((rgb(0x007a2c), rgb(0x00ff41))),
        border_type: BorderType::Plain,
    },
    Theme {
        id: "papel",
        name: "Papel (claro)",
        bg: rgb(0xfaf8f5),
        fg: rgb(0x2b2b33),
        muted: rgb(0x63636e),
        border: rgb(0xb9b4aa),
        title: rgb(0x7c3aed),
        accent: rgb(0xb01e53),
        selection: rgb(0xe6def7),
        info: rgb(0x1864ab),
        success: rgb(0x23692a),
        warning: rgb(0x8a4a00),
        error: rgb(0xb42323),
        track: rgb(0xdedad1),
        gradient: Some((rgb(0x4c6ef5), rgb(0xc2255c))),
        border_type: BorderType::Rounded,
    },
];

impl Theme {
    /// Busca un tema por su nombre de configuración; si no existe, el predeterminado.
    pub fn find(id: &str) -> &'static Theme {
        THEMES.iter().find(|t| t.id == id).unwrap_or(&THEMES[0])
    }

    /// El tema que está `step` posiciones más allá en la lista, dando la vuelta.
    pub fn step(&self, step: isize) -> &'static Theme {
        let current = THEMES.iter().position(|t| t.id == self.id).unwrap_or(0);
        let len = THEMES.len() as isize;
        &THEMES[(current as isize + step).rem_euclid(len) as usize]
    }

    pub fn base(&self) -> Style {
        Style::new().fg(self.fg).bg(self.bg)
    }

    /// Fila seleccionada. Sin color de fondo propio basta con la negrita y el marcador.
    pub fn selected(&self) -> Style {
        Style::new().bg(self.selection).add_modifier(Modifier::BOLD)
    }

    /// Color de las barras en la posición `at` (de 0 a 1).
    pub fn bar(&self, at: f64) -> Color {
        match self.gradient {
            Some((from, to)) => mix(from, to, at),
            None => self.info,
        }
    }
}

fn mix(from: Color, to: Color, at: f64) -> Color {
    let (Color::Rgb(r1, g1, b1), Color::Rgb(r2, g2, b2)) = (from, to) else {
        return from;
    };
    let at = at.clamp(0.0, 1.0);
    let channel = |a: u8, b: u8| (a as f64 + (b as f64 - a as f64) * at).round() as u8;
    Color::Rgb(channel(r1, r2), channel(g1, g2), channel(b1, b2))
}

/// Si la terminal anuncia color de 24 bits. En Windows lo admiten todas las consolas desde
/// Windows 10, pero no lo anuncian.
pub fn supports_truecolor() -> bool {
    cfg!(windows)
        || std::env::var("COLORTERM").is_ok_and(|v| {
            let v = v.to_ascii_lowercase();
            v.contains("truecolor") || v.contains("24bit")
        })
}

/// Aproxima los colores de 24 bits a la paleta de 256, para terminales que no los admiten.
pub fn reduce_colors(buffer: &mut Buffer) {
    for cell in &mut buffer.content {
        cell.fg = to_256(cell.fg);
        cell.bg = to_256(cell.bg);
    }
}

fn to_256(color: Color) -> Color {
    let Color::Rgb(r, g, b) = color else {
        return color;
    };
    const LEVELS: [u8; 6] = [0, 95, 135, 175, 215, 255];
    let distance = |c: [u8; 3]| -> u32 {
        [r, g, b]
            .iter()
            .zip(c)
            .map(|(a, b)| (*a as i32 - b as i32).pow(2) as u32)
            .sum()
    };
    let nearest = |v: u8| -> usize {
        (0..LEVELS.len())
            .min_by_key(|i| LEVELS[*i].abs_diff(v))
            .unwrap_or(0)
    };
    // La paleta tiene un cubo de 6x6x6 colores y una escala de 24 grises: gana el más cercano.
    let (ri, gi, bi) = (nearest(r), nearest(g), nearest(b));
    let cube = distance([LEVELS[ri], LEVELS[gi], LEVELS[bi]]);
    let average = (r as u32 + g as u32 + b as u32) / 3;
    let gray_index = (average.saturating_sub(3) / 10).min(23) as u8;
    let gray = 8 + 10 * gray_index;
    if distance([gray; 3]) < cube {
        Color::Indexed(232 + gray_index)
    } else {
        Color::Indexed((16 + 36 * ri + 6 * gi + bi) as u8)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Contraste según WCAG (de 1 a 21).
    fn contrast(a: Color, b: Color) -> f64 {
        let luminance = |c: Color| {
            let Color::Rgb(r, g, b) = c else {
                panic!("se esperaba un color RGB")
            };
            let f = |v: u8| {
                let v = v as f64 / 255.0;
                if v <= 0.04045 {
                    v / 12.92
                } else {
                    ((v + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * f(r) + 0.7152 * f(g) + 0.0722 * f(b)
        };
        let (x, y) = (luminance(a), luminance(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }

    #[test]
    fn themes_are_readable() {
        let mut problems = Vec::new();
        for t in THEMES.iter().filter(|t| t.bg != Color::Reset) {
            let texts = [
                ("fg", t.fg),
                ("muted", t.muted),
                ("title", t.title),
                ("accent", t.accent),
                ("info", t.info),
                ("success", t.success),
                ("warning", t.warning),
                ("error", t.error),
            ];
            for (name, color) in texts {
                for (on, bg, min) in [("bg", t.bg, 4.5), ("selection", t.selection, 3.0)] {
                    let c = contrast(color, bg);
                    if c < min {
                        problems.push(format!("{}: {name} sobre {on} = {c:.1}", t.id));
                    }
                }
            }
        }
        assert!(problems.is_empty(), "{problems:#?}");
    }

    #[test]
    fn ids_are_unique_and_unknown_falls_back() {
        for t in &THEMES {
            assert_eq!(THEMES.iter().filter(|o| o.id == t.id).count(), 1);
            assert_eq!(Theme::find(t.id), t);
        }
        assert_eq!(Theme::find("no-existe").id, "clasico");
    }

    #[test]
    fn stepping_wraps_around() {
        assert_eq!(THEMES[0].step(-1).id, THEMES[THEMES.len() - 1].id);
        assert_eq!(THEMES[THEMES.len() - 1].step(1).id, THEMES[0].id);
    }

    #[test]
    fn gradient_and_256_colors() {
        assert_eq!(mix(rgb(0x000000), rgb(0xffffff), 0.5), rgb(0x808080));
        assert_eq!(mix(Color::Cyan, Color::Red, 0.5), Color::Cyan);
        assert_eq!(to_256(rgb(0xff0000)), Color::Indexed(196));
        assert_eq!(to_256(rgb(0xffffff)), Color::Indexed(231));
        assert_eq!(to_256(rgb(0x808080)), Color::Indexed(244));
        assert_eq!(to_256(Color::Reset), Color::Reset);
    }
}
