use crate::bridge;
use crate::island_dom::set_surface_pointer_capture;
use leptos::prelude::*;
use wasm_bindgen_futures::spawn_local;

/// Pure horizontal drag state machine for the unlocked collapsed Dynamic Island pill.
pub const DRAG_THRESHOLD_PX: i32 = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DragSession {
    pub active: bool,
    pub pointer_id: i32,
    pub start_screen_x: i32,
    pub start_offset_x: i32,
    pub current_offset_x: i32,
    pub moved: bool,
}

impl DragSession {
    pub fn begin(pointer_id: i32, screen_x: i32, current_offset_x: i32) -> Self {
        Self {
            active: true,
            pointer_id,
            start_screen_x: screen_x,
            start_offset_x: current_offset_x,
            current_offset_x,
            moved: false,
        }
    }

    /// Update pointer position; returns `Some(raw_offset_x)` once drag threshold is crossed.
    pub fn update(&mut self, pointer_id: i32, screen_x: i32) -> Option<i32> {
        if !self.active || self.pointer_id != pointer_id {
            return None;
        }
        let delta = screen_x - self.start_screen_x;
        if !self.moved && delta.abs() < DRAG_THRESHOLD_PX {
            return None;
        }
        self.moved = true;
        self.current_offset_x = self.start_offset_x + delta;
        Some(self.current_offset_x)
    }

    /// Finish drag; returns `Some(final_raw_offset_x)` if dragged, or `None` for a plain click.
    pub fn finish(&mut self, pointer_id: i32) -> Option<i32> {
        if !self.active || self.pointer_id != pointer_id {
            return None;
        }
        let result = self.moved.then_some(self.current_offset_x);
        *self = Self::default();
        result
    }
}

/// Reactive controller handling pointerdown/move/up/cancel + center-snap persistence for `IslandView`.
#[derive(Clone, Copy)]
pub struct IslandDragController {
    drag: ReadSignal<DragSession>,
    set_drag: WriteSignal<DragSession>,
    snapped_center: ReadSignal<bool>,
    set_snapped_center: WriteSignal<bool>,
    suppress_click: ReadSignal<bool>,
    set_suppress_click: WriteSignal<bool>,
    in_flight: ReadSignal<bool>,
    set_in_flight: WriteSignal<bool>,
    offset_x: ReadSignal<i32>,
    set_offset_x: WriteSignal<i32>,
}

impl IslandDragController {
    pub fn new(offset_x: ReadSignal<i32>, set_offset_x: WriteSignal<i32>) -> Self {
        let (drag, set_drag) = signal(DragSession::default());
        let (snapped_center, set_snapped_center) = signal(false);
        let (suppress_click, set_suppress_click) = signal(false);
        let (in_flight, set_in_flight) = signal(false);
        Self {
            drag,
            set_drag,
            snapped_center,
            set_snapped_center,
            suppress_click,
            set_suppress_click,
            in_flight,
            set_in_flight,
            offset_x,
            set_offset_x,
        }
    }

    pub fn is_dragging(&self) -> bool {
        self.drag.get().moved
    }

    pub fn is_snapped(&self) -> bool {
        self.drag.get().moved && self.snapped_center.get()
    }

    pub fn on_pointer_down(&self, ev: web_sys::PointerEvent, expanded: bool, locked: bool) {
        if ev.button() != 0 || expanded || locked {
            return;
        }
        set_surface_pointer_capture(ev.pointer_id(), true);
        self.set_drag.set(DragSession::begin(
            ev.pointer_id(),
            ev.screen_x(),
            self.offset_x.get_untracked(),
        ));
        self.set_snapped_center.set(false);
    }

    pub fn on_pointer_move(&self, ev: web_sys::PointerEvent) {
        let mut cur = self.drag.get_untracked();
        if let Some(raw_x) = cur.update(ev.pointer_id(), ev.screen_x()) {
            self.set_drag.set(cur);
            if !self.in_flight.get_untracked() {
                self.set_in_flight.set(true);
                let set_snapped = self.set_snapped_center;
                let set_in_flight = self.set_in_flight;
                spawn_local(async move {
                    if let Some(snapped) = bridge::island_drag_move(raw_x).await {
                        set_snapped.set(snapped == 0);
                    }
                    set_in_flight.set(false);
                });
            }
        }
    }

    pub fn on_pointer_end(&self, ev: web_sys::PointerEvent, suppress_trailing_click: bool) {
        let mut cur = self.drag.get_untracked();
        if !cur.active || cur.pointer_id != ev.pointer_id() {
            return;
        }
        set_surface_pointer_capture(ev.pointer_id(), false);
        let final_x = cur.finish(ev.pointer_id());
        self.set_drag.set(cur);
        self.set_snapped_center.set(false);
        if let Some(raw_x) = final_x {
            if suppress_trailing_click {
                self.set_suppress_click.set(true);
            }
            let set_offset = self.set_offset_x;
            spawn_local(async move {
                if let Some(saved) = bridge::island_drag_end(raw_x).await {
                    set_offset.set(saved);
                }
            });
        }
    }

    pub fn take_suppress_click(&self) -> bool {
        if self.suppress_click.get_untracked() {
            self.set_suppress_click.set(false);
            true
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distinguishes_plain_click_from_horizontal_drag() {
        let mut s = DragSession::begin(1, 500, 20);
        assert_eq!(s.update(1, 502), None);
        assert_eq!(s.finish(1), None);

        let mut d = DragSession::begin(2, 500, 20);
        assert_eq!(d.update(2, 540), Some(60));
        assert_eq!(d.update(2, 480), Some(0));
        assert_eq!(d.finish(2), Some(0));
        assert!(!d.active);
    }
}
