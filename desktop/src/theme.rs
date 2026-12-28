use ratatui::style::{Color, Modifier, Style};

/// Every color lives here: changing the theme changes every app.
pub struct Theme {
    pub desk: Style,
    pub icon: Style,
    pub icon_on: Style,
    pub label: Style,
    pub bar: Style,
    pub bar_on: Style,
    pub bar_dim: Style,
    pub bar_alert: Style,
    pub title: Style,
    pub title_off: Style,
    pub body: Style,
    pub strong: Style,
    pub dim: Style,
    pub error: Style,
    pub field: Style,
    pub detail: Style,
    pub select: Style,
    pub select_off: Style,
    pub button: Style,
    pub button_on: Style,
    pub button_off: Style,
    /// Title of a group of items in a list.
    pub heading: Style,
    pub shadow: Style,
    pub toast: Style,
    pub canvas: Style,
    /// The 16 basic colors inside a canvas. `None`: the outer terminal's own.
    pub palette: Option<[(u8, u8, u8); 16]>,
}

impl Theme {
    pub fn detect() -> Self {
        let rich = std::env::var("COLORTERM").is_ok_and(|v| v == "truecolor" || v == "24bit");
        let c = |r, g, b, basic| if rich { Color::Rgb(r, g, b) } else { basic };
        let (black, white) = (c(16, 18, 24, Color::Black), c(255, 255, 255, Color::White));
        let gray = c(200, 203, 208, Color::Gray);
        let mid = c(92, 98, 110, Color::DarkGray);
        let teal = c(20, 98, 104, Color::Cyan);
        let navy = c(24, 48, 128, Color::Blue);
        let paper = c(250, 250, 246, Color::White);
        let s = |fg, bg| Style::new().fg(fg).bg(bg);
        let bold = Modifier::BOLD;
        Theme {
            desk: s(c(34, 118, 124, Color::Black), teal),
            icon: s(navy, gray),
            icon_on: s(white, navy),
            label: s(white, teal).add_modifier(bold),
            bar: s(black, gray),
            bar_on: s(white, navy).add_modifier(bold),
            bar_dim: s(mid, gray),
            bar_alert: s(white, c(176, 32, 32, Color::Red)).add_modifier(bold),
            title: s(white, navy).add_modifier(bold),
            title_off: s(gray, mid),
            body: s(black, gray),
            strong: s(black, gray).add_modifier(bold),
            dim: s(mid, gray),
            error: s(c(160, 20, 20, Color::Red), gray).add_modifier(bold),
            field: s(black, paper),
            detail: s(mid, paper),
            select: s(white, navy),
            select_off: s(black, c(176, 184, 204, Color::Gray)),
            button: s(black, c(226, 228, 232, Color::White)),
            button_on: s(white, navy).add_modifier(bold),
            button_off: s(c(150, 154, 162, Color::DarkGray), c(214, 216, 221, Color::White)),
            heading: s(mid, paper).add_modifier(bold),
            shadow: s(c(70, 84, 88, Color::DarkGray), c(8, 40, 44, Color::Black)),
            canvas: s(c(222, 224, 228, Color::Gray), c(18, 20, 28, Color::Black)),
            palette: rich.then_some([
                (40, 44, 54),
                (224, 84, 84),
                (92, 190, 100),
                (214, 176, 72),
                (92, 148, 240),
                (196, 120, 216),
                (72, 188, 196),
                (204, 206, 212),
                (112, 118, 132),
                (255, 124, 118),
                (136, 224, 136),
                (244, 214, 112),
                (134, 180, 255),
                (224, 156, 240),
                (120, 222, 228),
                (255, 255, 255),
            ]),
            toast: s(black, c(250, 224, 130, Color::Yellow)),
        }
    }
}
