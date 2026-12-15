use super::*;
use crossdraw_engine::TextLayerInfo;
use windows_sys::Win32::{
    System::LibraryLoader::{LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32},
    UI::Controls::{EM_CANUNDO, EM_EMPTYUNDOBUFFER, EM_GETLIMITTEXT, EM_UNDO, NMHDR},
};

const LIST: i32 = 40;
const EDITOR: i32 = 41;
const UNDO: i32 = 42;
const REDO: i32 = 43;
// windows-sys 0.61 omits these Richedit.h messages and flags.
const EM_EXLIMITTEXT: u32 = WM_USER + 53;
const EM_SETEVENTMASK: u32 = WM_USER + 69;
const EM_REDO: u32 = WM_USER + 84;
const EM_CANREDO: u32 = WM_USER + 85;
const EM_SETTEXTMODE: u32 = WM_USER + 89;
const EM_GETTEXTMODE: u32 = WM_USER + 90;
const TM_PLAINTEXT: usize = 1;
const TM_MULTILEVELUNDO: usize = 8;
const TM_MULTICODEPAGE: usize = 32;
const ENM_CHANGE: isize = 1;
const ENM_KEYEVENTS: isize = 0x10000;
const EN_MSGFILTER: u32 = 0x0700;

// Richedit.h packs MSGFILTER on 4-byte boundaries, including its WPARAM.
#[repr(C, packed(4))]
struct MsgFilter {
    header: NMHDR,
    message: u32,
    key: WPARAM,
    param: LPARAM,
}
// Valid lettering is at most 64 KiB of UTF-8: one UTF-16 unit per byte, or two
// for a CRLF break. Text that reaches this limit is always over 64 KiB, so a
// paste cut short by the control is refused by validation instead of saved.
const LIMIT: usize = 2 * 64 * 1024 + 2;
const FULL: &str = "The text reached the editor limit, so the last input was cut short. Lettering is limited to 64 KiB.";
const CHANGED: &str = "Windows would alter characters in this lettering. Use the web editor.";

type Item<'a> = (&'a str, u16, [u16; 4], u32, &'a str);
// Rows, then the complete messages for a failed listing and for no selection.
// Whole sentences rather than a noun, because translations inflect around it.
type Choices<'a> = (&'a [String], &'a str, &'a str);

struct Target<'a> {
    source: &'a [u8],
    layer: &'a TextLayerInfo,
    index: usize,
}

pub(super) unsafe fn edit(
    hwnd: HWND,
    source: &[u8],
    layers: &[TextLayerInfo],
) -> Result<(), String> {
    // RICHEDIT50W must remain registered for the lifetime of the dialogs.
    thread_local! { static LOADED: Cell<bool> = const { Cell::new(false) }; }
    if !LOADED.get() {
        if LoadLibraryExW(w!("msftedit.dll"), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32).is_null() {
            return Err(last_error());
        }
        LOADED.set(true);
    }
    let rows: Vec<_> = layers
        .iter()
        .enumerate()
        .map(|(index, layer)| label(layer, index))
        .collect();
    let Some(index) = pick(
        hwnd,
        tr("Edit lettering"),
        tr("&Text layers by board, bottom to top:"),
        &rows,
        tr("Windows could not list every text layer."),
        tr("Choose a text layer."),
    )?
    else {
        return Ok(());
    };
    let target = Target {
        source,
        layer: layers.get(index).ok_or(tr("Choose a text layer."))?,
        index,
    };
    let text = WS_TABSTOP
        | WS_BORDER
        | WS_VSCROLL
        | (ES_MULTILINE | ES_AUTOVSCROLL | ES_WANTRETURN) as u32;
    let editor_template = template(
        hwnd,
        tr("Edit lettering"),
        [420, 250],
        &[
            (
                "Static",
                0xffff,
                [8, 6, 404, 10],
                0,
                tr("&Text (Ctrl+Z undo, Ctrl+Y redo):"),
            ),
            ("RICHEDIT50W", EDITOR as u16, [8, 18, 404, 200], text, ""),
            (
                "Button",
                UNDO as u16,
                [8, 228, 50, 14],
                WS_TABSTOP,
                tr("&Undo"),
            ),
            (
                "Button",
                REDO as u16,
                [62, 228, 50, 14],
                WS_TABSTOP,
                tr("&Redo"),
            ),
            (
                "Button",
                IDOK as u16,
                [292, 228, 64, 14],
                WS_TABSTOP,
                tr("Save &Copy…"),
            ),
            (
                "Button",
                IDCANCEL as u16,
                [360, 228, 52, 14],
                WS_TABSTOP,
                tr("Cancel"),
            ),
        ],
    )?;
    modal(
        hwnd,
        &editor_template,
        Some(editor),
        std::ptr::from_ref(&target) as LPARAM,
    )
    .map(drop)
}

