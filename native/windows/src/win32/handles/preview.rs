use super::*;
use crate::curve::{Drag, Preview, View};
use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass};

#[derive(Default)]
pub(super) struct Canvas {
    pub selected: usize,
    pub(super) hover: Option<usize>,
    drag: Option<Drag>,
    target: Option<Preview>,
}

fn points(d: &Draft) -> [[f64; 2]; 3] {
    POINTS.map(|(_, k, ..)| d.handles.point(k))
}

fn fit(d: &Draft, size: [i32; 2], dpi: u32) -> Result<View, String> {
    let [c1, c2, end] = points(d);
    Ok(View::fit(size, dpi, [d.handles.start()?, c1, c2, end]))
}

fn label(i: usize, [x, y]: [f64; 2]) -> String {
    trf(
        "{0} · Layer x {1}, y {2}",
        &[tr(POINTS[i].2), &num(x), &num(y)],
    )
}

pub(super) unsafe fn cancel(hwnd: HWND) -> bool {
    if with(hwnd, |d| {
        d.canvas.target = None;
        d.canvas.drag.take().is_some()
    }) != Some(true)
    {
        return false;
    }
    let child = GetDlgItem(hwnd, CURVE);
    if GetCapture() == child {
        ReleaseCapture();
    }
    InvalidateRect(child, null(), 0);
    if let Err(error) = set_text(hwnd, STATUS, "") {
        report(hwnd, &error);
    }
    true
}

pub(super) unsafe extern "system" fn arrows(
    child: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    dialog: usize,
) -> LRESULT {
    let hwnd = dialog as HWND;
    match msg {
        WM_NCDESTROY => {
            RemoveWindowSubclass(child, Some(arrows), id);
        }
        WM_KILLFOCUS => {
            cancel(hwnd);
        }
        WM_GETDLGCODE => return DefSubclassProc(child, msg, w, l) | DLGC_WANTARROWS as isize,
        WM_KEYDOWN if GetKeyState(i32::from(VK_CONTROL)) >= 0 => {
            let (dx, dy) = match w as u16 {
                VK_LEFT => (-1., 0.),
                VK_RIGHT => (1., 0.),
                VK_UP => (0., -1.),
                VK_DOWN => (0., 1.),
                _ => return DefSubclassProc(child, msg, w, l),
            };
            if cancel(hwnd) {
                return 0;
            }
            let i = (id as i32 - CONTROL1) as usize;
            let handle = POINTS[i].1;
            let result = with(hwnd, |d| {
                let [x, y] = d.handles.point(handle);
                d.handles.set(handle, x + dx, y + dy)?;
                Ok::<_, String>(label(i, d.handles.point(handle)))
            });
            if let Some(Err(e)) = result.map(|r| {
                r.and_then(|s| {
                    sync(hwnd)?;
                    set_text(hwnd, STATUS, &s)
                })
            }) {
                if let Err(error) = set_text(hwnd, STATUS, tr(&e)) {
                    report(hwnd, &error);
                }
            }
            return 0;
        }
        _ => {}
    }
    DefSubclassProc(child, msg, w, l)
}

