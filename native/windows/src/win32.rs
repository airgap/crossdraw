use crate::editor::{Editor, Page, Sample};
use crossdraw_engine::Drawing;
use std::{
    cell::{OnceCell, RefCell},
    ffi::OsString,
    io,
    mem::size_of,
    os::windows::ffi::OsStringExt,
    path::PathBuf,
    ptr::{null, null_mut},
};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Controls::Dialogs::*,
            HiDpi::*,
            Input::{KeyboardAndMouse::*, Pointer::*},
            WindowsAndMessaging::*,
        },
    },
};

const OPEN: usize = 1;
const SAVE: usize = 2;
const UNDO: usize = 3;
const REDO: usize = 4;
const EXIT: usize = 5;
const BRUSH: usize = 6;
const ERASER: usize = 7;
const MOUSE: u32 = u32::MAX;

thread_local! {
    static APP: OnceCell<RefCell<Editor>> = const {OnceCell::new()};
}

// Modal dialogs and window operations can dispatch messages synchronously. Keep
// the UI thread's borrow scoped to the drawing operation before entering Win32.
fn with_editor<R>(f: impl FnOnce(&mut Editor) -> R) -> R {
    APP.with(|cell| {
        f(&mut cell
            .get()
            .expect("Editor initialized before window creation")
            .borrow_mut())
    })
}

fn last_error() -> String {
    io::Error::last_os_error().to_string()
}

pub fn report(hwnd: HWND, message: &str) {
    let wide: Vec<_> = message.encode_utf16().chain([0]).collect();
    unsafe {
        MessageBoxW(hwnd, wide.as_ptr(), w!("Crossdraw"), MB_OK | MB_ICONERROR);
    }
}

pub fn run() -> Result<(), String> {
    let editor = Editor::launch(std::env::args_os().skip(1).map(PathBuf::from))?;
    APP.with(|cell| assert!(cell.set(RefCell::new(editor)).is_ok()));
    unsafe {
        if SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) == 0 {
            return Err(last_error());
        }
        let instance = GetModuleHandleW(null());
        let class = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            hCursor: LoadCursorW(null_mut(), IDC_CROSS),
            lpszClassName: w!("CrossdrawInkWindow"),
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            return Err(last_error());
        }
        let menu = CreateMenu();
        let file = CreatePopupMenu();
        let edit = CreatePopupMenu();
        let tools = CreatePopupMenu();
        if menu.is_null()
            || file.is_null()
            || edit.is_null()
            || tools.is_null()
            || AppendMenuW(menu, MF_POPUP, file as usize, w!("&File")) == 0
            || AppendMenuW(menu, MF_POPUP, edit as usize, w!("&Edit")) == 0
            || AppendMenuW(menu, MF_POPUP, tools as usize, w!("&Tools")) == 0
            || AppendMenuW(tools, MF_STRING | MF_CHECKED, BRUSH, w!("&Brush\tB")) == 0
            || AppendMenuW(tools, MF_STRING, ERASER, w!("Stroke &Eraser\tE")) == 0
            || AppendMenuW(file, MF_STRING, OPEN, w!("&Open…\tCtrl+O")) == 0
            || AppendMenuW(file, MF_STRING, SAVE, w!("&Save Copy…\tCtrl+S")) == 0
            || AppendMenuW(file, MF_STRING, EXIT, w!("E&xit\tAlt+F4")) == 0
            || AppendMenuW(edit, MF_STRING, UNDO, w!("&Undo\tCtrl+Z")) == 0
            || AppendMenuW(edit, MF_STRING, REDO, w!("&Redo\tCtrl+Y")) == 0
        {
            return Err(last_error());
        }
        let hwnd = CreateWindowExW(
            0,
            class.lpszClassName,
            w!("Crossdraw"),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            1100,
            850,
            null_mut(),
            menu,
            instance,
            null(),
        );
        if hwnd.is_null() {
            return Err(last_error());
        }
        let mut msg = MSG::default();
        loop {
            match GetMessageW(&mut msg, null_mut(), 0, 0) {
                -1 => return Err(last_error()),
                0 => return Ok(()),
                _ => {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
        }
    }
}