pub(super) unsafe fn pick(
    hwnd: HWND,
    title: &str,
    heading: &str,
    rows: &[String],
    unlisted: &str,
    unselected: &str,
) -> Result<Option<usize>, String> {
    let list = WS_TABSTOP | WS_BORDER | WS_VSCROLL | (LBS_NOTIFY | LBS_NOINTEGRALHEIGHT) as u32;
    let default = WS_TABSTOP | BS_DEFPUSHBUTTON as u32;
    let picker_template = template(
        hwnd,
        title,
        [420, 170],
        &[
            ("Static", 0xffff, [8, 6, 404, 10], 0, heading),
            ("ListBox", LIST as u16, [8, 18, 404, 124], list, heading),
            (
                "Button",
                IDOK as u16,
                [304, 150, 52, 14],
                default,
                tr("&Edit…"),
            ),
            (
                "Button",
                IDCANCEL as u16,
                [360, 150, 52, 14],
                WS_TABSTOP,
                tr("Cancel"),
            ),
        ],
    )?;
    let choices: Choices = (rows, unlisted, unselected);
    let param = std::ptr::from_ref(&choices) as LPARAM;
    let choice = modal(hwnd, &picker_template, Some(picker), param)?;
    Ok((choice != IDCANCEL as isize).then(|| (choice - 3) as usize))
}

// Windows maps dialog units using the alphabet width of the actual typeface.
// A substituted font can move Save and Cancel off-screen at high DPI.
unsafe fn dialog_font(hwnd: HWND, size: [u16; 2], style: u32) -> Result<u16, String> {
    let dpi = GetDpiForWindow(hwnd);
    let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
    let mut area = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let mut frame = RECT::default();
    if dpi == 0
        || GetMonitorInfoW(monitor, &mut area) == 0
        || AdjustWindowRectExForDpi(&mut frame, style, 0, WS_EX_DLGMODALFRAME, dpi) == 0
    {
        return Err(last_error());
    }
    let width = area.rcWork.right - area.rcWork.left - (frame.right - frame.left);
    let height = area.rcWork.bottom - area.rcWork.top - (frame.bottom - frame.top);
    for pt in (6..=9u16).rev() {
        let pixels = (u32::from(pt) * dpi + 36) / 72;
        if pixels < 10 {
            break;
        }
        let dc = CreateCompatibleDC(null_mut());
        if dc.is_null() {
            return Err(last_error());
        }
        let font = CreateFontW(
            -(pixels as i32),
            0,
            0,
            0,
            FW_NORMAL as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET.into(),
            OUT_DEFAULT_PRECIS.into(),
            CLIP_DEFAULT_PRECIS.into(),
            DEFAULT_QUALITY.into(),
            DEFAULT_PITCH.into(),
            w!("Segoe UI"),
        );
        if font.is_null() {
            let error = last_error();
            DeleteDC(dc);
            return Err(error);
        }
        let mut abc = SIZE::default();
        let old = SelectObject(dc, font);
        let measured = !old.is_null()
            && GetTextExtentPoint32W(
                dc,
                w!("ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz"),
                52,
                &mut abc,
            ) != 0;
        let error = (!measured).then(last_error);
        DeleteDC(dc);
        DeleteObject(font);
        if let Some(message) = error {
            return Err(message);
        }
        if fits(size, abc, width, height) {
            return Ok(pt);
        }
    }
    Err(tr("This editor needs more screen space. Reduce display scaling or move Crossdraw to a larger screen.").into())
}

