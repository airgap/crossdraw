use super::lettering::{layer_row, wide};
use super::mask::{keys, REDO, UNDO};
use super::sizing::{modal, template};
use super::*;
use crossdraw_engine::{LayerVisibility, VisibilityLayerInfo};
use windows_sys::Win32::UI::{
    Controls::{CheckDlgButton, IsDlgButtonChecked, BST_CHECKED, BST_UNCHECKED},
    Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
};

const LIST: i32 = 70;
const VISIBLE: i32 = 71;
const OPACITY: i32 = 72;
const BLEND: i32 = 73;
const NEW_PANEL: i32 = 74;
const PANEL_INFO: i32 = 75;
const MOVE: i32 = 76;
const OFFSET:&str="Enter two whole offsets in parent units, separated by a space. Positive moves right and down. Negative moves left and up.";
const TITLE: &str = "Layer visibility, opacity, blend and position";
const UNAVAILABLE: &str = "Layer editor unavailable.";
const UNLISTED: &str = "Windows could not list every editable layer.";
const PERCENT: &str = "Enter an opacity from 0 to 100 percent.";

struct Draft {
    copy: LayerVisibility,
    layers: Vec<VisibilityLayerInfo>,
}

impl Draft {
    fn step(&mut self, redo: bool) -> Result<Option<usize>, String> {
        let Some(target) = self.copy.history_target(redo) else {
            return Ok(None);
        };
        let row = self
            .layers
            .iter()
            .position(|layer| layer.board_id == target.board_id && layer.path == target.path)
            .ok_or(tr(UNAVAILABLE))?;
        if redo {
            self.copy.redo();
        } else {
            self.copy.undo();
        }
        Ok(Some(row))
    }
}

