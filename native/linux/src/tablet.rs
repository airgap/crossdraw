use super::{Editor, Input, raster::Hover};
use gravitas_ui::geometry::Point;
use std::{collections::HashMap, rc::Rc};
use wayland_client::{
    Connection, Dispatch, Proxy, QueueHandle, WEnum, delegate_noop, event_created_child,
    protocol::{wl_registry, wl_seat::WlSeat, wl_surface::WlSurface},
};
use wayland_protocols::wp::tablet::zv2::client::{
    zwp_tablet_manager_v2::ZwpTabletManagerV2 as Manager,
    zwp_tablet_pad_group_v2::{self as group, ZwpTabletPadGroupV2},
    zwp_tablet_pad_ring_v2::ZwpTabletPadRingV2,
    zwp_tablet_pad_strip_v2::ZwpTabletPadStripV2,
    zwp_tablet_pad_v2::{self as pad, ZwpTabletPadV2},
    zwp_tablet_seat_v2::{self as seat, ZwpTabletSeatV2},
    zwp_tablet_tool_v2::{self as tool, ZwpTabletToolV2},
    zwp_tablet_v2::ZwpTabletV2,
};

pub struct Tablets {
    editor: Rc<Editor>,
    pub(super) popup: bool,
    manager: Option<Manager>,
    seats: HashMap<u32, WlSeat>,
    tools: HashMap<u32, Pen>,
}

impl Tablets {
    pub fn new(editor: Rc<Editor>) -> Self {
        Self {
            editor,
            popup: false,
            manager: None,
            seats: HashMap::new(),
            tools: HashMap::new(),
        }
    }
}

// Wayland groups pressure, position and contact changes in one frame, in any order.
#[derive(Default)]
struct Pen {
    position: Option<Point>,
    tilt: Point,
    pressure: Option<f32>,
    release_force: f32,
    eraser: bool,
    down: bool,
    starting: bool,
    seat: u32,
    // Popup contacts and main-window hover can both start while a menu is open.
    pending_surface: Option<WlSurface>,
    suppressed: bool,
}

impl Pen {
    fn route(&mut self, editor: &Editor, id: u32, event: tool::Event, popup: bool) {
        if !popup && let Some(surface) = self.pending_surface.take() {
            self.suppressed = !surface.is_alive();
        }
        match event {
            tool::Event::ProximityIn { surface, .. } => {
                // The UI queue may have closed the popup in the same Wayland dispatch.
                self.suppressed = !surface.is_alive();
                self.pending_surface = popup.then_some(surface);
                if self.suppressed || popup {
                    self.finish(editor, id, true);
                }
            }
            tool::Event::ProximityOut | tool::Event::Removed => {
                self.suppressed = false;
                self.pending_surface = None;
                self.finish(editor, id, true);
            }
            tool::Event::Type { .. } | tool::Event::Capability { .. } => {
                self.handle(editor, id, event)
            }
            _ if self.suppressed => {}
            _ if popup => self.finish(editor, id, true),
            _ => self.handle(editor, id, event),
        }
    }

    fn finish(&mut self, editor: &Editor, id: u32, cancel: bool) {
        let owner = if self.eraser {
            Input::Eraser(id)
        } else {
            Input::Pen(id)
        };
        // The marker may belong to another input that is still drawing.
        if cancel {
            self.position = None;
            self.tilt = Point::default();
            if editor.owner.get().is_none_or(|o| o == owner)
                && editor.paint.hover.peek().is_some_and(|h| h.source == owner)
            {
                editor.paint.hover.set(None);
            }
        }
        if self.down {
            editor.finish(owner, cancel);
        }
        self.down = false;
        self.starting = false;
        self.release_force = 0.;
        if self.pressure.is_some() {
            self.pressure = Some(0.)
        }
    }