unsafe fn motion(hwnd: HWND, child: HWND, msg: u32, at: [i32; 2]) -> Result<(), String> {
    let mut rect = RECT::default();
    if GetClientRect(child, &mut rect) == 0 {
        return Err(last_error());
    }
    if let Some(drag) = with(hwnd, |d| d.canvas.drag).flatten() {
        if GetCapture() != child {
            cancel(hwnd);
            return Ok(());
        }
        let target = with(hwnd, |d| drag.preview(&d.handles, at)).ok_or(tr(UNAVAILABLE))?;
        let update = if msg == WM_LBUTTONUP {
            cancel(hwnd);
            let Some(point) = target? else {
                return Ok(());
            };
            let [x, y] = point.point;
            with(hwnd, |d| d.handles.set(drag.handle, x, y)).ok_or(tr(UNAVAILABLE))??;
            sync(hwnd)?;
            label(drag.handle as usize, point.point)
        } else {
            with(hwnd, |d| {
                d.canvas.target = target.as_ref().ok().copied().flatten()
            });
            match target {
                Ok(Some(point)) => label(drag.handle as usize, point.point),
                Ok(None) => String::new(),
                Err(e) => tr(&e).to_string(),
            }
        };
        set_text(hwnd, STATUS, &update)?;
        InvalidateRect(child, null(), 0);
        return Ok(());
    }
    let dpi = GetDpiForWindow(child);
    let Some((view, hit)) = with(hwnd, |d| {
        let v = fit(d, [rect.right, rect.bottom], dpi).ok()?;
        Some((v, v.hit(points(d), d.canvas.selected, at)))
    })
    .flatten() else {
        return Ok(());
    };
    if matches!(msg, WM_LBUTTONDOWN | WM_LBUTTONDBLCLK) {
        let Some(i) = hit else { return Ok(()) };
        let target = GetDlgItem(hwnd, POINTS[i].0);
        SendMessageW(hwnd, WM_NEXTDLGCTL, target as WPARAM, 1);
        SetCapture(child);
        if GetCapture() != child {
            return Err(tr(UNAVAILABLE).into());
        }
        let mut settings = options(hwnd);
        settings.zoom = view.zoom;
        settings.threshold = 6.;
        with(hwnd, |d| {
            d.canvas.hover = None;
            d.canvas.selected = i;
            d.canvas.drag = Some(Drag {
                handle: POINTS[i].1,
                view,
                down: at,
                options: settings,
            });
        });
        InvalidateRect(child, null(), 0);
    } else if with(hwnd, |d| std::mem::replace(&mut d.canvas.hover, hit) != hit) == Some(true) {
        if hit.is_some() {
            let mut track = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: child,
                dwHoverTime: 0,
            };
            TrackMouseEvent(&mut track);
        }
        InvalidateRect(child, null(), 0);
    }
    Ok(())
}

pub(super) unsafe extern "system" fn pointer(
    child: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    dialog: usize,
) -> LRESULT {
    let hwnd = dialog as HWND;
    match msg {
        WM_NCDESTROY => {
            RemoveWindowSubclass(child, Some(pointer), id);
        }
        WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_LBUTTONUP => {
            let at = [l as i16 as i32, (l >> 16) as i16 as i32];
            if let Err(error) = motion(hwnd, child, msg, at) {
                cancel(hwnd);
                report(hwnd, &error);
            }
            return 0;
        }
        WM_MOUSELEAVE => {
            with(hwnd, |d| d.canvas.hover = None);
            InvalidateRect(child, null(), 0);
        }
        WM_CAPTURECHANGED | WM_CANCELMODE | WM_SIZE => {
            cancel(hwnd);
        }
        _ => {}
    }
    DefSubclassProc(child, msg, w, l)
}

