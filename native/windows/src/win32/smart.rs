use super::lettering::{layer_row, wide};
use super::mask::{keys, REDO, UNDO};
use super::sizing::{modal, template};
use super::*;
use crate::linked::Linked;
use crossdraw_engine::{list_smart_objects, SmartPng};
use std::rc::Rc;
use windows_sys::Win32::{
    System::SystemServices::SS_OWNERDRAW,
    UI::{
        Controls::DRAWITEMSTRUCT,
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
    },
};

const LIST: i32 = 80;
const IMAGE: i32 = 81;
const STATUS: i32 = 82;
const REPLACE: i32 = 83;
const TITLE: &str = "Embedded PNG sources";
const LINK_TITLE: &str = "Linked PNG sources";
const LINK_HINT:&str="Choose a PNG with the listed name and size. Ctrl+Z and Ctrl+Y follow changes across all links. Save Copy keeps the link and its refreshed pixels.";
const HEADING: &str = "&Images by board and layer";
const PREVIEW_LABEL: &str = "Source before filters and transforms";
const HINT: &str = "Choose an 8-bit sRGB PNG of the same size. Ctrl+Z and Ctrl+Y apply to the selected image. Save Copy keeps all replacements.";
const UNLISTED: &str = "Windows could not list every editable layer.";
const UNAVAILABLE: &str = "Layer editor unavailable.";

enum Source {
    Embedded(SmartPng),
    Linked(Linked),
}

impl Source {
    fn modified(&self) -> bool {
        match self {
            Self::Embedded(copy) => copy.is_modified(),
            Self::Linked(copy) => copy.modified(),
        }
    }
    fn size(&self) -> (u32, u32) {
        match self {
            Self::Embedded(copy) => copy.size(),
            Self::Linked(copy) => {
                let layer = &copy.layers[copy.selected].0;
                (layer.width, layer.height)
            }
        }
    }
}

struct Draft {
    copy: Source,
    rows: Vec<Vec<u16>>,
    preview: Rc<Vec<u8>>,
}

pub(super) unsafe fn edit(hwnd: HWND, source: &[u8]) -> Result<(), String> {
    let layers = list_smart_objects(source)?;
    let first = layers.first().ok_or(tr("No editable PNG sources. Choose an uncompressed sRGB .crow v3 drawing with unlocked, embedded PNG images on a static board."))?;
    let copy = SmartPng::open(source, &first.layer_id)?;
    let rows = layers
        .iter()
        .enumerate()
        .map(|(i, l)| wide(&layer_row(i, &l.board_id, &l.board_name, &l.name)))
        .collect();
    show(hwnd, Source::Embedded(copy), rows)
}

pub(super) unsafe fn refresh_links(hwnd: HWND, source: &[u8]) -> Result<(), String> {
    let copy = Linked::open(source)?;
    let rows = copy
        .layers
        .iter()
        .enumerate()
        .map(|(i, (layer, name))| {
            let label = layer_row(i, &layer.board_id, &layer.board_name, &layer.name);
            wide(&format!("{} · {label}", super::lettering::clean(name, 96)))
        })
        .collect();
    show(hwnd, Source::Linked(copy), rows)
}

