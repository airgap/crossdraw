use crate::editor::{Editor, Format, LayerAction, Page, Sample, Session};
use crossdraw_engine::Drawing;
use std::{
    cell::{Cell, OnceCell, RefCell},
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
const COLOR: usize = 8;
const SMALLER: usize = 9;
const LARGER: usize = 10;
const PNG: usize = 11;
const SVG: usize = 12;
const ABOVE: usize = 13;
const BELOW: usize = 14;
const VISIBILITY: usize = 15;
const RAISE: usize = 16;
const LOWER: usize = 17;
const DELETE_LAYER: usize = 18;
const PICK_LAYER: usize = 1000;
const LAYER_COMMANDS: [(usize, LayerAction, &str); 6] = [
    (ABOVE, LayerAction::Above, "Select layer &above\tPage Up"),
    (BELOW, LayerAction::Below, "Select layer &below\tPage Down"),
    (VISIBILITY, LayerAction::Toggle, "&Visible\tCtrl+H"),
    (RAISE, LayerAction::Raise, "Move &up\tCtrl+Page Up"),
    (LOWER, LayerAction::Lower, "Move &down\tCtrl+Page Down"),
    (DELETE_LAYER, LayerAction::Delete, "D&elete layer\tDelete"),
];
const MOUSE: u32 = u32::MAX;

thread_local! {
    static PAINT_WARNED: Cell<bool> = const {Cell::new(false)};
    static APP: OnceCell<RefCell<Session>> = const {OnceCell::new()};
}

// Modal dialogs and window operations can dispatch messages synchronously. Keep
// the UI thread's borrow scoped to the drawing operation before entering Win32.
fn with_editor<R>(f: impl FnOnce(&mut Editor) -> R) -> R {
    with_session(|s| f(&mut s.editor))
}

fn edit(f: impl FnOnce(&mut Editor) -> Result<(), String>) -> Result<(), String> {
    with_session(|s| s.edit(f))
}

fn with_session<R>(f: impl FnOnce(&mut Session) -> R) -> R {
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
    let local = std::env::var_os("LOCALAPPDATA")
        .filter(|p| !p.is_empty())
        .ok_or("Windows did not provide a local application data folder.")?;
    let recovery = PathBuf::from(local).join(r"Crossdraw\InkPreview\Recovery");
    let (session, requested) =
        Session::launch(&recovery, std::env::args_os().skip(1).map(PathBuf::from))?;
    APP.with(|cell| assert!(cell.set(RefCell::new(session)).is_ok()));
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
        let layers = CreatePopupMenu();
        if menu.is_null()
            || file.is_null()
            || edit.is_null()
            || tools.is_null()
            || layers.is_null()
            || AppendMenuW(menu, MF_POPUP, file as usize, w!("&File")) == 0
            || AppendMenuW(menu, MF_POPUP, edit as usize, w!("&Edit")) == 0
            || AppendMenuW(menu, MF_POPUP, tools as usize, w!("&Tools")) == 0
            || AppendMenuW(menu, MF_POPUP, layers as usize, w!("&Layers")) == 0
            || AppendMenuW(layers, MF_GRAYED, 0, w!("No ink layers")) == 0
            || AppendMenuW(tools, MF_STRING | MF_CHECKED, BRUSH, w!("&Brush\tB")) == 0
            || AppendMenuW(tools, MF_STRING, ERASER, w!("Stroke &Eraser\tE")) == 0
            || AppendMenuW(tools, MF_SEPARATOR, 0, null()) == 0
            || AppendMenuW(tools, MF_STRING, COLOR, w!("Ink &color…\tC")) == 0
            || AppendMenuW(tools, MF_STRING, SMALLER, w!("&Smaller brush\t[")) == 0
            || AppendMenuW(tools, MF_STRING, LARGER, w!("&Larger brush\t]")) == 0
            || AppendMenuW(file, MF_STRING, OPEN, w!("&Open…\tCtrl+O")) == 0
            || AppendMenuW(file, MF_STRING, SAVE, w!("&Save Copy…\tCtrl+S")) == 0
            || AppendMenuW(file, MF_STRING, PNG, w!("Export &PNG…\tCtrl+Shift+P")) == 0
            || AppendMenuW(file, MF_STRING, SVG, w!("Export S&VG…\tCtrl+Shift+V")) == 0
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
        refresh(hwnd);
        if let Some(path) = requested {
            if let Err(e) = open_drawing(hwnd, &path) {
                report(hwnd, &e);
            }
            refresh(hwnd);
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

unsafe fn choose(hwnd: HWND, action: usize) -> Result<Option<PathBuf>, String> {
    let save = action != OPEN;
    let (filter, ext, title) = match action {
        PNG => (
            w!("PNG image (*.png)\0*.png\0"),
            w!("png"),
            w!("Export PNG"),
        ),
        SVG => (
            w!("SVG image (*.svg)\0*.svg\0"),
            w!("svg"),
            w!("Export SVG"),
        ),
        _ => (
            w!("Crossdraw drawings (*.crow)\0*.crow\0"),
            w!("crow"),
            if save {
                w!("Save a new copy")
            } else {
                w!("Open drawing")
            },
        ),
    };
    let mut path = vec![0u16; 32768];
    let mut options = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: hwnd,
        lpstrFilter: filter,
        lpstrFile: path.as_mut_ptr(),
        nMaxFile: path.len() as u32,
        lpstrDefExt: ext,
        lpstrTitle: title,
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
    let Some(path) = choose(hwnd, SAVE)? else {
        return Ok(false);
    };
    with_session(|s| s.save_copy(&path))?;
    Ok(true)
}

unsafe fn can_replace(hwnd: HWND, opening: bool) -> Result<bool, String> {
    if !with_editor(|e| e.dirty) {
        return Ok(true);
    }
    match MessageBoxW(
        hwnd,
        if opening && with_session(|s| s.recovered) {
            w!("Crossdraw recovered unsaved work. Save a copy before opening the requested file? Choose No to discard recovered work, or Cancel to keep it open.")
        } else if opening {
            w!("Save the current drawing before opening another file? Choose No to discard unsaved work, or Cancel to keep this drawing open.")
        } else {
            w!("Save a copy before leaving this drawing? Choose No to discard unsaved work.")
        },
        w!("Crossdraw"),
        MB_YESNOCANCEL | MB_ICONQUESTION,
    ) {
        IDYES => save_copy(hwnd),
        IDNO => Ok(true),
        IDCANCEL => Ok(false),
        _ => Err(last_error()),
    }
}

unsafe fn open_drawing(hwnd: HWND, path: &std::path::Path) -> Result<(), String> {
    if can_replace(hwnd, true)? {
        with_session(|s| s.open(path))?;
    }
    Ok(())
}

unsafe fn choose_color(hwnd: HWND) -> Result<(), String> {
    // COLORREF stores red first in memory, while the engine takes 0xRRGGBB.
    let swap = |rgb: u32| rgb.swap_bytes() >> 8;
    let mut colors = [0xffffff; 16];
    let mut options = CHOOSECOLORW {
        lStructSize: size_of::<CHOOSECOLORW>() as u32,
        hwndOwner: hwnd,
        rgbResult: swap(with_editor(|e| e.drawing.brush().0)),
        lpCustColors: colors.as_mut_ptr(),
        Flags: CC_FULLOPEN | CC_RGBINIT,
        ..Default::default()
    };
    if ChooseColorW(&mut options) == 0 {
        let code = CommDlgExtendedError();
        if code != 0 {
            return Err(format!("Color dialog failed ({code:#x})"));
        }
        return Ok(());
    }
    with_editor(|e| e.brush(swap(options.rgbResult), e.drawing.brush().1))
}

unsafe fn menu_text(
    menu: HMENU,
    flags: MENU_ITEM_FLAGS,
    id: usize,
    label: &str,
) -> Result<(), String> {
    let text: Vec<u16> = label.encode_utf16().chain([0]).collect();
    if AppendMenuW(menu, flags, id, text.as_ptr()) == 0 {
        return Err(last_error());
    }
    Ok(())
}

unsafe fn submenu(parent: HMENU, label: &str) -> Result<HMENU, String> {
    let child = CreatePopupMenu();
    if child.is_null() {
        return Err(last_error());
    }
    if let Err(error) = menu_text(parent, MF_POPUP, child as usize, label) {
        DestroyMenu(child);
        return Err(error);
    }
    Ok(child)
}

unsafe fn layers_menu(menu: HMENU) -> Result<(), String> {
    let count = GetMenuItemCount(menu);
    if count < 0 {
        return Err(last_error());
    }
    for _ in 0..count {
        if DeleteMenu(menu, 0, MF_BYPOSITION) == 0 {
            return Err(last_error());
        }
    }
    let (selected, labels, visible, commands) = with_editor(|e| {
        let selected = e.selected_layer();
        let labels = (0..e.drawing.layer_count())
            .map(|i| e.layer_label(i).replace('&', "&&"))
            .collect::<Vec<_>>();
        let visible = selected.and_then(|i| e.drawing.layer_visible(i)) == Some(true);
        let commands =
            LAYER_COMMANDS.map(|(id, action, label)| (id, e.layer_enabled(action), label));
        (selected, labels, visible, commands)
    });
    let header = selected.map_or("No ink layers", |i| labels[i].as_str());
    menu_text(menu, MF_GRAYED, 0, header)?;
    if !with_editor(|e| e.layer_enabled(LayerAction::Pick(0))) {
        menu_text(menu, MF_GRAYED, 0, "&Select layer")?;
    } else {
        let picker = submenu(menu, "&Select layer")?;
        // Long stacks would otherwise require scrolling through up to 1,024 menu rows.
        for first in (0..labels.len()).step_by(32).rev() {
            let end = (first + 32).min(labels.len());
            let group = if labels.len() > 32 {
                submenu(picker, &format!("Layers {}–{}", first + 1, end))?
            } else {
                picker
            };
            for i in (first..end).rev() {
                let flags = if Some(i) == selected {
                    MF_CHECKED
                } else {
                    MF_STRING
                };
                menu_text(group, flags, PICK_LAYER + i, &labels[i])?;
            }
        }
    }
    for (id, enabled, label) in commands {
        let mut flags = if enabled { MF_ENABLED } else { MF_GRAYED };
        if id == VISIBILITY && visible {
            flags |= MF_CHECKED;
        }
        if matches!(id, VISIBILITY | DELETE_LAYER)
            && AppendMenuW(menu, MF_SEPARATOR, 0, null()) == 0
        {
            return Err(last_error());
        }
        menu_text(menu, flags, id, label)?;
    }
    Ok(())
}

unsafe fn refresh(hwnd: HWND) {
    let (dirty, eraser, (rgb, size)) = with_editor(|e| (e.dirty, e.eraser, e.drawing.brush()));
    let tool = if eraser {
        "Stroke Eraser".to_owned()
    } else {
        format!("Brush {size} px · #{rgb:06X}")
    };
    let recovered = if with_session(|s| s.recovered) {
        " (recovered)"
    } else {
        ""
    };
    let layer = with_editor(|e| {
        e.selected_layer()
            .map(|i| e.layer_label(i))
            .unwrap_or_else(|| "No ink layers".to_string())
    });
    let title: Vec<u16> = format!(
        "{}Crossdraw{recovered} — {layer} — {tool}",
        if dirty { "* " } else { "" }
    )
    .encode_utf16()
    .chain([0])
    .collect();
    SetWindowTextW(hwnd, title.as_ptr());
    let tools = GetSubMenu(GetMenu(hwnd), 2);
    for (item, checked) in [(BRUSH, !eraser), (ERASER, eraser)] {
        CheckMenuItem(
            tools,
            item as u32,
            if checked { MF_CHECKED } else { MF_UNCHECKED },
        );
    }
    for (item, enabled) in [(SMALLER, size > 1.), (LARGER, size < 64.)] {
        EnableMenuItem(
            tools,
            item as u32,
            if enabled { MF_ENABLED } else { MF_GRAYED },
        );
    }
    InvalidateRect(hwnd, null(), 0);
}

unsafe fn command(hwnd: HWND, id: usize) -> Result<(), String> {
    // Opening a modal picker during contact would interrupt capture. The engine
    // snapshots other tool settings at the start of each stroke.
    if id == COLOR && with_editor(|e| e.in_contact()) {
        return Ok(());
    }
    if matches!(id, OPEN | SAVE | EXIT | PNG | SVG) {
        let result = edit(Editor::finish);
        if GetCapture() == hwnd {
            ReleaseCapture();
        }
        result?;
    }
    match id {
        0 => with_editor(Editor::cancel),
        OPEN => {
            if let Some(path) = choose(hwnd, OPEN)? {
                open_drawing(hwnd, &path)?;
            }
        }
        SAVE => {
            save_copy(hwnd)?;
        }
        EXIT => {
            if can_replace(hwnd, false)? {
                if with_editor(|e| e.dirty) {
                    with_session(Session::discard)?;
                }
                DestroyWindow(hwnd);
                return Ok(());
            }
        }
        PNG | SVG => {
            if let Some(path) = choose(hwnd, id)? {
                with_editor(|e| e.write(&path, if id == PNG { Format::Png } else { Format::Svg }))?;
            }
        }
        COLOR => choose_color(hwnd)?,
        SMALLER | LARGER => with_editor(|e| {
            let (rgb, size) = e.drawing.brush();
            let step = if id == SMALLER { -1. } else { 1. };
            e.brush(rgb, (size + step).clamp(1., 64.))
        })?,
        BRUSH | ERASER => with_editor(|e| e.eraser = id == ERASER),
        UNDO | REDO => edit(|e| {
            e.history(id == REDO);
            Ok(())
        })?,
        PICK_LAYER.. => edit(|e| e.layer(LayerAction::Pick(id - PICK_LAYER)))?,
        _ => {
            if let Some((_, action, _)) = LAYER_COMMANDS.iter().find(|(cmd, _, _)| *cmd == id) {
                edit(|e| e.layer(*action))?;
            }
        }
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
    edit(|e| e.pointer(id, down, up, &page, &samples))?;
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

fn shortcut(message: u32, key: u16, control: bool, shift: bool, alt: bool) -> Option<usize> {
    // AltGr can set both Ctrl and Alt. Only translated characters identify the
    // bracket keys consistently across keyboard layouts.
    if message == WM_CHAR {
        return match char::from_u32(key.into())? {
            '[' => Some(SMALLER),
            ']' => Some(LARGER),
            _ => None,
        };
    }
    if alt {
        return None;
    }
    match (control, key) {
        (_, VK_ESCAPE) => Some(0),
        (true, VK_Z) if shift => Some(REDO),
        (true, VK_Z) => Some(UNDO),
        (true, VK_Y) => Some(REDO),
        (true, VK_P) if shift => Some(PNG),
        (true, VK_V) if shift => Some(SVG),
        (true, VK_S) => Some(SAVE),
        (true, VK_O) => Some(OPEN),
        (false, VK_PRIOR) => Some(ABOVE),
        (false, VK_NEXT) => Some(BELOW),
        (true, VK_PRIOR) => Some(RAISE),
        (true, VK_NEXT) => Some(LOWER),
        (true, VK_H) => Some(VISIBILITY),
        (false, VK_DELETE) if !shift => Some(DELETE_LAYER),
        (false, VK_B) => Some(BRUSH),
        (false, VK_C) => Some(COLOR),
        (false, VK_E) => Some(ERASER),
        _ => None,
    }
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
            let result = edit(|e| {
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
        WM_INITMENUPOPUP if w as HMENU == GetSubMenu(GetMenu(hwnd), 3) => {
            if let Err(error) = layers_menu(w as HMENU) {
                report(hwnd, &error);
            }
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
        WM_KEYDOWN | WM_CHAR | WM_COMMAND | WM_CLOSE => {
            let action = if msg == WM_CLOSE {
                EXIT
            } else if msg == WM_COMMAND {
                id as usize
            } else {
                let Some(cmd) = shortcut(
                    msg,
                    w as u16,
                    GetKeyState(VK_CONTROL as i32) < 0,
                    GetKeyState(VK_SHIFT as i32) < 0,
                    GetKeyState(VK_MENU as i32) < 0,
                ) else {
                    return DefWindowProcW(hwnd, msg, w, l);
                };
                if l & (1 << 30) != 0 {
                    return 0;
                }
                cmd
            };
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
                let bounds = RECT {
                    left: page.x,
                    top: page.y,
                    right: page.x + page.width,
                    bottom: page.y + page.height,
                };
                if RectVisible(dc, &bounds) == 0 {
                    1
                } else {
                    blit(dc, page, &e.drawing)
                }
            });
            EndPaint(hwnd, &ps);
            if (result == 0 || result == GDI_ERROR) && !PAINT_WARNED.with(|flag| flag.replace(true))
            {
                report(hwnd, "Could not display the drawing.");
            }
        }
        WM_DESTROY => PostQuitMessage(0),
        _ => return DefWindowProcW(hwnd, msg, w, l),
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layer_shortcuts_distinguish_picking_moving_and_editing() {
        for (key, control, action) in [
            (VK_PRIOR, false, ABOVE),
            (VK_NEXT, false, BELOW),
            (VK_PRIOR, true, RAISE),
            (VK_NEXT, true, LOWER),
            (VK_H, true, VISIBILITY),
            (VK_DELETE, false, DELETE_LAYER),
        ] {
            assert_eq!(
                shortcut(WM_KEYDOWN, key, control, false, false),
                Some(action)
            );
            assert_eq!(shortcut(WM_KEYDOWN, key, control, false, true), None);
        }
        assert_eq!(shortcut(WM_KEYDOWN, VK_DELETE, false, true, false), None);
    }

    #[test]
    fn altgr_uses_characters_without_firing_control_shortcuts() {
        for key in [VK_Z, VK_S, VK_O, VK_E, VK_B] {
            assert_eq!(shortcut(WM_KEYDOWN, key, true, false, true), None);
        }
        assert_eq!(shortcut(WM_KEYDOWN, VK_OEM_4, false, false, false), None);
        assert_eq!(
            shortcut(WM_CHAR, b'[' as u16, true, false, true),
            Some(SMALLER)
        );
        assert_eq!(
            shortcut(WM_CHAR, b']' as u16, false, false, false),
            Some(LARGER)
        );
        assert_eq!(shortcut(WM_KEYDOWN, VK_Z, true, false, false), Some(UNDO));
        assert_eq!(shortcut(WM_KEYDOWN, VK_Z, true, true, false), Some(REDO));
    }
}
