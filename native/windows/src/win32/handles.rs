use super::sizing::{modal, template};
mod preview;
use super::dialog::prompt;
use super::lettering::{layer_row, pick, wide};
use super::mask::{keys, REDO, UNDO};
use super::*;
use crossdraw_engine::{CubicHandles, CubicSegmentInfo, Handle, SnapOptions};
use windows_sys::Win32::UI::Shell::SetWindowSubclass;
use windows_sys::Win32::{
    System::SystemServices::{SS_NOTIFY, SS_OWNERDRAW},
    UI::Controls::{IsDlgButtonChecked, BST_CHECKED, DRAWITEMSTRUCT},
};

const SEGMENT: i32 = 60;
const CONTROL1: i32 = 61;
const ANCHOR: i32 = 63;
const GUIDES: i32 = 64;
const ARTBOARD: i32 = 65;
const GRID: i32 = 66;
const PIXEL: i32 = 67;
const STATUS: i32 = 68;
const CURVE: i32 = 69;
const SPLIT: i32 = 70;
const TYPED: i32 = 71;
const UNAVAILABLE: &str = "Handle editor unavailable.";
const NUMBERS: &str = "Type two numbers, x then y, separated by a space.";
const POINTS: [(i32, Handle, &str, &str); 3] = [
    (
        CONTROL1,
        Handle::Control1,
        "Control 1",
        "Control &1 · x {0}, y {1}",
    ),
    (
        CONTROL1 + 1,
        Handle::Control2,
        "Control 2",
        "Control &2 · x {0}, y {1}",
    ),
    (ANCHOR, Handle::Anchor, "Anchor", "&Anchor · x {0}, y {1}"),
];

struct Draft {
    handles: CubicHandles,
    canvas: preview::Canvas,
    row: String,
}

pub(super) unsafe fn edit(
    hwnd: HWND,
    source: &[u8],
    segments: &[CubicSegmentInfo],
) -> Result<(), String> {
    let row = |i, s: &CubicSegmentInfo| {
        trf(
            "Segment {2} · {0} · Path {1}",
            &[
                &layer_row(i, &s.board_id, &s.board_name, &s.name),
                &super::lettering::clean(&s.path_id, 24),
                &s.segment.to_string(),
            ],
        )
    };
    let rows: Vec<_> = segments
        .iter()
        .enumerate()
        .map(|(i, s)| row(i, s))
        .collect();
    let Some(index) = pick(
        hwnd,
        tr("Edit cubic handles"),
        tr("&Cubic segments by board, bottom to top:"),
        &rows,
        tr("Windows could not list every cubic segment."),
        tr("Choose a cubic segment."),
    )?
    else {
        return Ok(());
    };
    let s = segments.get(index).ok_or(tr("Choose a cubic segment."))?;
    let mut draft = Draft {
        handles: CubicHandles::open(source, &s.board_id, &s.layer_id, &s.path_id, s.segment)?,
        row: rows[index].clone(),
        canvas: preview::Canvas::default(),
    };
    let check = WS_TABSTOP | BS_AUTOCHECKBOX as u32;
    let mut items = vec![
        ("Static", SEGMENT as u16, [8, 6, 404, 16], 0, ""),
        ("Static", CURVE as u16, [8, 25, 226, 147], SS_OWNERDRAW | SS_NOTIFY, tr("Curve in layer coordinates")),
        ("Static", 0xffff, [8, 175, 226, 26], 0, tr("Drag 1, 2 or A. Esc or releasing outside cancels. Select a button to type coordinates.")),
    ];
    for (i, &(id, ..)) in POINTS.iter().enumerate() {
        items.push((
            "Button",
            id as u16,
            [242, 25 + 23 * i as u16, 170, 20],
            WS_TABSTOP | BS_NOTIFY as u32,
            "",
        ));
    }
    items.extend([
        (
            "Static",
            0xffff,
            [242, 94, 170, 20],
            0,
            tr("Snaps within 6 screen pixels on drag or 4 document units when typing."),
        ),
        (
            "Button",
            GUIDES as u16,
            [242, 115, 170, 12],
            check,
            tr("Snap to &guides"),
        ),
        (
            "Button",
            ARTBOARD as u16,
            [242, 128, 170, 12],
            check,
            tr("Snap to art&board"),
        ),
        (
            "Button",
            GRID as u16,
            [242, 141, 170, 12],
            check,
            tr("Snap to 8 px gri&d"),
        ),
        (
            "Button",
            PIXEL as u16,
            [242, 154, 170, 12],
            check,
            tr("Snap to whole &pixels"),
        ),
        (
            "Button",
            TYPED as u16,
            [242, 167, 170, 12],
            check,
            tr("Snap &typed coordinates too"),
        ),
        ("Static", STATUS as u16, [8, 203, 404, 17], 0, ""),
        (
            "Static",
            0xffff,
            [242, 181, 170, 20],
            0,
            tr("Arrows move the focused point by 1. Ctrl+Z undoes, Ctrl+Y redoes."),
        ),
        (
            "Button",
            UNDO as u16,
            [8, 223, 62, 16],
            WS_TABSTOP,
            tr("&Undo"),
        ),
        (
            "Button",
            REDO as u16,
            [74, 223, 62, 16],
            WS_TABSTOP,
            tr("&Redo"),
        ),
        (
            "Button",
            SPLIT as u16,
            [140, 223, 116, 16],
            WS_TABSTOP,
            tr("Save &split copy…"),
        ),
        (
            "Button",
            IDOK as u16,
            [260, 223, 88, 16],
            WS_TABSTOP | BS_DEFPUSHBUTTON as u32,
            tr("Save &Copy…"),
        ),
        (
            "Button",
            IDCANCEL as u16,
            [352, 223, 60, 16],
            WS_TABSTOP,
            tr("Cancel"),
        ),
    ]);
    let editor_template = template(hwnd, tr("Edit cubic handles"), [420, 247], &items)?;
    modal(
        hwnd,
        &editor_template,
        editor,
        std::ptr::from_mut(&mut draft) as LPARAM,
    )
    .map(drop)
}

