use ratatui::style::Color;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ThemeMode {
    Dark,
    Light,
}

/// Semantic colour tokens from the ez house style (dark default + light pair).
#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub bg: Color,
    pub surface: Color,
    pub raised: Color,
    pub hover: Color,
    pub line: Color,
    pub line_focus: Color,
    pub ink: Color,
    pub dim: Color,
    pub mute: Color,
    pub accent: Color,
    pub accent_fg: Color,
    pub ok: Color,
    pub ok_dim: Color,
    pub ok_emph: Color,
    pub warn: Color,
    pub bad: Color,
    pub bad_dim: Color,
    pub bad_emph: Color,
    pub hunk_bg: Color,
    pub empty_bg: Color,
}

impl Palette {
    pub const DARK: Palette = Palette {
        bg: Color::Rgb(23, 23, 25),         // #171719
        surface: Color::Rgb(19, 18, 23),    // #131217
        raised: Color::Rgb(33, 32, 35),     // #212023
        hover: Color::Rgb(38, 37, 42),      // #26252a
        line: Color::Rgb(35, 35, 38),       // #232326
        line_focus: Color::Rgb(58, 58, 62), // #3a3a3e
        ink: Color::Rgb(242, 242, 243),     // #f2f2f3
        dim: Color::Rgb(189, 189, 192),     // #bdbdc0
        mute: Color::Rgb(138, 140, 146),    // #8a8c92
        accent: Color::Rgb(56, 189, 248),   // #38bdf8
        accent_fg: Color::Rgb(8, 19, 26),   // #08131a
        ok: Color::Rgb(68, 162, 130),       // #44a282
        ok_dim: Color::Rgb(20, 40, 34),     // dark diff add
        ok_emph: Color::Rgb(32, 74, 60),    // dark diff add intra-line
        warn: Color::Rgb(217, 164, 65),     // #d9a441
        bad: Color::Rgb(229, 86, 111),      // #e5566f
        bad_dim: Color::Rgb(44, 26, 32),    // #2c1a20
        bad_emph: Color::Rgb(92, 37, 51),   // dark diff del intra-line
        hunk_bg: Color::Rgb(28, 33, 41),    // subtle sky-tinted dark bar
        empty_bg: Color::Rgb(23, 23, 26),   // split filler
    };

    pub const LIGHT: Palette = Palette {
        bg: Color::Rgb(249, 250, 251),         // #f9fafb
        surface: Color::Rgb(255, 255, 255),    // #ffffff
        raised: Color::Rgb(244, 244, 245),     // #f4f4f5
        hover: Color::Rgb(238, 238, 239),      // #eeeeef
        line: Color::Rgb(232, 232, 232),       // #e8e8e8
        line_focus: Color::Rgb(209, 213, 219), // #d1d5db
        ink: Color::Rgb(17, 17, 17),           // #111111
        dim: Color::Rgb(63, 65, 70),           // #3f4146
        mute: Color::Rgb(95, 99, 104),         // #5f6368
        accent: Color::Rgb(3, 105, 161),       // #0369a1
        accent_fg: Color::Rgb(255, 255, 255),
        ok: Color::Rgb(36, 123, 80), // #247b50
        ok_dim: Color::Rgb(231, 245, 238),
        ok_emph: Color::Rgb(186, 230, 208),
        warn: Color::Rgb(146, 64, 14),      // #92400e
        bad: Color::Rgb(196, 36, 42),       // #c4242a
        bad_dim: Color::Rgb(255, 237, 234), // #ffedea
        bad_emph: Color::Rgb(247, 197, 192),
        hunk_bg: Color::Rgb(238, 246, 252),
        empty_bg: Color::Rgb(246, 247, 249),
    };

    pub fn for_mode(mode: ThemeMode) -> &'static Palette {
        match mode {
            ThemeMode::Dark => &Self::DARK,
            ThemeMode::Light => &Self::LIGHT,
        }
    }
}
