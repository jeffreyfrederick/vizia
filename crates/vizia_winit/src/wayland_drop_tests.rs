//! Files dropped on a window under Wayland: the `text/uri-list` the source sends, and the order of
//! the events a drag over the window gives the app (`wayland_drop.rs`).

use std::path::PathBuf;

#[cfg(unix)]
use crate::wayland_drop::parse_uri_list;
use crate::wayland_drop::{DragTrack, DropEvent};

const W: u64 = 7;

fn paths(list: &[&str]) -> Vec<PathBuf> {
    list.iter().map(PathBuf::from).collect()
}

#[test]
#[cfg(unix)]
fn a_uri_list_gives_the_local_files_in_order() {
    let list = b"file:///music/a%20song.mid\r\n# a comment\r\nfile://localhost/music/b.mid\r\n";
    assert_eq!(parse_uri_list(list), paths(&["/music/a song.mid", "/music/b.mid"]));
}

#[test]
#[cfg(unix)]
fn a_uri_list_skips_what_is_not_a_local_file() {
    // Other hosts and schemes can't be opened as files; an empty line or a lone LF is no file.
    let list = b"https://example.com/a.mid\nfile://elsewhere/c.mid\n\nfile:///d.mid";
    assert_eq!(parse_uri_list(list), paths(&["/d.mid"]));
    assert_eq!(parse_uri_list(b""), Vec::<PathBuf>::new());
}

#[test]
#[cfg(unix)]
fn percent_escapes_decode_to_bytes_not_characters() {
    // UTF-8 "é" is two escaped bytes; a stray "%" stays as it is.
    assert_eq!(parse_uri_list(b"file:///tmp/caf%C3%A9%2.mid"), paths(&["/tmp/café%2.mid"]));
}

#[test]
fn the_files_come_before_any_motion_and_then_the_cursor_follows() {
    let mut t = DragTrack::default();
    // The file names are still on their way at enter: nothing for the app yet.
    assert_eq!(t.enter(W, 10.0, 20.0), vec![]);
    assert_eq!(t.motion(11.0, 21.0), vec![]);
    assert_eq!(
        t.paths(paths(&["/a.mid"])),
        vec![
            DropEvent::Hovered { window: W, path: PathBuf::from("/a.mid") },
            DropEvent::Moved { window: W, x: 11.0, y: 21.0 },
        ]
    );
    assert_eq!(t.motion(40.5, 60.0), vec![DropEvent::Moved { window: W, x: 40.5, y: 60.0 }]);
    assert_eq!(t.drop(), vec![DropEvent::Dropped { window: W, path: PathBuf::from("/a.mid") }]);
    assert!(!t.active(), "the drop ends the drag");
    // Some compositors send a leave after the drop: it cancels nothing.
    assert_eq!(t.leave(), vec![]);
}

#[test]
fn a_drop_before_the_names_arrive_waits_for_them() {
    let mut t = DragTrack::default();
    t.enter(W, 1.0, 2.0);
    assert_eq!(t.drop(), vec![]);
    assert!(t.active(), "still waiting for the file names");
    assert_eq!(t.leave(), vec![], "a leave after the drop doesn't cancel it");
    assert_eq!(
        t.paths(paths(&["/a.mid", "/b.mid"])),
        vec![
            DropEvent::Hovered { window: W, path: PathBuf::from("/a.mid") },
            DropEvent::Hovered { window: W, path: PathBuf::from("/b.mid") },
            DropEvent::Moved { window: W, x: 1.0, y: 2.0 },
            DropEvent::Dropped { window: W, path: PathBuf::from("/a.mid") },
            DropEvent::Dropped { window: W, path: PathBuf::from("/b.mid") },
        ]
    );
    assert!(!t.active());
}

#[test]
fn leaving_cancels_the_hover_once() {
    let mut t = DragTrack::default();
    t.enter(W, 1.0, 2.0);
    t.paths(paths(&["/a.mid"]));
    assert_eq!(t.leave(), vec![DropEvent::Cancelled { window: W }]);
    assert!(!t.active());
    assert_eq!(t.leave(), vec![]);
    assert_eq!(t.motion(3.0, 4.0), vec![], "no motion outside a drag");
}

#[test]
fn leaving_before_the_names_arrive_tells_the_app_nothing() {
    let mut t = DragTrack::default();
    t.enter(W, 1.0, 2.0);
    assert_eq!(t.leave(), vec![]);
    // The names that arrive afterwards belong to no drag.
    assert_eq!(t.paths(paths(&["/a.mid"])), vec![]);
}

#[test]
fn a_drag_with_no_files_is_never_shown_or_dropped() {
    let mut t = DragTrack::default();
    t.enter(W, 1.0, 2.0);
    assert_eq!(t.paths(vec![]), vec![]);
    assert_eq!(t.motion(5.0, 5.0), vec![]);
    assert_eq!(t.drop(), vec![]);
    assert!(!t.active());
}

#[test]
fn entering_another_window_cancels_the_first() {
    let mut t = DragTrack::default();
    t.enter(W, 1.0, 2.0);
    t.paths(paths(&["/a.mid"]));
    assert_eq!(t.enter(W + 1, 5.0, 6.0), vec![DropEvent::Cancelled { window: W }]);
    assert_eq!(
        t.paths(paths(&["/a.mid"])),
        vec![
            DropEvent::Hovered { window: W + 1, path: PathBuf::from("/a.mid") },
            DropEvent::Moved { window: W + 1, x: 5.0, y: 6.0 },
        ]
    );
}