pub(super) unsafe fn edit(hwnd: HWND, source: &[u8]) -> Result<(), String> {
    let copy = LayerVisibility::open(source)?;
    let layers = copy.layers();
    if layers.is_empty() {
        return Err(tr("No editable layers. Choose an uncompressed .crow v3 drawing with unlocked layers on a static board.").into());
    }
    let mut draft = Draft { copy, layers };
    let list = WS_TABSTOP | WS_BORDER | WS_VSCROLL | (LBS_NOTIFY | LBS_NOINTEGRALHEIGHT) as u32;
    let heading = tr("&Layers by board, bottom to top. Indented layers are inside groups.");
    let controls = template(hwnd,
        tr(TITLE),
        [372, 222],
        &[
            ("Static", 0xffff, [8, 6, 356, 10], 0, heading),
            ("ListBox", LIST as u16, [8, 18, 356, 78], list, heading),
            (
                "Button",
                VISIBLE as u16,
                [8, 103, 68, 14],
                WS_TABSTOP | BS_AUTOCHECKBOX as u32,
                tr("&Visible"),
            ),
            ("Button", OPACITY as u16, [80, 101, 148, 16], WS_TABSTOP, ""),
            ("Button", BLEND as u16, [232, 101, 132, 16], WS_TABSTOP, ""),
            ("Button",MOVE as u16,[8,122,356,16],WS_TABSTOP,""),
            (
                "Static",
                0xffff,
                [8, 142, 356, 20],
                0,
                tr("Hidden groups hide children. Ctrl+Z undoes, Ctrl+Y redoes. Move by 1 parent unit per arrow press or 10 with Shift."),
            ),
            ("Static",PANEL_INFO as u16,[8,165,356,30],0,tr("Save panel copy adds a comic panel to the selected layer’s board in a new file. It includes all current edits and keeps this history open.")),
            (
                "Button",
                UNDO as u16,
                [8, 200, 50, 14],
                WS_TABSTOP,
                tr("&Undo"),
            ),
            (
                "Button",
                REDO as u16,
                [62, 200, 50, 14],
                WS_TABSTOP,
                tr("&Redo"),
            ),
            ("Button",NEW_PANEL as u16,[118,200,124,14],WS_TABSTOP,tr("Save &panel copy…")),
            (
                "Button",
                IDOK as u16,
                [248, 200, 64, 14],
                WS_TABSTOP | BS_DEFPUSHBUTTON as u32,
                tr("Save &Copy…"),
            ),
            (
                "Button",
                IDCANCEL as u16,
                [316, 200, 48, 14],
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

// A synchronous Win32 call can dispatch another command, so the draft borrow
// must end before updating a control or displaying a nested modal dialog.
unsafe fn with<R>(
    hwnd: HWND,
    f: impl FnOnce(&mut Draft) -> Result<R, String>,
) -> Result<R, String> {
    let draft = (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Draft)
        .as_mut()
        .ok_or(tr(UNAVAILABLE))?;
    f(draft)
}

unsafe fn init(hwnd: HWND, l: LPARAM) -> Result<(), String> {
    SetLastError(ERROR_SUCCESS);
    if SetWindowLongPtrW(hwnd, GWLP_USERDATA, l) == 0 && GetLastError() != ERROR_SUCCESS {
        return Err(last_error());
    }
    let rows = with(hwnd, |d| {
        Ok(d.layers
            .iter()
            .enumerate()
            .map(|(i, layer)| {
                let indent = "   ".repeat(layer.path.len() - 1);
                let row = layer_row(i, &layer.board_id, &layer.board_name, &layer.name);
                wide(&format!("{indent}{row}"))
            })
            .collect::<Vec<_>>())
    })?;
    for row in rows {
        if SendDlgItemMessageW(hwnd, LIST, LB_ADDSTRING, 0, row.as_ptr() as LPARAM) < 0 {
            return Err(tr(UNLISTED).into());
        }
    }
    for id in [
        LIST, VISIBLE, OPACITY, BLEND, MOVE, UNDO, REDO, NEW_PANEL, IDOK, IDCANCEL,
    ] {
        let child = GetDlgItem(hwnd, id);
        if SetWindowSubclass(child, Some(keys), 0, hwnd as usize) == 0
            || SetWindowSubclass(child, Some(super::smart::hover), 0, 0) == 0
            || (id == MOVE && SetWindowSubclass(child, Some(arrows), 0, hwnd as usize) == 0)
        {
            return Err(tr(UNAVAILABLE).into());
        }
    }
    select(hwnd, 0)?;
    sync(hwnd)
}

unsafe fn select(hwnd: HWND, index: usize) -> Result<(), String> {
    if SendDlgItemMessageW(hwnd, LIST, LB_SETCURSEL, index, 0) < 0 {
        return Err(tr(UNLISTED).into());
    }
    Ok(())
}

unsafe fn selected(hwnd: HWND) -> Result<VisibilityLayerInfo, String> {
    let index = usize::try_from(SendDlgItemMessageW(hwnd, LIST, LB_GETCURSEL, 0, 0))
        .map_err(|_| tr(UNLISTED))?;
    with(hwnd, |d| {
        d.layers
            .get(index)
            .cloned()
            .ok_or_else(|| tr(UNLISTED).into())
    })
}

fn percent(value: f64) -> String {
    let n = value * 100.;
    // Display stored percentages such as 29% without binary multiplication noise.
    let rounded = (n * 1e10).round() / 1e10;
    let text = if rounded / 100. == value { rounded } else { n }.to_string();
    if text.len() > 24 {
        format!("{n:e}")
    } else {
        text
    }
}

fn parse_percent(value: &str) -> Option<f64> {
    value
        .trim()
        .replace(',', ".")
        .parse::<f64>()
        .ok()
        .filter(|n| (0.0..=100.).contains(n))
}

unsafe fn sync(hwnd: HWND) -> Result<(), String> {
    let layer = selected(hwnd)?;
    let (visible, opacity, mode, position, movable, undo, redo, modified) = with(hwnd, |d| {
        Ok((
            d.copy.visible(&layer.board_id, &layer.path)?,
            d.copy.opacity(&layer.board_id, &layer.path)?,
            d.copy.blend_mode(&layer.board_id, &layer.path)?,
            d.copy.position(&layer.board_id, &layer.path)?,
            d.copy.can_translate(&layer.board_id, &layer.path)?,
            d.copy.can_undo(),
            d.copy.can_redo(),
            d.copy.is_modified(),
        ))
    })?;
    let label = match opacity {
        Some(value) => trf("&Opacity {0}%…", &[&percent(value)]),
        None => tr("Opacity unavailable").to_owned(),
    };
    let blend = match mode {
        Some(m) => trf("&Blend · {0}…", &[tr(&format!("{m:?}"))]),
        None => tr("Blend unavailable").to_owned(),
    };
    let movement = match position {
        Some([x, y]) => {
            let row = if movable {
                "&Move in parent · x {0}, y {1}…"
            } else {
                "Auto-layout · x {0}, y {1}"
            };
            trf(row, &[&handles::num(x), &handles::num(y)])
        }
        None => tr("Layer position unavailable").to_owned(),
    };
    if CheckDlgButton(
        hwnd,
        VISIBLE,
        if visible { BST_CHECKED } else { BST_UNCHECKED },
    ) == 0
        || SetDlgItemTextW(hwnd, OPACITY, wide(&label).as_ptr()) == 0
        || SetDlgItemTextW(hwnd, BLEND, wide(&blend).as_ptr()) == 0
        || SetDlgItemTextW(hwnd, MOVE, wide(&movement).as_ptr()) == 0
    {
        return Err(last_error());
    }
    for (id, enabled) in [
        (OPACITY, opacity.is_some()),
        (BLEND, mode.is_some()),
        (MOVE, movable),
        (UNDO, undo),
        (REDO, redo),
        (IDOK, modified),
    ] {
        let button = GetDlgItem(hwnd, id);
        if !enabled && GetFocus() == button {
            SendMessageW(hwnd, WM_NEXTDLGCTL, GetDlgItem(hwnd, LIST) as WPARAM, 1);
        }
        EnableWindow(button, enabled.into());
    }
    Ok(())
}

fn offsets(text: &str) -> Option<[i32; 2]> {
    let mut parts = text.split_whitespace();
    let result = [parts.next()?.parse().ok()?, parts.next()?.parse().ok()?];
    parts.next().is_none().then_some(result)
}

unsafe fn translate(
    hwnd: HWND,
    layer: &VisibilityLayerInfo,
    [dx, dy]: [i32; 2],
) -> Result<(), String> {
    with(hwnd, |d| {
        d.copy
            .translate(&layer.board_id, &layer.path, f64::from(dx), f64::from(dy))
    })?;
    Ok(())
}

unsafe fn move_layer(hwnd: HWND) -> Result<(), String> {
    let layer = selected(hwnd)?;
    if !with(hwnd, |d| d.copy.can_translate(&layer.board_id, &layer.path))? {
        return Ok(());
    }
    let mut text = String::from("0 0");
    while let Some(value) = dialog::prompt(hwnd, tr("Move layer within parent"), tr(OFFSET), &text)?
    {
        match offsets(&value) {
            Some(delta) => match translate(hwnd, &layer, delta) {
                Ok(()) => break,
                Err(e) => report(hwnd, &e),
            },
            None => report(hwnd, OFFSET),
        }
        text = value;
    }
    Ok(())
}

unsafe extern "system" fn arrows(
    child: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    dialog: usize,
) -> LRESULT {
    match msg {
        WM_NCDESTROY => {
            RemoveWindowSubclass(child, Some(arrows), id);
        }
        WM_GETDLGCODE => return DefSubclassProc(child, msg, w, l) | DLGC_WANTARROWS as isize,
        WM_KEYDOWN if GetKeyState(i32::from(VK_CONTROL)) >= 0 => {
            let n = if GetKeyState(i32::from(VK_SHIFT)) < 0 {
                10
            } else {
                1
            };
            let delta = match w as u16 {
                VK_LEFT => [-n, 0],
                VK_RIGHT => [n, 0],
                VK_UP => [0, -n],
                VK_DOWN => [0, n],
                _ => return DefSubclassProc(child, msg, w, l),
            };
            // One history entry per deliberate press. Repeats can exhaust
            // the shared layer history or reopen a coordinate-limit alert.
            if l & (1 << 30) != 0 {
                return 0;
            }
            let hwnd = dialog as HWND;
            if let Err(e) = selected(hwnd)
                .and_then(|layer| translate(hwnd, &layer, delta))
                .and_then(|()| sync(hwnd))
            {
                report(hwnd, &e);
            }
            return 0;
        }
        _ => {}
    }
    DefSubclassProc(child, msg, w, l)
}

unsafe fn opacity(hwnd: HWND) -> Result<(), String> {
    let layer = selected(hwnd)?;
    let Some(old) = with(hwnd, |d| d.copy.opacity(&layer.board_id, &layer.path))? else {
        return Ok(());
    };
    let mut text = percent(old);
    while let Some(value) = dialog::prompt(hwnd, tr("Layer opacity"), tr(PERCENT), &text)? {
        if let Some(n) = parse_percent(&value) {
            // A decimal round trip through percent units can change a float's low bit.
            if n != old * 100. && n / 100. != old {
                with(hwnd, |d| {
                    d.copy.set_opacity(&layer.board_id, &layer.path, n / 100.)
                })?;
            }
            break;
        }
        report(hwnd, PERCENT);
        text = value;
    }
    Ok(())
}

unsafe fn blend(hwnd: HWND) -> Result<(), String> {
    let layer = selected(hwnd)?;
    let Some(current) = with(hwnd, |d| d.copy.blend_mode(&layer.board_id, &layer.path))? else {
        return Ok(());
    };
    let mut rect = RECT::default();
    if GetWindowRect(GetDlgItem(hwnd, BLEND), &mut rect) == 0 {
        return Err(last_error());
    }
    let menu = CreatePopupMenu();
    if menu.is_null() {
        return Err(last_error());
    }
    for (i, (id, mode)) in BLENDS.into_iter().enumerate() {
        let label = format!("&{}  {}", i + 1, tr(&format!("{mode:?}")));
        if let Err(e) = menu_text(
            menu,
            if current == mode {
                MF_CHECKED
            } else {
                MF_STRING
            },
            id,
            &label,
        ) {
            DestroyMenu(menu);
            return Err(e);
        }
    }
    // Returning the selection directly keeps layer menu commands away from the main drawing.
    let id = TrackPopupMenu(
        menu,
        TPM_RETURNCMD | TPM_NONOTIFY,
        rect.left,
        rect.bottom,
        0,
        hwnd,
        null(),
    );
    DestroyMenu(menu);
    if let Some((_, mode)) = BLENDS.into_iter().find(|(key, _)| *key == id as usize) {
        with(hwnd, |d| {
            d.copy.set_blend_mode(&layer.board_id, &layer.path, mode)
        })?;
    }
    Ok(())
}

unsafe fn command(hwnd: HWND, id: i32, notification: u32) -> Result<(), String> {
    match (id, notification) {
        (LIST, LBN_SELCHANGE) => {}
        (VISIBLE, BN_CLICKED) => {
            let layer = selected(hwnd)?;
            let checked = IsDlgButtonChecked(hwnd, VISIBLE) == BST_CHECKED;
            with(hwnd, |d| {
                d.copy.set_visible(&layer.board_id, &layer.path, checked)
            })?;
        }
        (OPACITY, BN_CLICKED) => opacity(hwnd)?,
        (BLEND, BN_CLICKED) => blend(hwnd)?,
        (MOVE, BN_CLICKED) => move_layer(hwnd)?,
        (UNDO | REDO, BN_CLICKED) => {
            if let Some(i) = with(hwnd, |d| d.step(id == REDO))? {
                let keep_move = GetFocus() == GetDlgItem(hwnd, MOVE)
                    && SendDlgItemMessageW(hwnd, LIST, LB_GETCURSEL, 0, 0) == i as isize;
                select(hwnd, i)?;
                if !keep_move && GetFocus() != GetDlgItem(hwnd, id) {
                    SendMessageW(hwnd, WM_NEXTDLGCTL, GetDlgItem(hwnd, LIST) as WPARAM, 1);
                }
            }
        }
        (NEW_PANEL, BN_CLICKED) => {
            let target = selected(hwnd)?;
            let bytes = with(hwnd, |d| d.copy.panel_copy(&target.board_id))?;
            if let Some(path) = choose(hwnd, SAVE)? {
                Editor::project_copy(&path, "comic panel", &bytes)?;
                let text=wide(tr("Panel copy saved. Use File → Edit lettering in copy and choose the new file to add text. Further layer edits here affect the original draft."));
                if SetDlgItemTextW(hwnd, PANEL_INFO, text.as_ptr()) == 0 {
                    return Err(last_error());
                }
            }
        }
        (IDOK, _) if with(hwnd, |d| Ok(d.copy.is_modified()))? => {
            if let Some(path) = choose(hwnd, SAVE)? {
                with(hwnd, |d| Editor::visibility_copy(&path, &d.copy))?;
                EndDialog(hwnd, IDOK as isize);
            }
            return Ok(());
        }
        (IDCANCEL, _) => {
            if !with(hwnd, |d| Ok(d.copy.is_modified()))?
                || ask(
                    hwnd,
                    tr("Discard the layer changes in this copy?"),
                    tr(TITLE),
                    MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2,
                ) == IDYES
            {
                EndDialog(hwnd, IDCANCEL as isize);
            }
            return Ok(());
        }
        _ => return Ok(()),
    }
    sync(hwnd)
}

unsafe extern "system" fn editor(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> isize {
    let result = match msg {
        WM_INITDIALOG => init(hwnd, l),
        WM_CLOSE => command(hwnd, IDCANCEL, 0),
        WM_COMMAND => command(hwnd, w as u16 as i32, (w >> 16) as u16 as u32),
        _ => return 0,
    };
    if let Err(error) = result {
        report(hwnd, &error);
        if msg == WM_INITDIALOG {
            EndDialog(hwnd, IDCANCEL as isize);
        } else if let Err(error) = sync(hwnd) {
            report(hwnd, &error);
        }
    }
    1
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn percentage_input_preserves_existing_values_and_rejects_invalid_edits() {
        for n in [0., f64::from_bits(1), 0.3333333333333333, 0.675, 1.] {
            assert_eq!(parse_percent(&percent(n)), Some(n * 100.));
        }
        assert_eq!(percent(0.29), "29");
        assert_eq!(percent(0.3575), "35.75");
        assert_eq!(parse_percent(" 37,5 "), Some(37.5));
        for invalid in ["", "101", "-1", "1,2.3", "NaN", "inf", "7%"] {
            assert_eq!(parse_percent(invalid), None);
        }
    }

    #[test]
    fn nested_moves_round_trip_with_unrelated_edits_and_preserve_redo() -> Result<(), String> {
        assert_eq!(offsets("-12 7"), Some([-12, 7]));
        for text in [
            "",
            "1",
            "1 2 0",
            "1.2 -3",
            "0 1e4",
            "-4 NaN",
            "0 9999999999",
        ] {
            assert_eq!(offsets(text), None);
        }
        let bytes = include_bytes!("../../../fixtures/masks.crow");
        let copy = LayerVisibility::open(bytes)?;
        let mut d = Draft {
            layers: copy.layers(),
            copy,
        };
        let child = d.layers[1].clone();
        let board = &child.board_id;
        let path = &child.path;
        assert!(d.copy.can_translate(board, path)?);
        assert_eq!(d.copy.position(board, path)?, Some([0., 0.]));
        d.copy.translate(board, path, -12., 7.)?;
        let other = &d.layers[2];
        d.copy.set_visible(&other.board_id, &other.path, false)?;
        d.copy.set_blend_mode(board, path, Blend::Screen)?;
        let saved = d.copy.save()?;
        let opened = LayerVisibility::open(&saved)?;
        assert_eq!(opened.position(board, path)?, Some([-12., 7.]));
        assert_eq!(opened.blend_mode(board, path)?, Some(Blend::Screen));
        assert!(!opened.visible(&other.board_id, &other.path)?);
        for i in [1, 2, 1] {
            assert_eq!(d.step(false)?, Some(i));
        }
        assert_eq!(d.copy.save()?, bytes);
        assert!(!d.copy.translate(board, path, 0., 0.)?);
        assert!(d.copy.translate(board, path, 65537., 0.).is_err());
        for i in [1, 2, 1] {
            assert_eq!(d.step(true)?, Some(i));
        }
        assert_eq!(d.copy.save()?, saved);
        Ok(())
    }
    #[test]
    fn mixed_history_reselects_the_touched_board_and_nested_layer() -> Result<(), String> {
        let source = include_bytes!("../../../fixtures/masks.crow");
        let copy = LayerVisibility::open(source)?;
        let mut d = Draft {
            layers: copy.layers(),
            copy,
        };
        assert_eq!(d.layers.len(), 3);
        assert_eq!(d.layers[1].path.len(), 2);
        assert_ne!(d.layers[1].board_id, d.layers[2].board_id);
        for i in [1, 2, 0] {
            let l = &d.layers[i];
            if i == 2 {
                d.copy.set_visible(&l.board_id, &l.path, false)?;
            } else {
                d.copy.set_opacity(&l.board_id, &l.path, 0.375)?;
            }
        }
        let nested = &d.layers[1];
        assert!(d
            .copy
            .set_blend_mode(&nested.board_id, &nested.path, Blend::Screen)?);
        assert!(!d
            .copy
            .set_blend_mode(&nested.board_id, &nested.path, Blend::Screen)?);
        let saved = d.copy.save()?;
        assert_ne!(saved, source);
        for i in [1, 0, 2, 1] {
            assert_eq!(d.step(false)?, Some(i));
        }
        assert_eq!(d.step(false)?, None);
        assert_eq!(d.copy.save()?, source);
        for i in [1, 2, 0, 1] {
            assert_eq!(d.step(true)?, Some(i));
        }
        assert_eq!(d.step(true)?, None);
        assert_eq!(d.copy.save()?, saved);
        Ok(())
    }
}
