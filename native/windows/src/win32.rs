mod clipboard;
mod dialog;
mod lettering;
mod mask;
mod presets;
use crate::editor::{
    Editor, Format, FrameAction, LayerAction, Page, Region, Sample, SelectionAction, Session,
    Shape, Tool, SHADOW_HIGHLIGHT, WARM_PHOTO_FILTER,
};
use crate::transform::Transform;
use crossdraw_engine::{Adjustment, Blend, Drawing, SelectionTransform};
use std::{
    cell::{Cell, OnceCell, RefCell},
    ffi::OsString,
    io::{self, Read},
    mem::size_of,
    os::windows::ffi::OsStringExt,
    path::PathBuf,
    ptr::{null, null_mut},
    time::Instant,
};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::{DataExchange::*, LibraryLoader::GetModuleHandleW},
        UI::{
            Controls::{Dialogs::*, WM_MOUSELEAVE},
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
const RENAME: usize = 19;
const DUPLICATE: usize = 20;
const REGION_MOVE: usize = 21;
const REGION_CLEAR: usize = 22;
const REGION_PNG: usize = 23;
const REGION_FIRST: usize = 24;
const REGION_LAST: usize = 28;
const REGION_ACTIONS: [(SelectionAction, &str); REGION_LAST - REGION_FIRST + 1] = [
    (
        SelectionAction::Transform(SelectionTransform::FlipHorizontal),
        "Flip &horizontally",
    ),
    (
        SelectionAction::Transform(SelectionTransform::FlipVertical),
        "Flip &vertically",
    ),
    (
        SelectionAction::Transform(SelectionTransform::RotateClockwise),
        "Rotate 90° &clockwise",
    ),
    (
        SelectionAction::Transform(SelectionTransform::RotateCounterclockwise),
        "Rotate 90° countercloc&kwise",
    ),
    (SelectionAction::Copy, "Copy to &new layer"),
];
const LETTERING: usize = 29;
const NEW_RASTER: usize = 30;
const PAINT: usize = 31;
const PIXEL_ERASE: usize = 32;
const FILL: usize = 33;
const LOCK_ALPHA: usize = 34;
const SOFTEN: usize = 35;
const HARDEN: usize = 36;
const LIGHTER: usize = 37;
const STRONGER: usize = 38;
const OPACITY_DOWN: usize = 39;
const OPACITY_UP: usize = 40;
const BLENDS: [(usize, Blend); 5] = [
    (41, Blend::Normal),
    (42, Blend::Multiply),
    (43, Blend::Screen),
    (44, Blend::Darken),
    (45, Blend::Lighten),
];
const PLACE: usize = 46;
const PASTE: usize = 47;
const SMUDGE: usize = 48;
const FILL_VISIBLE: usize = 49;
const MASK: usize = 50;
const PAINT_TOOLS: [(usize, &str); 10] = [
    (PAINT, "&Paint pixels\tP"),
    (PIXEL_ERASE, "Erase pi&xels\tX"),
    (SMUDGE, "S&mudge pixels\tM"),
    (FILL, "&Fill selected layer\tF"),
    (FILL_VISIBLE, "Fill using &visible layers\tShift+F"),
    (LOCK_ALPHA, "Lock &alpha\tA"),
    (SOFTEN, "Increase softness by 10%"),
    (HARDEN, "Decrease softness by 10%"),
    (LIGHTER, "Decrease paint opacity or smudge strength by 10%"),
    (STRONGER, "Increase paint opacity or smudge strength by 10%"),
];
const TOLERANCE_MENU: &str = "Fill &tolerance";
const TOLERANCE_FIRST: usize = 51;
const TOLERANCES: [(usize, u8, &str); 3] = [
    (TOLERANCE_FIRST, 0, "&0 · exact colors"),
    (TOLERANCE_FIRST + 1, 24, "&24 · similar colors"),
    (TOLERANCE_FIRST + 2, 64, "&64 · broad range"),
];
const GAP_MENU: &str = "Close fill &gaps";
const GAP_FIRST: usize = 54;
const GAPS: [(usize, u8, &str); 3] = [
    (GAP_FIRST, 0, "&0 · off"),
    (GAP_FIRST + 1, 1, "&1 px"),
    (GAP_FIRST + 2, 3, "&3 px"),
];
const EXPAND_MENU: &str = "Expan&d fill";
const EXPAND_FIRST: usize = 57;
const EXPANSIONS: [(usize, u8, &str); 3] = [
    (EXPAND_FIRST, 0, "&0 · off"),
    (EXPAND_FIRST + 1, 1, "&1 px"),
    (EXPAND_FIRST + 2, 2, "&2 px"),
];
const LASSO: usize = 60;
const LASSO_COPY: usize = 61;
const LASSO_CUT: usize = 62;
const LASSO_MOVE: usize = 63;
const LASSO_POINT: usize = 64;
const LASSO_DESELECT: usize = 65;
const LASSO_COMMANDS: [(usize, &str); 6] = [
    (LASSO, "Polygon &lasso\tL"),
    (LASSO_COPY, "&Copy lasso\tCtrl+C"),
    (LASSO_CUT, "Cu&t lasso\tCtrl+X"),
    (LASSO_MOVE, "&Move lasso…"),
    (LASSO_POINT, "Remove last lasso p&oint\tBackspace"),
    (LASSO_DESELECT, "&Deselect lasso\tEsc"),
];
const ANIMATED_GIF: usize = 108;
const TIMELINE_PDF: usize = 109;
const ANIMATED_PNG: usize = 110;
const PLAY: usize = 310;
const CLEAR_FRAMES: usize = 311;
const CLEAR_EFFECTS: usize = 312;
const PREVIOUS_FRAME: usize = 313;
const NEXT_FRAME: usize = 314;
const GO_FRAME: usize = 315;
const COPY_FRAME: usize = 316;
const DURATION: usize = 317;
const RECAPTURE: usize = 318;
const EARLIER: usize = 319;
const LATER: usize = 320;
const DELETE_FRAME: usize = 321;
const TIMER: usize = 7;
const VIEW_TIMER: usize = 8;
const CAPTURES: [(usize, u32, &str); 4] = [
    (300, 100, "&Capture 100 ms\tCtrl+K"),
    (301, 250, "Capture &250 ms"),
    (302, 500, "Capture &500 ms"),
    (303, 1000, "Capture &1 second"),
];
const LAST_EFFECT: usize = 416;
const EFFECTS: [(usize, Adjustment, &str); 17] = [
    (400, Adjustment::Invert, "&Invert\tCtrl+I"),
    (401, Adjustment::Desaturate, "&Desaturate"),
    (402, Adjustment::Threshold { value: 64. }, "Threshold 64"),
    (403, Adjustment::Threshold { value: 128. }, "&Threshold 128"),
    (404, Adjustment::Threshold { value: 192. }, "Threshold 192"),
    (
        405,
        Adjustment::Posterize { levels: 2 },
        "Posterize 2 levels",
    ),
    (
        406,
        Adjustment::Posterize { levels: 4 },
        "&Posterize 4 levels",
    ),
    (
        407,
        Adjustment::Posterize { levels: 8 },
        "Posterize 8 levels",
    ),
    (
        408,
        Adjustment::BrightnessContrast {
            brightness: 10.,
            contrast: 0.,
        },
        "&Brightness +10",
    ),
    (
        409,
        Adjustment::BrightnessContrast {
            brightness: -10.,
            contrast: 0.,
        },
        "Brightness −10",
    ),
    (
        410,
        Adjustment::BrightnessContrast {
            brightness: 0.,
            contrast: 10.,
        },
        "&Contrast +10",
    ),
    (
        411,
        Adjustment::BrightnessContrast {
            brightness: 0.,
            contrast: -10.,
        },
        "Contrast −10",
    ),
    (
        412,
        Adjustment::Vibrance {
            amount: 50.,
            saturation: 0.,
        },
        "&Vibrance +50%",
    ),
    (
        413,
        Adjustment::Exposure {
            exposure: 1.,
            offset: 0.,
            gamma: 1.,
        },
        "&Exposure +1 EV",
    ),
    (
        414,
        Adjustment::Exposure {
            exposure: -1.,
            offset: 0.,
            gamma: 1.,
        },
        "Exposure −1 EV",
    ),
    (415, WARM_PHOTO_FILTER, "Photo &filter #ec8a00 25%"),
    (416, SHADOW_HIGHLIGHT, "&Shadows +25, highlights +25"),
];
const SHAPES: [(usize, Shape, &str, &str, &str); 4] = [
    (
        700,
        Shape::Line,
        "&Line…",
        "Add line",
        "Start x, y, end x, y",
    ),
    (
        701,
        Shape::Rectangle,
        "&Rectangle…",
        "Add rectangle",
        "Opposite corners, x1, y1, x2, y2",
    ),
    (
        702,
        Shape::Ellipse,
        "&Ellipse…",
        "Add ellipse",
        "Center x, y, horizontal radius, vertical radius",
    ),
    (
        703,
        Shape::Bezier,
        "Cubic &Bézier…",
        "Add cubic Bézier",
        "Start x, y, control 1 x, y, control 2 x, y, end x, y",
    ),
];
const ZOOM_IN: usize = 720;
const ZOOM_OUT: usize = 721;
const FIT: usize = 722;
const PAN_LEFT: usize = 723;
const PAN_RIGHT: usize = 724;
const PAN_UP: usize = 725;
const PAN_DOWN: usize = 726;
const PICK_LAYER: usize = 1000;
const EXPORTS: [(usize, Format, &str, &str, &str); 12] = [
    (
        PNG,
        Format::Png,
        "Export &PNG (white)…\tCtrl+Shift+P",
        "png",
        "Export PNG",
    ),
    (
        101,
        Format::TransparentPng,
        "Export transparent PN&G…",
        "png",
        "Export transparent PNG",
    ),
    (
        102,
        Format::Jpeg,
        "Export &JPEG (white)…",
        "jpg",
        "Export JPEG",
    ),
    (
        103,
        Format::Gif,
        "Export G&IF (white)…",
        "gif",
        "Export GIF",
    ),
    (
        ANIMATED_GIF,
        Format::AnimatedGif,
        "Export &animated GIF…",
        "gif",
        "Export animated GIF",
    ),
    (
        ANIMATED_PNG,
        Format::AnimatedPng,
        "Export animate&d PNG (APNG)…",
        "png",
        "Export animated PNG",
    ),
    (104, Format::Webp, "Export &WebP…", "webp", "Export WebP"),
    (105, Format::Tiff, "Export &TIFF…", "tiff", "Export TIFF"),
    (
        SVG,
        Format::Svg,
        "Export S&VG…\tCtrl+Shift+V",
        "svg",
        "Export SVG",
    ),
    (106, Format::Pdf, "Export PD&F…", "pdf", "Export PDF"),
    (
        TIMELINE_PDF,
        Format::TimelinePdf,
        "Export ti&meline PDF (one page per frame)…",
        "pdf",
        "Export timeline PDF",
    ),
    (
        107,
        Format::Psd,
        "Export &layered PSD…",
        "psd",
        "Export PSD",
    ),
];
const LAYER_COMMANDS: [(usize, LayerAction, &str); 6] = [
    (ABOVE, LayerAction::Above, "Select layer &above\tPage Up"),
    (BELOW, LayerAction::Below, "Select layer &below\tPage Down"),
    (VISIBILITY, LayerAction::Toggle, "&Visible\tCtrl+H"),
    (RAISE, LayerAction::Raise, "Move &up\tCtrl+Page Up"),
    (LOWER, LayerAction::Lower, "Move &down\tCtrl+Page Down"),
    (DELETE_LAYER, LayerAction::Delete, "D&elete layer\tDelete"),
];
const MOUSE: u32 = u32::MAX;
const TRANSFORMS: [(usize, Transform, &str); 16] = [
    (200, Transform::Nudge(-1, 0), "Move left 1 px\tLeft"),
    (201, Transform::Nudge(1, 0), "Move right 1 px\tRight"),
    (202, Transform::Nudge(0, -1), "Move up 1 px\tUp"),
    (203, Transform::Nudge(0, 1), "Move down 1 px\tDown"),
    (204, Transform::Rotate(-15), "Rotate 15° counterclockwise"),
    (205, Transform::Rotate(15), "&Rotate 15° clockwise"),
    (206, Transform::Scale(0.9), "Shrink to 90%"),
    (207, Transform::Scale(1.1), "&Enlarge to 110%"),
    (208, Transform::ApplyBrush, "Apply &brush to ink path"),
    (209, Transform::Points, "Edit ink &points\tF2"),
    (210, Transform::Previous, "Previous point\tCtrl+Left"),
    (211, Transform::Next, "Next point\tCtrl+Right"),
    (
        212,
        Transform::Insert,
        "Insert midpoint after selection\tInsert",
    ),
    (213, Transform::Remove, "Delete selected point\tCtrl+Delete"),
    (214, Transform::Pressure(-5), "Decrease pressure by 5%"),
    (215, Transform::Pressure(5), "Increase pressure by 5%"),
];

struct Preview {
    started: Instant,
    index: usize,
    pixels: Vec<u8>,
}

thread_local! {
    static PREVIEW: RefCell<Option<Preview>> = const {RefCell::new(None)};
    static DRAG:Cell<Option<(i32,i32)>>=const {Cell::new(None)};
    static COLORS: Cell<[u32;16]> = const {Cell::new([0xffffff;16])};
    static HOVER: Cell<Option<(i32,i32)>> = const {Cell::new(None)};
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
    // Let an invalid shell path surface in the window. Recovery and lock
    // failures still abort startup before opening any other document.
    let paths = std::env::args_os()
        .skip(1)
        .map(PathBuf::from)
        .collect::<Vec<_>>();
    let mut launch_error = None;
    let (session, requested) = match Session::launch(&recovery, paths.iter().cloned()) {
        Err(error) if !paths.is_empty() => {
            launch_error = Some(error);
            Session::launch(&recovery, std::iter::empty())?
        }
        result => result?,
    };
    APP.with(|cell| assert!(cell.set(RefCell::new(session)).is_ok()));
    let settings = presets::load(recovery.with_file_name("preferences.json"));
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
            || AppendMenuW(edit, MF_STRING, UNDO, w!("&Undo\tCtrl+Z")) == 0
            || AppendMenuW(edit, MF_STRING, REDO, w!("&Redo\tCtrl+Y")) == 0
        {
            return Err(last_error());
        }
        menu_text(edit, MF_STRING, PASTE, "&Paste PNG as layer\tCtrl+V")?;
        menu_text(edit, MF_SEPARATOR, 0, "")?;
        for (id, label) in LASSO_COMMANDS {
            menu_text(edit, MF_STRING, id, label)?;
        }
        menu_text(
            file,
            MF_STRING,
            PLACE,
            "Place PNG as &new layer…\tCtrl+Shift+O",
        )?;
        menu_text(file, MF_STRING, LETTERING, "&Edit lettering in copy…")?;
        menu_text(file, MF_STRING, MASK, "Edit vector mas&k in copy…")?;
        for (id, _, label, _, _) in EXPORTS {
            menu_text(file, MF_STRING, id, label)?;
        }
        menu_text(file, MF_STRING, EXIT, "E&xit\tAlt+F4")?;
        for (id, label) in PAINT_TOOLS {
            menu_text(tools, MF_STRING, id, label)?;
            if id == FILL_VISIBLE {
                for (title, choices) in [
                    (TOLERANCE_MENU, TOLERANCES),
                    (GAP_MENU, GAPS),
                    (EXPAND_MENU, EXPANSIONS),
                ] {
                    let choice = submenu(tools, title)?;
                    for (id, _, label) in choices {
                        menu_text(choice, MF_STRING, id, label)?;
                    }
                }
            }
        }
        let transforms = submenu(menu, "T&ransform")?;
        for (id, _, label) in TRANSFORMS {
            if id == 204 {
                menu_text(transforms, MF_SEPARATOR, 0, "")?;
                menu_text(
                    transforms,
                    MF_GRAYED,
                    0,
                    "Around canvas center · raster edges crop",
                )?;
            }
            if id == 209 {
                menu_text(transforms, MF_SEPARATOR, 0, "")?;
            }
            menu_text(transforms, MF_STRING, id, label)?;
        }
        let adjustments = submenu(menu, "Ad&justments")?;
        for (id, _, label) in EFFECTS {
            menu_text(adjustments, MF_STRING, id, label)?;
        }
        menu_text(adjustments, MF_SEPARATOR, 0, "")?;
        menu_text(
            adjustments,
            MF_STRING,
            CLEAR_EFFECTS,
            "&Remove all adjustments from layer",
        )?;
        let animation = submenu(menu, "&Animation")?;
        menu_text(
            animation,
            MF_GRAYED,
            0,
            "Capture shares artwork. Playback uses saved visibility and opacity.",
        )?;
        for (id, _, label) in CAPTURES {
            menu_text(animation, MF_STRING, id, label)?;
        }
        menu_text(animation, MF_SEPARATOR, 0, "")?;
        menu_text(
            animation,
            MF_STRING,
            COPY_FRAME,
            "Make &independent copy (vector layers only)\tF8",
        )?;
        menu_text(animation, MF_STRING, PREVIOUS_FRAME, "Pre&vious frame\tF6")?;
        menu_text(animation, MF_STRING, NEXT_FRAME, "&Next frame\tF7")?;
        menu_text(animation, MF_STRING, GO_FRAME, "Edit &frame by number…")?;
        menu_text(animation, MF_STRING, DURATION, "Frame &duration…")?;
        menu_text(
            animation,
            MF_STRING,
            RECAPTURE,
            "&Update frame visibility and opacity from layers",
        )?;
        menu_text(animation, MF_STRING, EARLIER, "Move frame &earlier")?;
        menu_text(animation, MF_STRING, LATER, "Move frame &later")?;
        menu_text(animation, MF_STRING, DELETE_FRAME, "Dele&te current frame…")?;
        menu_text(animation, MF_SEPARATOR, 0, "")?;
        menu_text(animation, MF_STRING, PLAY, "&Play / stop\tSpace")?;
        menu_text(animation, MF_STRING, CLEAR_FRAMES, "&Remove all frames…")?;
        let presets = submenu(menu, "&Presets")?;
        menu_text(presets, MF_GRAYED, 0, "Brush and shortcut settings")?;
        let shapes = submenu(menu, "&Shapes")?;
        menu_text(
            shapes,
            MF_GRAYED,
            0,
            "Editable outlines in the current brush color and size",
        )?;
        for (id, _, label, _, _) in SHAPES {
            menu_text(shapes, MF_STRING, id, label)?;
        }
        let view = submenu(menu, "&View")?;
        for (id, label) in [
            (ZOOM_IN, "Zoom &in\tCtrl++"),
            (ZOOM_OUT, "Zoom &out\tCtrl+-"),
            (FIT, "&Fit page\tCtrl+0"),
            (PAN_LEFT, "Pan &left\tShift+Left"),
            (PAN_RIGHT, "Pan &right\tShift+Right"),
            (PAN_UP, "Pan &up\tShift+Up"),
            (PAN_DOWN, "Pan &down\tShift+Down"),
        ] {
            menu_text(view, MF_STRING, id, label)?;
        }
        menu_text(
            view,
            MF_GRAYED,
            0,
            "Ctrl+wheel zooms here · Middle-drag pans",
        )?;
        let dpi = GetDpiForSystem() as i32;
        let mut work = RECT::default();
        if dpi == 0
            || SystemParametersInfoW(SPI_GETWORKAREA, 0, std::ptr::from_mut(&mut work).cast(), 0)
                == 0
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
            (1100 * dpi / 96).min(work.right - work.left),
            (850 * dpi / 96).min(work.bottom - work.top),
            null_mut(),
            menu,
            instance,
            null(),
        );
        if hwnd.is_null() {
            return Err(last_error());
        }
        refresh(hwnd);
        if let Some(warning) = with_session(|s| s.view_warning.take()) {
            report(hwnd, &warning);
        }
        if let Err(error) = settings {
            report(hwnd, &error);
        }
        if let Some(error) = launch_error {
            report(hwnd, &error);
        }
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
    let save = !matches!(action, OPEN | PLACE | LETTERING | MASK);
    let (filter, ext, title) = match action {
        REGION_PNG => (
            "PNG image (*.png)\0*.png".to_owned(),
            "png",
            "Export rectangle as PNG",
        ),
        PLACE => (
            "PNG image (*.png)\0*.png".to_owned(),
            "png",
            "Place PNG as layer",
        ),
        LETTERING => (
            "Crossdraw drawings (*.crow)\0*.crow".to_owned(),
            "crow",
            "Choose a drawing to edit lettering",
        ),
        MASK => (
            "Crossdraw drawings (*.crow)\0*.crow".to_owned(),
            "crow",
            "Choose a drawing to switch a vector mask",
        ),
        OPEN => (
            "Drawings (*.crow, *.psd)\0*.crow;*.psd".to_owned(),
            "crow",
            "Open drawing",
        ),
        SAVE => (
            "Crossdraw drawings (*.crow)\0*.crow".to_owned(),
            "crow",
            "Save a new copy",
        ),
        _ => {
            let (_, _, _, ext, title) = EXPORTS
                .iter()
                .copied()
                .find(|entry| entry.0 == action)
                .ok_or("Unknown file format")?;
            (
                format!("{} (*.{ext})\0*.{ext}", ext.to_ascii_uppercase()),
                ext,
                title,
            )
        }
    };
    let filter: Vec<u16> = filter.encode_utf16().chain([0, 0]).collect();
    let ext: Vec<u16> = ext.encode_utf16().chain([0]).collect();
    let title: Vec<u16> = title.encode_utf16().chain([0]).collect();
    let mut path = vec![0u16; 32768];
    let mut options = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: hwnd,
        lpstrFilter: filter.as_ptr(),
        lpstrFile: path.as_mut_ptr(),
        nMaxFile: path.len() as u32,
        lpstrDefExt: ext.as_ptr(),
        lpstrTitle: title.as_ptr(),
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

unsafe fn save_lettering(
    hwnd: HWND,
    source: &[u8],
    layer: &crossdraw_engine::TextLayerInfo,
    input: &str,
) -> Result<bool, String> {
    let Some(path) = choose(hwnd, SAVE)? else {
        return Ok(false);
    };
    Editor::lettering_copy(&path, source, layer, input)?;
    Ok(true)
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
    let mut colors = COLORS.with(Cell::get);
    let mut options = CHOOSECOLORW {
        lStructSize: size_of::<CHOOSECOLORW>() as u32,
        hwndOwner: hwnd,
        rgbResult: swap(with_editor(|e| e.drawing.brush().0)),
        lpCustColors: colors.as_mut_ptr(),
        Flags: CC_FULLOPEN | CC_RGBINIT,
        ..Default::default()
    };
    let chosen = ChooseColorW(&mut options);
    COLORS.with(|v| v.set(colors));
    if chosen == 0 {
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
    let active = with_editor(|e| e.in_contact());
    menu_text(
        menu,
        if active { MF_GRAYED } else { MF_STRING },
        NEW_RASTER,
        "&New raster layer\tCtrl+N",
    )?;
    let style = selected.filter(|_| !active);
    let opacity = style.and_then(|i| with_editor(|e| e.drawing.layer_opacity(i)));
    for (id, label, enabled) in [
        (
            OPACITY_DOWN,
            "Decrease opacity by 10%",
            opacity.is_some_and(|a| a > 0.),
        ),
        (
            OPACITY_UP,
            "Increase opacity by 10%",
            opacity.is_some_and(|a| a < 1.),
        ),
    ] {
        menu_text(menu, if enabled { MF_STRING } else { MF_GRAYED }, id, label)?;
    }
    if let Some(i) = style {
        let blend = submenu(menu, "Blend &mode")?;
        let current = with_editor(|e| e.drawing.layer_blend(i));
        for (id, mode) in BLENDS {
            menu_text(
                blend,
                if current == Some(mode) {
                    MF_CHECKED
                } else {
                    MF_STRING
                },
                id,
                &format!("{mode:?}"),
            )?;
        }
    } else {
        menu_text(menu, MF_GRAYED, 0, "Blend &mode")?;
    }
    let raster = !active && with_editor(|e| e.paint_target().is_some());
    for (id, label, enabled) in [
        (RENAME, "&Rename layer…", style.is_some()),
        (DUPLICATE, "Du&plicate layer", style.is_some()),
        (REGION_MOVE, "Move rectan&gle…", raster),
        (REGION_CLEAR, "&Clear rectangle…", raster),
        (REGION_PNG, "E&xport rectangle as PNG…", style.is_some()),
    ] {
        menu_text(menu, if enabled { MF_STRING } else { MF_GRAYED }, id, label)?;
    }
    let rectangle = "&Transform or copy rectangle";
    if raster {
        let actions = submenu(menu, rectangle)?;
        for (i, (_, label)) in REGION_ACTIONS.iter().enumerate() {
            menu_text(actions, MF_STRING, REGION_FIRST + i, &format!("{label}…"))?;
        }
    } else {
        menu_text(menu, MF_GRAYED, 0, rectangle)?;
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
    let (dirty, mode, (rgb, size), options, (tolerance, gap, expand), raster) = with_editor(|e| {
        (
            e.dirty,
            e.tool,
            e.drawing.brush(),
            e.options,
            (e.tolerance, e.gap, e.expand),
            e.paint_target().is_some(),
        )
    });
    let lock = if options.alpha_lock {
        " · alpha locked"
    } else {
        ""
    };
    let opacity = options.opacity * 100.;
    let paint = format!(
        "{size} px · opacity {opacity:.0}% · softness {:.0}%{lock}",
        options.softness * 100.
    );
    let tool = match mode {
        Tool::Brush => format!("Brush {size} px · #{rgb:06X}"),
        Tool::StrokeEraser => "Stroke Eraser".to_owned(),
        Tool::Paint => format!("Paint #{rgb:06X} · {paint}"),
        Tool::PixelEraser => format!("Pixel Eraser · {paint}"),
        Tool::Smudge => format!(
            "Smudge {size} px · strength {opacity:.0}% · softness {:.0}%{lock}",
            options.softness * 100.
        ),
        Tool::Fill | Tool::FillVisible => {
            let fill = match (mode, (tolerance, gap, expand)) {
                (Tool::FillVisible, (0, 0, 0)) => "Fill visible (white paper)",
                (Tool::FillVisible, _) => "Fill visible (transparent board)",
                _ => "Fill",
            };
            let exact = if tolerance == 0 { " (exact)" } else { "" };
            format!(
                "{fill} #{rgb:06X} · opacity {opacity:.0}% · tolerance {tolerance}{exact} · gap {gap} px · expand {expand} px{lock}"
            )
        }
    };
    let picking = with_editor(|e| e.lasso_outline().map(<[_]>::len));
    let tool = match picking {
        Some(n) => format!(
            "Polygon lasso · {n} point{} · {} · Esc to dismiss{lock}",
            if n == 1 { "" } else { "s" },
            if n < 3 {
                "Click to add corners"
            } else {
                "Ctrl+C / Ctrl+X / Edit → Move"
            }
        ),
        None => tool,
    };
    let recovered = if with_session(|s| s.recovered) {
        " (recovered)"
    } else {
        ""
    };
    let mut layer = with_editor(|e| {
        e.selected_layer()
            .map(|i| e.layer_label(i))
            .unwrap_or_else(|| "No ink layers".to_string())
    });
    if let Some(label) = with_editor(|e| {
        let i = e.selected_layer()?;
        let n = e.selected_point()?;
        let (x, y, pressure) = e.drawing.layer_point(i, n)?;
        Some(format!(
            " · Point {}/{} ({x:.1}, {y:.1}) · {:.0}%",
            n + 1,
            e.drawing.layer_point_count(i),
            pressure * 100.
        ))
    }) {
        layer.push_str(&label);
    }
    let count = with_editor(|e| e.drawing.frame_count());
    if count > 0 {
        if let Some(index) = PREVIEW.with_borrow(|p| p.as_ref().map(|v| v.index)) {
            layer = format!("Playback {}/{count} · Space to stop", index + 1);
        } else if let Some(frame) = with_editor(|e| e.frame_label()) {
            layer = format!("{frame} · {layer}");
        }
    }
    let view = with_editor(|e| e.view);
    if view != crate::view::View::default() {
        layer = format!("{:.0}% of fit · {layer}", view.zoom * 100.);
    }
    let title: Vec<u16> = format!(
        "{}Crossdraw{recovered} — {layer} — {tool}",
        if dirty { "* " } else { "" }
    )
    .encode_utf16()
    .chain([0])
    .collect();
    SetWindowTextW(hwnd, title.as_ptr());
    let tools = GetSubMenu(GetMenu(hwnd), 2);
    let active = |tool| picking.is_none() && mode == tool;
    for (item, checked) in [
        (BRUSH, active(Tool::Brush)),
        (ERASER, active(Tool::StrokeEraser)),
        (PAINT, active(Tool::Paint)),
        (PIXEL_ERASE, active(Tool::PixelEraser)),
        (SMUDGE, active(Tool::Smudge)),
        (FILL, active(Tool::Fill)),
        (FILL_VISIBLE, active(Tool::FillVisible)),
        (LOCK_ALPHA, options.alpha_lock),
    ]
    .into_iter()
    .chain(TOLERANCES.map(|(id, value, _)| (id, value == tolerance)))
    .chain(GAPS.map(|(id, value, _)| (id, value == gap)))
    .chain(EXPANSIONS.map(|(id, value, _)| (id, value == expand)))
    {
        CheckMenuItem(
            tools,
            item as u32,
            if checked { MF_CHECKED } else { MF_UNCHECKED },
        );
    }
    for (item, enabled) in [
        (SMALLER, size > 1.),
        (LARGER, size < 64.),
        (PAINT, raster),
        (PIXEL_ERASE, raster),
        (SMUDGE, raster),
        (FILL, raster),
        (FILL_VISIBLE, raster),
        (SOFTEN, options.softness < 1.),
        (HARDEN, options.softness > 0.),
        (LIGHTER, options.opacity > 0.1),
        (STRONGER, options.opacity < 1.),
    ] {
        EnableMenuItem(
            tools,
            item as u32,
            if enabled { MF_ENABLED } else { MF_GRAYED },
        );
    }
    InvalidateRect(hwnd, null(), 0);
}

unsafe fn stop_preview(hwnd: HWND) -> bool {
    if PREVIEW.take().is_none() {
        return false;
    }
    KillTimer(hwnd, TIMER);
    refresh(hwnd);
    true
}

unsafe fn advance_preview(hwnd: HWND) -> Result<(), String> {
    let changed = PREVIEW.with_borrow_mut(|state| {
        with_editor(|e| {
            let Some(preview) = state else {
                return Ok(false);
            };
            let timeline = e.drawing.animation().ok_or("No animation")?;
            let elapsed = preview.started.elapsed().as_secs_f64() * 1000.;
            if !timeline.looping() && elapsed >= timeline.total_time() {
                KillTimer(hwnd, TIMER);
                *state = None;
                return Ok(true);
            }
            let index = timeline.frame_at(elapsed)?;
            if index == preview.index {
                return Ok(false);
            }
            preview.pixels = e.drawing.frame_pixels(index)?;
            preview.index = index;
            Ok::<_, String>(true)
        })
    })?;
    if changed {
        refresh(hwnd);
    }
    Ok(())
}

unsafe fn viewport(hwnd: HWND) -> Result<[i32; 2], String> {
    let mut rect = RECT::default();
    if GetClientRect(hwnd, &mut rect) == 0 {
        return Err(last_error());
    }
    Ok([rect.right, rect.bottom])
}

unsafe fn change_view(
    hwnd: HWND,
    change: impl FnOnce(&mut Editor, [i32; 2]),
) -> Result<bool, String> {
    if with_editor(|e| e.in_contact()) {
        return Ok(false);
    }
    let size = viewport(hwnd)?;
    hover(hwnd, None);
    Ok(with_editor(|e| {
        let before = e.view;
        change(e, size);
        e.dirty && before != e.view
    }))
}

unsafe fn start_pan(hwnd: HWND, l: LPARAM) {
    if with_editor(|e| e.in_contact()) || DRAG.get().is_some() {
        return;
    }
    hover(hwnd, None);
    SetCapture(hwnd);
    if GetCapture() != hwnd {
        report(hwnd, "Could not capture the mouse for panning.");
        return;
    }
    DRAG.set(Some((l as i16 as i32, (l >> 16) as i16 as i32)));
}

unsafe fn finish_pan(hwnd: HWND) {
    if DRAG.take().is_none() {
        return;
    }
    if GetCapture() == hwnd {
        ReleaseCapture();
    }
    KillTimer(hwnd, VIEW_TIMER);
    if let Err(error) = with_session(|s| s.save_view()) {
        report(hwnd, &error);
    }
    refresh(hwnd);
}

unsafe fn change_frame(hwnd: HWND, id: usize) -> Result<(), String> {
    let Some((index, count, duration)) = with_editor(|e| {
        let t = e.drawing.animation()?;
        Some((t.current(), t.frame_count(), t.duration(t.current())?))
    }) else {
        return Ok(());
    };
    let action = match id {
        COPY_FRAME
            if with_editor(|e| (0..e.drawing.layer_count()).any(|i| e.drawing.is_raster(i))) =>
        {
            return Ok(())
        }
        COPY_FRAME => FrameAction::Copy,
        PREVIOUS_FRAME if index > 0 => FrameAction::Select(index - 1),
        NEXT_FRAME if index + 1 < count => FrameAction::Select(index + 1),
        EARLIER if index > 0 => FrameAction::Move(index - 1),
        LATER if index + 1 < count => FrameAction::Move(index + 1),
        RECAPTURE => FrameAction::Recapture,
        GO_FRAME => {
            let label =
                format!("Frame 1 to {count}. Edits affect every frame that shares this drawing.");
            return dialog::edit_prompt(
                hwnd,
                "Edit frame",
                &label,
                &(index + 1).to_string(),
                |value| {
                    let number = value
                        .trim()
                        .parse::<usize>()
                        .ok()
                        .filter(|n| (1..=count).contains(n))
                        .ok_or_else(|| format!("Enter a frame number from 1 to {count}."))?;
                    edit(|e| e.frame(FrameAction::Select(number - 1)))
                },
            );
        }
        DURATION => {
            let label =
                "Milliseconds (0 uses frame rate). GIF needs 20 ms or more. APNG uses whole ms.";
            return dialog::edit_prompt(
                hwnd,
                "Frame duration",
                label,
                &duration.to_string(),
                |value| {
                    let ms = value
                        .trim()
                        .parse::<f64>()
                        .map_err(|_| "Enter milliseconds between 0 and 600000.")?;
                    // Leaving the effective duration alone preserves an inherited frame rate.
                    if ms == duration {
                        return Ok(());
                    }
                    edit(|e| e.frame(FrameAction::Duration(ms)))
                },
            );
        }
        DELETE_FRAME if count > 1 => match MessageBoxW(
            hwnd,
            w!("Delete this frame? A drawing used only by this frame will also be removed."),
            w!("Delete frame"),
            MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2,
        ) {
            IDYES => FrameAction::Delete,
            IDNO => return Ok(()),
            _ => return Err(last_error()),
        },
        CLEAR_FRAMES => match MessageBoxW(
            hwnd,
            w!("Remove all frames? Only the current drawing will remain."),
            w!("Remove all frames"),
            MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2,
        ) {
            IDYES => FrameAction::Clear,
            IDNO => return Ok(()),
            _ => return Err(last_error()),
        },
        _ => return Ok(()),
    };
    edit(|e| e.frame(action))
}

unsafe fn command(hwnd: HWND, id: usize) -> Result<(), String> {
    finish_pan(hwnd);
    if matches!(id, ZOOM_IN..=PAN_DOWN) {
        if change_view(hwnd, |e, size| match id {
            ZOOM_IN => e.zoom(size, 2., None),
            ZOOM_OUT => e.zoom(size, 0.5, None),
            FIT => e.view = crate::view::View::default(),
            PAN_LEFT => e.pan(size, 64, 0),
            PAN_RIGHT => e.pan(size, -64, 0),
            PAN_UP => e.pan(size, 0, 64),
            _ => e.pan(size, 0, -64),
        })? {
            KillTimer(hwnd, VIEW_TIMER);
            with_session(|s| s.save_view())?;
        }
        refresh(hwnd);
        return Ok(());
    }
    // The playback frame can differ from the edit target, even when their paths share IDs.
    if stop_preview(hwnd) && matches!(id, PLAY | CLEAR_FRAMES | PREVIOUS_FRAME..=DELETE_FRAME) {
        return Ok(());
    }
    if matches!(id,LETTERING|MASK|PLACE|PASTE|LASSO..=LASSO_DESELECT|PLAY|CLEAR_FRAMES|CLEAR_EFFECTS|PREVIOUS_FRAME..=DELETE_FRAME|300..=303|400..=LAST_EFFECT)
        && with_editor(|e| e.in_contact())
    {
        return Ok(());
    }
    // Opening a modal picker during contact would interrupt capture. The engine
    // snapshots other tool settings at the start of each stroke.
    if matches!(
        id,
        BRUSH | ERASER | PAINT | PIXEL_ERASE | SMUDGE | FILL | FILL_VISIBLE
    ) {
        hover(hwnd, None);
    }
    if id == COLOR && with_editor(|e| e.in_contact()) {
        return Ok(());
    }
    let export = EXPORTS.iter().find(|entry| entry.0 == id);
    if matches!(id, OPEN | SAVE | EXIT) || export.is_some() {
        let result = edit(Editor::finish);
        if GetCapture() == hwnd {
            ReleaseCapture();
        }
        result?;
    }
    match id {
        0 | LASSO_DESELECT => with_editor(|e| {
            e.cancel();
            e.lasso = None;
        }),
        LASSO => with_editor(Editor::toggle_lasso)?,
        LASSO_POINT => with_editor(Editor::remove_lasso_point),
        LASSO_COPY | LASSO_CUT => {
            if with_editor(|e| e.lasso.is_none()) {
                return Ok(());
            }
            // No borrow spans the clipboard calls, which can send messages to this window.
            let (png, copied) = with_editor(|e| e.lasso_clip(id == LASSO_CUT))?;
            clipboard::write_png(hwnd, &png)?;
            if id == LASSO_CUT {
                edit(|e| e.cut_lasso(&copied))?;
            }
        }
        LASSO_MOVE => {
            with_editor(|e| e.lasso_target().map(drop))?;
            let label = "Horizontal and vertical offsets in canvas pixels, such as 10, -5. The moved pixels must stay on the canvas.";
            dialog::edit_prompt(hwnd, "Move lasso", label, "", |input| {
                edit(|e| e.move_lasso(input))
            })?;
        }
        OPEN => {
            if let Some(path) = choose(hwnd, OPEN)? {
                open_drawing(hwnd, &path)?;
            }
        }
        LETTERING => {
            if let Some(path) = choose(hwnd, LETTERING)? {
                let source = Editor::read_input(&path)?;
                let layers = crossdraw_engine::list_text_layers(&source)?;
                if layers.is_empty() {
                    return Err("No editable text layers. Choose an uncompressed .crow v3 drawing with unlocked text.".into());
                }
                lettering::edit(hwnd, &source, &layers)?;
            }
        }
        MASK => {
            if let Some(path) = choose(hwnd, MASK)? {
                let source = Editor::read_input(&path)?;
                let layers = crossdraw_engine::list_mask_layers(&source)?;
                if layers.is_empty() {
                    return Err("No switchable vector masks. Choose an uncompressed .crow v3 drawing with an unlocked vector mask on a static board.".into());
                }
                mask::edit(hwnd, &source, &layers)?;
            }
        }
        PLACE | PASTE => {
            let data = if id == PASTE {
                clipboard::read_png(hwnd)?
            } else {
                let Some(path) = choose(hwnd, PLACE)? else {
                    return Ok(());
                };
                let mut bytes = Vec::new();
                std::fs::File::open(path)
                    .and_then(|f| f.take(16 * 1024 * 1024 + 1).read_to_end(&mut bytes))
                    .map_err(|e| e.to_string())?;
                bytes
            };
            edit(|e| e.paste(&data))?;
        }
        PLAY => {
            if with_editor(|e| e.drawing.frame_count() == 0) {
                return Ok(());
            }
            let pixels = with_editor(|e| e.drawing.frame_pixels(0))?;
            if SetTimer(hwnd, TIMER, 16, None) == 0 {
                return Err(last_error());
            }
            PREVIEW.set(Some(Preview {
                started: Instant::now(),
                index: 0,
                pixels,
            }));
            hover(hwnd, None);
        }
        PREVIOUS_FRAME..=DELETE_FRAME | CLEAR_FRAMES => change_frame(hwnd, id)?,
        CLEAR_EFFECTS => edit(|e| e.adjustment(None))?,
        300..=303 => edit(|e| e.frame(FrameAction::Capture(CAPTURES[id - 300].1)))?,
        400..=LAST_EFFECT => edit(|e| e.adjustment(Some(EFFECTS[id - 400].1)))?,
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
        _ if export.is_some() => {
            let format = export.unwrap().1;
            match format {
                Format::AnimatedGif => with_editor(|e| e.drawing.check_animated_gif())?,
                Format::AnimatedPng => with_editor(|e| e.drawing.check_animated_png())?,
                _ => {}
            }
            if format == Format::Psd
                && with_editor(|e| {
                    e.drawing.frame_count() > 0
                        || (0..e.drawing.layer_count())
                            .any(|i| !e.drawing.is_raster(i) || e.drawing.adjustment_count(i) > 0)
                })
            {
                match MessageBoxW(hwnd,w!("PSD exports pixel layers with adjustments applied. Animation frames and editable vector paths are omitted. Save a .crow copy to retain them. Continue?"),w!("Export layered PSD"),MB_YESNO|MB_ICONWARNING|MB_DEFBUTTON2) {
                    IDYES=>{},
                    IDNO=>return Ok(()),
                    _=>return Err(last_error()),
                }
            }
            if let Some(path) = choose(hwnd, id)? {
                with_editor(|e| e.write(&path, format))?;
            }
        }
        COLOR => choose_color(hwnd)?,
        SMALLER | LARGER => with_editor(|e| {
            let (rgb, size) = e.drawing.brush();
            let step = if id == SMALLER { -1. } else { 1. };
            e.brush(rgb, (size + step).clamp(1., 64.))
        })?,
        BRUSH | ERASER | PAINT | PIXEL_ERASE | SMUDGE | FILL | FILL_VISIBLE => with_editor(|e| {
            if e.in_contact() {
                return Ok::<(), String>(());
            }
            if matches!(id, PAINT | PIXEL_ERASE | SMUDGE | FILL | FILL_VISIBLE)
                && e.paint_target().is_none()
            {
                return Err("Select a visible raster layer or add one with Ctrl+N.".into());
            }
            e.point = None;
            e.lasso = None;
            e.tool = match id {
                BRUSH => Tool::Brush,
                ERASER => Tool::StrokeEraser,
                PAINT => Tool::Paint,
                PIXEL_ERASE => Tool::PixelEraser,
                SMUDGE => Tool::Smudge,
                FILL_VISIBLE => Tool::FillVisible,
                _ => Tool::Fill,
            };
            Ok(())
        })?,
        NEW_RASTER => edit(Editor::new_raster)?,
        DUPLICATE => edit(|e| e.layer(LayerAction::Duplicate))?,
        REGION_FIRST..=REGION_LAST => {
            if with_editor(|e| e.in_contact()) {
                return Ok(());
            }
            let (action, title) = REGION_ACTIONS[id - REGION_FIRST];
            let (w, h) = with_editor(|e| (e.drawing.width(), e.drawing.height()));
            let hint = match action {
                SelectionAction::Transform(
                    SelectionTransform::RotateClockwise
                    | SelectionTransform::RotateCounterclockwise,
                ) => "Keep top left. Swap width and height.",
                SelectionAction::Copy => "Keep the same position.",
                _ => "Measure from the top left.",
            };
            let label = format!("x, y, width, height in pixels ({w} × {h}). {hint}");
            dialog::edit_prompt(hwnd, &title.replace('&', ""), &label, "", |input| {
                let region = Region::parse(input, false)?;
                edit(|e| e.edit_selection(region.rect, action))
            })?;
        }
        RENAME | REGION_MOVE | REGION_CLEAR | REGION_PNG => {
            if with_editor(|e| e.in_contact()) {
                return Ok(());
            }
            if id == RENAME {
                let old =
                    with_editor(|e| e.drawing.layer_name(e.selected_layer()?).map(str::to_owned))
                        .ok_or("Select a layer.")?;
                dialog::edit_prompt(hwnd, "Rename layer", "Enter a layer name.", &old, |name| {
                    if name == old {
                        return Ok(());
                    }
                    edit(|e| e.rename(name.to_owned()))
                })?;
            } else {
                let (w, h) = with_editor(|e| (e.drawing.width(), e.drawing.height()));
                let (title, fields) = match id {
                    REGION_MOVE => (
                        "Move rectangle",
                        "x, y, width, height, horizontal offset, vertical offset",
                    ),
                    REGION_CLEAR => (
                        "Clear rectangle",
                        "x, y, width, height to clear to transparent",
                    ),
                    _ => (
                        "Export rectangle",
                        "x, y, width, height before opacity and blending",
                    ),
                };
                let label = format!(
                    "Layer pixels on a {w} × {h} canvas from top left (0, 0). Enter {fields}."
                );
                dialog::edit_prompt(hwnd, title, &label, "", |input| {
                    let region = Region::parse(input, id == REGION_MOVE)?;
                    if id == REGION_PNG {
                        if let Some(path) = choose(hwnd, REGION_PNG)? {
                            with_editor(|e| e.write(&path, Format::SelectionPng(region.rect)))?;
                        }
                    } else {
                        edit(|e| e.edit_region(region))?;
                    }
                    Ok(())
                })?;
            }
        }
        OPACITY_DOWN => edit(|e| e.style(-10, None))?,
        OPACITY_UP => edit(|e| e.style(10, None))?,
        41..=45 => edit(|e| e.style(0, Some(BLENDS[id - 41].1)))?,
        _ if TOLERANCES.iter().any(|t| t.0 == id) => {
            with_editor(|e| e.set_tolerance(TOLERANCES[id - TOLERANCE_FIRST].1))
        }
        _ if GAPS.iter().any(|t| t.0 == id) => with_editor(|e| e.set_gap(GAPS[id - GAP_FIRST].1)),
        _ if EXPANSIONS.iter().any(|t| t.0 == id) => {
            with_editor(|e| e.set_expand(EXPANSIONS[id - EXPAND_FIRST].1))
        }
        LOCK_ALPHA | SOFTEN | HARDEN | LIGHTER | STRONGER => with_editor(|e| {
            let o = &mut e.options;
            let step = |value: f32, by: f32| ((value * 10.).round() + by).clamp(0., 10.) / 10.;
            match id {
                LOCK_ALPHA => o.alpha_lock = !o.alpha_lock,
                SOFTEN => o.softness = step(o.softness, 1.),
                HARDEN => o.softness = step(o.softness, -1.),
                LIGHTER => o.opacity = step(o.opacity, -1.).max(0.1),
                _ => o.opacity = step(o.opacity, 1.),
            }
        }),
        UNDO | REDO => edit(|e| {
            e.history(id == REDO);
            Ok(())
        })?,
        200..=215 => {
            let (_, action, _) = TRANSFORMS[id - 200];
            edit(|e| e.transform(action))?;
        }
        500..=695 => presets::command(hwnd, id)?,
        700..=703 => {
            if with_editor(|e| e.in_contact()) {
                return Ok(());
            }
            let (_, kind, _, title, fields) = SHAPES[id - 700];
            let (w, h) = with_editor(|e| (e.drawing.width(), e.drawing.height()));
            let label = format!("{fields}. Use commas and canvas pixels ({w} × {h}).");
            dialog::edit_prompt(hwnd, title, &label, "", |input| {
                edit(|e| e.construct(kind, input))
            })?;
        }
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

unsafe fn hover(hwnd: HWND, pos: Option<(i32, i32)>) {
    if HOVER.with(|v| v.replace(pos)) != pos {
        InvalidateRect(hwnd, null(), 0);
    }
}

// One vertex per press. Later updates of the same contact fall through to hover handling,
// since no stroke owns them.
unsafe fn lasso_pointer(hwnd: HWND, id: u32) -> Result<(), String> {
    let mut info = POINTER_INFO::default();
    if GetPointerInfo(id, &mut info) == 0 {
        return Err(last_error());
    }
    match info.pointerType {
        PT_PEN => {
            let mut pen = POINTER_PEN_INFO::default();
            if GetPointerPenInfo(id, &mut pen) == 0 {
                return Err(last_error());
            }
            // The eraser end and barrel button erase in paint tools. A vertex would
            // silently reshape the outline instead.
            if pen.penFlags & (PEN_FLAG_ERASER | PEN_FLAG_INVERTED | PEN_FLAG_BARREL) != 0 {
                return Ok(());
            }
        }
        PT_MOUSE if info.pointerFlags & POINTER_FLAG_FIRSTBUTTON != 0 => {}
        _ => return Ok(()),
    }
    if info.pointerFlags & (POINTER_FLAG_INCONTACT | POINTER_FLAG_CANCELED)
        != POINTER_FLAG_INCONTACT
    {
        return Ok(());
    }
    let mut pos = info.ptPixelLocation;
    if ScreenToClient(hwnd, &mut pos) == 0 {
        return Err(last_error());
    }
    let [w, h] = viewport(hwnd)?;
    let result = with_editor(|e| e.lasso_click(&e.page(w, h), pos.x, pos.y));
    refresh(hwnd);
    result
}

unsafe fn pointer(hwnd: HWND, msg: u32, id: u32) -> Result<(), String> {
    let down = msg == WM_POINTERDOWN;
    let up = msg == WM_POINTERUP;
    if down && with_editor(|e| e.lasso.is_some() && !e.in_contact()) {
        hover(hwnd, None);
        return lasso_pointer(hwnd, id);
    }
    if !down && !with_editor(|e| e.owns(id)) {
        if !up && !with_editor(|e| e.in_contact()) {
            let mut info = POINTER_INFO::default();
            if GetPointerInfo(id, &mut info) != 0 && info.pointerType == PT_PEN {
                let mut point = info.ptPixelLocation;
                let flags = POINTER_FLAG_INRANGE | POINTER_FLAG_INCONTACT | POINTER_FLAG_CANCELED;
                if info.pointerFlags & flags == POINTER_FLAG_INRANGE
                    && ScreenToClient(hwnd, &mut point) != 0
                {
                    hover(hwnd, Some((point.x, point.y)));
                } else {
                    hover(hwnd, None);
                }
            }
        }
        return Ok(());
    }
    hover(hwnd, None);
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

unsafe fn blit(dc: HDC, page: Page, drawing: &Drawing, pixels: &[u8]) -> i32 {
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
    // The default monochrome stretch mode ANDs the colors of dropped samples.
    if (page.width < drawing.width() as i32 || page.height < drawing.height() as i32)
        && (SetStretchBltMode(dc, HALFTONE) == 0 || SetBrushOrgEx(dc, 0, 0, null_mut()) == 0)
    {
        return GDI_ERROR;
    }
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
        pixels.as_ptr().cast(),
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
    if let Some(action) = presets::history(key, control, shift, alt) {
        return Some(action);
    }
    match (control, key) {
        (true, VK_B) if shift => Some(presets::SAVE_PRESET),
        (_, VK_ESCAPE) => Some(0),
        (true, VK_OEM_PLUS | VK_ADD) => Some(ZOOM_IN),
        (true, VK_OEM_MINUS | VK_SUBTRACT) => Some(ZOOM_OUT),
        (true, VK_0 | VK_NUMPAD0) => Some(FIT),
        (false, VK_LEFT) if shift => Some(PAN_LEFT),
        (false, VK_RIGHT) if shift => Some(PAN_RIGHT),
        (false, VK_UP) if shift => Some(PAN_UP),
        (false, VK_DOWN) if shift => Some(PAN_DOWN),
        (true, VK_Z) if shift => Some(REDO),
        (true, VK_Z) => Some(UNDO),
        (true, VK_Y) => Some(REDO),
        (true, VK_P) if shift => Some(PNG),
        (true, VK_V) if shift => Some(SVG),
        (true, VK_S) => Some(SAVE),
        (true, VK_O) if shift => Some(PLACE),
        (true, VK_O) => Some(OPEN),
        (true, VK_V) => Some(PASTE),
        (true, VK_C) => Some(LASSO_COPY),
        (true, VK_X) => Some(LASSO_CUT),
        (false, VK_L) => Some(LASSO),
        (false, VK_BACK) => Some(LASSO_POINT),
        (true, VK_I) => Some(400),
        (true, VK_K) => Some(300),
        (false, VK_SPACE) => Some(PLAY),
        (false, VK_F6) if !shift => Some(PREVIOUS_FRAME),
        (false, VK_F7) if !shift => Some(NEXT_FRAME),
        (false, VK_F8) if !shift => Some(COPY_FRAME),
        (false, VK_LEFT) => Some(200),
        (false, VK_RIGHT) => Some(201),
        (false, VK_UP) => Some(202),
        (false, VK_DOWN) => Some(203),
        (false, VK_F2) => Some(209),
        (true, VK_LEFT) => Some(210),
        (true, VK_RIGHT) => Some(211),
        (false, VK_INSERT) if !shift => Some(212),
        (true, VK_DELETE) if !shift => Some(213),
        (false, VK_PRIOR) => Some(ABOVE),
        (false, VK_NEXT) => Some(BELOW),
        (true, VK_PRIOR) => Some(RAISE),
        (true, VK_NEXT) => Some(LOWER),
        (true, VK_H) => Some(VISIBILITY),
        (false, VK_DELETE) if !shift => Some(DELETE_LAYER),
        (true, VK_N) => Some(NEW_RASTER),
        (false, VK_P) => Some(PAINT),
        (false, VK_X) => Some(PIXEL_ERASE),
        (false, VK_M) => Some(SMUDGE),
        (false, VK_F) if shift => Some(FILL_VISIBLE),
        (false, VK_F) => Some(FILL),
        (false, VK_A) => Some(LOCK_ALPHA),
        (false, VK_B) => Some(BRUSH),
        (false, VK_C) => Some(COLOR),
        (false, VK_E) => Some(ERASER),
        _ => None,
    }
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let id = (w & 0xffff) as u32;
    // Mouse capture during a pan must exclude simultaneous pen or button strokes.
    if DRAG.get().is_some()
        && matches!(
            msg,
            WM_LBUTTONDOWN | WM_LBUTTONUP | WM_POINTERDOWN | WM_POINTERUP | WM_POINTERUPDATE
        )
    {
        return 0;
    }
    // A click on an animation frame must never paint the underlying page.
    if matches!(msg, WM_LBUTTONDOWN | WM_POINTERDOWN) && stop_preview(hwnd) {
        return 0;
    }
    if msg == WM_KILLFOCUS {
        stop_preview(hwnd);
    }
    match msg {
        WM_MBUTTONDOWN => start_pan(hwnd, l),
        WM_MBUTTONUP => finish_pan(hwnd),
        WM_MOUSEMOVE if DRAG.get().is_some() => {
            let point = (l as i16 as i32, (l >> 16) as i16 as i32);
            let (x, y) = DRAG.replace(Some(point)).unwrap();
            if let Err(error) = change_view(hwnd, |e, size| e.pan(size, point.0 - x, point.1 - y)) {
                finish_pan(hwnd);
                report(hwnd, &error);
            }
            InvalidateRect(hwnd, null(), 0);
        }
        WM_MOUSEWHEEL if GetKeyState(VK_CONTROL as i32) < 0 && GetKeyState(VK_MENU as i32) >= 0 => {
            if DRAG.get().is_some() {
                return 0;
            }
            let mut p = POINT {
                x: l as i16 as i32,
                y: (l >> 16) as i16 as i32,
            };
            if ScreenToClient(hwnd, &mut p) == 0 {
                report(hwnd, &last_error());
                return 0;
            }
            let ticks = f64::from((w >> 16) as i16) / f64::from(WHEEL_DELTA);
            match change_view(hwnd, |e, size| {
                e.zoom(size, 2f64.powf(ticks), Some([p.x, p.y]))
            }) {
                // Touchpad bursts reset the same timer to avoid disk writes per sample.
                Ok(true) if SetTimer(hwnd, VIEW_TIMER, 180, None) == 0 => {
                    report(hwnd, &last_error())
                }
                Err(error) => report(hwnd, &error),
                Ok(_) => {}
            }
            refresh(hwnd);
        }
        WM_TIMER if w == VIEW_TIMER => {
            if DRAG.get().is_none()
                && !with_editor(|e| e.in_contact())
                && KillTimer(hwnd, VIEW_TIMER) != 0
            {
                if let Err(error) = with_session(|s| s.save_view()) {
                    report(hwnd, &error);
                }
            }
        }
        WM_TIMER if w == TIMER => {
            if let Err(error) = advance_preview(hwnd) {
                stop_preview(hwnd);
                report(hwnd, &error);
            }
        }
        WM_LBUTTONDOWN | WM_MOUSEMOVE | WM_LBUTTONUP => {
            // Ignore compatibility messages synthesized from pen or touch input.
            if GetMessageExtraInfo() as u32 & 0xffff_ff00 == 0xff51_5700 {
                return 0;
            }
            if msg == WM_LBUTTONDOWN && with_editor(|e| e.lasso.is_some() && !e.in_contact()) {
                hover(hwnd, None);
                let (x, y) = (l as i16 as i32, (l >> 16) as i16 as i32);
                let result = viewport(hwnd)
                    .and_then(|[w, h]| with_editor(|e| e.lasso_click(&e.page(w, h), x, y)));
                refresh(hwnd);
                if let Err(error) = result {
                    report(hwnd, &error);
                }
                return 0;
            }
            if msg != WM_LBUTTONDOWN && !with_editor(|e| e.owns(MOUSE)) {
                if msg == WM_MOUSEMOVE
                    && with_editor(|e| {
                        !e.in_contact()
                            && matches!(e.tool, Tool::Paint | Tool::PixelEraser | Tool::Smudge)
                    })
                {
                    let mut track = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    if TrackMouseEvent(&mut track) != 0 {
                        hover(hwnd, Some((l as i16 as i32, (l >> 16) as i16 as i32)));
                    }
                } else {
                    hover(hwnd, None);
                }
                return 0;
            }
            hover(hwnd, None);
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
            finish_pan(hwnd);
            if with_editor(|e| e.owns(MOUSE)) {
                with_editor(Editor::cancel);
                InvalidateRect(hwnd, null(), 0);
            }
        }
        WM_MOUSELEAVE | WM_POINTERLEAVE => hover(hwnd, None),
        WM_POINTERENTER | WM_POINTERDOWN | WM_POINTERUPDATE | WM_POINTERUP => {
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
            finish_pan(hwnd);
            hover(hwnd, None);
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
        WM_INITMENUPOPUP if w as HMENU == GetSubMenu(GetMenu(hwnd), 7) => {
            if let Err(error) = presets::menu(w as HMENU) {
                report(hwnd, &error);
            }
        }
        WM_INITMENUPOPUP if w as HMENU == GetSubMenu(GetMenu(hwnd), 3) => {
            if let Err(error) = layers_menu(w as HMENU) {
                report(hwnd, &error);
            }
        }
        WM_INITMENU => {
            if let Err(error) = presets::edit_labels(GetSubMenu(w as HMENU, 1)) {
                report(hwnd, &error);
            }
            let transforms = GetSubMenu(w as HMENU, 4);
            for (id, action, _) in TRANSFORMS {
                let enabled = with_editor(|e| e.transform_enabled(action));
                EnableMenuItem(
                    transforms,
                    id as u32,
                    if enabled { MF_ENABLED } else { MF_GRAYED },
                );
            }
            CheckMenuItem(
                transforms,
                209,
                if with_editor(|e| e.selected_point().is_some()) {
                    MF_CHECKED
                } else {
                    MF_UNCHECKED
                },
            );
            let (ready, can_adjust, adjusted, frames) = with_editor(|e| {
                let i = e.selected_layer();
                (
                    !e.in_contact(),
                    i.is_some_and(|i| e.drawing.adjustment_count(i) < 4),
                    i.is_some_and(|i| e.drawing.adjustment_count(i) > 0),
                    e.drawing
                        .animation()
                        .map(|t| (t.current(), t.frame_count())),
                )
            });
            let enable = |id: usize, allowed: bool| {
                EnableMenuItem(
                    w as HMENU,
                    id as u32,
                    if allowed && ready {
                        MF_ENABLED
                    } else {
                        MF_GRAYED
                    },
                );
            };
            let view = with_editor(|e| e.view);
            enable(ZOOM_IN, view.zoom < crate::view::MAX);
            enable(ZOOM_OUT, view.zoom > crate::view::MIN);
            enable(FIT, view != crate::view::View::default());
            for id in PAN_LEFT..=PAN_DOWN {
                enable(id, view.zoom > 1.);
            }
            for (id, _, _, _, _) in SHAPES {
                enable(id, true);
            }
            for (id, _, _) in EFFECTS {
                enable(id, can_adjust);
            }
            for (id, _, _) in CAPTURES {
                enable(id, true);
            }
            for (id, _, _) in TOLERANCES.into_iter().chain(GAPS).chain(EXPANSIONS) {
                enable(id, true);
            }
            for id in [
                PLAY,
                CLEAR_FRAMES,
                ANIMATED_GIF,
                ANIMATED_PNG,
                TIMELINE_PDF,
                GO_FRAME,
                DURATION,
                RECAPTURE,
            ] {
                enable(id, frames.is_some());
            }
            for id in [PREVIOUS_FRAME, EARLIER] {
                enable(id, frames.is_some_and(|(i, _)| i > 0));
            }
            for id in [NEXT_FRAME, LATER] {
                enable(id, frames.is_some_and(|(i, n)| i + 1 < n));
            }
            enable(DELETE_FRAME, frames.is_some_and(|(_, n)| n > 1));
            enable(
                COPY_FRAME,
                frames.is_some()
                    && with_editor(|e| {
                        !(0..e.drawing.layer_count()).any(|i| e.drawing.is_raster(i))
                    }),
            );
            enable(CLEAR_EFFECTS, adjusted);
            enable(PLACE, true);
            let png = RegisterClipboardFormatW(w!("PNG"));
            enable(PASTE, png != 0 && IsClipboardFormatAvailable(png) != 0);
            let (lasso, points, raster) = with_editor(|e| {
                (
                    e.lasso.is_some(),
                    e.lasso_outline().map_or(0, <[_]>::len),
                    e.paint_target().is_some(),
                )
            });
            enable(LASSO, lasso || raster);
            enable(LASSO_COPY, points >= 3);
            enable(
                LASSO_CUT,
                points >= 3 && !with_editor(|e| e.options.alpha_lock),
            );
            enable(LASSO_MOVE, points >= 3);
            enable(LASSO_POINT, points > 0);
            enable(LASSO_DESELECT, lasso);
            CheckMenuItem(
                w as HMENU,
                LASSO as u32,
                if lasso { MF_CHECKED } else { MF_UNCHECKED },
            );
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
                if l & (1 << 30) != 0
                    && !matches!(cmd, 200..=203 | 210 | 211 | 214 | 215 | SMALLER | LARGER | ZOOM_IN..=PAN_DOWN)
                {
                    return 0;
                }
                if cmd == DELETE_LAYER && with_editor(|e| e.selected_point().is_some()) {
                    213
                } else {
                    cmd
                }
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
                    if let Some(rendered) = PREVIEW.with_borrow(|preview| {
                        preview
                            .as_ref()
                            .map(|p| blit(dc, e.page(r.right, r.bottom), &e.drawing, &p.pixels))
                    }) {
                        return rendered;
                    }
                    let indicator = e.selected_layer().zip(e.selected_point()).map(|(i, p)| {
                        let (x, y, _) = e.drawing.layer_point(i, p).unwrap();
                        (
                            page.x
                                + (x * page.width as f32 / e.drawing.width() as f32).round() as i32,
                            page.y
                                + (y * page.height as f32 / e.drawing.height() as f32).round()
                                    as i32,
                        )
                    });
                    let outline: Vec<POINT> = e
                        .lasso_outline()
                        .unwrap_or_default()
                        .iter()
                        .map(|&[x, y]| POINT {
                            x: page.x
                                + (x * page.width as f32 / e.drawing.width() as f32).round() as i32,
                            y: page.y
                                + (y * page.height as f32 / e.drawing.height() as f32).round()
                                    as i32,
                        })
                        .collect();
                    let indicator = indicator.or(outline.last().map(|p| (p.x, p.y)));
                    let diameter =
                        e.drawing.brush().1 * page.width as f32 / e.drawing.width() as f32;
                    let rendered = blit(dc, page, &e.drawing, e.drawing.pixels());
                    if let Some(&first) = outline.first() {
                        let mut closed = outline;
                        closed.push(first);
                        // Dark and light passes keep the outline visible over any artwork.
                        let pen = SelectObject(dc, GetStockObject(BLACK_PEN));
                        Polyline(dc, closed.as_ptr(), closed.len() as i32);
                        for p in &mut closed {
                            p.x += 1;
                            p.y += 1;
                        }
                        SelectObject(dc, GetStockObject(WHITE_PEN));
                        Polyline(dc, closed.as_ptr(), closed.len() as i32);
                        SelectObject(dc, pen);
                    }
                    if let Some((x, y)) = HOVER.with(Cell::get).filter(|&(x, y)| {
                        e.lasso.is_none()
                            && matches!(e.tool, Tool::Paint | Tool::PixelEraser | Tool::Smudge)
                            && e.paint_target().is_some()
                            && x >= bounds.left
                            && x < bounds.right
                            && y >= bounds.top
                            && y < bounds.bottom
                    }) {
                        let radius = (diameter * 0.5).round().max(2.) as i32;
                        let brush = SelectObject(dc, GetStockObject(HOLLOW_BRUSH));
                        let pen = SelectObject(dc, GetStockObject(BLACK_PEN));
                        Ellipse(
                            dc,
                            x - radius - 1,
                            y - radius - 1,
                            x + radius + 2,
                            y + radius + 2,
                        );
                        SelectObject(dc, GetStockObject(WHITE_PEN));
                        Ellipse(dc, x - radius, y - radius, x + radius + 1, y + radius + 1);
                        SelectObject(dc, pen);
                        SelectObject(dc, brush);
                    }
                    if let Some((x, y)) = indicator {
                        for (size, brush) in [(5, BLACK_BRUSH), (4, WHITE_BRUSH)] {
                            let marker = RECT {
                                left: x - size,
                                top: y - size,
                                right: x + size + 1,
                                bottom: y + size + 1,
                            };
                            FrameRect(dc, &marker, GetStockObject(brush));
                        }
                    }
                    rendered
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
            (VK_OEM_PLUS, true, ZOOM_IN),
            (VK_ADD, true, ZOOM_IN),
            (VK_OEM_MINUS, true, ZOOM_OUT),
            (VK_SUBTRACT, true, ZOOM_OUT),
            (VK_0, true, FIT),
            (VK_PRIOR, false, ABOVE),
            (VK_NEXT, false, BELOW),
            (VK_PRIOR, true, RAISE),
            (VK_NEXT, true, LOWER),
            (VK_H, true, VISIBILITY),
            (VK_DELETE, false, DELETE_LAYER),
            (VK_N, true, NEW_RASTER),
            (VK_I, true, 400),
            (VK_K, true, 300),
            (VK_SPACE, false, PLAY),
            (VK_F6, false, PREVIOUS_FRAME),
            (VK_F7, false, NEXT_FRAME),
            (VK_F8, false, COPY_FRAME),
            (VK_V, true, PASTE),
            (VK_P, false, PAINT),
            (VK_X, false, PIXEL_ERASE),
            (VK_M, false, SMUDGE),
            (VK_F, false, FILL),
            (VK_A, false, LOCK_ALPHA),
            (VK_F2, false, 209),
            (VK_RIGHT, true, 211),
            (VK_INSERT, false, 212),
            (VK_DELETE, true, 213),
        ] {
            assert_eq!(
                shortcut(WM_KEYDOWN, key, control, false, false),
                Some(action)
            );
            assert_eq!(shortcut(WM_KEYDOWN, key, control, false, true), None);
        }
        assert_eq!(
            shortcut(WM_KEYDOWN, VK_F, false, true, false),
            Some(FILL_VISIBLE)
        );
        assert_eq!(shortcut(WM_KEYDOWN, VK_DELETE, false, true, false), None);
        assert_eq!(shortcut(WM_KEYDOWN, VK_O, true, true, false), Some(PLACE));
        assert_eq!(shortcut(WM_KEYDOWN, VK_V, true, true, false), Some(SVG));
    }

    #[test]
    fn effect_ids_dispatch_by_position_and_include_vibrance_and_exposure() {
        // `400..=LAST_EFFECT` dispatches through `EFFECTS[id - 400]`.
        for (i, (id, _, _)) in EFFECTS.iter().enumerate() {
            assert_eq!(*id, 400 + i);
        }
        assert_eq!(EFFECTS[EFFECTS.len() - 1].0, LAST_EFFECT);
        let labels: Vec<&str> = EFFECTS.iter().map(|e| e.2).collect();
        for label in ["&Vibrance +50%", "&Exposure +1 EV", "Exposure −1 EV"] {
            assert!(labels.contains(&label), "{label}");
        }
        assert!(matches!(
            EFFECTS[412 - 400].1,
            Adjustment::Vibrance { amount, saturation } if amount == 50. && saturation == 0.
        ));
        for (id, ev) in [(413, 1.), (414, -1.)] {
            assert!(matches!(
                EFFECTS[id - 400].1,
                Adjustment::Exposure { exposure, offset, gamma }
                    if exposure == ev && offset == 0. && gamma == 1.
            ));
        }
        // Menu-only choices: Ctrl+I stays the sole effect shortcut.
        assert_eq!(shortcut(WM_KEYDOWN, VK_I, true, false, false), Some(400));
        for key in 0..=0xffu16 {
            for (control, shift) in [(false, false), (true, false), (false, true), (true, true)] {
                let action = shortcut(WM_KEYDOWN, key, control, shift, false);
                assert!(!matches!(action, Some(412..=LAST_EFFECT)), "{key:#x}");
            }
        }
    }

    #[test]
    fn photo_filter_and_shadow_highlight_presets_have_ids_values_and_unique_mnemonics() {
        assert_eq!(LAST_EFFECT, 416);
        assert_eq!(EFFECTS[415 - 400].2, "Photo &filter #ec8a00 25%");
        assert_eq!(EFFECTS[416 - 400].2, "&Shadows +25, highlights +25");
        assert!(matches!(
            EFFECTS[415 - 400].1,
            Adjustment::PhotoFilter { color: 0xec8a00, density, preserve_luminosity: true }
                if density == 25.
        ));
        assert!(matches!(
            EFFECTS[416 - 400].1,
            Adjustment::ShadowHighlight { shadows, highlights }
                if shadows == 25. && highlights == 25.
        ));
        assert_eq!(
            EFFECTS
                .iter()
                .filter(|e| matches!(e.1, Adjustment::PhotoFilter { .. }))
                .count(),
            1
        );
        assert_eq!(
            EFFECTS
                .iter()
                .filter(|e| matches!(e.1, Adjustment::ShadowHighlight { .. }))
                .count(),
            1
        );
        // Every entry in the submenu, including Remove, shares one mnemonic namespace.
        let mut keys: Vec<char> = EFFECTS
            .iter()
            .map(|e| e.2)
            .chain(["&Remove all adjustments from layer"])
            .filter_map(|label| {
                let (_, rest) = label.split_once('&')?;
                rest.chars().next().map(|c| c.to_ascii_lowercase())
            })
            .collect();
        let count = keys.len();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), count, "{keys:?}");
        assert!(keys.contains(&'f') && keys.contains(&'s'));
    }

    #[test]
    fn lasso_commands_keep_their_ids_shortcuts_and_edit_mnemonics() {
        assert_eq!(LASSO_COMMANDS.map(|c| c.0), [60, 61, 62, 63, 64, 65]);
        for (key, control, action) in [
            (VK_C, true, LASSO_COPY),
            (VK_X, true, LASSO_CUT),
            (VK_L, false, LASSO),
            (VK_BACK, false, LASSO_POINT),
            (VK_ESCAPE, false, 0),
            (VK_V, true, PASTE),
            (VK_C, false, COLOR),
            (VK_X, false, PIXEL_ERASE),
        ] {
            assert_eq!(
                shortcut(WM_KEYDOWN, key, control, false, false),
                Some(action)
            );
            assert_eq!(shortcut(WM_KEYDOWN, key, control, false, true), None);
        }
        let mut keys: Vec<char> = [
            "&Undo\tCtrl+Z",
            "&Redo\tCtrl+Y",
            "&Paste PNG as layer\tCtrl+V",
        ]
        .into_iter()
        .chain(LASSO_COMMANDS.map(|c| c.1))
        .filter_map(|label| label.split_once('&')?.1.chars().next())
        .map(|c| c.to_ascii_lowercase())
        .collect();
        let count = keys.len();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), count, "{keys:?}");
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

    #[test]
    fn fill_choices_have_unique_ids_and_mnemonics() {
        assert_eq!(TOLERANCES.map(|t| t.1), [0, 24, 64]);
        assert_eq!(GAPS.map(|t| t.1), [0, 1, 3]);
        assert_eq!(EXPANSIONS.map(|t| t.1), [0, 1, 2]);
        // Dispatch indexes each table by `id - FIRST`, between MASK and the exports.
        let ids: Vec<usize> = [
            (TOLERANCES, TOLERANCE_FIRST),
            (GAPS, GAP_FIRST),
            (EXPANSIONS, EXPAND_FIRST),
        ]
        .into_iter()
        .flat_map(|(choices, first)| {
            choices.into_iter().enumerate().map(move |(i, (id, _, _))| {
                assert_eq!(id, first + i);
                id
            })
        })
        .collect();
        assert_eq!(ids, (MASK + 1..=59).collect::<Vec<_>>());
        let mnemonic = |label: &str| {
            let (_, rest) = label.split_once('&')?;
            rest.chars().next().map(|c| c.to_ascii_lowercase())
        };
        let tools: Vec<char> = [
            "&Brush\tB",
            "Stroke &Eraser\tE",
            "Ink &color…\tC",
            "&Smaller brush\t[",
            "&Larger brush\t]",
        ]
        .into_iter()
        .chain(PAINT_TOOLS.map(|t| t.1))
        .chain([TOLERANCE_MENU, GAP_MENU, EXPAND_MENU])
        .filter_map(mnemonic)
        .collect();
        let mnemonics = |choices: [(usize, u8, &str); 3]| -> Vec<char> {
            choices.iter().filter_map(|t| mnemonic(t.2)).collect()
        };
        let choices = [TOLERANCES, GAPS, EXPANSIONS].map(mnemonics);
        assert_eq!(
            choices,
            [['0', '2', '6'], ['0', '1', '3'], ['0', '1', '2']].map(Vec::from)
        );
        for keys in [tools].into_iter().chain(choices) {
            let mut unique = keys.clone();
            unique.sort_unstable();
            unique.dedup();
            assert_eq!(unique.len(), keys.len(), "{keys:?}");
        }
    }
}
