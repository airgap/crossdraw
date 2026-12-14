use super::{Editor, Input};
use gravitas_ui::geometry::Point;
use std::{collections::HashMap, rc::Rc};
use wayland_client::{
    Connection, Dispatch, Proxy, QueueHandle, WEnum, delegate_noop, event_created_child,
    protocol::{wl_registry, wl_seat::WlSeat},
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
    manager: Option<Manager>,
    seats: HashMap<u32, WlSeat>,
    tools: HashMap<u32, Pen>,
}

impl Tablets {
    pub fn new(editor: Rc<Editor>) -> Self {
        Self {
            editor,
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
    pressure: Option<f32>,
    release_force: f32,
    eraser: bool,
    down: bool,
    starting: bool,
}

impl Pen {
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
            tool::Event::Motion { x, y } => {
                self.position = Some(Point {
                    x: x as f32,
                    y: y as f32,
                })
            }
            tool::Event::Frame { .. } if !self.down => {
                let origin = editor.origin.get();
                editor.paint.hover.set(self.position.map(|p| Point {
                    x: p.x - origin.x,
                    y: p.y - origin.y,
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
                    editor.sample(
                        owner,
                        Point {
                            x: p.x - origin.x,
                            y: p.y - origin.y,
                        },
                        force,
                        self.starting,
                    );
                    self.starting = false;
                }
                self.release_force = 0.;
            }
            _ => {}
        }
        if matches!(
            event,
            tool::Event::Up | tool::Event::ProximityOut | tool::Event::Removed
        ) {
            let cancel = !matches!(event, tool::Event::Up);
            self.release_force = 0.;
            editor.finish(owner, cancel);
            self.down = false;
            self.starting = false;
            if cancel {
                editor.paint.hover.set(None);
                self.position = None;
            }
            if self.pressure.is_some() {
                self.pressure = Some(0.)
            }
        }
    }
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
                    m.get_tablet_seat(&seat, q, ());
                }
                state.seats.insert(name, seat);
            }
            wl_registry::Event::Global {
                name, interface, ..
            } if interface == Manager::interface().name => {
                let m = reg.bind::<Manager, _, _>(name, 1, q, ());
                for seat in state.seats.values() {
                    m.get_tablet_seat(seat, q, ());
                }
                state.manager = Some(m);
            }
            wl_registry::Event::GlobalRemove { name } => {
                state.seats.remove(&name);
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
        state
            .tools
            .entry(id)
            .or_default()
            .handle(&state.editor, id, event);
        if removed {
            state.tools.remove(&id);
            proxy.destroy();
        }
    }
}

impl Dispatch<ZwpTabletSeatV2, ()> for Tablets {
    fn event(
        _: &mut Self,
        _: &ZwpTabletSeatV2,
        _: seat::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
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
            pen.handle(&editor, 7, e)
        }
        assert_eq!(editor.paint.hover.peek(), Some(Point { x: 50., y: 88. }));
        assert!(!editor.dirty.get());
        for e in [
            Down { serial: 2 },
            Frame { time: 2 },
            Pressure { pressure: 8192 },
            Frame { time: 3 },
            Pressure { pressure: 65535 },
            Motion { x: 410., y: 122. },
            Frame { time: 4 },
            Pressure { pressure: 0 },
            Up,
            Frame { time: 5 },
        ] {
            pen.handle(&editor, 7, e)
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
            pen.handle(&editor, 7, e)
        }
        assert_eq!(editor.drawing.borrow().pixels(), expected.pixels());
        assert!(editor.owner.get().is_none());
        assert!(editor.paint.hover.peek().is_none());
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
            pen.handle(&editor, 9, event);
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
                eraser.handle(&editor, 8, event);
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
}
