//! The application id reaches the window's attributes (Wayland `app_id`, X11 `WM_CLASS`).

use crate::app_id::with_app_id;

/// winit keeps the name in a private field; its `Debug` output is the only way to read it back.
fn described(id: Option<&str>) -> String {
    format!("{:?}", with_app_id(winit::window::Window::default_attributes(), id))
}

#[test]
fn no_id_leaves_the_attributes_as_they_are() {
    assert_eq!(described(None), format!("{:?}", winit::window::Window::default_attributes()));
}

#[cfg(all(
    any(feature = "x11", feature = "wayland"),
    unix,
    not(any(target_os = "macos", target_os = "ios", target_os = "android"))
))]
#[test]
fn an_id_names_the_window_on_wayland_and_x11() {
    let text = described(Some("com.example.app"));
    assert!(
        text.contains(r#"name: Some(ApplicationName { general: "com.example.app", instance: "com.example.app" })"#),
        "{text}"
    );
}