// Shortest exact round trip, switching to exponent form for tiny magnitudes so
// both values always fit the prompt.
pub(super) fn num(value: f64) -> String {
    let text = value.to_string();
    if text.len() > 24 {
        format!("{value:e}")
    } else {
        text
    }
}

fn parse(text: &str) -> Option<(f64, f64)> {
    let parts: Vec<&str> = text.split_whitespace().collect();
    let [x, y] = parts[..] else {
        return None;
    };
    let number = |s: &str| s.parse::<f64>().ok().filter(|v| v.is_finite());
    Some((number(x)?, number(y)?))
}

// Each borrow ends inside the closure, so none spans a Windows call that can
// pump messages back into the dialog.
unsafe fn with<R>(hwnd: HWND, f: impl FnOnce(&mut Draft) -> R) -> Option<R> {
    (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Draft)
        .as_mut()
        .map(f)
}

unsafe fn set_text(hwnd: HWND, id: i32, text: &str) -> Result<(), String> {
    let text = wide(text);
    if SetDlgItemTextW(hwnd, id, text.as_ptr()) == 0 {
        return Err(last_error());
    }
    Ok(())
}

unsafe fn init(hwnd: HWND, l: LPARAM) -> Result<(), String> {
    // The modal loop ends before the draft on edit's stack goes out of scope.
    SetLastError(ERROR_SUCCESS);
    if SetWindowLongPtrW(hwnd, GWLP_USERDATA, l) == 0 && GetLastError() != ERROR_SUCCESS {
        return Err(last_error());
    }
    let row = (*(l as *const Draft)).row.clone();
    let title = wide(&trf("Edit cubic handles — {0}", &[&row]));
    // A literal ampersand could steal a dialog shortcut.
    let label = wide(&row.replace('&', "&&"));
    if SetWindowTextW(hwnd, title.as_ptr()) == 0
        || SetDlgItemTextW(hwnd, SEGMENT, label.as_ptr()) == 0
    {
        return Err(last_error());
    }
    let ids = POINTS.map(|(id, ..)| id);
    for id in ids.into_iter().chain([
        GUIDES, ARTBOARD, GRID, PIXEL, TYPED, UNDO, REDO, SPLIT, IDOK, IDCANCEL,
    ]) {
        let child = GetDlgItem(hwnd, id);
        if SetWindowSubclass(child, Some(keys), 0, hwnd as usize) == 0
            || SetWindowSubclass(child, Some(super::smart::hover), 0, 0) == 0
            || ((CONTROL1..=ANCHOR).contains(&id)
                && SetWindowSubclass(child, Some(preview::arrows), id as usize, hwnd as usize) == 0)
        {
            return Err(tr("Windows could not initialize the handle editor shortcuts.").into());
        }
    }
    if SetWindowSubclass(
        GetDlgItem(hwnd, CURVE),
        Some(preview::pointer),
        0,
        hwnd as usize,
    ) == 0
    {
        return Err(tr(UNAVAILABLE).into());
    }
    sync(hwnd)
}