unsafe fn show(hwnd: HWND, copy: Source, rows: Vec<Vec<u16>>) -> Result<(), String> {
    let (title, hint) = match &copy {
        Source::Embedded(_) => (TITLE, HINT),
        Source::Linked(_) => (LINK_TITLE, LINK_HINT),
    };
    let mut draft = Draft {
        copy,
        rows,
        preview: Rc::default(),
    };
    let list = WS_TABSTOP | WS_BORDER | WS_VSCROLL | (LBS_NOTIFY | LBS_NOINTEGRALHEIGHT) as u32;
    let controls = template(
        hwnd,
        tr(title),
        [384, 260],
        &[
            ("Static", 0xffff, [8, 6, 368, 10], 0, tr(HEADING)),
            ("ListBox", LIST as u16, [8, 18, 368, 50], list, tr(HEADING)),
            ("Static", 0xffff, [8, 75, 368, 10], 0, tr(PREVIEW_LABEL)),
            (
                "Static",
                IMAGE as u16,
                [8, 87, 368, 90],
                SS_OWNERDRAW,
                tr(PREVIEW_LABEL),
            ),
            ("Static", STATUS as u16, [8, 182, 368, 12], 0, ""),
            ("Static", 0xffff, [8, 197, 368, 32], 0, tr(hint)),
            (
                "Button",
                REPLACE as u16,
                [8, 236, 80, 16],
                WS_TABSTOP | BS_DEFPUSHBUTTON as u32,
                tr("Choose &PNG…"),
            ),
            (
                "Button",
                UNDO as u16,
                [94, 236, 54, 16],
                WS_TABSTOP,
                tr("&Undo"),
            ),
            (
                "Button",
                REDO as u16,
                [152, 236, 54, 16],
                WS_TABSTOP,
                tr("&Redo"),
            ),
            (
                "Button",
                IDOK as u16,
                [250, 236, 68, 16],
                WS_TABSTOP,
                tr("Save &Copy…"),
            ),
            (
                "Button",
                IDCANCEL as u16,
                [322, 236, 54, 16],
                WS_TABSTOP,
                tr("Cancel"),
            ),
        ],
    )?;
    modal(
        hwnd,
        &controls,
        editor,
        std::ptr::from_mut(&mut draft) as LPARAM,
    )
    .map(drop)
}

// Native controls can dispatch messages synchronously. No draft borrow may
// span a control update, preview paint or nested file dialog.
unsafe fn with<R>(
    hwnd: HWND,
    f: impl FnOnce(&mut Draft) -> Result<R, String>,
) -> Result<R, String> {
    let draft = (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Draft)
        .as_mut()
        .ok_or(tr(UNAVAILABLE))?;
    f(draft)
}

// Classic Windows buttons and list boxes can lack a visible hot state.
// A narrow outer border leaves their native press, selection and focus cues intact.
pub(super) unsafe extern "system" fn hover(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    hot: usize,
) -> LRESULT {
    let enabled = IsWindowEnabled(hwnd) != 0;
    match msg {
        WM_NCDESTROY => {
            RemoveWindowSubclass(hwnd, Some(hover), id);
        }
        WM_MOUSEMOVE if hot == 0 && enabled => {
            let mut track = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: hwnd,
                dwHoverTime: 0,
            };
            if TrackMouseEvent(&mut track) != 0 && SetWindowSubclass(hwnd, Some(hover), id, 1) != 0
            {
                InvalidateRect(hwnd, null(), 0);
            }
        }
        WM_MOUSELEAVE | WM_ENABLE if hot != 0 => {
            SetWindowSubclass(hwnd, Some(hover), id, 0);
            InvalidateRect(hwnd, null(), 0);
        }
        _ => {}
    }
    let result = DefSubclassProc(hwnd, msg, w, l);
    if msg == WM_PAINT && hot != 0 && enabled {
        let mut r = RECT::default();
        if GetClientRect(hwnd, &mut r) != 0 {
            let dc = GetDC(hwnd);
            if !dc.is_null() {
                let border = GetSysColorBrush(COLOR_HIGHLIGHT);
                for _ in 0..((GetDpiForWindow(hwnd) + 48) / 96).max(1) {
                    FrameRect(dc, &r, border);
                    InflateRect(&mut r, -1, -1);
                }
                ReleaseDC(hwnd, dc);
            }
        }
    }
    result
}

unsafe fn init(hwnd: HWND, l: LPARAM) -> Result<(), String> {
    SetLastError(ERROR_SUCCESS);
    if SetWindowLongPtrW(hwnd, GWLP_USERDATA, l) == 0 && GetLastError() != ERROR_SUCCESS {
        return Err(last_error());
    }
    for row in with(hwnd, |d| Ok(std::mem::take(&mut d.rows)))? {
        if SendDlgItemMessageW(hwnd, LIST, LB_ADDSTRING, 0, row.as_ptr() as LPARAM) < 0 {
            return Err(tr(UNLISTED).into());
        }
    }
    for id in [LIST, REPLACE, UNDO, REDO, IDOK, IDCANCEL] {
        let child = GetDlgItem(hwnd, id);
        if SetWindowSubclass(child, Some(keys), 0, hwnd as usize) == 0
            || SetWindowSubclass(child, Some(hover), 0, 0) == 0
        {
            return Err(tr(UNAVAILABLE).into());
        }
    }
    if SendDlgItemMessageW(hwnd, LIST, LB_SETCURSEL, 0, 0) < 0 {
        return Err(tr(UNLISTED).into());
    }
    sync(hwnd, false)
}

