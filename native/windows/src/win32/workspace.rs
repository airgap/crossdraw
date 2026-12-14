use super::*;
use crate::preferences::{Backdrop, Dock, Workspace};
use windows_sys::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};

pub(super) const HIDE: usize = 730;
const RIGHT: usize = 731;
const BOTTOM: usize = 732;
const SYSTEM: usize = 733;
const LIGHT: usize = 734;
const DARK: usize = 735;
const ENGLISH: usize = 736;
const SPANISH: usize = 737;
pub(super) const THUMB: usize = 738;

thread_local! {
    // Native menus and dialog captions must use one language for their whole lifetime.
    static SETTINGS: OnceCell<(PathBuf, Cell<Workspace>)> = const { OnceCell::new() };
    static SPANISH_UI: Cell<bool> = const { Cell::new(false) };
    static HIGH_CONTRAST: Cell<bool> = const { Cell::new(true) };
}

pub(super) fn is_spanish() -> bool {
    SPANISH_UI.get()
}

pub(super) fn dock() -> Dock {
    current().map_or(Dock::Hidden, |state| state.dock)
}

pub(super) unsafe fn contrast() -> Result<(), String> {
    let mut flags = HIGHCONTRASTW {
        cbSize: size_of::<HIGHCONTRASTW>() as u32,
        ..Default::default()
    };
    if SystemParametersInfoW(
        SPI_GETHIGHCONTRAST,
        flags.cbSize,
        std::ptr::from_mut(&mut flags).cast(),
        0,
    ) == 0
    {
        HIGH_CONTRAST.set(true);
        return Err(last_error());
    }
    HIGH_CONTRAST.set(flags.dwFlags & HCF_HIGHCONTRASTON != 0);
    Ok(())
}

fn current() -> Option<Workspace> {
    SETTINGS.with(|s| s.get().map(|(_, w)| w.get()))
}

pub(super) fn load(path: PathBuf) -> Result<(), String> {
    let state = Workspace::load(&path).map_err(|e| {
        trf(
            "Workspace settings are disabled. Repair or move {0} and restart. {1}",
            &[&path.display().to_string(), &e],
        )
    })?;
    SETTINGS.with(|s| {
        s.set((path, Cell::new(state)))
            .map_err(|_| tr("Settings already loaded"))
    })?;
    SPANISH_UI.set(state.spanish);
    Ok(())
}

pub(super) unsafe fn menu(view: HMENU) -> Result<(), String> {
    menu_text(view, MF_SEPARATOR, 0, "")?;
    for (title, items) in [
        (
            "Tool &panel",
            &[
                (HIDE, "&Hidden"),
                (RIGHT, "&Right"),
                (BOTTOM, "&Bottom"),
                (THUMB, "&Thumb rail"),
            ][..],
        ),
        (
            "Workspace &color",
            &[(SYSTEM, "&System"), (LIGHT, "&Light"), (DARK, "&Dark")][..],
        ),
        (
            "Lan&guage",
            &[(ENGLISH, "&English"), (SPANISH, "E&spañol")][..],
        ),
    ] {
        let popup = submenu(view, tr(title))?;
        for &(id, name) in items {
            menu_text(popup, MF_STRING, id, tr(name))?;
        }
    }
    Ok(())
}

pub(super) unsafe fn checks(menu: HMENU) {
    let settings = current();
    let Workspace {
        dock,
        backdrop,
        spanish,
    } = settings.unwrap_or_default();
    for (id, selected) in [
        (HIDE, dock == Dock::Hidden),
        (RIGHT, dock == Dock::Right),
        (BOTTOM, dock == Dock::Bottom),
        (THUMB, dock == Dock::Thumb),
        (SYSTEM, backdrop == Backdrop::System),
        (LIGHT, backdrop == Backdrop::Light),
        (DARK, backdrop == Backdrop::Dark),
        (ENGLISH, !spanish),
        (SPANISH, spanish),
    ] {
        EnableMenuItem(
            menu,
            id as u32,
            if settings.is_some() {
                MF_ENABLED
            } else {
                MF_GRAYED
            },
        );
        CheckMenuItem(
            menu,
            id as u32,
            if selected { MF_CHECKED } else { MF_UNCHECKED },
        );
    }
}

pub(super) unsafe fn change(hwnd: HWND, id: usize) -> Result<(), String> {
    let mut next = current().ok_or("Settings unavailable")?;
    let previous = next;
    match id {
        HIDE => next.dock = Dock::Hidden,
        RIGHT => next.dock = Dock::Right,
        BOTTOM => next.dock = Dock::Bottom,
        THUMB => next.dock = Dock::Thumb,
        SYSTEM => next.backdrop = Backdrop::System,
        LIGHT => next.backdrop = Backdrop::Light,
        DARK => next.backdrop = Backdrop::Dark,
        ENGLISH | SPANISH => next.spanish = id == SPANISH,
        _ => unreachable!(),
    }
    if previous == next {
        return Ok(());
    }
    SETTINGS.with(|s| -> Result<(), String> {
        let (path, settings) = s.get().ok_or(tr("Settings unavailable"))?;
        next.save(path)?;
        settings.set(next);
        Ok(())
    })?;
    if previous.dock != next.dock {
        hover(hwnd, None);
        panel::layout(hwnd)?;
    }
    refresh(hwnd);
    if previous.spanish != next.spanish && next.spanish != is_spanish() {
        let english = "Reopen Crossdraw to use the new language.";
        let label = format!("{english}\n\n{}", spanish::translate(english));
        if ask(hwnd, &label, "Crossdraw", MB_OK | MB_ICONINFORMATION) == 0 {
            return Err(last_error());
        }
    }
    Ok(())
}

fn background(choice: Backdrop, high_contrast: bool) -> Option<COLORREF> {
    match (choice, high_contrast) {
        (Backdrop::Light, false) => Some(0xe9e5df),
        (Backdrop::Dark, false) => Some(0x302a26),
        _ => None,
    }
}

pub(super) unsafe fn fill(dc: HDC, canvas: &RECT) {
    let choice = current().map_or(Backdrop::System, |w| w.backdrop);
    let brush = match background(choice, HIGH_CONTRAST.get()) {
        Some(color) => {
            SetDCBrushColor(dc, color);
            GetStockObject(DC_BRUSH)
        }
        None => GetSysColorBrush(COLOR_APPWORKSPACE),
    };
    FillRect(dc, canvas, brush);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn high_contrast_always_uses_the_system_workspace() {
        for choice in [Backdrop::System, Backdrop::Light, Backdrop::Dark] {
            assert_eq!(background(choice, true), None);
        }
        assert_eq!(background(Backdrop::System, false), None);
        assert_ne!(
            background(Backdrop::Dark, false),
            background(Backdrop::Light, false)
        );
    }
}