pub(super) unsafe fn draw(hwnd: HWND, item: &DRAWITEMSTRUCT) {
    let mut rect = item.rcItem;
    let dc = item.hDC;
    FillRect(dc, &rect, GetSysColorBrush(COLOR_WINDOW));
    let dpi = GetDpiForWindow(item.hwndItem);
    let size = [rect.right, rect.bottom];
    let Some(Some((view, start, mut nodes, selected, hover, target, grid))) = with(hwnd, |d| {
        Some((
            fit(d, size, dpi).ok()?,
            d.handles.start().ok()?,
            points(d),
            d.canvas.selected,
            d.canvas.hover,
            d.canvas.target,
            d.handles.grid_origin().ok(),
        ))
    }) else {
        DrawTextW(
            dc,
            wide(tr("Start unavailable. Use the point buttons.")).as_ptr(),
            -1,
            &mut rect,
            DT_SINGLELINE | DT_CENTER | DT_VCENTER,
        );
        return;
    };
    let saved = SaveDC(dc);
    if saved == 0 {
        return;
    }
    SelectObject(dc, GetStockObject(DC_PEN));
    SelectObject(dc, GetStockObject(DC_BRUSH));
    let ink = GetSysColor(COLOR_WINDOWTEXT);
    let accent = GetSysColor(COLOR_HIGHLIGHT);
    let paper = GetSysColor(COLOR_WINDOW);
    let line = |axis: usize, at: i32| {
        let mut a = POINT::default();
        let mut b = POINT {
            x: size[0],
            y: size[1],
        };
        if axis == 0 {
            a.x = at;
            b.x = at;
        } else {
            a.y = at;
            b.y = at;
        }
        Polyline(dc, [a, b].as_ptr(), 2);
    };
    let settings = options(hwnd);
    for (guides, enabled) in [(false, settings.artboard), (true, settings.guides)] {
        if !enabled {
            continue;
        }
        if let Some(Ok(lines)) = with(hwnd, |d| d.handles.snap_lines(guides)) {
            SetDCPenColor(dc, GetSysColor(COLOR_3DSHADOW));
            for (axis, values) in lines.iter().enumerate() {
                let mut painted = vec![false; size[axis] as usize];
                for &v in values {
                    let pixel = view.screen([v, v])[axis];
                    if (0..size[axis]).contains(&pixel) && !painted[pixel as usize] {
                        line(axis, pixel);
                        painted[pixel as usize] = true;
                    }
                }
            }
        }
    }
    if settings.grid {
        if let Some(origin) = grid {
            SetDCPenColor(dc, GetSysColor(COLOR_BTNFACE));
            let step = view.zoom * 8.;
            // Keep coarse grids aligned without iterating through subpixel cells.
            if step >= 4. {
                for (axis, first) in view.screen(origin).into_iter().enumerate() {
                    let mut at = f64::from(first).rem_euclid(step);
                    while at < f64::from(size[axis]) {
                        line(axis, at.round() as i32);
                        at += step;
                    }
                }
            }
        }
    }
    if let Some(p) = target {
        nodes[selected] = p.point;
        SetDCPenColor(dc, accent);
        for (axis, guide) in p.lines.into_iter().enumerate() {
            if guide.is_some() {
                line(axis, view.screen(p.point)[axis]);
            }
        }
    }
    let project = |p| {
        let [x, y] = view.screen(p);
        POINT { x, y }
    };
    let [c1, c2, end] = nodes.map(project);
    let start = project(start);
    SetDCPenColor(dc, GetSysColor(COLOR_GRAYTEXT));
    Polyline(dc, [start, c1].as_ptr(), 2);
    Polyline(dc, [c2, end].as_ptr(), 2);
    let pen = CreatePen(PS_SOLID, (view.radius / 4).max(1), ink);
    let old = SelectObject(dc, pen);
    PolyBezier(dc, [start, c1, c2, end].as_ptr(), 4);
    SelectObject(dc, old);
    DeleteObject(pen);
    SetDCPenColor(dc, ink);
    SetDCBrushColor(dc, paper);
    let marker = (view.radius / 3).max(1);
    Rectangle(
        dc,
        start.x - marker,
        start.y - marker,
        start.x + marker + 1,
        start.y + marker + 1,
    );
    SetBkMode(dc, TRANSPARENT as i32);
    SelectObject(dc, SendMessageW(item.hwndItem, WM_GETFONT, 0, 0) as HGDIOBJ);
    let mut order = [0, 1, 2];
    order.sort_by_key(|&i| (hover == Some(i), i == selected));
    for i in order {
        let [x, y] = view.screen(nodes[i]);
        let r = view.radius;
        let active = selected == i || hover == Some(i);
        if hover == Some(i) || (target.is_some() && i == selected) {
            SetDCPenColor(dc, accent);
            SetDCBrushColor(dc, paper);
            let halo = r + marker;
            Ellipse(dc, x - halo, y - halo, x + halo + 1, y + halo + 1);
        }
        SetDCPenColor(dc, if active { accent } else { ink });
        SetDCBrushColor(dc, if active { accent } else { paper });
        SetTextColor(
            dc,
            if active {
                GetSysColor(COLOR_HIGHLIGHTTEXT)
            } else {
                ink
            },
        );
        Ellipse(dc, x - r, y - r, x + r + 1, y + r + 1);
        let mut area = RECT {
            left: x - r,
            top: y - r,
            right: x + r,
            bottom: y + r,
        };
        DrawTextW(
            dc,
            [w!("1"), w!("2"), w!("A")][i],
            1,
            &mut area,
            DT_SINGLELINE | DT_CENTER | DT_VCENTER,
        );
    }
    RestoreDC(dc, saved);
}