fn checker(pixels: &mut [u8], width: u32, height: u32) {
    // GDI ignores the alpha byte. Composite a display copy only, including
    // transparent pixels whose stored RGB must survive a save.
    let step = (width.max(height) / 24).max(1) as usize;
    let width = width as usize;
    for (i, p) in pixels.chunks_exact_mut(4).enumerate() {
        let bg = if (i % width / step + i / width / step).is_multiple_of(2) {
            236
        } else {
            196
        };
        let a = u32::from(p[3]);
        for channel in &mut p[..3] {
            *channel = ((u32::from(*channel) * a + bg * (255 - a) + 127) / 255) as u8;
        }
    }
}

unsafe fn sync(hwnd: HWND, identical: bool) -> Result<(), String> {
    let (status, undo, redo, modified) = with(hwnd, |d| {
        let (w, h) = d.copy.size();
        let (mut pixels, undo, redo) = match &d.copy {
            Source::Embedded(copy) => (copy.rgba()?, copy.undo_len(), copy.redo_len()),
            Source::Linked(copy) => {
                let (undo, redo) = copy.history();
                (copy.rgba()?, undo, redo)
            }
        };
        checker(&mut pixels, w, h);
        d.preview = Rc::new(pixels);
        let mut status = trf(
            "{0} × {1} px · Undo {2} · Redo {3}",
            &[
                &w.to_string(),
                &h.to_string(),
                &undo.to_string(),
                &redo.to_string(),
            ],
        );
        if identical {
            status.push_str(tr(match d.copy {
                Source::Embedded(_) => " · Same pixels. No change.",
                Source::Linked(_) => " · Cached source already matches.",
            }))
        }
        Ok((wide(&status), undo != 0, redo != 0, d.copy.modified()))
    })?;
    if SetDlgItemTextW(hwnd, STATUS, status.as_ptr()) == 0 {
        return Err(last_error());
    }
    InvalidateRect(GetDlgItem(hwnd, IMAGE), null(), 0);
    for (id, enabled) in [(UNDO, undo), (REDO, redo), (IDOK, modified)] {
        let button = GetDlgItem(hwnd, id);
        if !enabled && button == GetFocus() {
            SendMessageW(hwnd, WM_NEXTDLGCTL, GetDlgItem(hwnd, LIST) as WPARAM, 1);
        }
        EnableWindow(button, enabled.into());
    }
    Ok(())
}

unsafe fn preview(hwnd: HWND, item: &DRAWITEMSTRUCT) {
    let r = item.rcItem;
    FillRect(item.hDC, &r, GetSysColorBrush(COLOR_BTNFACE));
    let Ok(((w, h), pixels)) = with(hwnd, |d| Ok((d.copy.size(), Rc::clone(&d.preview)))) else {
        return;
    };
    if pixels.is_empty() {
        return;
    }
    let width = r.right - r.left;
    let height = r.bottom - r.top;
    let scale = (f64::from(width) / f64::from(w)).min(f64::from(height) / f64::from(h));
    let dx = (scale * f64::from(w)).round().max(1.) as i32;
    let dy = (scale * f64::from(h)).round().max(1.) as i32;
    let left = r.left + (width - dx) / 2;
    let top = r.top + (height - dy) / 2;
    let bounds = RECT {
        left,
        top,
        right: left + dx,
        bottom: top + dy,
    };
    if matches!(blit(item.hDC, bounds, (w, h), &pixels), 0 | GDI_ERROR) {
        let mut text = wide(tr("Source preview unavailable."));
        let mut area = r;
        DrawTextW(
            item.hDC,
            text.as_mut_ptr(),
            -1,
            &mut area,
            DT_SINGLELINE | DT_CENTER | DT_VCENTER,
        );
    }
}

