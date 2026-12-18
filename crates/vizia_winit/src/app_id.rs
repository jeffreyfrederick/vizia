//! The application's id on Linux and the BSDs: the Wayland `app_id` (xdg-toplevel) and the X11
//! `WM_CLASS`.
//!
//! A desktop matches a window with its `.desktop` file by this id: the taskbar or dock groups the
//! windows under the file's name and icon, and Wayland compositors (Hyprland, GNOME, KDE) name the
//! window's class by it in their window rules. Without one, winit sends no `app_id` on Wayland, and
//! on X11 the class is the executable's name.
//!
//! The id should be the `.desktop` file's name without the extension, in reverse-DNS form
//! (`com.example.App`), per the Desktop Entry Specification's "Desktop File ID". Both halves of the
//! X11 `WM_CLASS` (instance and class) get the same id, so a `.desktop` file's `StartupWMClass`
//! matches it as well.
//!
//! Other platforms have no such id on a window (Windows groups by the process's AppUserModelID,
//! macOS by the bundle), so the attributes go through unchanged there.

use winit::window::WindowAttributes;

/// `attributes` with the application id `id` set, where the platform has one (see the module
/// docs). `None` leaves them as they are.
pub(crate) fn with_app_id(attributes: WindowAttributes, id: Option<&str>) -> WindowAttributes {
    let Some(id) = id else { return attributes };
    #[cfg(all(
        feature = "wayland",
        unix,
        not(any(target_os = "macos", target_os = "ios", target_os = "android"))
    ))]
    {
        // Sets the one name winit keeps for both backends: the Wayland `app_id`, and the X11
        // `WM_CLASS` when the window opens on X11 instead.
        winit::platform::wayland::WindowAttributesExtWayland::with_name(attributes, id, id)
    }
    #[cfg(all(
        feature = "x11",
        not(feature = "wayland"),
        unix,
        not(any(target_os = "macos", target_os = "ios", target_os = "android"))
    ))]
    {
        winit::platform::x11::WindowAttributesExtX11::with_name(attributes, id, id)
    }
    #[cfg(not(all(
        any(feature = "x11", feature = "wayland"),
        unix,
        not(any(target_os = "macos", target_os = "ios", target_os = "android"))
    )))]
    {
        let _ = id;
        attributes
    }
}
