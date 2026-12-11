#![allow(clippy::uninlined_format_args)]
#![allow(mismatched_lifetime_syntaxes)]

#[cfg(feature = "accesskit")]
mod access_state;
#[cfg(all(test, feature = "accesskit"))]
mod access_state_tests;
pub mod application;
mod app_id;
#[cfg(test)]
mod app_id_tests;
mod convert;
mod press_time;
#[cfg(test)]
mod press_time_tests;
mod wayland_drop;
#[cfg(test)]
mod wayland_drop_tests;
#[cfg(target_os = "macos")]
mod vblank;
pub mod window;
pub mod window_modifiers;

pub trait ModifyWindow {
    /// Takes a closure which mutates the parent window of the current view.
    fn modify_window<T>(&mut self, f: impl FnOnce(&winit::window::Window) -> T) -> Option<T>;
    /// Returns a read-only pointer to the parent window of the current view.
    fn window(&self) -> Option<Arc<winit::window::Window>>;
}

use std::sync::Arc;

use vizia_core::{context::TreeProps, prelude::EventContext};
use window::Window;

impl ModifyWindow for EventContext<'_> {
    fn modify_window<T>(&mut self, f: impl FnOnce(&winit::window::Window) -> T) -> Option<T> {
        self.with_current(self.parent_window(), move |cx| {
            cx.get_view::<Window>()
                .and_then(|window| window.window.clone())
                .map(|window| (f)(window.as_ref()))
        })
    }

    fn window(&self) -> Option<Arc<winit::window::Window>> {
        self.get_view_with::<Window>(self.parent_window()).and_then(|window| window.window.clone())
    }
}
