use super::lettering::{layer_row, modal, template, wide};
use super::mask::{keys, REDO, UNDO};
use super::*;
use crossdraw_engine::{LayerVisibility, VisibilityLayerInfo};
use windows_sys::Win32::UI::{
    Controls::{CheckDlgButton, IsDlgButtonChecked, BST_CHECKED, BST_UNCHECKED},
    Shell::SetWindowSubclass,
};

const LIST: i32 = 70;
const VISIBLE: i32 = 71;
const OPACITY: i32 = 72;
const TITLE: &str = "Layer visibility and opacity";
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
    let controls = template(
        tr(TITLE),
        [372, 196],
        &[
            ("Static", 0xffff, [8, 6, 356, 10], 0, heading),
            ("ListBox", LIST as u16, [8, 18, 356, 100], list, heading),
            (
                "Button",
                VISIBLE as u16,
                [8, 126, 124, 14],
                WS_TABSTOP | BS_AUTOCHECKBOX as u32,
                tr("&Visible"),
            ),
            (
                "Button",
                OPACITY as u16,
                [140, 124, 224, 16],
                WS_TABSTOP,
                "",
            ),
            (
                "Static",
                0xffff,
                [8, 146, 356, 20],
                0,
                tr("Hidden groups hide their children. Ctrl+Z to undo, Ctrl+Y to redo."),
            ),
            (
                "Button",
                UNDO as u16,
                [8, 174, 50, 14],
                WS_TABSTOP,
                tr("&Undo"),
            ),
            (
                "Button",
                REDO as u16,
                [62, 174, 50, 14],
                WS_TABSTOP,
                tr("&Redo"),
            ),
            (
                "Button",
                IDOK as u16,
                [248, 174, 64, 14],
                WS_TABSTOP | BS_DEFPUSHBUTTON as u32,
                tr("Save &Copy…"),
            ),
            (
                "Button",
                IDCANCEL as u16,
                [316, 174, 48, 14],
                WS_TABSTOP,
                tr("Cancel"),
            ),
        ],
    );
    modal(
        hwnd,
        &controls,
        Some(editor),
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
    for id in [LIST, VISIBLE, OPACITY, UNDO, REDO, IDOK, IDCANCEL] {
        if SetWindowSubclass(GetDlgItem(hwnd, id), Some(keys), 0, hwnd as usize) == 0 {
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
    let index = SendDlgItemMessageW(hwnd, LIST, LB_GETCURSEL, 0, 0);
    with(hwnd, |d| {
        d.layers
            .get(index as usize)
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
    let (visible, opacity, undo, redo) = with(hwnd, |d| {
        Ok((
            d.copy.visible(&layer.board_id, &layer.path)?,
            d.copy.opacity(&layer.board_id, &layer.path)?,
            d.copy.can_undo(),
            d.copy.can_redo(),
        ))
    })?;
    let label = match opacity {
        Some(value) => trf("&Opacity {0}%…", &[&percent(value)]),
        None => tr("Opacity unavailable").to_owned(),
    };
    if CheckDlgButton(
        hwnd,
        VISIBLE,
        if visible { BST_CHECKED } else { BST_UNCHECKED },
    ) == 0
        || SetDlgItemTextW(hwnd, OPACITY, wide(&label).as_ptr()) == 0
    {
        return Err(last_error());
    }
    for (id, enabled) in [(OPACITY, opacity.is_some()), (UNDO, undo), (REDO, redo)] {
        let button = GetDlgItem(hwnd, id);
        if !enabled && GetFocus() == button {
            SendMessageW(hwnd, WM_NEXTDLGCTL, GetDlgItem(hwnd, LIST) as WPARAM, 1);
        }
        EnableWindow(button, enabled.into());
    }
    Ok(())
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
        (UNDO | REDO, BN_CLICKED) => {
            if let Some(i) = with(hwnd, |d| d.step(id == REDO))? {
                select(hwnd, i)?;
                if GetFocus() != GetDlgItem(hwnd, id) {
                    SendMessageW(hwnd, WM_NEXTDLGCTL, GetDlgItem(hwnd, LIST) as WPARAM, 1);
                }
            }
        }
        (IDOK, _) => {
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
        let saved = d.copy.save()?;
        assert_ne!(saved, source);
        for i in [0, 2, 1] {
            assert_eq!(d.step(false)?, Some(i));
        }
        assert_eq!(d.step(false)?, None);
        assert_eq!(d.copy.save()?, source);
        for i in [1, 2, 0] {
            assert_eq!(d.step(true)?, Some(i));
        }
        assert_eq!(d.step(true)?, None);
        assert_eq!(d.copy.save()?, saved);
        Ok(())
    }
}