unsafe fn choose(hwnd: HWND, save: bool) -> Result<Option<PathBuf>, String> {
    let mut path = vec![0u16; 32768];
    let mut options = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: hwnd,
        lpstrFilter: w!("Crossdraw drawings (*.crow)\0*.crow\0"),
        lpstrFile: path.as_mut_ptr(),
        nMaxFile: path.len() as u32,
        lpstrDefExt: w!("crow"),
        lpstrTitle: if save {
            w!("Save a new copy")
        } else {
            w!("Open drawing")
        },
        Flags: OFN_EXPLORER
            | OFN_HIDEREADONLY
            | OFN_NOCHANGEDIR
            | OFN_PATHMUSTEXIST
            | if save { 0 } else { OFN_FILEMUSTEXIST },
        ..Default::default()
    };
    let result = if save {
        GetSaveFileNameW(&mut options)
    } else {
        GetOpenFileNameW(&mut options)
    };
    if result == 0 {
        let error = CommDlgExtendedError();
        return if error == 0 {
            Ok(None)
        } else {
            Err(format!("File dialog failed ({error:#x})"))
        };
    }
    let end = path
        .iter()
        .position(|&c| c == 0)
        .ok_or("Invalid file path")?;
    Ok(Some(OsString::from_wide(&path[..end]).into()))
}

unsafe fn save_copy(hwnd: HWND) -> Result<bool, String> {
    let Some(path) = choose(hwnd, true)? else {
        return Ok(false);
    };
    with_editor(|e| e.save_copy(&path))?;
    Ok(true)
}

unsafe fn can_replace(hwnd: HWND) -> Result<bool, String> {
    if !with_editor(|e| e.dirty) {
        return Ok(true);
    }
    match MessageBoxW(
        hwnd,
        w!("Save a copy before leaving this drawing?"),
        w!("Crossdraw"),
        MB_YESNOCANCEL | MB_ICONQUESTION,
    ) {
        IDYES => save_copy(hwnd),
        IDNO => Ok(true),
        IDCANCEL => Ok(false),
        _ => Err(last_error()),
    }
}

unsafe fn refresh(hwnd: HWND) {
    let (dirty, eraser) = with_editor(|e| (e.dirty, e.eraser));
    SetWindowTextW(
        hwnd,
        match (dirty, eraser) {
            (true, true) => w!("* Crossdraw — Stroke Eraser"),
            (true, false) => w!("* Crossdraw"),
            (false, true) => w!("Crossdraw — Stroke Eraser"),
            (false, false) => w!("Crossdraw"),
        },
    );
    InvalidateRect(hwnd, null(), 0);
}

unsafe fn command(hwnd: HWND, id: usize) -> Result<(), String> {
    if matches!(id, OPEN | SAVE | EXIT | BRUSH | ERASER) {
        let result = with_editor(Editor::finish);
        if GetCapture() == hwnd {
            ReleaseCapture();
        }
        result?;
    }
    match id {
        0 => with_editor(Editor::cancel),
        OPEN => {
            if let Some(path) = choose(hwnd, false)? {
                if can_replace(hwnd)? {
                    with_editor(|e| e.open(&path))?;
                }
            }
        }
        SAVE => {
            save_copy(hwnd)?;
        }
        EXIT => {
            if can_replace(hwnd)? {
                DestroyWindow(hwnd);
                return Ok(());
            }
        }
        BRUSH | ERASER => {
            with_editor(|e| e.eraser = id == ERASER);
            let tools = GetSubMenu(GetMenu(hwnd), 2);
            for item in [BRUSH, ERASER] {
                CheckMenuItem(
                    tools,
                    item as u32,
                    if item == id { MF_CHECKED } else { MF_UNCHECKED },
                );
            }
        }
        UNDO | REDO => with_editor(|e| e.history(id == REDO)),
        _ => {}
    }
    if GetCapture() == hwnd && !with_editor(|e| e.owns(MOUSE)) {
        ReleaseCapture();
    }
    refresh(hwnd);
    Ok(())
}

