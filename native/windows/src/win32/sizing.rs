use super::*;
use windows_sys::Win32::System::LibraryLoader::GetProcAddress;
use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};

type Item<'a> = (&'a str, u16, [u16; 4], u32, &'a str);

const STYLE: u32 =
    WS_CAPTION | WS_POPUP | WS_SYSMENU | (DS_MODALFRAME | DS_CENTER | DS_SETFONT) as u32;
const MEASURE: &str = "Windows could not measure this dialog for the display.";
const RESIZE: &str = "Windows could not fit all controls on this display.";
struct Font(HFONT);
impl Drop for Font {
    fn drop(&mut self) {
        unsafe {
            DeleteObject(self.0);
        }
    }
}
struct Metrics {
    points: u16,
    font: Font,
    units: [i32; 2],
    work: RECT,
    outer: [i32; 2],
}
pub(super) struct Template {
    words: Vec<u32>,
    size: [u16; 2],
    controls: Vec<(u16, [u16; 4])>,
}

type DialogFn = unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> isize;

struct Layout<'a> {
    template: &'a Template,
    param: LPARAM,
    proc: DialogFn,
    controls: OnceCell<Vec<HWND>>,
    font: Cell<Option<Font>>,
    adjusting: Cell<bool>,
    pending: Cell<Option<(u32, RECT)>>,
}

// Windows maps dialog units using the alphabet width of the actual typeface.
// A substituted font can move Save and Cancel off-screen at high DPI.
unsafe fn measure(dpi: u32, monitor: HMONITOR, size: [u16; 2]) -> Result<Metrics, String> {
    let mut area = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let mut frame = RECT::default();
    if dpi == 0
        || GetMonitorInfoW(monitor, &mut area) == 0
        || AdjustWindowRectExForDpi(&mut frame, STYLE, 0, WS_EX_DLGMODALFRAME, dpi) == 0
    {
        return Err(tr(MEASURE).into());
    }
    let width = area.rcWork.right - area.rcWork.left - (frame.right - frame.left);
    let height = area.rcWork.bottom - area.rcWork.top - (frame.bottom - frame.top);
    for pt in (1..=9u16).rev() {
        let pixels = (u32::from(pt) * dpi + 36) / 72;
        if pixels < 10 {
            break;
        }
        let dc = CreateCompatibleDC(null_mut());
        if dc.is_null() {
            return Err(tr(MEASURE).into());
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
            DeleteDC(dc);
            return Err(tr(MEASURE).into());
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
        DeleteDC(dc);
        let font = Font(font);
        if !measured {
            return Err(tr(MEASURE).into());
        }
        let units = [(abc.cx / 26 + 1) / 2, abc.cy];
        let [cx, cy] = layout(size, units);
        if cx <= width && cy <= height {
            return Ok(Metrics {
                points: pt,
                font,
                units,
                work: area.rcWork,
                outer: [cx + frame.right - frame.left, cy + frame.bottom - frame.top],
            });
        }
    }
    Err(tr("This editor needs more screen space. Reduce display scaling or move Crossdraw to a larger screen.").into())
}

fn layout([x, y]: [u16; 2], [w, h]: [i32; 2]) -> [i32; 2] {
    [(i32::from(x) * w + 2) / 4, (i32::from(y) * h + 4) / 8]
}

#[cfg(test)]
#[test]
fn modal_actions_fit_even_when_a_large_font_exceeds_the_work_area() {
    for size in [[420, 247], [372, 222], [384, 260], [420, 250]] {
        let [wide, tall] = layout(size, [14, 27]);
        assert!(wide <= 1904 && tall <= 1011);
        assert!(wide > 1270 || tall > 754);
        let [wide, tall] = layout(size, [11, 22]);
        assert!(wide <= 1270 && tall <= 754);
    }
}

// Templates hold only fixed strings. File-derived names and text reach the
// controls through messages, where they are never parsed as template data.
pub(super) unsafe fn template(
    hwnd: HWND,
    title: &str,
    size: [u16; 2],
    items: &[Item],
) -> Result<Template, String> {
    let style = STYLE;
    let points = measure(
        GetDpiForWindow(hwnd),
        MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST),
        size,
    )?
    .points;
    let mut words = vec![
        style as u16,
        (style >> 16) as u16,
        0,
        0,
        u16::try_from(items.len()).map_err(|_| tr(RESIZE))?,
        0,
        0,
        size[0],
        size[1],
        0,
        0,
    ];
    words.extend(title.encode_utf16().chain([0, points]));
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
    Ok(Template {
        size,
        controls: items.iter().map(|i| (i.1, i.2)).collect(),
        words: words
            .chunks_exact(2)
            .map(|pair| u32::from(pair[0]) | (u32::from(pair[1]) << 16))
            .collect(),
    })
}

