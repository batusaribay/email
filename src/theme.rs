use std::sync::OnceLock;

pub use theme::{Role, Theme};

static THEME: OnceLock<Theme> = OnceLock::new();

pub fn init(decorated: bool) {
    let theme = if decorated {
        Theme::auto()
    } else {
        Theme::plain()
    };
    let _ = THEME.set(theme);
}

pub fn current() -> Theme {
    *THEME.get().unwrap_or(&Theme::plain())
}