unsafe fn pointer(hwnd: HWND, msg: u32, id: u32) -> Result<(), String> {
    let down = msg == WM_POINTERDOWN;
    let up = msg == WM_POINTERUP;
    if !down && !with_editor(|e| e.owns(id)) {
        return Ok(());
    }
    let mut info = POINTER_INFO::default();
    if GetPointerInfo(id, &mut info) == 0 {
        return Err(last_error());
    }
    let mut rect = RECT::default();
    if GetClientRect(hwnd, &mut rect) == 0 {
        return Err(last_error());
    }
    let page = with_editor(|e| e.page(rect.right, rect.bottom));
    let mut samples = Vec::new();
    let mut record =
        |p: &POINTER_INFO, pressure: Option<u32>, pen_flags: u32| -> Result<(), String> {
            let mut pos = p.ptPixelLocation;
            if ScreenToClient(hwnd, &mut pos) == 0 {
                return Err(last_error());
            }
            samples.push(Sample {
                x: pos.x,
                y: pos.y,
                pressure,
                pen_eraser: pen_flags & (PEN_FLAG_ERASER | PEN_FLAG_INVERTED | PEN_FLAG_BARREL)
                    != 0,
                canceled: p.pointerFlags & POINTER_FLAG_CANCELED != 0,
                contact: p.pointerFlags & POINTER_FLAG_INCONTACT != 0,
            });
            Ok(())
        };
    match info.pointerType {
        PT_PEN => {
            let mut count = info.historyCount.max(1);
            let mut pens = vec![POINTER_PEN_INFO::default(); count as usize];
            if GetPointerPenInfoHistory(id, &mut count, pens.as_mut_ptr()) == 0 {
                return Err(last_error());
            }
            if count == 0 || count as usize > pens.len() {
                return Err("Incomplete pen history".into());
            }
            for p in &pens[..count as usize] {
                record(
                    &p.pointerInfo,
                    (p.penMask & PEN_MASK_PRESSURE != 0).then_some(p.pressure),
                    p.penFlags,
                )?;
            }
        }
        PT_MOUSE => {
            if down && info.pointerFlags & POINTER_FLAG_FIRSTBUTTON == 0 {
                return Ok(());
            }
            record(&info, None, 0)?;
        }
        // Consuming touch prevents palm contacts from being promoted to mouse strokes.
        _ => return Ok(()),
    }
    with_editor(|e| e.pointer(id, down, up, &page, &samples))?;
    if up || !with_editor(|e| e.owns(id)) {
        refresh(hwnd)
    } else {
        InvalidateRect(hwnd, null(), 0);
    }
    Ok(())
}

#[repr(C)]
struct RgbaBitmap {
    header: BITMAPINFOHEADER,
    masks: [u32; 3],
}

