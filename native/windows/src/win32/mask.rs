use super::lettering::{layer_row, pick, wide};
use super::sizing::{modal, template};
use super::*;
use crossdraw_engine::{MaskCopy, MaskLayerInfo};
use windows_sys::Win32::UI::Controls::{
    CheckDlgButton, IsDlgButtonChecked, BST_CHECKED, BST_UNCHECKED,
};

use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};

const LAYER: i32 = 50;
const CHECK: i32 = 51;
pub(super) const UNDO: i32 = 52;
pub(super) const REDO: i32 = 53;

struct Draft {
    copy: MaskCopy,
    row: String,
}

pub(super) unsafe fn edit(
    hwnd: HWND,
    source: &[u8],
    layers: &[MaskLayerInfo],
) -> Result<(), String> {
    let row =
        |i, layer: &MaskLayerInfo| layer_row(i, &layer.board_id, &layer.board_name, &layer.name);
    let choices: Vec<_> = layers
        .iter()
        .enumerate()
        .map(|(index, layer)| {
            let state = if layer.enabled {
                "{0} · Mask on"
            } else {
                "{0} · Mask off"
            };
            trf(state, &[&row(index, layer)])
        })
        .collect();
    let Some(index) = pick(
        hwnd,
        tr("Edit mask"),
        tr("&Layers with vector masks by board, bottom to top:"),
        &choices,
        tr("Windows could not list every masked layer."),
        tr("Choose a masked layer."),
    )?
    else {
        return Ok(());
    };
    let layer = layers.get(index).ok_or(tr("Choose a masked layer."))?;
    let mut draft = Draft {
        copy: MaskCopy::open(source, &layer.board_id, &layer.layer_id)?,
        row: row(index, layer),
    };
    let editor_template = template(
        hwnd,
        tr("Edit mask"),
        [300, 88],
        &[
            ("Static", LAYER as u16, [8, 6, 284, 22], 0, ""),
            (
                "Button",
                CHECK as u16,
                [8, 32, 284, 12],
                WS_TABSTOP | BS_AUTOCHECKBOX as u32,
                tr("Vector &mask enabled"),
            ),
            (
                "Static",
                0xffff,
                [8, 48, 284, 10],
                0,
                tr("Ctrl+Z to undo, Ctrl+Y to redo"),
            ),
            (
                "Button",
                UNDO as u16,
                [8, 66, 50, 14],
                WS_TABSTOP,
                tr("&Undo"),
            ),
            (
                "Button",
                REDO as u16,
                [62, 66, 50, 14],
                WS_TABSTOP,
                tr("&Redo"),
            ),
            (
                "Button",
                IDOK as u16,
                [176, 66, 64, 14],
                WS_TABSTOP | BS_DEFPUSHBUTTON as u32,
                tr("Save &Copy…"),
            ),
            (
                "Button",
                IDCANCEL as u16,
                [244, 66, 48, 14],
                WS_TABSTOP,
                tr("Cancel"),
            ),
        ],
    )?;
    modal(
        hwnd,
        &editor_template,
        editor,
        std::ptr::from_mut(&mut draft) as LPARAM,
    )
    .map(drop)
}

// A modal dialog bypasses the main accelerator loop. Confine shortcuts to
// its own controls so nested file pickers keep their native behavior.
pub(super) unsafe extern "system" fn keys(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    subclass: usize,
    dialog: usize,
) -> LRESULT {
    if msg == WM_NCDESTROY {
        RemoveWindowSubclass(hwnd, Some(keys), subclass);
    }
    let held = |key: u16| GetKeyState(i32::from(key)) < 0;
    if msg == WM_KEYDOWN && held(VK_CONTROL) && !held(VK_MENU) {
        let command = match w as u16 {
            VK_Z if held(VK_SHIFT) => REDO,
            VK_Z => UNDO,
            VK_Y => REDO,
            _ => return DefSubclassProc(hwnd, msg, w, l),
        };
        if l & (1 << 30) == 0 {
            SendMessageW(dialog as HWND, WM_COMMAND, command as WPARAM, 0);
        }
        return 0;
    }
    DefSubclassProc(hwnd, msg, w, l)
}

