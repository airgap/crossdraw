use super::*;
use crate::preferences::Dock;
use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
// A failed tool change must leave the previous check state intact.
const BUTTONS: [(usize, &str, bool); 12] = [
    (UNDO, "Undo", false),
    (REDO, "Redo", false),
    (BRUSH, "Brush", true),
    (ERASER, "Stroke eraser", true),
    (SMALLER, "Smaller", false),
    (LARGER, "Larger", false),
    (COLOR, "Color", false),
    (NEW_RASTER, "New raster", false),
    (PAINT, "Paint", true),
    (PIXEL_ERASE, "Pixel eraser", true),
    (FILL, "Fill", true),
    (SMUDGE, "Smudge", true),
];
const COUNT: usize = BUTTONS.len();
const RAIL_COUNT: usize = 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Metrics {
    button: [i32; 2],
    gap: i32,
    margin: i32,
    min: [i32; 2],
}

impl Metrics {
    fn new(dpi: u32, font_height: i32) -> Self {
        let dpi = dpi.max(96) as i32;
        let ui = |v: i32| (v * dpi + 48) / 96;
        // Text scaling enlarges the message font without changing DPI.
        let text = |v: i32| ui(v).max((v * font_height.abs() + 6) / 12);
        Self {
            button: [text(100), text(40)],
            gap: text(4),
            margin: text(8),
            min: [ui(240), ui(160)],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Plan {
    edge: Dock,
    lines: i32,
    client: [i32; 2],
    viewport: [i32; 2],
    metrics: Metrics,
}

impl Plan {
    fn visible(self) -> usize {
        match self.edge {
            Dock::Hidden => 0,
            Dock::Thumb => RAIL_COUNT,
            Dock::Right | Dock::Bottom => COUNT,
        }
    }
}

fn plan(dock: Dock, client: [i32; 2], m: Metrics) -> Plan {
    let hidden = Plan {
        edge: Dock::Hidden,
        lines: 0,
        client,
        viewport: client,
        metrics: m,
    };
    let [w, h] = client;
    let span = |n: i32, size: i32| 2 * m.margin + n * size + (n - 1) * m.gap;
    let order = match dock {
        Dock::Hidden => return hidden,
        Dock::Thumb => {
            let width = w - span(1, m.button[0]);
            return if width >= m.min[0] && h >= span(RAIL_COUNT as i32, m.button[1]) {
                Plan {
                    edge: dock,
                    lines: 1,
                    viewport: [width, h],
                    ..hidden
                }
            } else {
                hidden
            };
        }
        Dock::Right => [Dock::Right, Dock::Bottom],
        Dock::Bottom => [Dock::Bottom, Dock::Right],
    };
    for edge in order {
        for lines in 1..=2 {
            let across = (COUNT as i32 + lines - 1) / lines;
            let (viewport, length, room) = if edge == Dock::Right {
                (
                    [w - span(lines, m.button[0]), h],
                    span(across, m.button[1]),
                    h,
                )
            } else {
                (
                    [w, h - span(lines, m.button[1])],
                    span(across, m.button[0]),
                    w,
                )
            };
            if viewport[0] >= m.min[0] && viewport[1] >= m.min[1] && room >= length {
                return Plan {
                    edge,
                    lines,
                    client,
                    viewport,
                    metrics: m,
                };
            }
        }
    }
    hidden
}

// `[x, y, width, height]` of button `i`; reading order matches tab order.
fn place(p: &Plan, i: usize) -> [i32; 4] {
    let m = p.metrics;
    let [bw, bh] = m.button;
    let per_line = match p.edge {
        Dock::Hidden => return [0; 4],
        Dock::Thumb => {
            let y = p.client[1] - m.margin - bh - (RAIL_COUNT - 1 - i) as i32 * (bh + m.gap);
            return [p.viewport[0] + m.margin, y, bw, bh];
        }
        Dock::Right => p.lines,
        Dock::Bottom => (COUNT as i32 + p.lines - 1) / p.lines,
    };
    let i = i as i32;
    let x = m.margin + (i % per_line) * (bw + m.gap);
    let y = m.margin + (i / per_line) * (bh + m.gap);
    if p.edge == Dock::Right {
        [p.viewport[0] + x, y, bw, bh]
    } else {
        [x, p.viewport[1] + y, bw, bh]
    }
}

// Tab order: canvas (`None`), then enabled buttons, then back to the canvas.
fn step(enabled: &[bool], from: Option<usize>, back: bool) -> Option<usize> {
    if back {
        (0..from.unwrap_or(enabled.len()))
            .rev()
            .find(|&i| enabled[i])
    } else {
        (from.map_or(0, |i| i + 1)..enabled.len()).find(|&i| enabled[i])
    }
}

// Arrow keys wrap within the panel instead of leaving it.
fn cycle(enabled: &[bool], from: usize, back: bool, stride: usize) -> Option<usize> {
    let n = enabled.len();
    let advance = |delta: usize| {
        if back {
            (from + n - delta) % n
        } else {
            (from + delta) % n
        }
    };
    // A single row and a column with no other enabled button both need a
    // way out. Fall through to the next available control in tab order.
    (stride..n)
        .step_by(stride)
        .chain(1..=n)
        .map(advance)
        .find(|&i| enabled[i])
}

// A disabled window keeps focus but drops keystrokes, so move to a neighbour.
fn relocate(enabled: &[bool], from: usize) -> Option<usize> {
    step(enabled, Some(from), false).or_else(|| step(enabled, Some(from), true))
}

#[derive(Clone, Copy)]
struct State {
    buttons: [HWND; COUNT],
    font: HFONT,
    dpi: u32,
    font_height: i32,
    plan: Option<Plan>,
    enabled: u16,
    checked: u16,
    synced: bool,
}

thread_local! {
    // Copied out before every Win32 call, so re-entrant messages never see a borrow.
    static NAVIGATION: Cell<bool> = const { Cell::new(false) };
    static HOT: Cell<Option<usize>> = const { Cell::new(None) };
    static PANEL: Cell<Option<State>> = const { Cell::new(None) };
}

fn index_of(s: &State, hwnd: HWND) -> Option<usize> {
    if hwnd.is_null() {
        return None;
    }
    s.buttons.iter().position(|&b| b == hwnd)
}

unsafe fn available(s: &State) -> [bool; COUNT] {
    let visible = s.plan.map_or(0, Plan::visible);
    std::array::from_fn(|i| i < visible && IsWindowEnabled(s.buttons[i]) != 0)
}

unsafe fn navigate(hwnd: HWND, s: &State, target: Option<usize>) {
    // Pen and mouse sessions start with focus rectangles hidden.
    SendMessageW(
        hwnd,
        WM_CHANGEUISTATE,
        (UISF_HIDEFOCUS << 16 | UIS_CLEAR) as WPARAM,
        0,
    );
    NAVIGATION.set(true);
    SetFocus(target.map_or(hwnd, |i| s.buttons[i]));
}

unsafe fn message_font(dpi: u32) -> Result<LOGFONTW, String> {
    let mut metrics = NONCLIENTMETRICSW {
        cbSize: size_of::<NONCLIENTMETRICSW>() as u32,
        ..Default::default()
    };
    if SystemParametersInfoForDpi(
        SPI_GETNONCLIENTMETRICS,
        metrics.cbSize,
        std::ptr::from_mut(&mut metrics).cast(),
        0,
        dpi,
    ) == 0
    {
        return Err(format!(
            "Tool panel could not read the system font: {}",
            last_error()
        ));
    }
    Ok(metrics.lfMessageFont)
}

unsafe fn window_dpi(hwnd: HWND) -> Result<u32, String> {
    match GetDpiForWindow(hwnd) {
        0 => Err("Tool panel could not read the window DPI.".into()),
        dpi => Ok(dpi),
    }
}

// A second contact on a BUTTON can steal capture before BN_CLICKED.
unsafe extern "system" fn button_proc(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    _: usize,
) -> LRESULT {
    if matches!(
        msg,
        WM_POINTERDOWN | WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | BM_CLICK
    ) {
        if with_editor(|e| e.in_contact()) || DRAG.get().is_some() {
            return 0;
        }
        if msg == WM_POINTERDOWN {
            let mut point = POINTER_INFO::default();
            if GetPointerInfo(w as u16 as u32, &mut point) == 0
                || (point.pointerType == PT_TOUCH
                    && point.pointerFlags & (POINTER_FLAG_CONFIDENCE | POINTER_FLAG_CANCELED)
                        != POINTER_FLAG_CONFIDENCE)
            {
                return 0;
            }
        }
    } else if msg == WM_NCDESTROY {
        RemoveWindowSubclass(hwnd, Some(button_proc), id);
    }
    DefSubclassProc(hwnd, msg, w, l)
}

pub(super) unsafe fn create(hwnd: HWND) -> Result<(), String> {
    if PANEL.get().is_some() {
        return Err("The tool panel already exists.".into());
    }
    let dpi = window_dpi(hwnd)?;
    let logfont = message_font(dpi)?;
    let font = CreateFontIndirectW(&logfont);
    if font.is_null() {
        return Err("Tool panel could not create its font.".into());
    }
    let instance = GetModuleHandleW(null());
    let mut buttons: [HWND; COUNT] = [null_mut(); COUNT];
    for (i, &(id, label, tool)) in BUTTONS.iter().enumerate() {
        let kind = if tool {
            BS_CHECKBOX | BS_PUSHLIKE
        } else {
            BS_PUSHBUTTON
        };
        let text: Vec<u16> = super::tr(label).encode_utf16().chain([0]).collect();
        let button = CreateWindowExW(
            0,
            w!("BUTTON"),
            text.as_ptr(),
            WS_CHILD | WS_TABSTOP | (kind | BS_MULTILINE) as u32,
            0,
            0,
            0,
            0,
            hwnd,
            id as HMENU,
            instance,
            null(),
        );
        if button.is_null() || SetWindowSubclass(button, Some(button_proc), id, 0) == 0 {
            let error = last_error();
            if !button.is_null() {
                DestroyWindow(button);
            }
            for &b in &buttons[..i] {
                DestroyWindow(b);
            }
            DeleteObject(font);
            return Err(format!(
                "Tool panel could not create the {label} button: {error}"
            ));
        }
        SendMessageW(button, WM_SETFONT, font as WPARAM, 0);
        buttons[i] = button;
    }
    PANEL.set(Some(State {
        buttons,
        font,
        dpi,
        font_height: logfont.lfHeight,
        plan: None,
        enabled: 0,
        checked: 0,
        synced: false,
    }));
    Ok(())
}

pub(super) unsafe fn layout(hwnd: HWND) -> Result<(), String> {
    let Some(mut s) = PANEL.get() else {
        return Ok(());
    };
    let mut rect = RECT::default();
    if GetClientRect(hwnd, &mut rect) == 0 {
        return Err(format!("Tool panel layout failed: {}", last_error()));
    }
    let dpi = window_dpi(hwnd)?;
    let logfont = message_font(dpi)?;
    if (dpi, logfont.lfHeight) != (s.dpi, s.font_height) {
        let font = CreateFontIndirectW(&logfont);
        if font.is_null() {
            return Err("Tool panel could not create its font.".into());
        }
        for &b in &s.buttons {
            SendMessageW(b, WM_SETFONT, font as WPARAM, 1);
        }
        let old = std::mem::replace(&mut s.font, font);
        s.dpi = dpi;
        s.font_height = logfont.lfHeight;
        PANEL.set(Some(s));
        DeleteObject(old);
    }
    let previous = s.plan;
    let p = plan(
        super::dock(),
        [rect.right, rect.bottom],
        Metrics::new(dpi, logfont.lfHeight),
    );
    if previous == Some(p) {
        return Ok(());
    }
    // A system text-size change can move the page between pointer samples.
    if previous.is_some_and(|old| old.viewport != p.viewport) {
        finish_pan(hwnd);
        TOUCH.with_borrow_mut(crate::view::Touch::reset);
        hover(hwnd, None);
        with_editor(Editor::cancel);
        if GetCapture() == hwnd {
            ReleaseCapture();
        }
    }
    // Stored first so `viewport` agrees with the buttons during re-entrant messages.
    HOT.set(None);
    s.plan = Some(p);
    PANEL.set(Some(s));
    if index_of(&s, GetFocus()).is_some_and(|i| i >= p.visible()) {
        SetFocus(hwnd);
    }
    for &b in &s.buttons[p.visible()..] {
        ShowWindow(b, SW_HIDE);
    }
    for (i, &b) in s.buttons[..p.visible()].iter().enumerate() {
        let [x, y, w, h] = place(&p, i);
        if SetWindowPos(
            b,
            null_mut(),
            x,
            y,
            w,
            h,
            SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW,
        ) == 0
        {
            let error = last_error();
            if index_of(&s, GetFocus()).is_some() {
                SetFocus(hwnd);
            }
            for &child in &s.buttons {
                ShowWindow(child, SW_HIDE);
            }
            // Forces a full retry on the next layout call.
            s.plan = None;
            PANEL.set(Some(s));
            return Err(format!("Tool panel layout failed: {error}"));
        }
    }
    // A dock change without a resize still moves the viewport edge.
    InvalidateRect(hwnd, null(), 0);
    Ok(())
}

pub(super) fn viewport(width: i32, height: i32) -> [i32; 2] {
    let Some(s) = PANEL.get() else {
        return [width, height];
    };
    match s.plan {
        Some(p) if p.client == [width, height] => p.viewport,
        _ => {
            plan(
                super::dock(),
                [width, height],
                Metrics::new(s.dpi, s.font_height),
            )
            .viewport
        }
    }
}

pub(super) unsafe fn update(hwnd: HWND) {
    let Some(mut s) = PANEL.get() else {
        return;
    };
    let (enabled, checked) = with_editor(|e| {
        let size = e.drawing.brush().1;
        let raster = e.paint_target().is_some();
        let idle = !e.in_contact();
        // The lasso overrides the tool, matching the Tools menu checks.
        let tool = e.lasso_outline().is_none().then_some(e.tool);
        let mut enabled = 0u16;
        let mut checked = 0u16;
        for (i, &(id, _, _)) in BUTTONS.iter().enumerate() {
            let (on, active) = match id {
                UNDO => (e.drawing.can_undo(), false),
                REDO => (e.drawing.can_redo(), false),
                SMALLER => (size > 1., false),
                LARGER => (size < 64., false),
                NEW_RASTER => (idle, false),
                BRUSH => (true, tool == Some(Tool::Brush)),
                ERASER => (true, tool == Some(Tool::StrokeEraser)),
                PAINT => (raster, tool == Some(Tool::Paint)),
                PIXEL_ERASE => (raster, tool == Some(Tool::PixelEraser)),
                FILL => (raster, tool == Some(Tool::Fill)),
                SMUDGE => (raster, tool == Some(Tool::Smudge)),
                _ => (true, false),
            };
            enabled |= u16::from(on) << i;
            checked |= u16::from(active) << i;
        }
        (enabled, checked)
    });
    if HOT.get().is_some_and(|i| enabled & (1 << i) == 0) {
        HOT.set(None);
    }
    let old = s;
    s.enabled = enabled;
    s.checked = checked;
    s.synced = true;
    PANEL.set(Some(s));
    // Disabling the focused window clears focus, so remember it first.
    let focused = index_of(&s, GetFocus());
    for (i, &b) in s.buttons.iter().enumerate() {
        let bit = 1u16 << i;
        // Skipping unchanged buttons avoids repaint flicker on every refresh.
        if !old.synced || (old.enabled ^ enabled) & bit != 0 {
            EnableWindow(b, i32::from(enabled & bit != 0));
        }
        if !old.synced || (old.checked ^ checked) & bit != 0 {
            SendMessageW(b, BM_SETCHECK, usize::from(checked & bit != 0), 0);
        }
    }
    if let Some(i) = focused.filter(|&i| enabled & (1 << i) == 0) {
        SetFocus(relocate(&available(&s), i).map_or(hwnd, |j| s.buttons[j]));
    }
}

fn outline(plan: &Plan, i: usize) -> RECT {
    let [x, y, width, height] = place(plan, i);
    let stroke = plan.metrics.gap / 2;
    RECT {
        left: x - stroke,
        top: y - stroke,
        right: x + width + stroke,
        bottom: y + height + stroke,
    }
}

// Classic BUTTON controls have no hot state. Keep the highlight outside
// their native content so Windows still paints focus, check and press.
pub(super) unsafe fn highlight(dc: HDC) {
    if let (Some(plan), Some(i)) = (PANEL.get().and_then(|s| s.plan), HOT.get()) {
        FillRect(dc, &outline(&plan, i), GetSysColorBrush(COLOR_HIGHLIGHT));
    }
}

pub(super) unsafe fn focus_cue(hwnd: HWND, dc: HDC, rect: RECT) {
    if NAVIGATION.get() && GetFocus() == hwnd && rect.right > 6 && rect.bottom > 6 {
        let mut cue = rect;
        InflateRect(&mut cue, -2, -2);
        DrawFocusRect(dc, &cue);
    }
}

unsafe fn track(hwnd: HWND, msg: &MSG) {
    let Some(s) = PANEL.get() else {
        return;
    };
    let Some(plan) = s.plan.filter(|p| p.edge != Dock::Hidden) else {
        return;
    };
    let index = index_of(&s, msg.hwnd);
    let previous = HOT.get();
    if msg.message == WM_MOUSELEAVE && index != previous {
        return;
    }
    let next = index.filter(|&i| {
        i < plan.visible() && msg.message == WM_MOUSEMOVE && s.enabled & (1 << i) != 0
    });
    if previous == next {
        return;
    }
    if next.is_some() {
        let mut request = TRACKMOUSEEVENT {
            cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
            dwFlags: TME_LEAVE,
            hwndTrack: msg.hwnd,
            dwHoverTime: 0,
        };
        if TrackMouseEvent(&mut request) == 0 {
            return;
        }
    }
    HOT.set(next);
    for i in previous.into_iter().chain(next) {
        InvalidateRect(hwnd, &outline(&plan, i), 0);
    }
}

pub(super) unsafe fn pretranslate(hwnd: HWND, msg: &MSG) -> bool {
    if matches!(
        msg.message,
        WM_POINTERDOWN | WM_LBUTTONDOWN | WM_MBUTTONDOWN
    ) && NAVIGATION.replace(false)
    {
        InvalidateRect(hwnd, null(), 0);
    }
    if matches!(msg.message, WM_MOUSEMOVE | WM_MOUSELEAVE) {
        track(hwnd, msg);
        return false;
    }
    if !matches!(msg.message, WM_KEYDOWN | WM_CHAR) {
        return false;
    }
    let Some(s) = PANEL.get() else {
        return false;
    };
    let from = index_of(&s, msg.hwnd);
    if from.is_none() && msg.hwnd != hwnd {
        return false;
    }
    let key = msg.wParam as u16;
    let held = |vk: VIRTUAL_KEY| GetKeyState(i32::from(vk)) < 0;
    if msg.message == WM_KEYDOWN && key == VK_TAB && !held(VK_CONTROL) && !held(VK_MENU) {
        if with_editor(|e| e.in_contact()) || DRAG.get().is_some() {
            return true;
        }
        let target = step(&available(&s), from, held(VK_SHIFT));
        if from.is_none() && target.is_none() {
            return false;
        }
        navigate(hwnd, &s, target);
        return true;
    }
    let Some(i) = from else {
        return false;
    };
    if msg.message == WM_CHAR {
        // Space belongs to the button; other characters only arrive here
        // because the relay below translated their key for host shortcuts.
        if key == u16::from(b' ') {
            return false;
        }
        SendMessageW(hwnd, WM_CHAR, msg.wParam, msg.lParam);
        return true;
    }
    let plain = !held(VK_CONTROL) && !held(VK_SHIFT) && !held(VK_MENU);
    match key {
        VK_ESCAPE => {
            navigate(hwnd, &s, None);
        }
        VK_RETURN => {
            // Auto-repeat must not fire Smaller, Undo and similar commands repeatedly.
            if msg.lParam & (1 << 30) == 0 && IsWindowEnabled(s.buttons[i]) != 0 {
                SendMessageW(
                    hwnd,
                    WM_COMMAND,
                    BUTTONS[i].0 | (BN_CLICKED as usize) << 16,
                    s.buttons[i] as LPARAM,
                );
            }
        }
        VK_SPACE => return false,
        VK_LEFT | VK_UP | VK_RIGHT | VK_DOWN if plain => {
            let columns = match s.plan {
                Some(Plan {
                    edge: Dock::Bottom,
                    lines,
                    ..
                }) => COUNT / lines as usize,
                Some(Plan {
                    edge: Dock::Right,
                    lines,
                    ..
                }) => lines as usize,
                _ => 1,
            };
            let stride = if matches!(key, VK_UP | VK_DOWN) {
                columns
            } else {
                1
            };
            navigate(
                hwnd,
                &s,
                cycle(&available(&s), i, matches!(key, VK_LEFT | VK_UP), stride),
            );
        }
        _ => {
            TranslateMessage(msg);
            SendMessageW(hwnd, WM_KEYDOWN, msg.wParam, msg.lParam);
        }
    }
    true
}

pub(super) unsafe fn destroy(hwnd: HWND) {
    let Some(s) = PANEL.take() else {
        return;
    };
    if index_of(&s, GetFocus()).is_some() {
        SetFocus(hwnd);
    }
    for &b in &s.buttons {
        DestroyWindow(b);
    }
    DeleteObject(s.font);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn standard() -> Metrics {
        Metrics::new(96, -12)
    }

    #[test]
    fn metrics_follow_dpi_and_text_scale() {
        let m = standard();
        assert_eq!(
            (m.button, m.gap, m.margin, m.min),
            ([100, 40], 4, 8, [240, 160])
        );
        let m = Metrics::new(144, -18);
        assert_eq!((m.button, m.min), ([150, 60], [360, 240]));
        assert_eq!(Metrics::new(120, -15).button, [125, 50]);
        // 150% text at 96 DPI grows buttons but not the minimum drawing area.
        let m = Metrics::new(96, -18);
        assert_eq!((m.button, m.min), ([150, 60], [240, 160]));
        // A font smaller than the default never shrinks touch targets.
        assert_eq!(Metrics::new(96, -9).button, [100, 40]);
    }

    #[test]
    fn hidden_dock_keeps_the_exact_client_viewport() {
        for client in [[1100, 850], [0, 0], [10, 5], [-1, 3]] {
            let p = plan(Dock::Hidden, client, standard());
            assert_eq!((p.edge, p.viewport), (Dock::Hidden, client));
        }
    }

    #[test]
    fn panel_adapts_lines_then_edge_then_hides() {
        let m = standard();
        let check = |dock, client, edge, lines, viewport| {
            let p = plan(dock, client, m);
            assert_eq!(
                (p.edge, p.lines, p.viewport),
                (edge, lines, viewport),
                "{client:?}"
            );
        };
        check(Dock::Right, [1100, 850], Dock::Right, 1, [984, 850]);
        check(Dock::Right, [800, 400], Dock::Right, 2, [580, 400]);
        check(Dock::Right, [1300, 270], Dock::Bottom, 1, [1300, 214]);
        check(Dock::Bottom, [1400, 800], Dock::Bottom, 1, [1400, 744]);
        check(Dock::Bottom, [700, 500], Dock::Bottom, 2, [700, 400]);
        check(Dock::Bottom, [500, 900], Dock::Right, 1, [384, 900]);
        check(Dock::Right, [356, 540], Dock::Right, 1, [240, 540]);
        check(Dock::Right, [355, 540], Dock::Hidden, 0, [355, 540]);
        for dock in [Dock::Right, Dock::Bottom] {
            check(dock, [400, 300], Dock::Hidden, 0, [400, 300]);
            check(dock, [0, 0], Dock::Hidden, 0, [0, 0]);
        }
    }

    #[test]
    fn thumb_rail_is_reachable_from_the_lower_right() {
        let m = standard();
        let p = plan(Dock::Thumb, [400, 300], m);
        assert_eq!(p.viewport, [284, 300]);
        assert_eq!(
            BUTTONS[..p.visible()]
                .iter()
                .map(|b| b.0)
                .collect::<Vec<_>>(),
            [UNDO, REDO, BRUSH, ERASER, SMALLER, LARGER]
        );
        assert_eq!(place(&p, 0), [292, 32, 100, 40]);
        assert_eq!(place(&p, 5), [292, 252, 100, 40]);
        assert_eq!(plan(Dock::Thumb, [356, 276], m).edge, Dock::Thumb);
        for client in [[355, 276], [356, 275]] {
            assert_eq!(plan(Dock::Thumb, client, m).visible(), 0);
        }
    }

    #[test]
    fn panel_never_overlaps_or_starves_the_viewport() {
        for (dpi, font) in [
            (96, -12),
            (120, -15),
            (144, -18),
            (192, -24),
            (96, -18),
            (288, -36),
        ] {
            let m = Metrics::new(dpi, font);
            for dock in [Dock::Right, Dock::Bottom, Dock::Thumb] {
                for w in (0..=2600).step_by(37) {
                    for h in (0..=1800).step_by(29) {
                        let p = plan(dock, [w, h], m);
                        if p.edge == Dock::Hidden {
                            assert_eq!(p.viewport, [w, h]);
                            continue;
                        }
                        assert!(p.viewport[0] >= m.min[0] && p.viewport[1] >= m.min[1]);
                        assert_eq!(
                            p.visible(),
                            if dock == Dock::Thumb {
                                RAIL_COUNT
                            } else {
                                COUNT
                            }
                        );
                        let rects: Vec<_> = (0..p.visible()).map(|i| place(&p, i)).collect();
                        for (i, &[x, y, bw, bh]) in rects.iter().enumerate() {
                            assert!([bw, bh] == m.button);
                            assert!(x >= 0 && y >= 0 && x + bw <= w && y + bh <= h);
                            assert!(x >= p.viewport[0] || y >= p.viewport[1]);
                            for &[x2, y2, _, _] in &rects[i + 1..] {
                                assert!(x + bw <= x2 || y + bh <= y2 || x2 + bw <= x);
                            }
                        }
                        // Tab order equals reading order.
                        for pair in rects.windows(2) {
                            let ([x1, y1, ..], [x2, y2, ..]) = (pair[0], pair[1]);
                            assert!(y2 > y1 || (y2 == y1 && x2 > x1));
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn tab_cycles_canvas_and_enabled_buttons() {
        let enabled = [true, false, true];
        assert_eq!(step(&enabled, None, false), Some(0));
        assert_eq!(step(&enabled, Some(0), false), Some(2));
        assert_eq!(step(&enabled, Some(2), false), None);
        assert_eq!(step(&enabled, None, true), Some(2));
        assert_eq!(step(&enabled, Some(2), true), Some(0));
        assert_eq!(step(&enabled, Some(0), true), None);
        assert_eq!(step(&[false; 3], None, false), None);
        assert_eq!(step(&[false; 3], None, true), None);
    }

    #[test]
    fn arrows_wrap_inside_the_panel() {
        assert_eq!(cycle(&[true; 12], 2, false, 2), Some(4));
        assert_eq!(cycle(&[true; 12], 3, true, 6), Some(9));
        assert_eq!(cycle(&[true, false, true, true], 3, true, 2), Some(2));
        let enabled = [true, false, true];
        assert_eq!(cycle(&enabled, 2, false, 1), Some(0));
        assert_eq!(cycle(&enabled, 0, true, 1), Some(2));
        assert_eq!(cycle(&[false, true, false], 1, false, 1), Some(1));
        assert_eq!(cycle(&[false; 3], 1, true, 1), None);
    }

    #[test]
    fn focus_leaves_newly_disabled_buttons() {
        assert_eq!(relocate(&[true, false, false, true], 1), Some(3));
        assert_eq!(relocate(&[true, false, false], 2), Some(0));
        assert_eq!(relocate(&[false; 3], 1), None);
    }

    #[test]
    fn buttons_use_unique_command_ids_and_mark_only_tools_checkable() {
        let mut ids: Vec<usize> = BUTTONS.iter().map(|b| b.0).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), COUNT);
        assert!(ids.len() <= 16 && !ids.contains(&0));
        for (id, label, tool) in BUTTONS {
            assert_eq!(
                tool,
                matches!(id, BRUSH | ERASER | PAINT | PIXEL_ERASE | FILL | SMUDGE),
                "{label}"
            );
            assert!(!label.is_empty() && !label.contains('&'));
        }
    }
}
