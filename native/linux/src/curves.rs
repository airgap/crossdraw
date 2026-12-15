use super::*;
use crossdraw_engine::{CubicHandles, CubicSegmentInfo, Handle, SnapOptions, list_cubic_segments};
use gravitas_ui::widgets::{MenuItem, menu};

const HANDLES: [Handle; 3] = [Handle::Control1, Handle::Control2, Handle::Anchor];

#[derive(Clone, Copy, PartialEq)]
enum Snap {
    Free,
    Pixel,
    Grid,
    Guides,
    Board,
}

impl Snap {
    fn name(self) -> &'static str {
        match self {
            Self::Free => tr!("Off"),
            Self::Pixel => tr!("Pixels"),
            Self::Grid => tr!("Grid 10 px"),
            Self::Guides => tr!("Guides"),
            Self::Board => tr!("Board edges & center"),
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
struct View {
    center: [f64; 2],
    zoom: f64,
    size: Size,
}

impl View {
    fn fit(points: [[f64; 2]; 4], size: Size) -> Self {
        let bounds = |axis: usize| {
            let values = points.iter().map(|p| p[axis]);
            let lo = values.clone().fold(f64::INFINITY, f64::min);
            let hi = values.fold(f64::NEG_INFINITY, f64::max);
            ((lo + hi) * 0.5, (hi - lo).max(20.))
        };
        let (x, w) = bounds(0);
        let (y, h) = bounds(1);
        let zoom = (f64::from((size.w - 48.).max(1.)) / w)
            .min(f64::from((size.h - 48.).max(1.)) / h)
            .min(32.);
        Self {
            center: [x, y],
            zoom,
            size,
        }
    }
    fn screen(self, [x, y]: [f64; 2]) -> Point {
        Point {
            x: self.size.w / 2. + ((x - self.center[0]) * self.zoom) as f32,
            y: self.size.h / 2. + ((y - self.center[1]) * self.zoom) as f32,
        }
    }
    fn contains(self, p: Point) -> bool {
        p.x >= 0. && p.y >= 0. && p.x < self.size.w && p.y < self.size.h
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Drag {
    source: Input,
    at: Point,
    preview: [f64; 2],
    snapped: [bool; 2],
    view: View,
}

pub(super) struct Session {
    source: Vec<u8>,
    segments: Vec<CubicSegmentInfo>,
    index: Signal<usize>,
    copy: RefCell<CubicHandles>,
    selected: Signal<Handle>,
    snap: Signal<Snap>,
    guides: RefCell<[Vec<f64>; 2]>,
    coords: [Signal<String>; 2],
    revision: Signal<u64>,
    bounds: Signal<[[f64; 2]; 4]>,
    drag: Signal<Option<Drag>>,
    view: Cell<View>,
    focus: Signal<bool>,
    confirm: Signal<bool>,
    message: Signal<String>,
}

impl PartialEq for Session {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self, other)
    }
}

fn open(source: &[u8], s: &CubicSegmentInfo) -> Result<CubicHandles, String> {
    CubicHandles::open(source, &s.board_id, &s.layer_id, &s.path_id, s.segment)
}

fn points(copy: &CubicHandles) -> Result<[[f64; 2]; 4], String> {
    let [a, b, c] = HANDLES.map(|h| copy.point(h));
    Ok([copy.start()?, a, b, c])
}

impl Session {
    fn modified(&self) -> bool {
        self.revision.get();
        self.copy.borrow().is_modified()
    }
    fn pending(&self) -> bool {
        self.revision.get();
        let xy = self.copy.borrow().point(self.selected.get());
        self.coords
            .iter()
            .zip(xy)
            .any(|(v, n)| v.get() != n.to_string())
    }
    pub(super) fn can_write(&self, action: FileAction) -> bool {
        self.drag.get().is_none()
            && (action == FileAction::SplitCurve || self.modified())
            && !self.pending()
    }
    fn reset(&self) {
        let xy = self.copy.borrow().point(self.selected.peek());
        for (field, v) in self.coords.iter().zip(xy) {
            field.set(v.to_string())
        }
        self.confirm.set(false);
        self.focus.set(false);
        self.focus.set(true);
        self.message.set(if self.modified() {
            tr!("Save a copy to keep this curve. No draft recovery.").into()
        } else {
            tr!("Drag a point or use 1–3 and the arrow keys. Layer coordinates.").into()
        });
    }
    fn ready(&self) -> bool {
        if self.drag.peek().is_some() {
            return false;
        }
        if self.pending() {
            self.message
                .set(tr!("Apply or reset the coordinates first.").into());
            return false;
        }
        true
    }
    fn choose(&self, h: Handle) {
        if self.ready() {
            self.selected.set(h);
            self.reset()
        }
    }
    fn fit(&self) {
        self.bounds
            .set(points(&self.copy.borrow()).expect("validated curve start"));
    }
    fn step(&self, forward: bool) {
        if !self.ready() {
            return;
        }
        if self.modified() {
            self.message
                .set(tr!("Save a copy or undo the changes before switching curves.").into());
            return;
        }
        let n = self.index.peek();
        let i = if forward { n + 1 } else { n.saturating_sub(1) };
        if n == i || i >= self.segments.len() {
            return;
        }
        let next = open(&self.source, &self.segments[i]).and_then(|c| Ok((points(&c)?, c)));
        match next {
            Ok((path, c)) => {
                self.copy.replace(c);
                self.set_snap(Snap::Free);
                self.index.set(i);
                self.selected.set(Handle::Control1);
                self.bounds.set(path);
                self.revision.update(|v| v + 1);
                self.reset()
            }
            Err(e) => self.message.set(e),
        }
    }
    fn set_snap(&self, snap: Snap) {
        let lines = match snap {
            Snap::Free => Ok(Default::default()),
            Snap::Grid | Snap::Pixel => {
                self.copy.borrow().grid_origin().map(|_| Default::default())
            }
            Snap::Guides | Snap::Board => self.copy.borrow().snap_lines(snap == Snap::Guides),
        };
        match lines {
            Ok(lines) => {
                self.guides.replace(lines);
                self.snap.set(snap);
                self.message
                    .set(tr!("Snapping applies only to drags.").into());
            }
            Err(msg) => self.message.set(locale::edit_error(&msg).into()),
        }
        self.focus.set(false);
        self.focus.set(true);
    }
    fn options(&self) -> SnapOptions {
        let snap = self.snap.peek();
        SnapOptions {
            enabled: snap != Snap::Free,
            guides: snap == Snap::Guides,
            grid: snap == Snap::Grid,
            show_grid: snap == Snap::Grid,
            artboard: snap == Snap::Board,
            pixel: snap == Snap::Pixel,
            grid_size: 10.,
            threshold: 8.,
            zoom: self.view.get().zoom,
        }
    }
    fn update(&self, result: Result<bool, String>) {
        match result {
            Err(msg) => self.message.set(locale::edit_error(&msg).into()),
            Ok(changed) => {
                if changed {
                    self.revision.update(|v| v + 1);
                    let v = self.view.get();
                    if points(&self.copy.borrow())
                        .expect("validated curve start")
                        .iter()
                        .any(|p| !v.contains(v.screen(*p)))
                    {
                        self.fit()
                    }
                }
                self.reset()
            }
        }
    }
    fn history(&self, redo: bool) {
        if !self.ready() {
            return;
        }
        let h = {
            let mut c = self.copy.borrow_mut();
            let before = HANDLES.map(|h| c.point(h));
            if redo {
                c.redo()
            } else {
                c.undo()
            };
            HANDLES
                .into_iter()
                .find(|&h| before[h as usize] != c.point(h))
        };
        if let Some(h) = h {
            self.selected.set(h);
            self.update(Ok(true))
        }
    }
    fn apply(&self) {
        if self.drag.peek().is_some() {
            return;
        }
        let [Some(x), Some(y)] = self
            .coords
            .each_ref()
            .map(|v| v.peek().trim().replace(',', ".").parse::<f64>().ok())
        else {
            self.message
                .set(tr!("Enter numeric X and Y coordinates.").into());
            return;
        };
        let result = self.copy.borrow_mut().set(self.selected.peek(), x, y);
        self.update(result);
    }
    fn nudge(&self, key: NamedKey, large: bool) {
        if !self.ready() {
            return;
        }
        let h = self.selected.peek();
        let [mut x, mut y] = self.copy.borrow().point(h);
        let step = if large { 10. } else { 1. };
        match key {
            NamedKey::Left => x -= step,
            NamedKey::Right => x += step,
            NamedKey::Up => y -= step,
            NamedKey::Down => y += step,
            _ => return,
        }
        // Arrow nudges allow a precise adjustment after snapping.
        let result = self.copy.borrow_mut().set(h, x, y);
        self.update(result);
    }
    fn hit(&self, p: Point) -> Option<Handle> {
        let c = self.copy.borrow();
        let view = self.view.get();
        let mut best = 12.;
        let mut hit = None;
        for h in HANDLES {
            let pos = view.screen(c.point(h));
            let d = (p.x - pos.x).hypot(p.y - pos.y);
            if d < best || (d == best && h == self.selected.peek()) {
                best = d;
                hit = Some(h);
            }
        }
        hit
    }
    pub(super) fn sample(&self, source: Input, p: Point, start: bool) {
        let view = self.view.get();
        if start {
            if view.size.w <= 48.
                || view.size.h <= 48.
                || matches!(source, Input::Eraser(_))
                || !view.contains(p)
                || !self.ready()
            {
                return;
            }
            if let Some(h) = self.hit(p) {
                self.choose(h);
                let preview = self.copy.borrow().point(h);
                self.drag.set(Some(Drag {
                    source,
                    at: p,
                    preview,
                    snapped: [false; 2],
                    view,
                }));
            }
        } else if let Some(mut drag) = self.drag.peek()
            && source == drag.source
        {
            if !view.contains(p) || view != drag.view {
                self.finish(source, true);
                return;
            }
            let dx = p.x - drag.at.x;
            let dy = p.y - drag.at.y;
            let h = self.selected.peek();
            let [x, y] = self.copy.borrow().point(h);
            if dx.hypot(dy) < 2. {
                drag.preview = [x, y];
                drag.snapped = [false; 2];
            } else {
                let result = self.copy.borrow().preview_snap(
                    x + f64::from(dx) / view.zoom,
                    y + f64::from(dy) / view.zoom,
                    &self.options(),
                );
                match result {
                    Ok((target, lines)) => {
                        drag.preview = target;
                        drag.snapped = lines.map(|l| l.is_some());
                    }
                    Err(e) => {
                        self.finish(source, true);
                        self.message.set(locale::edit_error(&e).into());
                        return;
                    }
                }
            }
            self.drag.set(Some(drag));
        }
    }
    pub(super) fn finish(&self, source: Input, cancel: bool) {
        if let Some(drag) = self.drag.peek()
            && drag.source == source
        {
            self.drag.set(None);
            if !cancel && drag.view == self.view.get() {
                let [x, y] = drag.preview;
                let result = self.copy.borrow_mut().set(self.selected.peek(), x, y);
                self.update(result)
            } else {
                self.message
                    .set(tr!("Drag cancelled. The point is unchanged.").into());
            }
        }
    }
}

impl Editor {
    pub(super) fn start_curve(&self, path: &Path) -> Result<String, String> {
        let source = read_project(path)?;
        let segments = list_cubic_segments(&source)?;
        let first = segments
            .first()
            .ok_or(tr!("No editable cubic curves on unlocked static boards."))?;
        let copy = open(&source, first)?;
        let path = points(&copy)?;
        self.paper.set(Rect::default());
        self.paint.hover.set(None);
        self.curve.set(Some(Rc::new(Session {
            source,
            segments,
            index: signal(0),
            selected: signal(Handle::Control1),
            snap: signal(Snap::Free),
            guides: RefCell::default(),
            coords: path[1].map(|v| signal(v.to_string())),
            bounds: signal(path),
            view: Cell::new(View::fit(path, Size::default())),
            copy: RefCell::new(copy),
            revision: signal(0),
            drag: signal(None),
            focus: signal(false),
            confirm: signal(false),
            message: self.message.clone(),
        })));
        Ok(tr!("Drag a point or use 1–3 and the arrow keys. Layer coordinates.").into())
    }
    pub(super) fn leave_curve(&self, discard: bool) {
        if self.busy.peek() {
            return;
        }
        let s = self.curve.peek().expect("curve editor");
        if let Some(d) = s.drag.peek() {
            s.finish(d.source, true);
            return;
        }
        if s.pending() {
            s.reset();
            self.message.set(tr!("Coordinates reset.").into());
            return;
        }
        if s.modified() && !(discard && s.confirm.peek()) {
            s.confirm.set(true);
            self.message.set(
                tr!("Save a copy or choose Discard & Return to lose the curve changes.").into(),
            );
            return;
        }
        self.curve.set(None);
        self.paint.hover.set(None);
        self.focus_paper.set(true);
        self.notice(tr!("Returned to drawing"))
    }
    pub(super) fn save_curve(&self, path: &Path, action: FileAction) -> Result<String, String> {
        let s = self.curve.peek().expect("curve editor");
        if !s.can_write(action) {
            return Err(tr!("Apply or reset the coordinates first.").into());
        }
        save_project_copy(path, || {
            if action == FileAction::SplitCurve {
                s.copy
                    .borrow()
                    .subdivide()
                    .map_err(|e| locale::edit_error(&e).into())
            } else {
                s.copy.borrow().save()
            }
        })?;
        if action == FileAction::SplitCurve {
            s.focus.set(false);
            s.focus.set(true);
            return Ok(tr!("Split copy saved. Current curve and history retained.").into());
        }
        self.curve.set(None);
        self.paint.hover.set(None);
        self.focus_paper.set(true);
        Ok(tr!("Curve copy saved and verified").into())
    }
}

struct Canvas {
    editor: Rc<Editor>,
    s: Rc<Session>,
    focused: Signal<bool>,
    overlay: Option<tiny_skia::Pixmap>,
}

impl Widget for Canvas {
    fn role(&self) -> accesskit::Role {
        accesskit::Role::Canvas
    }
    fn focusable(&self) -> bool {
        true
    }
    fn access(&self, node: &mut accesskit::Node) {
        node.set_label(tr!("Cubic curve"))
    }
    fn geometry_changed(&mut self, rect: Option<Rect>) {
        if let Some(p) = rect {
            self.editor.origin.set(Point { x: p.x, y: p.y });
        }
    }
    fn event(&mut self, cx: &mut EventCx<'_>, event: &Event) {
        let s = &self.s;
        match *event {
            Event::FocusIn => self.focused.set(true),
            Event::FocusOut => {
                self.focused.set(false);
                s.focus.set(false);
                s.cancel();
                self.editor.paint.hover.set(None);
                cx.release_pointer();
            }
            Event::PointerLeave => {
                self.editor.paint.hover.set(None);
                s.finish(Input::Pointer, true);
                cx.release_pointer();
            }
            _ if self.editor.busy.peek() => {}
            Event::PointerButton {
                pos,
                button: MouseButton::Left,
                pressed: true,
            } => {
                cx.request_focus();
                s.sample(Input::Pointer, pos, true);
                if s.drag.peek().is_some_and(|d| d.source == Input::Pointer) {
                    cx.capture_pointer()
                }
            }
            Event::PointerMove { pos } => {
                self.editor.paint.hover.set(Some(raster::Hover {
                    source: Input::Pointer,
                    at: pos,
                    tilt: Point::default(),
                }));
                s.sample(Input::Pointer, pos, false);
            }
            Event::PointerButton {
                pos,
                button: MouseButton::Left,
                pressed: false,
            } => {
                s.sample(Input::Pointer, pos, false);
                s.finish(Input::Pointer, false);
                cx.release_pointer()
            }
            _ => {}
        }
    }
    fn paint(&mut self, cx: &mut PaintCx<'_>) {
        let s = &self.s;
        s.revision.get();
        let view = View::fit(s.bounds.get(), cx.size());
        s.view.set(view);
        let Size { w, h } = view.size;
        if w <= 0. || h <= 0. {
            return;
        }
        let rect = Rect { x: 0., y: 0., w, h };
        let accent = cx.skin().colors.accent;
        let paper = Color::from_rgba8(246, 248, 252, 255);
        let ink = Color::from_rgba8(25, 44, 73, 255);
        cx.fill_rect(rect, paper);
        cx.push_clip(rect);
        let selected = s.selected.get();
        let drag = s.drag.get();
        let copy = s.copy.borrow();
        let mut path = points(&copy).expect("validated curve start");
        if let Some(d) = drag {
            path[selected as usize + 1] = d.preview;
        }
        if s.snap.get() == Snap::Grid
            && let Ok(origin) = copy.grid_origin()
        {
            let start = view.screen(origin);
            let step = 10. * view.zoom as f32;
            // At small scales draw major grid lines so minor ones never obscure the curve.
            let step = step * (6. / step).ceil().max(1.);
            let color = Color::from_rgba8(215, 224, 236, 255);
            let mut x = start.x.rem_euclid(step);
            while x < w {
                cx.fill_rect(Rect { x, y: 0., w: 1., h }, color);
                x += step
            }
            let mut y = start.y.rem_euclid(step);
            while y < h {
                cx.fill_rect(Rect { x: 0., y, w, h: 1. }, color);
                y += step
            }
        }
        if matches!(s.snap.get(), Snap::Guides | Snap::Board) {
            let guides = s.guides.borrow();
            let color = Color::from_rgba8(127, 181, 202, 255);
            for &pos in &guides[0] {
                let x = view.screen([pos, 0.]).x;
                if (0. ..w).contains(&x) {
                    cx.fill_rect(Rect { x, y: 0., w: 1., h }, color);
                }
            }
            for &pos in &guides[1] {
                let y = view.screen([0., pos]).y;
                if (0. ..h).contains(&y) {
                    cx.fill_rect(Rect { x: 0., y, w, h: 1. }, color);
                }
            }
        }
        let nodes = path.map(|p| view.screen(p));
        let [p, a, b, q] = nodes;
        let (width, height) = cx.physical_size();
        let scale = cx.scale();
        if self
            .overlay
            .as_ref()
            .is_none_or(|o| o.width() != width as u32 || o.height() != height as u32)
        {
            self.overlay = tiny_skia::Pixmap::new(width as u32, height as u32);
        }
        if let Some(overlay) = self.overlay.as_mut() {
            overlay.data_mut().fill(0);
            let mut lines = tiny_skia::PathBuilder::new();
            lines.move_to(p.x, p.y);
            lines.line_to(a.x, a.y);
            lines.move_to(q.x, q.y);
            lines.line_to(b.x, b.y);
            let mut curve = tiny_skia::PathBuilder::new();
            curve.move_to(p.x, p.y);
            curve.cubic_to(a.x, a.y, b.x, b.y, q.x, q.y);
            for (path, weight, [r, g, b]) in
                [(lines, 1.5, [95, 130, 170]), (curve, 3., [25, 44, 73])]
            {
                if let Some(path) = path.finish() {
                    let mut paint = tiny_skia::Paint::default();
                    paint.set_color_rgba8(r, g, b, 255);
                    overlay.stroke_path(
                        &path,
                        &paint,
                        &tiny_skia::Stroke {
                            width: weight,
                            ..Default::default()
                        },
                        tiny_skia::Transform::from_scale(scale, scale),
                        None,
                    );
                }
            }
            cx.draw_pixmap_with(
                overlay.as_ref(),
                tiny_skia::Transform::from_scale(1. / scale, 1. / scale),
                tiny_skia::FilterQuality::Nearest,
            );
        }
        if let Some(d) = drag
            && s.snap.get() != Snap::Pixel
        {
            let target = nodes[selected as usize + 1];
            let snap = Color::from_rgba8(174, 59, 137, 255);
            if d.snapped[0] {
                cx.fill_rect(
                    Rect {
                        x: target.x,
                        y: 0.,
                        w: 1.5,
                        h,
                    },
                    snap,
                )
            }
            if d.snapped[1] {
                cx.fill_rect(
                    Rect {
                        x: 0.,
                        y: target.y,
                        w,
                        h: 1.5,
                    },
                    snap,
                )
            }
        }
        cx.fill_circle(p, 4., ink);
        let hover = self
            .editor
            .paint
            .hover
            .get()
            .filter(|h| {
                drag.is_none() && !matches!(h.source, Input::Eraser(_)) && !self.editor.busy.get()
            })
            .and_then(|h| s.hit(h.at));
        for handle in HANDLES
            .into_iter()
            .filter(|h| *h != selected)
            .chain([selected])
        {
            let at = nodes[handle as usize + 1];
            if hover == Some(handle) {
                cx.fill_circle(at, 12., Color::from_rgba8(132, 197, 240, 255))
            }
            let fill = if handle == selected { accent } else { paper };
            for (radius, color) in [(8., ink), (6., fill)] {
                if handle == Handle::Anchor {
                    cx.fill_rect(
                        Rect {
                            x: at.x - radius,
                            y: at.y - radius,
                            w: radius * 2.,
                            h: radius * 2.,
                        },
                        color,
                    );
                } else {
                    cx.fill_circle(at, radius, color)
                }
            }
        }
        if self.focused.get() {
            cx.stroke_rounded_rect(rect, 0., 3., accent)
        }
        cx.pop_clip();
    }
}

impl Session {
    pub(super) fn cancel(&self) {
        if let Some(d) = self.drag.peek() {
            self.finish(d.source, true);
        }
    }
    pub(super) fn key(&self, app: &Shortcuts, e: &KeyEvent, focus: accesskit::Role) -> bool {
        let m = e.modifiers;
        if app.editor.busy.peek() || m.logo || m.alt || focus == accesskit::Role::Menu {
            return false;
        }
        let field = focus == accesskit::Role::TextInput;
        match e.key {
            Key::Named(NamedKey::Escape) if !e.repeat => app.editor.leave_curve(false),
            _ if self.drag.peek().is_some() => return true,
            Key::Char('s' | 'S') if m.ctrl && !e.repeat => {
                if self.ready() {
                    if self.modified() {
                        app.editor
                            .choose(FileAction::SaveCurve, false, &*app.choose)
                    } else {
                        self.message.set(tr!("No curve changes to save.").into())
                    }
                }
            }
            _ if field => return false,
            Key::Char('z' | 'Z' | 'y' | 'Y') if m.ctrl => {
                self.history(m.shift || matches!(e.key, Key::Char('y' | 'Y')))
            }
            _ if m.ctrl => return false,
            Key::Named(NamedKey::PageDown | NamedKey::PageUp) => {
                self.step(e.key == Key::Named(NamedKey::PageDown))
            }
            Key::Char(c @ '1'..='3') => self.choose(HANDLES[c as usize - '1' as usize]),
            Key::Named(
                key @ (NamedKey::Left | NamedKey::Right | NamedKey::Up | NamedKey::Down),
            ) if focus == accesskit::Role::Canvas => self.nudge(key, m.shift),
            _ => return false,
        }
        true
    }
}

pub(super) fn panel(editor: Rc<Editor>, s: Rc<Session>, choose: Rc<dyn Fn(FileAction)>) -> Element {
    let blocked = |check: fn(&Session) -> bool| {
        let s = s.clone();
        let busy = editor.busy.clone();
        Prop::compute(move || busy.get() || s.drag.get().is_some() || check(&s))
    };
    let nav = |forward: bool| {
        let act = s.clone();
        button(if forward {
            tr!("Next curve")
        } else {
            tr!("Previous curve")
        })
        .disabled(blocked(if forward {
            |s| s.index.get() + 1 == s.segments.len() || s.pending() || s.modified()
        } else {
            |s| s.index.get() == 0 || s.pending() || s.modified()
        }))
        .on_click(move || act.step(forward))
    };
    let pick = |name: &'static str, h: Handle| {
        let act = s.clone();
        button(name)
            .disabled(blocked(Session::pending))
            .on_click(move || act.choose(h))
    };
    let coord = |name: &str, i: usize| {
        let apply = s.clone();
        let busy = editor.busy.clone();
        SpokenField(
            text_field(s.coords[i].clone())
                .label(name)
                .on_submit(move |_| {
                    if !busy.peek() {
                        apply.apply()
                    }
                }),
        )
        .into_element()
        .style(|t| t.size.width = taffy::Dimension::length(90.))
    };
    let history = |redo: bool| {
        let act = s.clone();
        button(if redo { tr!("Redo") } else { tr!("Undo") })
            .disabled(blocked(if redo {
                |s| s.pending() || !s.copy.borrow().can_redo()
            } else {
                |s| s.pending() || !s.copy.borrow().can_undo()
            }))
            .on_click(move || act.history(redo))
    };
    let info = s.clone();
    let fit = s.clone();
    let split = editor.clone();
    let verify = s.clone();
    let save_split = choose.clone();
    let save = editor.clone();
    let leave = editor.clone();
    let confirm = s.confirm.clone();
    let apply = s.clone();
    let reset = s.clone();
    let mode = s.snap.clone();
    let popup = signal(false);
    let trigger = popup.clone();
    let items = [
        Snap::Free,
        Snap::Pixel,
        Snap::Grid,
        Snap::Guides,
        Snap::Board,
    ]
    .into_iter()
    .map(|snap| {
        let mode = s.clone();
        MenuItem::new(snap.name(), move || mode.set_snap(snap))
    })
    .collect();
    let row_style = |t: &mut taffy::Style| {
        t.gap = taffy::Size::length(6.);
        t.align_items = taffy::AlignItems::CENTER;
        t.flex_shrink = 0.;
    };
    let message = s.message.clone();
    column((
        Spoken(
            label(Prop::compute(move || {
                let n = info.index.get();
                let l = &info.segments[n];
                let selected = info.selected.get();
                let handle = match selected {
                    Handle::Control1 => tr!("Control 1"),
                    Handle::Control2 => tr!("Control 2"),
                    Handle::Anchor => tr!("End anchor"),
                };
                let [x, y] = info.copy.borrow().point(selected);
                let dirty = if info.modified() { "* " } else { "" };
                format!(
                    "{dirty}{} / {} · {handle} ({x}, {y}) · {} · {}",
                    n + 1,
                    info.segments.len(),
                    l.board_name,
                    l.name
                )
            }))
            .single_line(true)
            .live(accesskit::Live::Polite),
        ),
        Element::new(Canvas {
            editor: editor.clone(),
            s: s.clone(),
            focused: signal(false),
            overlay: None,
        })
        .autofocus()
        .focus_when(s.focus.clone())
        .style(|t| {
            t.flex_grow = 1.;
            t.min_size = taffy::Size::length(0.)
        }),
        row((
            nav(false),
            nav(true),
            button(tr!("Fit view"))
                .disabled(blocked(|_| false))
                .on_click(move || fit.fit()),
            column((
                button(Prop::compute(move || {
                    translated!("Snap · {}", "Ajuste · {}", mode.get().name())
                }))
                .disabled(blocked(|_| false))
                .on_click(move || trigger.set(true)),
                menu(popup, items),
            )),
            button(tr!("Split copy…"))
                .disabled(blocked(Session::pending))
                .on_click(move || {
                    if let Err(e) = verify.copy.borrow().subdivide() {
                        verify.message.set(locale::edit_error(&e).into());
                        return;
                    }
                    split.choose(FileAction::SplitCurve, true, &*save_split)
                })
                .into_element()
                .tooltip(tr!(
                    "Split at halfway in a separate file. Keep editing this curve."
                )),
        ))
        .style(row_style)
        .style(|t| t.flex_wrap = taffy::FlexWrap::Wrap),
        row((
            pick(tr!("Control 1"), Handle::Control1),
            pick(tr!("Control 2"), Handle::Control2),
            pick(tr!("End anchor"), Handle::Anchor),
            label("X"),
            coord(tr!("Curve X"), 0),
            label("Y"),
            coord(tr!("Curve Y"), 1),
            button(tr!("Apply"))
                .disabled(blocked(|_| false))
                .on_click(move || apply.apply()),
        ))
        .style(row_style)
        .style(|t| t.flex_wrap = taffy::FlexWrap::Wrap),
        row((
            history(false),
            history(true),
            button(tr!("Reset input"))
                .disabled(blocked(|s| !s.pending()))
                .on_click(move || reset.reset()),
            button(tr!("Save copy & close…"))
                .disabled(blocked(|s| !s.can_write(FileAction::SaveCurve)))
                .on_click(move || save.choose(FileAction::SaveCurve, true, &*choose)),
            button(Prop::compute(move || {
                if confirm.get() {
                    tr!("Discard & Return")
                } else {
                    tr!("Back to drawing")
                }
                .to_string()
            }))
            .disabled(blocked(|_| false))
            .on_click(move || leave.leave_curve(true)),
        ))
        .style(row_style)
        .style(|t| t.flex_wrap = taffy::FlexWrap::Wrap),
        Spoken(
            label(Prop::compute(move || message.get()))
                .small()
                .live(accesskit::Live::Polite),
        ),
    ))
    .style(|t| {
        t.gap = taffy::Size::length(5.);
        t.padding = taffy::Rect::length(10.);
        t.flex_grow = 1.;
        t.min_size = taffy::Size::length(0.)
    })
    .into_element()
}
