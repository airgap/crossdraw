use super::*;
use windows_sys::Win32::UI::Controls::{EM_SETLIMITTEXT, EM_SETSEL};
use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
const EDIT: i32 = 42;
thread_local! {static RESPONSE:Cell<[u16;129]>=const {Cell::new([0;129])};}

// A native modal EDIT keeps its own text undo stack separate from the canvas.
pub(super) unsafe fn prompt(
    hwnd: HWND,
    title: &str,
    label: &str,
    initial: &str,
) -> Result<Option<String>, String> {
    if initial.encode_utf16().count() > 128 {
        return Err(tr("This value is too long to edit without truncation.").into());
    }
    let style =
        WS_CAPTION | WS_POPUP | WS_SYSMENU | (DS_MODALFRAME | DS_CENTER | DS_SETFONT) as u32;
    // Localized coordinate instructions can wrap to four or five lines.
    let extra = if label.chars().count() > 76 { 30 } else { 0 };
    let mut words = vec![
        style as u16,
        (style >> 16) as u16,
        0,
        0,
        4,
        0,
        0,
        242,
        87 + extra,
        0,
        0,
    ];
    words.extend(title.encode_utf16().chain([0, 9]));
    words.extend("Segoe UI".encode_utf16().chain([0]));
    for (class, id, rect, extra, text) in [
        (0x82, 0xffff, [8, 6, 226, 22 + extra], 0, label),
        (
            0x81,
            EDIT as u16,
            [8, 30 + extra, 226, 15],
            WS_TABSTOP | WS_BORDER | ES_AUTOHSCROLL as u32,
            initial,
        ),
        (
            0x80,
            IDOK as u16,
            [126, 60 + extra, 52, 16],
            WS_TABSTOP | BS_DEFPUSHBUTTON as u32,
            tr("OK"),
        ),
        (
            0x80,
            IDCANCEL as u16,
            [182, 60 + extra, 52, 16],
            WS_TABSTOP,
            tr("Cancel"),
        ),
    ] {
        let style = WS_CHILD | WS_VISIBLE | extra;
        words.resize(words.len().next_multiple_of(2), 0);
        words.extend([style as u16, (style >> 16) as u16, 0, 0]);
        words.extend(rect);
        words.extend([id, 0xffff, class]);
        words.extend(text.encode_utf16().chain([0, 0]));
    }
    // DLGTEMPLATE and each of its DLGITEMTEMPLATE records need DWORD alignment.
    words.resize(words.len().next_multiple_of(2), 0);
    let template: Vec<u32> = words
        .chunks_exact(2)
        .map(|pair| u32::from(pair[0]) | (u32::from(pair[1]) << 16))
        .collect();
    match DialogBoxIndirectParamW(
        GetModuleHandleW(null()),
        template.as_ptr().cast(),
        hwnd,
        Some(dialog),
        0,
    ) {
        1 => {
            let text = RESPONSE.get();
            String::from_utf16(&text[..text.iter().position(|&c| c == 0).unwrap()])
                .map(Some)
                .map_err(|e| e.to_string())
        }
        2 => Ok(None),
        _ => Err(last_error()),
    }
}

// Single-line EDIT controls do not consistently implement Select All.
pub(super) unsafe extern "system" fn select_all(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    _: usize,
) -> LRESULT {
    if msg == WM_CHAR
        && w == 1
        && GetKeyState(VK_CONTROL as i32) < 0
        && GetKeyState(VK_MENU as i32) >= 0
        && GetKeyState(VK_SHIFT as i32) >= 0
    {
        SendMessageW(hwnd, EM_SETSEL, 0, -1);
        return 0;
    }
    if msg == WM_NCDESTROY {
        RemoveWindowSubclass(hwnd, Some(select_all), id);
    }
    DefSubclassProc(hwnd, msg, w, l)
}

unsafe extern "system" fn dialog(hwnd: HWND, msg: u32, w: WPARAM, _l: LPARAM) -> isize {
    match msg {
        WM_INITDIALOG => {
            if SetWindowSubclass(GetDlgItem(hwnd, EDIT), Some(select_all), 1, 0) == 0 {
                EndDialog(hwnd, -1);
                return 1;
            }
            // An extra unit lets us refuse a long paste before a clipped coordinate looks valid.
            SendDlgItemMessageW(hwnd, EDIT, EM_SETLIMITTEXT, 129, 0);
            SendDlgItemMessageW(hwnd, EDIT, EM_SETSEL, 0, -1);
            1
        }
        WM_CLOSE => {
            EndDialog(hwnd, IDCANCEL as isize);
            1
        }
        WM_COMMAND => {
            match w as u16 as i32 {
                IDOK => {
                    let mut value = [0u16; 130];
                    SetLastError(ERROR_SUCCESS);
                    let len = GetDlgItemTextW(hwnd, EDIT, value.as_mut_ptr(), 130);
                    if len == 0 && GetLastError() != ERROR_SUCCESS {
                        report(hwnd, &last_error());
                        return 1;
                    }
                    if len > 128 {
                        report(
                            hwnd,
                            tr("This value is too long to edit without truncation."),
                        );
                        SendMessageW(hwnd, WM_NEXTDLGCTL, GetDlgItem(hwnd, EDIT) as usize, 1);
                        SendDlgItemMessageW(hwnd, EDIT, EM_SETSEL, 0, -1);
                        return 1;
                    }
                    RESPONSE.set(std::array::from_fn(|i| value[i]));
                    EndDialog(hwnd, IDOK as isize);
                }
                IDCANCEL => {
                    EndDialog(hwnd, IDCANCEL as isize);
                }
                _ => return 0,
            }
            1
        }
        _ => 0,
    }
}

pub(super) unsafe fn edit_prompt(
    hwnd: HWND,
    title: &str,
    label: &str,
    initial: &str,
    apply: impl Fn(&str) -> Result<(), String>,
) -> Result<(), String> {
    let mut value = initial.to_owned();
    while let Some(next) = prompt(hwnd, title, label, &value)? {
        value = next;
        let before = with_editor(|e| e.drawing.revision());
        match apply(&value) {
            Ok(()) => break,
            // A failed checkpoint can follow a successful edit. Retrying that edit
            // would apply the same shape or region change twice.
            Err(error) if with_editor(|e| e.drawing.revision() != before) => return Err(error),
            Err(error) => report(hwnd, &error),
        }
    }
    Ok(())
}