    fn handle(&mut self, editor: &Editor, id: u32, event: tool::Event) {
        let owner = if self.eraser {
            Input::Eraser(id)
        } else {
            Input::Pen(id)
        };
        match event {
            tool::Event::Type {
                tool_type: WEnum::Value(tool::Type::Eraser),
            } => self.eraser = true,
            tool::Event::Capability {
                capability: WEnum::Value(tool::Capability::Pressure),
            } => self.pressure = Some(0.),
            tool::Event::Tilt { tilt_x, tilt_y } => {
                self.tilt = Point {
                    x: tilt_x as f32,
                    y: tilt_y as f32,
                };
            }
            tool::Event::Motion { x, y } => {
                self.position = Some(Point {
                    x: x as f32,
                    y: y as f32,
                })
            }
            tool::Event::Frame { .. } if !self.down => {
                if editor.owner.get().is_some() || self.position.is_none() {
                    return;
                }
                let origin = editor.origin.get();
                editor.paint.hover.set(self.position.map(|p| Hover {
                    source: owner,
                    at: Point {
                        x: p.x - origin.x,
                        y: p.y - origin.y,
                    },
                    tilt: self.tilt,
                }));
            }
            tool::Event::Pressure { pressure } => {
                // A lift can clear pressure in the same frame as the last motion.
                if pressure == 0
                    && self.down
                    && let Some(force) = self.pressure
                    && force > 0.
                {
                    self.release_force = force;
                }
                self.pressure = Some(pressure as f32 / 65535.);
            }
            tool::Event::Down { .. } => {
                self.down = true;
                self.starting = true;
            }
            tool::Event::Frame { .. } | tool::Event::Up if self.down => {
                // Up ends logical contact. Motion after it belongs to hover.
                let up = matches!(event, tool::Event::Up);
                let mut force = self.pressure.unwrap_or(0.5);
                if up && force == 0. {
                    force = self.release_force;
                }
                if force > 0.
                    && let Some(p) = self.position
                {
                    let origin = editor.origin.get();
                    editor.sample_tilt(
                        owner,
                        Point {
                            x: p.x - origin.x,
                            y: p.y - origin.y,
                        },
                        force,
                        self.tilt,
                        self.starting,
                    );
                    self.starting = false;
                }
                self.release_force = 0.;
            }
            _ => {}
        }
        if matches!(event, tool::Event::Up) {
            self.finish(editor, id, false);
        }
    }
}

fn drop_seat(tools: &mut HashMap<u32, Pen>, editor: &Editor, seat: u32) {
    tools.retain(|&id, pen| {
        if pen.seat != seat {
            return true;
        }
        pen.finish(editor, id, true);
        false
    });
}

