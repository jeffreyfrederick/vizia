//! How quick clicks count (Cartwave's song note 3): a hand moves a pixel or two between the presses of a
//! double-click (on Wayland, a fraction of one: positions are 1/256 px), and two double-clicks in a row are
//! two double-clicks.

use crate::context::WindowState;
use crate::events::EventManager;
use crate::prelude::*;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use web_time::Instant;

const MS: Duration = Duration::from_millis(1);

/// A left click (down + up) at (`x`, `y`) physical px that happened at `time`.
fn click_at(cx: &mut Context, em: &mut EventManager, x: f32, y: f32, time: Instant) {
    cx.mouse.cursor_x = x;
    cx.mouse.cursor_y = y;
    for message in
        [WindowEvent::MouseDown(MouseButton::Left), WindowEvent::MouseUp(MouseButton::Left)]
    {
        cx.event_queue.push_back(
            Event::new(message).target(Entity::root()).origin(Entity::root()).time(time),
        );
    }
    em.flush_events(cx, |_| {});
}

/// The double- and triple-clicks the context emits, in order ("d", "t").
fn record(cx: &mut Context) -> Arc<Mutex<Vec<&'static str>>> {
    cx.windows.insert(Entity::root(), WindowState::default());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let s = seen.clone();
    cx.global_listeners.push(Box::new(move |_, event| {
        event.map(|window_event, _| match window_event {
            WindowEvent::MouseDoubleClick(MouseButton::Left) => s.lock().unwrap().push("d"),
            WindowEvent::MouseTripleClick(MouseButton::Left) => s.lock().unwrap().push("t"),
            _ => {}
        });
    }));
    seen
}

#[test]
fn a_double_click_whose_second_press_moved_two_pixels_is_a_double_click() {
    let (cx, em) = (&mut Context::default(), &mut EventManager::new());
    let seen = record(cx);
    let t0 = Instant::now();
    click_at(cx, em, 400.0, 300.0, t0);
    click_at(cx, em, 402.0, 301.0, t0 + 100 * MS);
    assert_eq!(*seen.lock().unwrap(), vec!["d"]);
}

#[test]
fn a_fraction_of_a_pixel_between_the_presses_is_a_double_click() {
    let (cx, em) = (&mut Context::default(), &mut EventManager::new());
    let seen = record(cx);
    let t0 = Instant::now();
    click_at(cx, em, 400.0, 300.0, t0);
    click_at(cx, em, 400.25, 299.5, t0 + 100 * MS);
    assert_eq!(*seen.lock().unwrap(), vec!["d"]);
}

#[test]
fn quick_clicks_on_two_places_are_not_a_double_click() {
    let (cx, em) = (&mut Context::default(), &mut EventManager::new());
    let seen = record(cx);
    let t0 = Instant::now();
    click_at(cx, em, 400.0, 300.0, t0);
    click_at(cx, em, 400.0, 312.0, t0 + 100 * MS);
    click_at(cx, em, 440.0, 300.0, t0 + 200 * MS);
    assert!(seen.lock().unwrap().is_empty(), "{:?}", seen.lock().unwrap());
}

#[test]
fn two_quick_double_clicks_in_one_place_are_two_double_clicks() {
    let (cx, em) = (&mut Context::default(), &mut EventManager::new());
    let seen = record(cx);
    let t0 = Instant::now();
    for i in 0..4u32 {
        click_at(cx, em, 400.0, 300.0, t0 + 120 * i * MS);
    }
    // The third press is a triple-click (a text box selects its line); the fourth ends the second double-click.
    assert_eq!(*seen.lock().unwrap(), vec!["d", "t", "d"]);
}

#[test]
fn three_quick_double_clicks_in_one_place_are_three_double_clicks() {
    let (cx, em) = (&mut Context::default(), &mut EventManager::new());
    let seen = record(cx);
    let t0 = Instant::now();
    for i in 0..6u32 {
        click_at(cx, em, 400.0, 300.0, t0 + 120 * i * MS);
    }
    assert_eq!(*seen.lock().unwrap(), vec!["d", "t", "d", "t", "d"]);
}

#[test]
fn the_slop_follows_the_scale_factor() {
    let (cx, em) = (&mut Context::default(), &mut EventManager::new());
    cx.style.dpi_factor = 2.0;
    let seen = record(cx);
    let t0 = Instant::now();
    // 6 physical px at 200 % is 3 logical px: one double-click.
    click_at(cx, em, 400.0, 300.0, t0);
    click_at(cx, em, 406.0, 300.0, t0 + 100 * MS);
    // 12 physical px at 200 % is 6 logical px: a new click, not a triple.
    click_at(cx, em, 418.0, 300.0, t0 + 200 * MS);
    assert_eq!(*seen.lock().unwrap(), vec!["d"]);
}