fn fits(size: [u16; 2], abc: SIZE, width: i32, height: i32) -> bool {
    let unit_x = (abc.cx / 26 + 1) / 2;
    (i32::from(size[0]) * unit_x + 2) / 4 <= width
        && (i32::from(size[1]) * abc.cy + 4) / 8 <= height
}

#[cfg(test)]
#[test]
fn modal_actions_fit_even_when_a_large_font_exceeds_the_work_area() {
    let large = SIZE { cx: 728, cy: 27 };
    let compact = SIZE { cx: 572, cy: 22 };
    for size in [[420, 247], [372, 222], [384, 260], [420, 250]] {
        assert!(fits(size, large, 1904, 1011));
        assert!(!fits(size, large, 1270, 754));
        assert!(fits(size, compact, 1270, 754));
    }
}

// Templates hold only fixed strings. File-derived names and text reach the
// controls through messages, where they are never parsed as template data.
pub(super) unsafe fn template(
    hwnd: HWND,
    title: &str,
    size: [u16; 2],
    items: &[Item],
) -> Result<Vec<u32>, String> {
    let style =
        WS_CAPTION | WS_POPUP | WS_SYSMENU | (DS_MODALFRAME | DS_CENTER | DS_SETFONT) as u32;
    let mut words = vec![
        style as u16,
        (style >> 16) as u16,
        0,
        0,
        items.len() as u16,
        0,
        0,
        size[0],
        size[1],
        0,
        0,
    ];
    words.extend(
        title
            .encode_utf16()
            .chain([0, dialog_font(hwnd, size, style)?]),
    );
    words.extend("Segoe UI".encode_utf16().chain([0]));
    for &(class, id, rect, extra, text) in items {
        let style = WS_CHILD | WS_VISIBLE | extra;
        words.resize(words.len().next_multiple_of(2), 0);
        words.extend([style as u16, (style >> 16) as u16, 0, 0]);
        words.extend(rect);
        words.push(id);
        words.extend(class.encode_utf16().chain([0]));
        words.extend(text.encode_utf16().chain([0, 0]));
    }
    // DLGTEMPLATE and each of its DLGITEMTEMPLATE records need DWORD alignment.
    words.resize(words.len().next_multiple_of(2), 0);
    Ok(words
        .chunks_exact(2)
        .map(|pair| u32::from(pair[0]) | (u32::from(pair[1]) << 16))
        .collect())
}

pub(super) unsafe fn modal(
    hwnd: HWND,
    template: &[u32],
    proc: DLGPROC,
    param: LPARAM,
) -> Result<isize, String> {
    match DialogBoxIndirectParamW(
        GetModuleHandleW(null()),
        template.as_ptr().cast(),
        hwnd,
        proc,
        param,
    ) {
        -1 | 0 => Err(last_error()),
        result => Ok(result),
    }
}

pub(super) fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