unsafe fn copy<'a>(hwnd: HWND) -> Option<&'a mut MaskCopy> {
    (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Draft)
        .as_mut()
        .map(|draft| &mut draft.copy)
}

unsafe fn init(hwnd: HWND, l: LPARAM) -> Result<(), String> {
    // The modal loop ends before the draft on edit's stack goes out of scope.
    SetLastError(ERROR_SUCCESS);
    if SetWindowLongPtrW(hwnd, GWLP_USERDATA, l) == 0 && GetLastError() != ERROR_SUCCESS {
        return Err(last_error());
    }
    let row = &(*(l as *const Draft)).row;
    let title = wide(&trf("Edit mask — {0}", &[row.as_str()]));
    // SS_NOPREFIX only affects painting. A literal ampersand could steal a dialog shortcut.
    let label = wide(&row.replace('&', "&&"));
    if SetWindowTextW(hwnd, title.as_ptr()) == 0
        || SetDlgItemTextW(hwnd, LAYER, label.as_ptr()) == 0
    {
        return Err(last_error());
    }
    for id in [CHECK, UNDO, REDO, IDOK, IDCANCEL] {
        if SetWindowSubclass(GetDlgItem(hwnd, id), Some(keys), 0, hwnd as usize) == 0 {
            return Err(tr("Windows could not initialize the mask editor shortcuts.").into());
        }
    }
    sync(hwnd);
    Ok(())
}

unsafe fn sync(hwnd: HWND) {
    let Some(copy) = copy(hwnd) else {
        return;
    };
    let state = if copy.enabled() {
        BST_CHECKED
    } else {
        BST_UNCHECKED
    };
    let history = [(UNDO, copy.can_undo()), (REDO, copy.can_redo())];
    CheckDlgButton(hwnd, CHECK, state);
    for (id, enabled) in history {
        EnableWindow(GetDlgItem(hwnd, id), enabled.into());
    }
}

unsafe fn save(hwnd: HWND) -> Result<bool, String> {
    let Some(path) = choose(hwnd, SAVE)? else {
        return Ok(false);
    };
    let mask = copy(hwnd).ok_or(tr("Mask editor unavailable."))?;
    Editor::mask_copy(&path, mask)?;
    Ok(true)
}

unsafe fn cancel(hwnd: HWND) {
    if !copy(hwnd).is_some_and(|copy| copy.is_modified())
        || ask(
            hwnd,
            tr("Discard the change to this mask?"),
            tr("Edit mask"),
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
        WM_CLOSE => {
            cancel(hwnd);
            1
        }
        WM_COMMAND => {
            let id = w as u16 as i32;
            match (id, (w >> 16) as u16 as u32) {
                (CHECK | UNDO | REDO, BN_CLICKED) => {
                    let checked = id == CHECK && IsDlgButtonChecked(hwnd, CHECK) == BST_CHECKED;
                    let Some(copy) = copy(hwnd) else {
                        return 0;
                    };
                    let changed = match id {
                        CHECK => copy.set_enabled(checked),
                        UNDO => copy.undo(),
                        _ => copy.redo(),
                    };
                    // Keep Space on the same history button while another step is available.
                    // Otherwise focus the checkbox so the change can be announced.
                    let repeat = (id == UNDO && copy.can_undo()) || (id == REDO && copy.can_redo());
                    if changed && id != CHECK && (!repeat || GetFocus() != GetDlgItem(hwnd, id)) {
                        SendMessageW(hwnd, WM_NEXTDLGCTL, GetDlgItem(hwnd, CHECK) as WPARAM, 1);
                    }
                    sync(hwnd);
                }
                (IDOK, _) => match save(hwnd) {
                    Ok(true) => {
                        EndDialog(hwnd, IDOK as isize);
                    }
                    Ok(false) => {}
                    Err(error) => report(hwnd, &error),
                },
                (IDCANCEL, _) => cancel(hwnd),
                _ => return 0,
            }
            1
        }
        _ => 0,
    }
}