impl Dispatch<wl_registry::WlRegistry, ()> for Tablets {
    fn event(
        state: &mut Self,
        reg: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        q: &QueueHandle<Self>,
    ) {
        match event {
            wl_registry::Event::Global {
                name, interface, ..
            } if interface == WlSeat::interface().name => {
                let seat = reg.bind::<WlSeat, _, _>(name, 1, q, ());
                if let Some(m) = &state.manager {
                    m.get_tablet_seat(&seat, q, name);
                }
                state.seats.insert(name, seat);
            }
            wl_registry::Event::Global {
                name, interface, ..
            } if interface == Manager::interface().name => {
                let m = reg.bind::<Manager, _, _>(name, 1, q, ());
                for (&name, seat) in &state.seats {
                    m.get_tablet_seat(seat, q, name);
                }
                state.manager = Some(m);
            }
            wl_registry::Event::GlobalRemove { name } => {
                if state.seats.remove(&name).is_some() {
                    drop_seat(&mut state.tools, &state.editor, name);
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<ZwpTabletToolV2, ()> for Tablets {
    fn event(
        state: &mut Self,
        proxy: &ZwpTabletToolV2,
        event: tool::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let id = proxy.id().protocol_id();
        let removed = matches!(event, tool::Event::Removed);
        // Tools of a removed seat stay inert until the compositor retires them.
        if let Some(pen) = state.tools.get_mut(&id) {
            pen.route(&state.editor, id, event, state.popup);
        }
        if removed {
            state.tools.remove(&id);
            proxy.destroy();
        }
    }
}

impl Dispatch<ZwpTabletSeatV2, u32> for Tablets {
    fn event(
        state: &mut Self,
        _: &ZwpTabletSeatV2,
        event: seat::Event,
        seat: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let seat::Event::ToolAdded { id } = event
            && state.seats.contains_key(seat)
        {
            state.tools.insert(
                id.id().protocol_id(),
                Pen {
                    seat: *seat,
                    ..Pen::default()
                },
            );
        }
    }
    event_created_child!(Tablets,ZwpTabletSeatV2,[
        seat::EVT_TABLET_ADDED_OPCODE=>(ZwpTabletV2,()),
        seat::EVT_TOOL_ADDED_OPCODE=>(ZwpTabletToolV2,()),
        seat::EVT_PAD_ADDED_OPCODE=>(ZwpTabletPadV2,()),
    ]);
}

// Pad controls can arrive alongside pens, even when the editor never uses the pad.
impl Dispatch<ZwpTabletPadV2, ()> for Tablets {
    fn event(
        _: &mut Self,
        proxy: &ZwpTabletPadV2,
        event: pad::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if matches!(event, pad::Event::Removed) {
            proxy.destroy();
        }
    }
    event_created_child!(Tablets,ZwpTabletPadV2,[pad::EVT_GROUP_OPCODE=>(ZwpTabletPadGroupV2,())]);
}
impl Dispatch<ZwpTabletPadGroupV2, ()> for Tablets {
    fn event(
        _: &mut Self,
        _: &ZwpTabletPadGroupV2,
        _: group::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
    event_created_child!(Tablets,ZwpTabletPadGroupV2,[
        group::EVT_RING_OPCODE=>(ZwpTabletPadRingV2,()),
        group::EVT_STRIP_OPCODE=>(ZwpTabletPadStripV2,()),
    ]);
}
delegate_noop!(Tablets:ignore ZwpTabletPadRingV2);
delegate_noop!(Tablets:ignore ZwpTabletPadStripV2);
delegate_noop!(Tablets:ignore ZwpTabletV2);
delegate_noop!(Tablets:ignore WlSeat);
delegate_noop!(Tablets:ignore Manager);

#[cfg(test)]
mod tests {
    use super::*;
    use crossdraw_engine::Drawing;
    use gravitas_ui::geometry::Rect;
    use tool::Event::*;
    #[test]
    fn frames_apply_position_and_pressure_together_and_cancel_on_loss() {
        let (_dir, editor) = super::super::test_editor(Drawing::new(320, 240).unwrap());
        editor.origin.set(Point { x: 0., y: 34. });
        editor.paper.set(Rect {
            x: 10.,
            y: 8.,
            w: 640.,
            h: 480.,
        });
        let mut pen = Pen::default();
        for e in [
            Motion { x: 50., y: 122. },
            Pressure { pressure: 0 },
            Frame { time: 1 },
        ] {
            pen.route(&editor, 7, e, false)
        }
        assert_eq!(
            editor.paint.hover.peek(),
            Some(Hover {
                at: Point { x: 50., y: 88. },
                source: Input::Pen(7),
                tilt: Point::default()
            })
        );
        assert!(!editor.dirty.get());
        for e in [
            Down { serial: 2 },
            Frame { time: 2 },
            Pressure { pressure: 8192 },
            Tilt {
                tilt_x: -26.,
                tilt_y: 35.,
            },
            Frame { time: 3 },
            Pressure { pressure: 65535 },
            Motion { x: 410., y: 122. },
            Frame { time: 4 },
            Pressure { pressure: 0 },
            Up,
            Frame { time: 5 },
        ] {
            pen.route(&editor, 7, e, false)
        }
        let mut expected = Drawing::new(320, 240).unwrap();
        expected.begin(20., 40., 8192. / 65535.);
        expected.push(200., 40., 1.);
        expected.end();
        assert_eq!(editor.drawing.borrow().pixels(), expected.pixels());
        for e in [
            Down { serial: 3 },
            Motion { x: 96., y: 200. },
            Pressure { pressure: 60000 },
            Frame { time: 6 },
            ProximityOut,
        ] {
            pen.route(&editor, 7, e, false)
        }
        assert_eq!(editor.drawing.borrow().pixels(), expected.pixels());
        assert!(editor.owner.get().is_none());
        assert!(editor.paint.hover.peek().is_none());
    }

    #[test]
    fn tilt_tracks_the_hovering_tool_until_proximity_ends() {
        let (_dir, editor) = super::super::test_editor(Drawing::new(160, 80).unwrap());
        let blank = editor.drawing.borrow().pixels().to_vec();
        let mut pen = Pen::default();
        pen.route(
            &editor,
            1,
            Tilt {
                tilt_x: 26.5,
                tilt_y: -12.,
            },
            false,
        );
        pen.route(&editor, 1, Motion { x: 6., y: 41. }, false);
        assert!(editor.paint.hover.peek().is_none());
        pen.route(&editor, 1, Frame { time: 1 }, false);
        let hover = Hover {
            at: Point { x: 6., y: 41. },
            tilt: Point { x: 26.5, y: -12. },
            source: Input::Pen(1),
        };
        assert_eq!(editor.paint.hover.peek(), Some(hover));
        pen.route(
            &editor,
            1,
            Tilt {
                tilt_x: -18.,
                tilt_y: 24.,
            },
            false,
        );
        assert_eq!(editor.paint.hover.peek(), Some(hover));
        pen.route(&editor, 1, Frame { time: 2 }, false);
        assert_eq!(
            editor.paint.hover.peek(),
            Some(Hover {
                tilt: Point { x: -18., y: 24. },
                ..hover
            })
        );
        let mut other = Pen::default();
        for event in [Motion { x: 32., y: 40. }, Frame { time: 3 }] {
            other.route(&editor, 2, event, false);
        }
        pen.route(&editor, 1, ProximityOut, false);
        assert_eq!(editor.paint.hover.peek().unwrap().source, Input::Pen(2));
        other.route(&editor, 2, Removed, false);
        assert!(editor.paint.hover.peek().is_none());
        for event in [Motion { x: 6., y: 41. }, Frame { time: 4 }] {
            pen.route(&editor, 1, event, false);
        }
        assert_eq!(
            editor.paint.hover.peek(),
            Some(Hover {
                tilt: Point::default(),
                ..hover
            })
        );
        assert_eq!(editor.drawing.borrow().pixels(), blank);
        assert!(!editor.dirty.get());
    }

    #[test]
    fn motion_in_lift_frame_is_kept_and_later_hover_is_ignored() {
        let (_dir, editor) = super::super::test_editor(Drawing::new(160, 80).unwrap());
        editor.paper.set(Rect {
            x: 0.,
            y: 0.,
            w: 160.,
            h: 80.,
        });
        let mut pen = Pen::default();
        for event in [
            Motion { x: 8., y: 40. },
            Down { serial: 1 },
            Pressure { pressure: 65535 },
            Frame { time: 1 },
            Motion { x: 84., y: 40. },
            Pressure { pressure: 0 },
            Up,
            Motion { x: 145., y: 40. },
            Frame { time: 2 },
        ] {
            pen.route(&editor, 9, event, false);
        }
        let mut expected = Drawing::new(160, 80).unwrap();
        expected.begin(8., 40., 1.);
        expected.push(84., 40., 1.);
        assert!(expected.end());
        assert_eq!(editor.drawing.borrow().pixels(), expected.pixels());
        assert!(editor.owner.get().is_none());
        assert_eq!(
            editor
                .recovery
                .borrow()
                .restore()
                .unwrap()
                .unwrap()
                .pixels(),
            expected.pixels()
        );
    }

    #[test]
    fn eraser_tip_does_not_change_brush_selection() {
        let mut drawing = Drawing::new(120, 80).unwrap();
        drawing.begin(10., 30., 0.5);
        drawing.push(110., 30., 0.5);
        assert!(drawing.end());
        let ink = drawing.pixels().to_vec();
        let (_dir, editor) = super::super::test_editor(drawing);
        editor.paper.set(Rect {
            x: 0.,
            y: 0.,
            w: 120.,
            h: 80.,
        });
        let mut eraser = Pen::default();
        eraser.handle(
            &editor,
            8,
            Type {
                tool_type: WEnum::Value(tool::Type::Eraser),
            },
        );
        for (terminal, committed) in [(ProximityOut, false), (Up, true)] {
            for event in [
                Motion { x: 56., y: 30. },
                Down { serial: 4 },
                Frame { time: 4 },
                terminal,
                Frame { time: 5 },
            ] {
                eraser.route(&editor, 8, event, false);
            }
            assert_eq!(editor.dirty.get(), committed);
            if !committed {
                assert_eq!(editor.drawing.borrow().pixels(), ink);
            }
        }
        assert!(editor.dirty.get());
        assert!(!editor.eraser.peek());
        assert!(editor.drawing.borrow().pixels().iter().all(|&b| b == 255));
        editor.history(false);
        assert_eq!(editor.drawing.borrow().pixels(), ink);
    }

    #[test]
    fn popup_contact_stays_blocked_after_dismissal_until_proximity_out() {
        let (_dir, editor) = super::super::test_editor(Drawing::new(160, 80).unwrap());
        editor.paper.set(Rect {
            x: 0.,
            y: 0.,
            w: 160.,
            h: 80.,
        });
        let blank = editor.drawing.borrow().pixels().to_vec();
        let mut pen = Pen {
            suppressed: true,
            ..Pen::default()
        };
        for (event, popup) in [
            (Motion { x: 20., y: 40. }, true),
            (Down { serial: 1 }, true),
            (Pressure { pressure: 65535 }, true),
            (Frame { time: 1 }, true),
            (
                Type {
                    tool_type: WEnum::Value(tool::Type::Eraser),
                },
                true,
            ),
            // The menu closes on activation while the tip is still down.
            (Motion { x: 90., y: 40. }, false),
            (Frame { time: 2 }, false),
            (Up, false),
            (Frame { time: 3 }, false),
        ] {
            pen.route(&editor, 3, event, popup);
        }
        assert!(pen.eraser);
        assert_eq!(editor.drawing.borrow().pixels(), blank);
        assert!(!editor.dirty.get());
        assert!(editor.owner.get().is_none());
        assert!(editor.paint.hover.peek().is_none());
        for event in [ProximityOut, Motion { x: 30., y: 40. }, Frame { time: 4 }] {
            pen.route(&editor, 3, event, false);
        }
        assert_eq!(
            editor.paint.hover.peek(),
            Some(Hover {
                at: Point { x: 30., y: 40. },
                source: Input::Eraser(3),
                tilt: Point::default()
            })
        );
    }

    #[test]
    fn opening_popup_cancels_stroke_and_keeps_other_owner_marker() {
        let (_dir, editor) = super::super::test_editor(Drawing::new(160, 80).unwrap());
        editor.paper.set(Rect {
            x: 0.,
            y: 0.,
            w: 160.,
            h: 80.,
        });
        let blank = editor.drawing.borrow().pixels().to_vec();
        let mut pen = Pen::default();
        for event in [
            Motion { x: 8., y: 40. },
            Down { serial: 1 },
            Pressure { pressure: 65535 },
            Frame { time: 1 },
            Motion { x: 84., y: 40. },
            Frame { time: 2 },
        ] {
            pen.route(&editor, 4, event, false);
        }
        assert!(editor.owner.get() == Some(Input::Pen(4)));
        pen.route(&editor, 4, Frame { time: 3 }, true);
        assert!(editor.owner.get().is_none());
        assert_eq!(editor.drawing.borrow().pixels(), blank);
        let mut other = Pen::default();
        for event in [Motion { x: 50., y: 20. }, Frame { time: 4 }] {
            other.route(&editor, 5, event, false);
        }
        editor.owner.set(Some(Input::Pointer));
        other.route(&editor, 5, Motion { x: 60., y: 20. }, true);
        assert_eq!(
            editor.paint.hover.peek(),
            Some(Hover {
                at: Point { x: 50., y: 20. },
                source: Input::Pen(5),
                tilt: Point::default()
            })
        );
    }

    #[test]
    fn removing_a_seat_cancels_only_its_tools() {
        let (_dir, editor) = super::super::test_editor(Drawing::new(160, 80).unwrap());
        editor.paper.set(Rect {
            x: 0.,
            y: 0.,
            w: 160.,
            h: 80.,
        });
        let blank = editor.drawing.borrow().pixels().to_vec();
        let mut tools = HashMap::new();
        for (id, seat) in [(1, 10), (2, 20)] {
            tools.insert(
                id,
                Pen {
                    seat,
                    ..Pen::default()
                },
            );
        }
        for event in [
            Motion { x: 8., y: 40. },
            Down { serial: 1 },
            Pressure { pressure: 65535 },
            Frame { time: 1 },
            Motion { x: 84., y: 40. },
            Frame { time: 2 },
        ] {
            tools.get_mut(&1).unwrap().route(&editor, 1, event, false);
        }
        drop_seat(&mut tools, &editor, 20);
        assert!(tools.contains_key(&1) && !tools.contains_key(&2));
        assert!(editor.owner.get() == Some(Input::Pen(1)));
        drop_seat(&mut tools, &editor, 10);
        assert!(tools.is_empty());
        assert!(editor.owner.get().is_none());
        assert_eq!(editor.drawing.borrow().pixels(), blank);
    }
}

#[cfg(test)]
#[test]
fn custom_tip_uses_frame_tilt_for_pressure_and_never_replaces_classic_strokes() {
    use crossdraw_engine::{Calibration, Drawing, Dynamics, Texture};
    use gravitas_ui::geometry::Rect;
    use tool::Event::*;
    let dynamics = Dynamics {
        spacing: 0.2,
        smoothing: 20.,
        calibration: Calibration::Linear,
        tilt_boost: 80.,
        texture: Some(Texture::Canvas),
        texture_scale: 100.,
        texture_depth: 80.,
    };
    let make = || {
        let mut d = Drawing::new(160, 80).unwrap();
        d.new_raster().unwrap();
        d.set_brush(0x1b273d, 32.).unwrap();
        d
    };
    let mut outcomes = Vec::new();
    for (tip, x, y) in [
        (None, 61., -17.),
        (Some(dynamics), 0., 0.),
        (Some(dynamics), 61., -17.),
    ] {
        let (_dir, e) = super::test_editor(make());
        e.paper.set(Rect {
            x: 0.,
            y: 0.,
            w: 160.,
            h: 80.,
        });
        e.paint.dynamics.set(tip);
        let mut pen = Pen::default();
        let original = e.drawing.borrow().pixels().to_vec();
        for cancel in [true, false] {
            for event in [
                Motion { x: 19., y: 37. },
                Down { serial: 1 },
                Pressure { pressure: 17000 },
                Tilt {
                    tilt_x: x,
                    tilt_y: y,
                },
                Frame { time: 1 },
                Tilt {
                    tilt_x: -x / 2.,
                    tilt_y: -y,
                },
                Pressure { pressure: 26000 },
                Motion { x: 118., y: 47. },
                Frame { time: 2 },
                if cancel { ProximityOut } else { Up },
            ] {
                pen.route(&e, 4, event, false);
            }
            if cancel {
                assert!(!e.dirty.get());
                assert!(e.drawing.borrow().pixels() == original);
            }
        }
        let mut oracle = make();
        let opts = e.paint.options(false);
        if let Some(tip) = tip {
            oracle
                .begin_preset(
                    0,
                    [19., 37., 17000. / 65535., x as f32, y as f32],
                    opts,
                    tip,
                )
                .unwrap();
        } else {
            oracle
                .begin_raster(0, 19., 37., 17000. / 65535., opts)
                .unwrap();
        }
        for _ in 0..2 {
            oracle.push_pen(118., 47., 26000. / 65535., -x as f32 / 2., -y as f32);
        }
        assert!(oracle.end());
        assert!(e.drawing.borrow().pixels() == oracle.pixels());
        outcomes.push(oracle.pixels().to_vec());
        e.history(false);
        assert!(e.drawing.borrow().pixels() == original);
        e.history(true);
        assert!(e.drawing.borrow().pixels() == oracle.pixels());
    }
    assert!(outcomes[0] != outcomes[1] && outcomes[1] != outcomes[2] && outcomes[0] != outcomes[2]);
}
