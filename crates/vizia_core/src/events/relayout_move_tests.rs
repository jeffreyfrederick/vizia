//! The pointer move the toolkit sends itself after a relayout doesn't undo a click.
//!
//! After a relayout the layout system queues a pointer move through the event proxy so the view
//! under the pointer is found again. When the app is behind, the window system's newer moves and
//! a press can be handled before that queued move. The move must then not take the pointer back
//! to where it was at the relayout: the release would happen "elsewhere" and the click would do
//! nothing.

use crate::backend::BackendContext;
use crate::context::{EventProxy, WindowState};
use crate::events::EventManager;
use crate::prelude::*;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

/// An event proxy that keeps what it is sent, to be handled when the test says so.
#[derive(Clone, Default)]
struct Held(Arc<Mutex<Vec<Event>>>);

impl EventProxy for Held {
    fn send(&self, event: Event) -> Result<(), ()> {
        self.0.lock().unwrap().push(event);
        Ok(())
    }

    fn make_clone(&self) -> Box<dyn EventProxy> {
        Box::new(self.clone())
    }
}

struct Win {
    cx: BackendContext,
    em: EventManager,
    held: Held,
    presses: [Arc<AtomicUsize>; 2],
}

impl Win {
    /// A 200x100 window with two 100x100 views side by side, each counting its presses.
    fn new() -> Win {
        let mut cx = Context::new();
        cx.windows.insert(Entity::root(), WindowState::default());
        let presses = [Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0))];
        HStack::new(&mut cx, |cx| {
            for count in &presses {
                let count = count.clone();
                Element::new(cx).size(Pixels(100.0)).on_press(move |_| {
                    count.fetch_add(1, Ordering::SeqCst);
                });
            }
        })
        .size(Stretch(1.0));
        let mut cx = BackendContext::new(cx);
        let held = Held::default();
        cx.set_event_proxy(Box::new(held.clone()));
        cx.set_window_size(Entity::root(), 200.0, 100.0);
        let mut win = Win { cx, em: EventManager::new(), held, presses };
        win.lay_out();
        win
    }

    fn lay_out(&mut self) {
        self.cx.process_style_updates();
        self.cx.process_visual_updates();
        self.em.flush_events(self.cx.context(), |_| {});
    }

    fn window(&mut self, message: WindowEvent) {
        self.cx.emit_window_event(Entity::root(), message);
        self.em.flush_events(self.cx.context(), |_| {});
    }

    /// Handles what the toolkit queued for itself through the proxy.
    fn handle_held(&mut self) {
        let held: Vec<Event> = self.held.0.lock().unwrap().drain(..).collect();
        for event in held {
            self.cx.send_event(event);
        }
        self.em.flush_events(self.cx.context(), |_| {});
    }

    fn relayout(&mut self) {
        self.cx.context().style.system_flags.set(SystemFlags::RELAYOUT, true);
        self.cx.process_visual_updates();
    }

    fn presses(&self) -> [usize; 2] {
        [self.presses[0].load(Ordering::SeqCst), self.presses[1].load(Ordering::SeqCst)]
    }
}

#[test]
fn a_relayout_move_handled_after_a_press_keeps_the_click() {
    let mut win = Win::new();
    win.handle_held();

    // The pointer is on the left view when a relayout happens: the toolkit queues a move there.
    win.window(WindowEvent::MouseMove(50.0, 50.0));
    win.relayout();
    assert!(!win.held.0.lock().unwrap().is_empty(), "the relayout queued a move");

    // The window system's move to the right view and the press come first, then the queued
    // move, then the release.
    win.window(WindowEvent::MouseMove(150.0, 50.0));
    win.window(WindowEvent::MouseDown(MouseButton::Left));
    win.handle_held();
    win.window(WindowEvent::MouseUp(MouseButton::Left));

    let cx = win.cx.context();
    assert_eq!((cx.mouse.cursor_x, cx.mouse.cursor_y), (150.0, 50.0), "the pointer stayed put");
    assert_eq!(win.presses(), [0, 1], "the right view's click counted once, the left view's none");
}

#[test]
fn a_relayout_move_still_finds_the_view_that_came_under_the_pointer() {
    let mut win = Win::new();
    win.handle_held();
    win.window(WindowEvent::MouseMove(150.0, 50.0));
    let right = win.cx.context().hovered;

    // The right view shrinks away from under the pointer: no window move comes, the toolkit's
    // own move finds that the pointer is now over no view.
    assert_eq!(win.cx.cache().get_bounds(right).x, 100.0, "the right view is hovered");
    win.cx.context().style.width.insert(right, Pixels(10.0));
    win.cx.context().style.system_flags.set(SystemFlags::RELAYOUT, true);
    win.lay_out();
    win.handle_held();

    let cx = win.cx.context();
    assert_ne!(cx.hovered, right, "the view that left the pointer is no longer hovered");
    assert_eq!((cx.mouse.cursor_x, cx.mouse.cursor_y), (150.0, 50.0));
}
