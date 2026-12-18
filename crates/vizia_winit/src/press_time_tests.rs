//! Matching winit's presses with the presses noted beside it, and their OS times.

use crate::press_time::{wayland_button, x11_button, NotedPress, PressQueue, PressTimes};
use vizia_core::prelude::Instant;
use winit::event::MouseButton;

fn press(window: u64, button: MouseButton, os_millis: u32) -> NotedPress {
    NotedPress { window, button, os_millis }
}

#[test]
fn presses_read_together_after_a_slow_frame_keep_their_own_times() {
    let mut queue = PressQueue::default();
    // A slow frame: both presses wait, then winit hands them on one after the other.
    queue.note(press(7, MouseButton::Left, 50_000));
    queue.note(press(7, MouseButton::Left, 50_300));
    assert_eq!(queue.take(7, MouseButton::Left), Some(50_000));
    assert_eq!(queue.take(7, MouseButton::Left), Some(50_300));
    assert_eq!(queue.take(7, MouseButton::Left), None);
}

#[test]
fn a_press_winit_never_handed_on_is_skipped_not_matched_later() {
    let mut queue = PressQueue::default();
    // A press on a window the app doesn't know, then one on ours.
    queue.note(press(9, MouseButton::Left, 1_000));
    queue.note(press(7, MouseButton::Right, 1_100));
    queue.note(press(7, MouseButton::Left, 1_200));
    assert_eq!(queue.take(7, MouseButton::Left), Some(1_200));
    // The skipped ones went with it: the next press matches only what comes after.
    queue.note(press(7, MouseButton::Right, 1_500));
    assert_eq!(queue.take(7, MouseButton::Right), Some(1_500));
}

#[test]
fn a_press_with_nothing_noted_falls_back_to_when_it_was_received() {
    let mut queue = PressQueue::default();
    assert_eq!(queue.take(7, MouseButton::Left), None);

    // No display attached (a test, or a platform without a source): receipt time.
    let mut times = PressTimes::default();
    let received = Instant::now();
    let window = winit::window::WindowId::dummy();
    assert_eq!(times.pressed(window, MouseButton::Left, received), received);
}

#[test]
fn the_queue_keeps_only_the_newest_presses() {
    let mut queue = PressQueue::default();
    for t in 0..100 {
        queue.note(press(7, MouseButton::Left, t));
    }
    assert_eq!(queue.take(7, MouseButton::Left), Some(36));
}

#[test]
fn buttons_map_as_winit_maps_them() {
    assert_eq!(x11_button(1), Some(MouseButton::Left));
    assert_eq!(x11_button(2), Some(MouseButton::Middle));
    assert_eq!(x11_button(3), Some(MouseButton::Right));
    assert_eq!(x11_button(4), None, "the wheel");
    assert_eq!(x11_button(7), None, "the wheel");
    assert_eq!(x11_button(8), Some(MouseButton::Back));
    assert_eq!(x11_button(9), Some(MouseButton::Forward));
    assert_eq!(x11_button(12), Some(MouseButton::Other(12)));
    assert_eq!(wayland_button(0x110), MouseButton::Left);
    assert_eq!(wayland_button(0x111), MouseButton::Right);
    assert_eq!(wayland_button(0x112), MouseButton::Middle);
    assert_eq!(wayland_button(0x113), MouseButton::Back);
    assert_eq!(wayland_button(0x115), MouseButton::Forward);
    assert_eq!(wayland_button(0x120), MouseButton::Other(0x120));
}