pub(super) unsafe fn modal(
    hwnd: HWND,
    template: &Template,
    proc: DialogFn,
    param: LPARAM,
) -> Result<isize, String> {
    // Windows owns the initial template font. Replacements must outlive every child.
    let session = Layout {
        template,
        param,
        proc,
        controls: OnceCell::new(),
        font: Cell::new(None),
        adjusting: Cell::new(false),
        pending: Cell::new(None),
    };
    match DialogBoxIndirectParamW(
        GetModuleHandleW(null()),
        template.words.as_ptr().cast(),
        hwnd,
        Some(launch),
        std::ptr::from_ref(&session) as LPARAM,
    ) {
        -1 | 0 => Err(last_error()),
        result => Ok(result),
    }
}

// Publish the actual dialog procedure and its own parameter as one operation.
// The per-dialog state type must never receive a pointer to Layout.
unsafe extern "system" fn launch(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> isize {
    if msg != WM_INITDIALOG {
        return 0;
    }
    let session = &*(l as *const Layout);
    if let Err(error) = attach(hwnd, session) {
        report(hwnd, &error);
        EndDialog(hwnd, IDCANCEL as isize);
        return 1;
    }
    (session.proc)(hwnd, msg, w, session.param)
}

// Some Win32 runtimes lack automatic per-monitor dialog scaling. Where it
// exists, leave child placement and font selection to refit alone.
unsafe fn manual_scaling(hwnd: HWND, children: &[HWND]) -> Result<(), String> {
    let module = GetModuleHandleW(w!("user32.dll"));
    if module.is_null() {
        return Err(last_error());
    }
    type Apply = unsafe extern "system" fn(HWND, i32, i32) -> i32;
    let lookup = |name: &std::ffi::CStr| -> Result<Option<Apply>, String> {
        match GetProcAddress(module, name.as_ptr().cast()) {
            Some(proc) => Ok(Some(std::mem::transmute::<
                unsafe extern "system" fn() -> isize,
                Apply,
            >(proc))),
            None if GetLastError() == ERROR_PROC_NOT_FOUND => Ok(None),
            None => Err(last_error()),
        }
    };
    match (
        lookup(c"SetDialogDpiChangeBehavior")?,
        lookup(c"SetDialogControlDpiChangeBehavior")?,
    ) {
        (None, None) => Ok(()),
        (Some(dialog), Some(control)) => {
            let mask = DCDC_DISABLE_FONT_UPDATE | DCDC_DISABLE_RELAYOUT;
            if dialog(hwnd, DDC_DISABLE_ALL, DDC_DISABLE_ALL) == 0
                || children
                    .iter()
                    .any(|&child| control(child, mask, mask) == 0)
            {
                return Err(tr(RESIZE).into());
            }
            Ok(())
        }
        _ => Err(tr(RESIZE).into()),
    }
}

// Capture the template order once. Static labels can share the same ID and
// tab traversal or a control update can change the Z order later.
unsafe fn attach(hwnd: HWND, session: &Layout) -> Result<(), String> {
    let mut controls = Vec::with_capacity(session.template.controls.len());
    let mut child = GetWindow(hwnd, GW_CHILD);
    for &(id, _) in &session.template.controls {
        if child.is_null() || GetDlgCtrlID(child) as u16 != id {
            return Err(tr(RESIZE).into());
        }
        controls.push(child);
        child = GetWindow(child, GW_HWNDNEXT);
    }
    manual_scaling(hwnd, &controls)?;
    if session.controls.set(controls).is_err()
        || SetWindowSubclass(hwnd, Some(refit), 0, std::ptr::from_ref(session) as usize) == 0
    {
        return Err(tr(RESIZE).into());
    }
    // windows-sys 0.61.2 omits DWLP_DLGPROC. DWL_DLGPROC is for 32-bit windows.
    const DWLP_DLGPROC: i32 = size_of::<LRESULT>() as i32;
    SetLastError(ERROR_SUCCESS);
    if SetWindowLongPtrW(hwnd, DWLP_DLGPROC, session.proc as usize as isize) == 0
        && GetLastError() != ERROR_SUCCESS
    {
        return Err(last_error());
    }
    Ok(())
}

unsafe extern "system" fn refit(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    data: usize,
) -> LRESULT {
    if msg == WM_NCDESTROY {
        RemoveWindowSubclass(hwnd, Some(refit), id);
    }
    if msg != WM_DPICHANGED {
        return DefSubclassProc(hwnd, msg, w, l);
    }
    let session = &*(data as *const Layout);
    // A move or error dialog can pump messages. Keep the newest target and
    // copy the transient Win32 rectangle before relinquishing control.
    session
        .pending
        .set(Some((u32::from(w as u16), *(l as *const RECT))));
    if session.adjusting.replace(true) {
        return 0;
    }
    while let Some((dpi, suggested)) = session.pending.take() {
        reposition(hwnd, session, dpi, suggested);
    }
    session.adjusting.set(false);
    0
}

unsafe fn reposition(hwnd: HWND, session: &Layout, dpi: u32, suggested: RECT) {
    let center = POINT {
        x: suggested.left.midpoint(suggested.right),
        y: suggested.top.midpoint(suggested.bottom),
    };
    let monitor = MonitorFromPoint(center, MONITOR_DEFAULTTONEAREST);
    match measure(dpi, monitor, session.template.size) {
        Ok(m) => {
            let [width, height] = m.outer;
            let x = suggested.left.clamp(m.work.left, m.work.right - width);
            let y = suggested.top.clamp(m.work.top, m.work.bottom - height);
            let flags = SWP_NOZORDER | SWP_NOACTIVATE;
            let mut ok = SetWindowPos(hwnd, null_mut(), x, y, width, height, flags) != 0;
            // Keep the template font owned by Windows. All child coordinates use
            // our measured units, since MapDialogRect would use the original font.
            let controls = session.controls.get().unwrap();
            for (&child, &(_, [x, y, w, h])) in controls.iter().zip(&session.template.controls) {
                let [x, y] = layout([x, y], m.units);
                let [w, h] = layout([w, h], m.units);
                SendMessageW(child, WM_SETFONT, m.font.0 as WPARAM, 0);
                ok &= SetWindowPos(child, null_mut(), x, y, w, h, flags) != 0;
            }
            session.font.set(Some(m.font));
            RedrawWindow(
                hwnd,
                null(),
                null_mut(),
                RDW_INVALIDATE | RDW_ALLCHILDREN | RDW_ERASE,
            );
            if !ok {
                report(hwnd, RESIZE);
            }
        }
        Err(message) => report(hwnd, &message),
    }
}

#[cfg(test)]
#[test]
fn dpi_transitions_keep_the_native_edit_buffer_and_actions_in_bounds() {
    use windows_sys::Win32::UI::Controls::{EM_CANUNDO, EM_REPLACESEL};
    unsafe extern "system" fn fixture(hwnd: HWND, msg: u32, _: WPARAM, l: LPARAM) -> isize {
        if msg == WM_INITDIALOG {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, l);
            return 1;
        }
        if msg == WM_APP {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, l);
            return 1;
        }
        0
    }
    unsafe {
        let template = template(
            GetDesktopWindow(),
            "Dimensions",
            [420, 247],
            &[
                ("Edit", 51, [8, 8, 404, 90], WS_TABSTOP, ""),
                (
                    "Button",
                    IDOK as u16,
                    [260, 223, 88, 16],
                    WS_TABSTOP,
                    "Save",
                ),
                (
                    "Button",
                    IDCANCEL as u16,
                    [352, 223, 60, 16],
                    WS_TABSTOP,
                    "Cancel",
                ),
            ],
        )
        .unwrap();
        let session = Layout {
            template: &template,
            param: 17,
            proc: fixture,
            controls: OnceCell::new(),
            font: Cell::new(None),
            adjusting: Cell::new(false),
            pending: Cell::new(None),
        };
        let hwnd = CreateDialogIndirectParamW(
            GetModuleHandleW(null()),
            template.words.as_ptr().cast(),
            null_mut(),
            Some(launch),
            std::ptr::from_ref(&session) as LPARAM,
        );
        assert!(!hwnd.is_null());
        assert_eq!(GetWindowLongPtrW(hwnd, GWLP_USERDATA), 17);
        SendMessageW(hwnd, WM_APP, 0, 29);
        assert_eq!(GetWindowLongPtrW(hwnd, GWLP_USERDATA), 29);
        let edit = GetDlgItem(hwnd, 51);
        SendMessageW(edit, EM_REPLACESEL, 1, w!("Aurora") as LPARAM);
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        assert_ne!(GetMonitorInfoW(monitor, &mut info), 0);
        let area = info.rcWork;
        let proposed = RECT {
            left: area.left - 50,
            top: area.top - 40,
            right: area.right + 200,
            bottom: area.bottom + 50,
        };
        for dpi in [96usize, 192, 168, 96] {
            SendMessageW(
                hwnd,
                WM_DPICHANGED,
                dpi | (dpi << 16),
                std::ptr::from_ref(&proposed) as LPARAM,
            );
            let mut outer = RECT::default();
            assert_ne!(GetWindowRect(hwnd, &mut outer), 0);
            assert_eq!((outer.left, outer.top), (area.left, area.top));
            assert!(outer.right <= area.right && outer.bottom <= area.bottom);
            let expected = measure(dpi as u32, monitor, template.size).unwrap();
            let height = -((usize::from(expected.points) * dpi + 36) as i32 / 72);
            for id in [51, IDOK, IDCANCEL] {
                let mut r = RECT::default();
                let child = GetDlgItem(hwnd, id);
                assert_ne!(GetWindowRect(child, &mut r), 0);
                assert!(outer.left <= r.left && r.left < r.right && r.right <= outer.right);
                assert!(outer.top <= r.top && r.top < r.bottom && r.bottom <= outer.bottom);
                let font = SendMessageW(child, WM_GETFONT, 0, 0);
                assert_ne!(font, 0);
                let mut details = LOGFONTW::default();
                assert_eq!(
                    GetObjectW(
                        font as HGDIOBJ,
                        size_of::<LOGFONTW>() as i32,
                        std::ptr::from_mut(&mut details).cast()
                    ),
                    size_of::<LOGFONTW>() as i32
                );
                assert_eq!(details.lfHeight, height);
            }
            let mut text = [0u16; 16];
            assert_eq!(GetWindowTextW(edit, text.as_mut_ptr(), 16), 6);
            assert_eq!(String::from_utf16(&text[..6]).unwrap(), "Aurora");
            assert_ne!(SendMessageW(edit, EM_CANUNDO, 0, 0), 0);
        }
        session.adjusting.set(true);
        SendMessageW(
            hwnd,
            WM_DPICHANGED,
            144 | (144 << 16),
            std::ptr::from_ref(&proposed) as LPARAM,
        );
        let (deferred, rect) = session.pending.take().unwrap();
        assert_eq!(
            (deferred, rect.left, rect.top),
            (144, proposed.left, proposed.top)
        );
        session.adjusting.set(false);
        assert_ne!(SendMessageW(edit, WM_UNDO, 0, 0), 0);
        assert_eq!(GetWindowTextLengthW(edit), 0);
        assert_ne!(DestroyWindow(hwnd), 0);
    }
}