// Keeps a file-supplied string on one row and stops control or bidirectional
// override characters from disguising the rest of the label.
pub(super) fn clean(text: &str, max: usize) -> String {
    let mut out: String = text
        .chars()
        .take(max)
        .map(|c| match c {
            '\u{061c}'
            | '\u{200e}'
            | '\u{200f}'
            | '\u{2028}'..='\u{202e}'
            | '\u{2066}'..='\u{2069}' => ' ',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect();
    if text.chars().nth(max).is_some() {
        out.push('…');
    }
    out
}

pub(super) fn layer_row(index: usize, board_id: &str, board_name: &str, name: &str) -> String {
    let board = if board_name.trim().is_empty() {
        board_id
    } else {
        board_name
    };
    let name = if name.trim().is_empty() {
        tr("Unnamed")
    } else {
        name
    };
    // Keep adjacent RTL names on their own sides of each separator.
    trf(
        "{0}. Board {1} · Layer {2}",
        &[
            &(index + 1).to_string(),
            &clean(board, 20),
            &clean(name, 24),
        ],
    )
}

fn label(layer: &TextLayerInfo, index: usize) -> String {
    let row = layer_row(index, &layer.board_id, &layer.board_name, &layer.name);
    trf("{0} · Text “{1}”", &[&row, &clean(&layer.text, 32)])
}

unsafe extern "system" fn picker(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> isize {
    match msg {
        WM_INITDIALOG => {
            // The modal loop ends before the choices on pick's stack go out of scope.
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, l);
            let (rows, unlisted, _) = *(l as *const Choices);
            for row in rows {
                let row = wide(row);
                // LB_ERR and LB_ERRSPACE are both negative.
                if SendDlgItemMessageW(hwnd, LIST, LB_ADDSTRING, 0, row.as_ptr() as LPARAM) < 0 {
                    report(hwnd, unlisted);
                    EndDialog(hwnd, IDCANCEL as isize);
                    return 1;
                }
            }
            SendDlgItemMessageW(hwnd, LIST, LB_SETCURSEL, 0, 0);
            1
        }
        WM_CLOSE => {
            EndDialog(hwnd, IDCANCEL as isize);
            1
        }
        WM_COMMAND => {
            match (w as u16 as i32, (w >> 16) as u16 as u32) {
                (IDOK, _) | (LIST, LBN_DBLCLK) => {
                    let index = SendDlgItemMessageW(hwnd, LIST, LB_GETCURSEL, 0, 0);
                    if index >= 0 {
                        // The first two positive results are reserved for IDOK and IDCANCEL.
                        EndDialog(hwnd, 3 + index);
                    } else if let Some((_, _, unselected)) =
                        (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Choices).as_ref()
                    {
                        report(hwnd, unselected);
                    }
                }
                (IDCANCEL, _) => {
                    EndDialog(hwnd, IDCANCEL as isize);
                }
                _ => return 0,
            }
            1
        }
        _ => 0,
    }
}

// RichEdit may count CRLF breaks differently in its length and its copy, so
// use a buffer with space beyond the copied text.
unsafe fn read(edit: HWND) -> Result<String, String> {
    SetLastError(ERROR_SUCCESS);
    let length = GetWindowTextLengthW(edit);
    if length == 0 && GetLastError() != ERROR_SUCCESS {
        return Err(last_error());
    }
    let mut buffer = vec![0u16; length as usize + 2];
    loop {
        SetLastError(ERROR_SUCCESS);
        let copied = GetWindowTextW(edit, buffer.as_mut_ptr(), buffer.len() as i32);
        if copied == 0 && GetLastError() != ERROR_SUCCESS {
            return Err(last_error());
        }
        let copied = copied as usize;
        if copied + 1 < buffer.len() {
            return Editor::lettering_input(&buffer[..copied]);
        }
        if buffer.len() > 2 * LIMIT + 2 {
            return Err(tr("The text editor returned more text than it can hold.").into());
        }
        buffer.resize(buffer.len() * 2, 0);
    }
}

unsafe fn init(hwnd: HWND, l: LPARAM) -> Result<(), String> {
    // The modal loop ends before the target on edit's stack goes out of scope.
    SetLastError(ERROR_SUCCESS);
    if SetWindowLongPtrW(hwnd, GWLP_USERDATA, l) == 0 && GetLastError() != ERROR_SUCCESS {
        return Err(last_error());
    }
    let target = &*(l as *const Target);
    let title = wide(&trf(
        "Edit lettering — {0}",
        &[&label(target.layer, target.index)],
    ));
    if SetWindowTextW(hwnd, title.as_ptr()) == 0 {
        return Err(last_error());
    }
    let edit = GetDlgItem(hwnd, EDITOR);
    if edit.is_null() {
        return Err(last_error());
    }
    // Plain text keeps pasted formatting out. The mode requires an empty control.
    let mode = TM_PLAINTEXT | TM_MULTILEVELUNDO | TM_MULTICODEPAGE;
    if SetWindowTextW(edit, w!("")) == 0 {
        return Err(last_error());
    }
    if SendMessageW(edit, EM_SETTEXTMODE, mode, 0) != 0
        || SendMessageW(edit, EM_GETTEXTMODE, 0, 0) as usize & mode != mode
    {
        return Err(tr("The Windows text editor could not switch to plain text.").into());
    }
    SendMessageW(edit, EM_EXLIMITTEXT, 0, LIMIT as LPARAM);
    if SendMessageW(edit, EM_GETLIMITTEXT, 0, 0) < LIMIT as LRESULT {
        return Err(tr("The Windows text editor refused the 64 KiB lettering limit.").into());
    }
    let original = &target.layer.text;
    let text = wide(&original.replace('\n', "\r\n"));
    if SetWindowTextW(edit, text.as_ptr()) == 0 {
        return Err(last_error());
    }
    // RichEdit stores breaks as CR and can rewrite NUL, CR and other controls.
    if read(edit)? != *original {
        return Err(tr(CHANGED).into());
    }
    // Undo must stop at the original text.
    SendMessageW(edit, EM_EMPTYUNDOBUFFER, 0, 0);
    SendMessageW(edit, EM_SETEVENTMASK, 0, ENM_CHANGE | ENM_KEYEVENTS);
    buttons(hwnd);
    Ok(())
}

unsafe fn buttons(hwnd: HWND) {
    for (id, query) in [(UNDO, EM_CANUNDO), (REDO, EM_CANREDO)] {
        let enabled = SendDlgItemMessageW(hwnd, EDITOR, query, 0, 0) != 0;
        EnableWindow(GetDlgItem(hwnd, id), enabled.into());
    }
}

unsafe fn save(hwnd: HWND) -> Result<bool, String> {
    let target = (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Target)
        .as_ref()
        .ok_or(tr("Choose a text layer."))?;
    let input = read(GetDlgItem(hwnd, EDITOR))?;
    super::save_lettering(hwnd, target.source, target.layer, &input)
}

unsafe fn cancel(hwnd: HWND) {
    let target = &*(GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Target);
    let edit = GetDlgItem(hwnd, EDITOR);
    let unchanged = read(edit).is_ok_and(|text| text == target.layer.text);
    if unchanged
        || ask(
            hwnd,
            tr("Discard the changes to this text?"),
            tr("Edit lettering"),
            MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2,
        ) == IDYES
    {
        EndDialog(hwnd, IDCANCEL as isize);
    } else {
        SetFocus(edit);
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
        WM_NOTIFY
            if w == EDITOR as usize
                && (l as *const NMHDR).read_unaligned().code == EN_MSGFILTER =>
        {
            let event = (l as *const MsgFilter).read_unaligned();
            if event.key != VK_TAB as usize
                || !matches!(event.message, WM_KEYDOWN | WM_CHAR)
                || GetKeyState(VK_CONTROL as i32) < 0
            {
                return 0;
            }
            // Rich Edit may claim the key or receive a translated Tab after dialog traversal.
            // Move focus only on keydown and keep the character out of the document.
            if event.message == WM_KEYDOWN && GetFocus() == GetDlgItem(hwnd, EDITOR) {
                SendMessageW(
                    hwnd,
                    WM_NEXTDLGCTL,
                    usize::from(GetKeyState(VK_SHIFT as i32) < 0),
                    0,
                );
            }
            SetWindowLongPtrW(hwnd, DWLP_MSGRESULT as i32, 1);
            1
        }
        // Escape arrives as IDCANCEL, or as WM_CLOSE when a multiline control keeps the key.
        WM_CLOSE => {
            cancel(hwnd);
            1
        }
        WM_COMMAND => {
            let id = w as u16 as i32;
            match (id, (w >> 16) as u16 as u32) {
                (EDITOR, EN_CHANGE) => buttons(hwnd),
                (EDITOR, EN_MAXTEXT) => report(hwnd, tr(FULL)),
                (UNDO | REDO, BN_CLICKED) => {
                    let action = if id == UNDO { EM_UNDO } else { EM_REDO };
                    SendDlgItemMessageW(hwnd, EDITOR, action, 0, 0);
                    // Back to the text before a button can disable itself while focused.
                    SetFocus(GetDlgItem(hwnd, EDITOR));
                    buttons(hwnd);
                }
                // A cancelled or failed chooser keeps the dialog, text and undo history.
                (IDOK, _) => match save(hwnd) {
                    Ok(true) => {
                        EndDialog(hwnd, IDOK as isize);
                    }
                    result => {
                        if let Err(error) = result {
                            report(hwnd, &error);
                        }
                        // A closed file picker can leave focus on Save Copy, swallowing Ctrl+Z.
                        SetFocus(GetDlgItem(hwnd, EDITOR));
                    }
                },
                (IDCANCEL, _) => {
                    cancel(hwnd);
                }
                _ => return 0,
            }
            1
        }
        _ => 0,
    }
}