unsafe fn blit(dc: HDC, page: Page, drawing: &Drawing) -> i32 {
    // Top-down bitfields let GDI read the engine's RGBA slice without converting each frame to BGRA.
    let bitmap = RgbaBitmap {
        header: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: drawing.width() as i32,
            biHeight: -(drawing.height() as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_BITFIELDS,
            ..Default::default()
        },
        masks: [0xff, 0xff00, 0xff0000],
    };
    StretchDIBits(
        dc,
        page.x,
        page.y,
        page.width,
        page.height,
        0,
        0,
        bitmap.header.biWidth,
        -bitmap.header.biHeight,
        drawing.pixels().as_ptr().cast(),
        (&bitmap as *const RgbaBitmap).cast(),
        DIB_RGB_COLORS,
        SRCCOPY,
    )
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let id = (w & 0xffff) as u32;
    match msg {
        WM_LBUTTONDOWN | WM_MOUSEMOVE | WM_LBUTTONUP => {
            // Ignore compatibility messages synthesized from pen or touch input.
            if GetMessageExtraInfo() as u32 & 0xffff_ff00 == 0xff51_5700
                || (msg != WM_LBUTTONDOWN && !with_editor(|e| e.owns(MOUSE)))
            {
                return 0;
            }
            let mut rect = RECT::default();
            if GetClientRect(hwnd, &mut rect) == 0 {
                report(hwnd, &last_error());
                return 0;
            }
            let sample = Sample {
                x: l as i16 as i32,
                y: (l >> 16) as i16 as i32,
                pressure: None,
                canceled: false,
                contact: true,
                pen_eraser: false,
            };
            let result = with_editor(|e| {
                e.pointer(
                    MOUSE,
                    msg == WM_LBUTTONDOWN,
                    msg == WM_LBUTTONUP,
                    &e.page(rect.right, rect.bottom),
                    &[sample],
                )
            });
            if with_editor(|e| e.owns(MOUSE)) {
                if msg == WM_LBUTTONDOWN {
                    SetCapture(hwnd);
                    if GetCapture() != hwnd {
                        with_editor(Editor::cancel);
                        report(hwnd, "Could not capture mouse input.");
                    }
                }
                InvalidateRect(hwnd, null(), 0);
            } else {
                if GetCapture() == hwnd {
                    ReleaseCapture();
                }
                refresh(hwnd);
            }
            if let Err(error) = result {
                report(hwnd, &error);
            }
        }
        WM_CAPTURECHANGED => {
            if with_editor(|e| e.owns(MOUSE)) {
                with_editor(Editor::cancel);
                InvalidateRect(hwnd, null(), 0);
            }
        }
        WM_POINTERDOWN | WM_POINTERUPDATE | WM_POINTERUP => {
            if let Err(error) = pointer(hwnd, msg, id) {
                with_editor(Editor::cancel);
                refresh(hwnd);
                report(hwnd, &error);
            }
        }
        WM_POINTERCAPTURECHANGED => {
            if with_editor(|e| e.owns(id)) {
                with_editor(Editor::cancel);
                InvalidateRect(hwnd, null(), 0);
            }
        }
        WM_CANCELMODE | WM_KILLFOCUS | WM_SIZE => {
            with_editor(Editor::cancel);
            if GetCapture() == hwnd {
                ReleaseCapture();
            }
            InvalidateRect(hwnd, null(), 0);
            return DefWindowProcW(hwnd, msg, w, l);
        }
        WM_DPICHANGED => {
            let r = &*(l as *const RECT);
            SetWindowPos(
                hwnd,
                null_mut(),
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
        WM_INITMENU => {
            let (undo, redo) = with_editor(|e| (e.drawing.can_undo(), e.drawing.can_redo()));
            for (cmd, enabled) in [(UNDO, undo), (REDO, redo)] {
                EnableMenuItem(
                    w as HMENU,
                    cmd as u32,
                    if enabled { MF_ENABLED } else { MF_GRAYED },
                );
            }
        }
        WM_KEYDOWN | WM_COMMAND | WM_CLOSE => {
            let action = if msg == WM_CLOSE {
                EXIT
            } else if msg == WM_COMMAND {
                id as usize
            } else if w == VK_ESCAPE as usize {
                0
            } else if GetKeyState(VK_CONTROL as i32) < 0 {
                match w as u16 {
                    VK_Z if GetKeyState(VK_SHIFT as i32) < 0 => REDO,
                    VK_Z => UNDO,
                    VK_Y => REDO,
                    VK_S => SAVE,
                    VK_O => OPEN,
                    _ => return DefWindowProcW(hwnd, msg, w, l),
                }
            } else {
                match w as u16 {
                    VK_B => BRUSH,
                    VK_E => ERASER,
                    _ => return DefWindowProcW(hwnd, msg, w, l),
                }
            };
            if msg == WM_KEYDOWN && l & (1 << 30) != 0 {
                return 0;
            }
            if let Err(e) = command(hwnd, action) {
                refresh(hwnd);
                report(hwnd, &e);
            }
        }
        WM_ERASEBKGND => return 1,
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut ps);
            let mut r = RECT::default();
            GetClientRect(hwnd, &mut r);
            FillRect(dc, &r, GetSysColorBrush(COLOR_APPWORKSPACE));
            let result = with_editor(|e| {
                let page = e.page(r.right, r.bottom);
                if page.width == 0 || page.height == 0 {
                    1
                } else {
                    blit(dc, page, &e.drawing)
                }
            });
            EndPaint(hwnd, &ps);
            if result == GDI_ERROR {
                report(hwnd, "Could not display the drawing.");
            }
        }
        WM_DESTROY => PostQuitMessage(0),
        _ => return DefWindowProcW(hwnd, msg, w, l),
    }
    0
}
