//! A double-click is decided by when the two clicks happened, not by when they are handled.

use crate::context::WindowState;
use crate::events::EventManager;
use crate::prelude::*;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use web_time::Instant;

/// Feeds a left click (down + up) that happened at `time` and handles it now.
fn click(cx: &mut Context, em: &mut EventManager, time: Instant) {
    for message in
        [WindowEvent::MouseDown(MouseButton::Left), WindowEvent::MouseUp(MouseButton::Left)]
    {
        cx.event_queue.push_back(
            Event::new(message).target(Entity::root()).origin(Entity::root()).time(time),
        );
    }
    em.flush_events(cx, |_| {});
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
fn two_quick_clicks_handled_late_are_a_double_click() {
    let cx = &mut Context::default();
    let em = &mut EventManager::new();
    let doubles = count_double_clicks(cx);
    let interval = cx.environment().double_click_interval;

    let t0 = Instant::now();
    click(cx, em, t0);
    // The app is busy for longer than the interval before it handles the second click.
    std::thread::sleep(interval + Duration::from_millis(100));
    click(cx, em, t0 + Duration::from_millis(100));

    assert_eq!(*doubles.lock().unwrap(), 1);
}

#[test]
fn two_clicks_far_apart_handled_together_are_not_a_double_click() {
    let cx = &mut Context::default();
    let em = &mut EventManager::new();
    let doubles = count_double_clicks(cx);
    let interval = cx.environment().double_click_interval;

    let t0 = Instant::now();
    click(cx, em, t0);
    click(cx, em, t0 + interval + Duration::from_millis(200));

    assert_eq!(*doubles.lock().unwrap(), 0);
}