unsafe fn sync(hwnd: HWND) -> Result<(), String> {
    let Some((points, undo, redo, modified)) = with(hwnd, |d| {
        d.canvas.hover = None;
        let h = &mut d.handles;
        (
            POINTS.map(|(_, k, ..)| h.point(k)),
            h.can_undo(),
            h.can_redo(),
            h.is_modified(),
        )
    }) else {
        return Err(tr(UNAVAILABLE).into());
    };
    for (&(id, _, _, caption), [x, y]) in POINTS.iter().zip(points) {
        set_text(hwnd, id, &trf(caption, &[&num(x), &num(y)]))?;
    }
    InvalidateRect(GetDlgItem(hwnd, CURVE), null(), 0);
    for (id, enabled) in [(UNDO, undo), (REDO, redo), (IDOK, modified)] {
        let button = GetDlgItem(hwnd, id);
        if !enabled && button == GetFocus() {
            SendMessageW(hwnd, WM_NEXTDLGCTL, GetDlgItem(hwnd, CONTROL1) as WPARAM, 1);
        }
        EnableWindow(button, enabled.into());
    }
    Ok(())
}

unsafe fn options(hwnd: HWND) -> SnapOptions {
    let on = |id| IsDlgButtonChecked(hwnd, id) == BST_CHECKED;
    let (guides, artboard, grid, pixel) = (on(GUIDES), on(ARTBOARD), on(GRID), on(PIXEL));
    SnapOptions {
        enabled: guides || artboard || grid || pixel,
        guides,
        grid,
        show_grid: grid,
        artboard,
        pixel,
        grid_size: 8.,
        threshold: 4.,
        zoom: 1.,
    }
}

unsafe fn place(hwnd: HWND, index: usize) -> Result<(), String> {
    let (_, handle, title, _) = POINTS[index];
    let [x, y] = with(hwnd, |d| d.handles.point(handle)).ok_or(tr(UNAVAILABLE))?;
    let (x, y) = (num(x), num(y));
    let label = trf(
        "Type x then y in layer coordinates, separated by a space. Now x {0}, y {1}.",
        &[&x, &y],
    );
    let mut text = format!("{x} {y}");
    while let Some(input) = prompt(hwnd, tr(title), &label, &text)? {
        text = input;
        let Some((x, y)) = parse(&text) else {
            report(hwnd, tr(NUMBERS));
            continue;
        };
        let settings = options(hwnd);
        let options = (settings.enabled && IsDlgButtonChecked(hwnd, TYPED) == BST_CHECKED)
            .then_some(settings);
        let result = with(hwnd, |d| match &options {
            Some(o) => d
                .handles
                .snap(handle, x, y, o)
                .map(|s| (s.moved, s.vertical, s.horizontal)),
            None => d.handles.set(handle, x, y).map(|moved| (moved, None, None)),
        })
        .ok_or(tr(UNAVAILABLE))?;
        // A snap refusal can require changing the targets in the parent dialog.
        let (moved, vertical, horizontal) = match result {
            Ok(done) => done,
            Err(error) if options.is_some() && x.abs() <= 65536. && y.abs() <= 65536. => {
                return Err(error)
            }
            Err(error) => {
                report(hwnd, &error);
                continue;
            }
        };
        let line = |l: Option<f64>| l.map_or_else(|| tr("as typed").to_owned(), num);
        let status = match (moved, vertical, horizontal) {
            (false, ..) => tr("The point was already there.").to_owned(),
            (true, None, None) => tr("Moved exactly as typed.").to_owned(),
            _ => trf(
                "Snapped to document x {0}, y {1}.",
                &[&line(vertical), &line(horizontal)],
            ),
        };
        sync(hwnd)?;
        set_text(hwnd, STATUS, &status)?;
        break;
    }
    Ok(())
}

unsafe fn step(hwnd: HWND, id: i32) -> Result<(), String> {
    let Some((changed, at, more)) = with(hwnd, |d| {
        let h = &mut d.handles;
        let before = POINTS.map(|(_, k, ..)| h.point(k));
        let changed = if id == UNDO { h.undo() } else { h.redo() };
        let at = POINTS
            .iter()
            .zip(before)
            .position(|(&(_, k, ..), point)| h.point(k) != point);
        let more = if id == UNDO {
            h.can_undo()
        } else {
            h.can_redo()
        };
        (changed, at, more)
    }) else {
        return Err(tr(UNAVAILABLE).into());
    };
    if let (true, Some(at)) = (changed, at) {
        set_text(hwnd, STATUS, "")?;
        // Keep Space on the same history button while another step is available.
        // Otherwise focus the changed point so its new values are announced.
        if !more || GetFocus() != GetDlgItem(hwnd, id) {
            let target = GetDlgItem(hwnd, POINTS[at].0);
            SendMessageW(hwnd, WM_NEXTDLGCTL, target as WPARAM, 1);
        }
    }
    sync(hwnd)
}