unsafe fn command(hwnd: HWND, id: i32, code: u32) -> Result<(), String> {
    let mut identical = false;
    match (id, code) {
        (LIST, LBN_SELCHANGE) => {
            let row = usize::try_from(SendDlgItemMessageW(hwnd, LIST, LB_GETCURSEL, 0, 0))
                .map_err(|_| tr(UNAVAILABLE))?;
            with(hwnd, |d| match &mut d.copy {
                Source::Embedded(copy) => copy.select(row),
                Source::Linked(copy) => copy.select(row),
            })?;
        }
        (REPLACE, BN_CLICKED) | (LIST, LBN_DBLCLK) => {
            let Some(path) = choose(hwnd, SMART_PNG)? else {
                return Ok(());
            };
            identical = !with(hwnd, |d| match &mut d.copy {
                Source::Embedded(copy) => copy.replace_png(&Editor::read_input(&path)?),
                Source::Linked(copy) => copy.replace(&path).map_err(|e| {
                    if e == "Select the named PNG source" {
                        // Quote invisible or directional characters instead of letting a name alter the message.
                        let name = &copy.layers[copy.selected].1;
                        if name.encode_utf16().count() > 255 {
                            tr("The linked filename exceeds 255 UTF-16 units.").to_owned()
                        } else {
                            trf(
                                "Select the named PNG source {0}. Capitalization must match.",
                                &[&format!("{name:?}")],
                            )
                        }
                    } else {
                        e
                    }
                }),
            })?;
        }
        (UNDO | REDO, BN_CLICKED) => {
            let selected = with(hwnd, |d| {
                Ok(match &mut d.copy {
                    Source::Embedded(copy) => {
                        if id == UNDO {
                            copy.undo();
                        } else {
                            copy.redo();
                        }
                        None
                    }
                    Source::Linked(copy) => copy.step(id == REDO),
                })
            })?;
            if let Some(i) = selected {
                if SendDlgItemMessageW(hwnd, LIST, LB_SETCURSEL, i, 0) < 0 {
                    return Err(tr(UNLISTED).into());
                }
            }
        }
        (IDOK, _) => {
            if with(hwnd, |d| Ok(d.copy.modified()))? {
                if let Some(path) = choose(hwnd, SAVE)? {
                    with(hwnd, |d| match &d.copy {
                        Source::Embedded(copy) => Editor::smart_copy(&path, copy),
                        Source::Linked(copy) => copy.save(&path),
                    })?;
                    EndDialog(hwnd, IDOK as isize);
                }
            }
            return Ok(());
        }
        (IDCANCEL, _) => {
            if !with(hwnd, |d| Ok(d.copy.modified()))?
                || ask(
                    hwnd,
                    tr("Discard all PNG replacements in this copy?"),
                    tr(with(hwnd, |d| {
                        Ok(match d.copy {
                            Source::Embedded(_) => TITLE,
                            Source::Linked(_) => LINK_TITLE,
                        })
                    })?),
                    MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2,
                ) == IDYES
            {
                EndDialog(hwnd, IDCANCEL as isize);
            }
            return Ok(());
        }
        _ => return Ok(()),
    }
    sync(hwnd, identical)
}

unsafe extern "system" fn editor(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> isize {
    let result = match msg {
        WM_INITDIALOG => init(hwnd, l),
        WM_DRAWITEM if w == IMAGE as usize => {
            preview(hwnd, &*(l as *const DRAWITEMSTRUCT));
            return 1;
        }
        WM_CLOSE => command(hwnd, IDCANCEL, 0),
        WM_COMMAND => command(hwnd, w as u16 as i32, (w >> 16) as u16 as u32),
        _ => return 0,
    };
    if let Err(error) = result {
        report(hwnd, &error);
        if msg == WM_INITDIALOG {
            EndDialog(hwnd, IDCANCEL as isize);
        }
    }
    1
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn checker_displays_transparency_without_modifying_saved_pixels() -> Result<(), String> {
        let bytes = include_bytes!("../../../fixtures/embedded.crow");
        let layer = &list_smart_objects(bytes)?[0];
        let copy = SmartPng::open(bytes, &layer.layer_id)?;
        let mut pixels = copy.rgba()?;
        checker(&mut pixels, 2, 2);
        assert_eq!(&pixels[..4], &[200, 5, 30, 255]);
        assert_eq!(&pixels[4..8], &[101, 113, 225, 127]);
        assert_eq!(&pixels[8..12], &[196, 196, 196, 0]);
        assert_eq!(copy.export()?, bytes);
        Ok(())
    }
}
