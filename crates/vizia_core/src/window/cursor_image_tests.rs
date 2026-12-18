//! An app can draw its own cursor: a checked RGBA image with a hotspot, sent to the window as
//! `WindowEvent::SetCursorImage`, and built by the backend once per distinct image.

use super::{CursorImage, CursorImageCache, CursorImageError, MAX_CURSOR_IMAGE_SIZE};
use crate::context::WindowState;
use crate::prelude::*;
use std::sync::{Arc, Mutex};

fn pixels(w: u16, h: u16, fill: u8) -> Vec<u8> {
    vec![fill; w as usize * h as usize * 4]
}

#[test]
fn a_well_formed_image_keeps_its_size_hotspot_and_pixels() {
    let mut rgba = pixels(16, 12, 0);
    rgba[4..8].copy_from_slice(&[1, 2, 3, 255]);
    let img = CursorImage::from_rgba(rgba, 16, 12, 3, 11).unwrap();
    assert_eq!((img.width(), img.height(), img.hotspot()), (16, 12, (3, 11)));
    assert_eq!(&img.rgba()[4..8], &[1, 2, 3, 255]);
}

#[test]
fn a_bad_image_is_refused_with_the_reason() {
    assert_eq!(
        CursorImage::from_rgba(pixels(16, 16, 0), 16, 15, 0, 0).unwrap_err(),
        CursorImageError::BadByteCount { expected: 16 * 15 * 4, actual: 16 * 16 * 4 }
    );
    assert_eq!(
        CursorImage::from_rgba(pixels(16, 16, 0), 16, 16, 16, 0).unwrap_err(),
        CursorImageError::HotspotOutside { hotspot_x: 16, hotspot_y: 0 }
    );
    assert_eq!(
        CursorImage::from_rgba(Vec::new(), 0, 0, 0, 0).unwrap_err(),
        CursorImageError::BadSize { width: 0, height: 0 }
    );
    let big = MAX_CURSOR_IMAGE_SIZE + 1;
    assert_eq!(
        CursorImage::from_rgba(pixels(big, 1, 0), big, 1, 0, 0).unwrap_err(),
        CursorImageError::BadSize { width: big, height: 1 }
    );
}

#[test]
fn images_are_equal_when_they_draw_the_same_cursor() {
    let a = CursorImage::from_rgba(pixels(8, 8, 7), 8, 8, 1, 1).unwrap();
    let same_pixels = CursorImage::from_rgba(pixels(8, 8, 7), 8, 8, 1, 1).unwrap();
    let other_hotspot = CursorImage::from_rgba(pixels(8, 8, 7), 8, 8, 2, 1).unwrap();
    let other_pixels = CursorImage::from_rgba(pixels(8, 8, 9), 8, 8, 1, 1).unwrap();
    assert_eq!(a, a.clone());
    assert_eq!(a, same_pixels);
    assert_ne!(a, other_hotspot);
    assert_ne!(a, other_pixels);
}

#[test]
fn the_cache_builds_each_distinct_image_once() {
    let speaker = CursorImage::from_rgba(pixels(8, 8, 1), 8, 8, 0, 0).unwrap();
    let other = CursorImage::from_rgba(pixels(8, 8, 2), 8, 8, 0, 0).unwrap();
    let mut cache: CursorImageCache<u32> = CursorImageCache::default();
    let mut builds = 0;
    let mut build = |_: &CursorImage| {
        builds += 1;
        builds
    };
    assert_eq!(*cache.get_or_build(&speaker, &mut build), 1);
    // Every mouse move sets the cursor again: a clone, or the same pixels anew, is not rebuilt.
    assert_eq!(*cache.get_or_build(&speaker.clone(), &mut build), 1);
    let again = CursorImage::from_rgba(pixels(8, 8, 1), 8, 8, 0, 0).unwrap();
    assert_eq!(*cache.get_or_build(&again, &mut build), 1);
    assert_eq!(*cache.get_or_build(&other, &mut build), 2);
    assert_eq!(cache.get(&speaker), Some(&1));
    assert_eq!(cache.len(), 2);
}

#[test]
fn a_view_sends_the_image_to_its_window() {
    let mut cx = Context::new();
    cx.windows.insert(Entity::root(), WindowState::default());
    let seen: Arc<Mutex<Vec<CursorImage>>> = Arc::default();
    let s = seen.clone();
    cx.add_global_listener(move |_, event| {
        event.map(|we: &WindowEvent, _| {
            if let WindowEvent::SetCursorImage(img) = we {
                s.lock().unwrap().push(img.clone());
            }
        })
    });
    let img = CursorImage::from_rgba(pixels(4, 4, 3), 4, 4, 0, 3).unwrap();
    let sent = img.clone();
    let view = Element::new(&mut cx).entity();
    cx.with_current(view, |cx| cx.emit(WindowEvent::SetCursorImage(sent)));
    let mut cx = crate::backend::BackendContext::new(cx);
    crate::events::EventManager::new().flush_events(cx.context(), |_| {});
    assert_eq!(*seen.lock().unwrap(), vec![img]);
}