unsafe fn save(hwnd: HWND, split: bool) -> Result<bool, String> {
    // Some styled paths cannot be subdivided without changing the artwork.
    let bytes = with(hwnd, |d| {
        if split {
            d.handles.subdivide()
        } else {
            d.handles.save()
        }
    })
    .ok_or(tr(UNAVAILABLE))??;
    let Some(path) = choose(hwnd, SAVE)? else {
        return Ok(false);
    };
    Editor::project_copy(&path, "curve", &bytes)?;
    if split {
        set_text(
            hwnd,
            STATUS,
            tr("Saved a midpoint split in a new file. The current segment remains editable."),
        )?;
    }
    Ok(!split)
}

unsafe fn cancel(hwnd: HWND) {
    if with(hwnd, |d| d.handles.is_modified()) == Some(false)
        || ask(
            hwnd,
            tr("Discard the changes to these handles?"),
            tr("Edit cubic handles"),
            MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2,
        ) == IDYES
    {
        EndDialog(hwnd, IDCANCEL as isize);
    }
}

unsafe extern "system" fn editor(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> isize {
    match msg {
        WM_INITDIALOG => {
            if let Err(error) = init(hwnd, l) {
                report(hwnd, &error);
                EndDialog(hwnd, IDCANCEL as isize);
            }
            1
        }
        WM_DRAWITEM if w == CURVE as usize => {
            preview::draw(hwnd, &*(l as *const DRAWITEMSTRUCT));
            1
        }
        WM_CANCELMODE | WM_ACTIVATE if msg == WM_CANCELMODE || w as u16 == WA_INACTIVE as u16 => {
            preview::cancel(hwnd);
            0
        }
        WM_CLOSE => {
            if !preview::cancel(hwnd) {
                cancel(hwnd);
            }
            1
        }
        WM_COMMAND => {
            let id = w as u16 as i32;
            if preview::cancel(hwnd) {
                return 1;
            }
            match (id, (w >> 16) as u16 as u32) {
                (CONTROL1..=ANCHOR, BN_SETFOCUS) => {
                    with(hwnd, |d| d.canvas.selected = (id - CONTROL1) as usize);
                    InvalidateRect(GetDlgItem(hwnd, CURVE), null(), 0);
                }
                (GUIDES..=PIXEL | TYPED, BN_CLICKED) => {
                    if let Err(e) = set_text(hwnd, STATUS, "") {
                        report(hwnd, &e);
                    }
                    InvalidateRect(GetDlgItem(hwnd, CURVE), null(), 0);
                }
                (CONTROL1..=ANCHOR, BN_CLICKED) => {
                    if let Err(error) = place(hwnd, (id - CONTROL1) as usize) {
                        report(hwnd, &error);
                    }
                }
                (UNDO | REDO, BN_CLICKED) => {
                    if let Err(error) = step(hwnd, id) {
                        report(hwnd, &error);
                    }
                }
                (IDOK | SPLIT, BN_CLICKED)
                    if id == SPLIT || with(hwnd, |d| d.handles.is_modified()) == Some(true) =>
                {
                    match save(hwnd, id == SPLIT) {
                        Ok(true) => {
                            EndDialog(hwnd, IDOK as isize);
                        }
                        Ok(false) => {}
                        Err(error) => report(hwnd, &error),
                    }
                }
                (IDCANCEL, _) => cancel(hwnd),
                _ => return 0,
            }
            1
        }
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coordinates_round_trip_even_near_zero_without_truncating() {
        for n in [
            0.,
            1.5,
            f64::from_bits(1),
            -f64::MIN_POSITIVE,
            65_536.,
            -65_536.,
            std::f64::consts::PI,
        ] {
            let entry = format!("{} {}", num(n), num(-n));
            assert!(entry.len() <= 128);
            assert_eq!(parse(&entry), Some((n, -n)));
        }
        for invalid in ["", "0", "0 0 0", "2,4", "NaN 2", "3 inf", "-1e500 0"] {
            assert_eq!(parse(invalid), None, "{invalid}");
        }
    }
}
