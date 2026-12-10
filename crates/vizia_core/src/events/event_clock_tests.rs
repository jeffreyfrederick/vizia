//! A double-click is decided by the OS's own time of the two presses, when the backend has it:
//! the event loop may receive the second press long after it happened (a slow frame).

use crate::backend::BackendContext;
use crate::context::WindowState;
use crate::events::{EventClock, EventManager};
use crate::prelude::*;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use web_time::Instant;

const MS: Duration = Duration::from_millis(1);

/// Feeds a left click whose press the OS stamped `os_millis` and the event loop received at
/// `received`, the way the winit backend does, and handles it.
fn click(
    bcx: &mut BackendContext,
    em: &mut EventManager,
    clock: &mut EventClock,
    os_millis: u32,
    received: Instant,
) {
    let pressed = clock.map(os_millis, received);
    bcx.emit_window_event_at(Entity::root(), WindowEvent::MouseDown(MouseButton::Left), pressed);
    bcx.emit_window_event_at(Entity::root(), WindowEvent::MouseUp(MouseButton::Left), received);
    em.flush_events(&mut bcx.0, |_| {});
}

/// Makes the root a window and counts the double-clicks the context emits.
fn count_double_clicks(cx: &mut Context) -> Arc<Mutex<usize>> {
    cx.windows.insert(Entity::root(), WindowState::default());
    let count = Arc::new(Mutex::new(0));
    let seen = count.clone();
    cx.global_listeners.push(Box::new(move |_, event| {
        event.map(|window_event, _| {
            if let WindowEvent::MouseDoubleClick(MouseButton::Left) = window_event {
                *seen.lock().unwrap() += 1;
            }
        });
    }));
    count
}

#[test]
fn presses_300_ms_apart_received_900_ms_apart_are_one_double_click() {
    let cx = &mut BackendContext::new(Context::default());
    let em = &mut EventManager::new();
    let clock = &mut EventClock::new();
    let doubles = count_double_clicks(&mut cx.0);
    assert_eq!(cx.0.environment().double_click_interval, 500 * MS);

    let r0 = Instant::now();
    click(cx, em, clock, 50_000, r0);
    // The first press starts a slow frame: the loop reads the second press 900 ms after the
    // first, though the OS says it came 300 ms after it.
    click(cx, em, clock, 50_300, r0 + 900 * MS);

    assert_eq!(*doubles.lock().unwrap(), 1);
}

#[test]
fn presses_900_ms_apart_received_together_are_not_a_double_click() {
    let cx = &mut BackendContext::new(Context::default());
    let em = &mut EventManager::new();
    let clock = &mut EventClock::new();
    let doubles = count_double_clicks(&mut cx.0);

    let r0 = Instant::now();
    // An earlier press, read at once, lets the clock see the OS clock's offset.
    click(cx, em, clock, 40_000, r0);
    // A slow frame: both presses wait in the queue and the loop reads them 1 ms apart.
    click(cx, em, clock, 50_000, r0 + 10_950 * MS);
    click(cx, em, clock, 50_900, r0 + 10_951 * MS);

    assert_eq!(*doubles.lock().unwrap(), 0);
}

#[test]
fn the_clock_follows_the_os_time_and_never_runs_ahead_of_receipt() {
    let clock = &mut EventClock::new();
    let r0 = Instant::now();
    assert_eq!(clock.map(1_000, r0), r0);
    // Read late: it happened 200 ms after the first, whenever it was read.
    assert_eq!(clock.map(1_200, r0 + 700 * MS), r0 + 200 * MS);
    // Read sooner than the first one was: the first was late too, so the clock moves earlier,
    // and the result is never after receipt.
    let t = clock.map(1_500, r0 + 400 * MS);
    assert_eq!(t, r0 + 400 * MS);
    assert_eq!(clock.map(1_600, r0 + 600 * MS), r0 + 500 * MS);
}

#[test]
fn the_clock_carries_over_the_os_time_wrapping_around() {
    let clock = &mut EventClock::new();
    let r0 = Instant::now();
    clock.map(u32::MAX - 99, r0);
    assert_eq!(clock.map(200, r0 + 900 * MS), r0 + 300 * MS);
}

#[test]
fn an_os_time_far_from_receipt_is_not_trusted() {
    let clock = &mut EventClock::new();
    let r0 = Instant::now();
    clock.map(1_000, r0);
    // An OS clock that stepped back a minute (or a stamp from another clock): use receipt.
    assert_eq!(clock.map(1_100, r0 + 60_000 * MS), r0 + 60_000 * MS);
    // From there on it follows the OS time again.
    assert_eq!(clock.map(1_400, r0 + 60_500 * MS), r0 + 60_300 * MS);
}
