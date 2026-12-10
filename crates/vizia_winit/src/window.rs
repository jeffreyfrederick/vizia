use crate::window_modifiers::WindowModifiers;
use glutin::context::GlProfile;
use vizia_core::context::TreeProps;
use vizia_window::{AnchorTarget, WindowDescription};
#[cfg(target_os = "windows")]
use winit::platform::windows::WindowExtWindows;
#[cfg(target_os = "windows")]
use winit::{platform::windows::WindowAttributesExtWindows, raw_window_handle::RawWindowHandle};

use crate::convert::cursor_icon_to_cursor_icon;
use hashbrown::HashMap;
use std::error::Error;
use std::num::NonZeroU32;
use std::{ffi::CString, sync::Arc};
use winit::raw_window_handle::HasWindowHandle;

use gl_rs as gl;
use glutin::config::Config;
use glutin_winit::DisplayBuilder;

use gl::types::*;

use glutin::{
    config::ConfigTemplateBuilder,
    context::{ContextApi, ContextAttributesBuilder},
    display::GetGlDisplay,
    prelude::*,
    surface::{SurfaceAttributesBuilder, SwapInterval, WindowSurface},
};

use skia_safe::{
    ColorSpace, ColorType, PixelGeometry, Surface, SurfaceProps, SurfacePropsFlags,
    gpu::{
        self, ContextOptions, SurfaceOrigin, backend_render_targets, ganesh::context_options,
        gl::FramebufferInfo,
    },
};

use vizia_core::prelude::*;
use vizia_core::window::CursorImageCache;
use winit::event_loop::ActiveEventLoop;
use winit::window::{CursorGrabMode, CursorIcon, CustomCursor, WindowAttributes, WindowLevel};
use winit::{dpi::*, window::WindowId};

pub struct WinState {
    pub entity: Entity,
    gl_config: Config,
    gl_context: glutin::context::PossiblyCurrentContext,
    pub gl_surface: glutin::surface::Surface<glutin::surface::WindowSurface>,
    pub id: WindowId,
    pub gr_context: skia_safe::gpu::DirectContext,
    pub window: Arc<winit::window::Window>,
    pub surface: skia_safe::Surface,
    pub dirty_surface: skia_safe::Surface,
    pub should_close: bool,
    #[cfg(target_os = "windows")]
    pub is_initially_cloaked: bool,
}

impl Drop for WinState {
    fn drop(&mut self) {
        self.gl_context.make_current(&self.gl_surface).unwrap();
    }
}

impl WinState {
    pub fn new(
        event_loop: &ActiveEventLoop,
        entity: Entity,
        #[allow(unused_mut)] mut window_attributes: WindowAttributes,
        #[allow(unused_variables)] owner: Option<Arc<winit::window::Window>>,
        vsync: bool,
    ) -> Result<Self, Box<dyn Error>> {
        #[cfg(target_os = "windows")]
        let (window, gl_config) = {
            if let Some(owner) = owner {
                let RawWindowHandle::Win32(handle) = owner.window_handle().unwrap().as_raw() else {
                    unreachable!();
                };
                window_attributes = window_attributes.with_owner_window(handle.hwnd.get());
            }

            // The current version of winit spawns new windows with unspecified position/size.
            // As a workaround, we'll hide the window during creation and reveal it afterward.
            let window_attributes = window_attributes.with_visible(false);

            let (window, config) = build_window(event_loop, window_attributes);

            let window = window.expect("Could not create window with OpenGL context");
            // Another problem is the white background that briefly flashes on window creation.
            // To avoid this one we must wait until the first draw is complete before revealing
            // our window. The visible property won't work in this case as it prevents drawing.
            // Instead we use the "cloak" attribute, which hides the window without that issue.
            set_cloak(&window, true);

            (window, config)
        };

        #[cfg(not(target_os = "windows"))]
        let (window, gl_config) = {
            let (window, config) = build_window(event_loop, window_attributes);
            let window = window.expect("Could not create window with OpenGL context");
            (window, config)
        };

        window.set_ime_allowed(true);

        let raw_window_handle = window.window_handle().unwrap().as_raw();

        let gl_display = gl_config.display();

        let context_attributes = ContextAttributesBuilder::new()
            .with_profile(GlProfile::Core)
            .with_context_api(ContextApi::OpenGl(None))
            .build(Some(raw_window_handle));

        let fallback_context_attributes = ContextAttributesBuilder::new()
            .with_profile(GlProfile::Core)
            .with_context_api(ContextApi::Gles(None))
            .build(Some(raw_window_handle));

        let not_current_gl_context = unsafe {
            gl_display.create_context(&gl_config, &context_attributes).unwrap_or_else(|_| {
                gl_display
                    .create_context(&gl_config, &fallback_context_attributes)
                    .expect("failed to create context")
            })
        };

        let (width, height): (u32, u32) = window.inner_size().into();

        let attrs = SurfaceAttributesBuilder::<WindowSurface>::new().with_srgb(Some(true)).build(
            raw_window_handle,
            NonZeroU32::new(width.max(1)).unwrap(),
            NonZeroU32::new(height.max(1)).unwrap(),
        );

        let gl_surface =
            unsafe { gl_config.display().create_window_surface(&gl_config, &attrs).unwrap() };

        let gl_context = not_current_gl_context.make_current(&gl_surface).unwrap();

        // Apply the requested swap interval explicitly rather than relying on the
        // driver default (which users can override, e.g. in the NVIDIA control panel).
        let interval = if vsync {
            SwapInterval::Wait(NonZeroU32::new(1).unwrap())
        } else {
            SwapInterval::DontWait
        };
        if let Err(err) = gl_surface.set_swap_interval(&gl_context, interval) {
            log::warn!("Failed to set swap interval ({interval:?}): {err}");
        }

        // Build skia renderer
        gl::load_with(|s| {
            gl_config.display().get_proc_address(CString::new(s).unwrap().as_c_str())
        });

        let interface = skia_safe::gpu::gl::Interface::new_load_with(|name| {
            if name == "eglGetCurrentDisplay" {
                return std::ptr::null();
            }
            gl_config.display().get_proc_address(CString::new(name).unwrap().as_c_str())
        })
        .expect("Could not create interface");

        // https://github.com/rust-skia/rust-skia/issues/476
        let mut context_options = ContextOptions::new();
        context_options.skip_gl_error_checks = context_options::Enable::Yes;

        let mut gr_context = skia_safe::gpu::direct_contexts::make_gl(interface, &context_options)
            .expect("Could not create direct context");

        let fb_info = {
            let mut fboid: GLint = 0;
            unsafe { gl::GetIntegerv(gl::FRAMEBUFFER_BINDING, &mut fboid) };

            FramebufferInfo {
                fboid: fboid.try_into().unwrap(),
                format: skia_safe::gpu::gl::Format::RGBA8.into(),
                ..Default::default()
            }
        };

        let num_samples = gl_config.num_samples() as usize;
        let stencil_size = gl_config.stencil_size() as usize;

        let mut surface =
            create_surface(&window, fb_info, &mut gr_context, num_samples, stencil_size);

        let inner_size = window.inner_size();

        let dirty_surface = surface
            .new_surface_with_dimensions((inner_size.width as i32, inner_size.height as i32))
            .unwrap();

        #[cfg(target_os = "macos")]
        pin_srgb_color_space(&window);

        // Build our window
        Ok(WinState {
            entity,
            gl_config,
            gl_context,
            id: window.id(),
            gr_context,
            gl_surface,
            window: Arc::new(window),
            surface,
            dirty_surface,
            should_close: false,
            #[cfg(target_os = "windows")]
            is_initially_cloaked: true,
        })
    }

    // Returns a reference to the winit window
    pub fn window(&self) -> &winit::window::Window {
        &self.window
    }

    /// Makes this window's GL context current, unless it already is.
    ///
    /// Each window owns its context and only ever binds it to its own surface,
    /// so "context is current" implies the right surface is bound. Skipping the
    /// redundant `wglMakeCurrent` matters: some drivers (e.g. NVIDIA with
    /// threaded optimization) synchronize with their worker thread on every
    /// make-current call and spin-wait until a pending swap has been presented.
    pub fn make_current(&mut self) {
        if !self.gl_context.is_current() {
            self.gl_context.make_current(&self.gl_surface).unwrap();
        }
    }

    pub fn resize(&mut self, size: PhysicalSize<u32>) {
        self.gl_context.make_current(&self.gl_surface).unwrap();
        let (width, height): (u32, u32) = size.into();

        if width == 0 || height == 0 {
            return;
        }

        let fb_info = {
            let mut fboid: GLint = 0;
            unsafe { gl::GetIntegerv(gl::FRAMEBUFFER_BINDING, &mut fboid) };

            FramebufferInfo {
                fboid: fboid.try_into().unwrap(),
                format: skia_safe::gpu::gl::Format::RGBA8.into(),
                ..Default::default()
            }
        };

        self.surface = create_surface(
            &self.window,
            fb_info,
            &mut self.gr_context,
            self.gl_config.num_samples() as usize,
            self.gl_config.stencil_size() as usize,
        );

        self.dirty_surface = self
            .surface
            .new_surface_with_dimensions((width.max(1) as i32, height.max(1) as i32))
            .unwrap();

        self.gl_surface.resize(
            &self.gl_context,
            NonZeroU32::new(width.max(1)).unwrap(),
            NonZeroU32::new(height.max(1)).unwrap(),
        );
    }

    /// Flushes Skia's GPU work and presents. Returns the time spent in each step.
    pub fn swap_buffers(&mut self) -> (Duration, Duration) {
        let start = Instant::now();
        self.gr_context.flush_and_submit();
        let flushed = Instant::now();
        self.gl_surface.swap_buffers(&self.gl_context).expect("Failed to swap buffers");
        (flushed - start, flushed.elapsed())
    }
}

fn build_window(
    event_loop: &ActiveEventLoop,
    window_attributes: WindowAttributes,
) -> (Option<winit::window::Window>, Config) {
    let template = ConfigTemplateBuilder::new().with_alpha_size(8).with_transparency(true);
    let display_builder = DisplayBuilder::new().with_window_attributes(Some(window_attributes));

    display_builder
        .build(event_loop, template, |configs| {
            // Find the config with the maximum number of samples, so our triangle will
            // be smooth.
            configs
                .reduce(|accum, config| {
                    let transparency_check = config.supports_transparency().unwrap_or(false)
                        & !accum.supports_transparency().unwrap_or(false);

                    if transparency_check || config.num_samples() < accum.num_samples() {
                        config
                    } else {
                        accum
                    }
                })
                .unwrap()
        })
        .unwrap()
}

/// Cloaks the window such that it is not visible to the user, but will still be composited.
///
/// <https://learn.microsoft.com/en-us/windows/win32/api/dwmapi/ne-dwmapi-dwmwindowattribute>
///
#[cfg(target_os = "windows")]
pub fn set_cloak(window: &winit::window::Window, state: bool) -> bool {
    use windows_sys::Win32::{
        Foundation::{BOOL, FALSE, HWND, TRUE},
        Graphics::Dwm::{DWMWA_CLOAK, DwmSetWindowAttribute},
    };

    let RawWindowHandle::Win32(handle) = window.window_handle().unwrap().as_raw() else {
        unreachable!();
    };

    let value = if state { TRUE } else { FALSE };

    let result = unsafe {
        DwmSetWindowAttribute(
            handle.hwnd.get() as HWND,
            DWMWA_CLOAK as u32,
            std::ptr::from_ref(&value).cast(),
            std::mem::size_of::<BOOL>() as u32,
        )
    };

    result == 0 // success
}

pub fn create_surface(
    window: &winit::window::Window,
    fb_info: FramebufferInfo,
    gr_context: &mut skia_safe::gpu::DirectContext,
    num_samples: usize,
    stencil_size: usize,
) -> Surface {
    let size = window.inner_size();
    let size = (
        size.width.try_into().expect("Could not convert width"),
        size.height.try_into().expect("Could not convert height"),
    );

    let backend_render_target =
        backend_render_targets::make_gl(size, num_samples, stencil_size, fb_info);

    let surface_props = SurfaceProps::new_with_text_properties(
        SurfacePropsFlags::default(),
        PixelGeometry::default(),
        0.5,
        0.0,
    );

    gpu::surfaces::wrap_backend_render_target(
        gr_context,
        &backend_render_target,
        SurfaceOrigin::BottomLeft,
        ColorType::RGBA8888,
        ColorSpace::new_srgb(),
        Some(surface_props).as_ref(),
        // None,
    )
    .expect("Could not create skia surface")
}

type WindowCallback = Option<Box<dyn Fn(&mut EventContext)>>;

/// macOS: a `WindowEvent::Redraw` is pending; `Application::about_to_wait` requests the
/// redraw within the frame-rate limit's slots and clears it.
#[cfg(target_os = "macos")]
pub(crate) static REDRAW_PENDING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// A window was given a `CursorImage` it hasn't built yet. Building a platform cursor needs
/// the event loop, so `Application::build_cursor_images` builds it after the event pass.
pub(crate) static CURSOR_IMAGE_PENDING: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

pub struct Window {
    pub window: Option<Arc<winit::window::Window>>,
    pub on_close: WindowCallback,
    pub on_create: WindowCallback,
    pub should_close: bool,
    pub(crate) custom_cursors: Arc<HashMap<CursorIcon, CustomCursor>>,
    /// macOS: the cursor last set, so a repeat of it is skipped (see `SetCursor`).
    #[cfg(target_os = "macos")]
    pub(crate) last_cursor: Option<vizia_core::prelude::CursorIcon>,
    /// macOS: the cursor image last set, so a repeat of it is skipped (see `SetCursorImage`).
    #[cfg(target_os = "macos")]
    pub(crate) last_image: Option<CursorImage>,
    /// The platform cursors built from the app's `CursorImage`s.
    pub(crate) cursor_images: CursorImageCache<CustomCursor>,
    /// An image set before its platform cursor was built (see `CURSOR_IMAGE_PENDING`).
    pub(crate) pending_image: Option<CursorImage>,
}

impl Window {
    fn window(&self) -> &winit::window::Window {
        self.window.as_ref().unwrap()
    }

    /// Builds the platform cursor for the image set last, if it wasn't built yet, and shows it.
    pub(crate) fn build_pending_image(&mut self, event_loop: &ActiveEventLoop) {
        let Some(image) = self.pending_image.take() else { return };
        let Some(window) = self.window.clone() else { return };
        let cursor = self.cursor_images.get_or_build(&image, |image| {
            let (x, y) = image.hotspot();
            let source = CustomCursor::from_rgba(image.rgba(), image.width(), image.height(), x, y)
                .expect("checked by CursorImage::from_rgba");
            event_loop.create_custom_cursor(source)
        });
        window.set_cursor(cursor.clone());
        window.set_cursor_visible(true);
    }

    pub fn new(cx: &mut Context, content: impl 'static + Fn(&mut Context)) -> Handle<Self> {
        Self {
            window: None,
            on_close: None,
            on_create: None,
            should_close: false,
            custom_cursors: Default::default(),
            #[cfg(target_os = "macos")]
            last_cursor: None,
            #[cfg(target_os = "macos")]
            last_image: None,
            cursor_images: Default::default(),
            pending_image: None,
        }
        .build(cx, |cx| {
            cx.windows.insert(
                cx.current(),
                WindowState {
                    content: Some(Arc::new(content)),
                    window_description: WindowDescription::new(),
                    ..Default::default()
                },
            );
            cx.tree.set_window(cx.current(), true);
        })
        .position_type(PositionType::Absolute)
        .anchor_target(AnchorTarget::Window)
    }

    pub fn popup(
        cx: &mut Context,
        is_modal: bool,
        content: impl 'static + Fn(&mut Context),
    ) -> Handle<Self> {
        Self {
            window: None,
            on_close: None,
            on_create: None,
            should_close: false,
            custom_cursors: Default::default(),
            #[cfg(target_os = "macos")]
            last_cursor: None,
            #[cfg(target_os = "macos")]
            last_image: None,
            cursor_images: Default::default(),
            pending_image: None,
        }
        .build(cx, |cx| {
            let parent_window = cx.parent_window();
            if is_modal {
                cx.emit_to(parent_window, WindowEvent::SetEnabled(false));
            }

            cx.windows.insert(
                cx.current(),
                WindowState {
                    owner: Some(parent_window),
                    is_modal: true,
                    content: Some(Arc::new(content)),
                    window_description: WindowDescription::new(),
                    ..Default::default()
                },
            );
            cx.tree.set_window(cx.current(), true);
        })
        .position_type(PositionType::Absolute)
        .anchor_target(AnchorTarget::Window)
        .lock_focus_to_within()
    }
}

/// The user scale factor requested for the application (see `WindowEvent::SetUserScaleFactor`).
///
/// The context has a single scale factor shared by all windows, so the main window's
/// `user_scale_factor` applies to every window.
pub(crate) fn user_scale_factor(cx: &EventContext) -> f64 {
    cx.windows
        .get(&Entity::root())
        .map_or(1.0, |window_state| window_state.window_description.user_scale_factor)
}

/// Converts a size in vizia's logical units (which include the user scale factor) to a winit
/// size, whose logical units only include the system's DPI scaling.
pub(crate) fn scaled_size(size: WindowSize, user_scale_factor: f64) -> LogicalSize<f64> {
    LogicalSize::new(size.width as f64 * user_scale_factor, size.height as f64 * user_scale_factor)
}

impl View for Window {
    fn element(&self) -> Option<&'static str> {
        Some("window")
    }

    fn event(&mut self, cx: &mut EventContext, event: &mut Event) {
        event.map(|window_event, meta| match window_event {
            WindowEvent::Destroyed => {
                let parent_window = cx.parent_window();
                cx.emit_to(parent_window, WindowEvent::SetEnabled(true));
            }

            WindowEvent::GrabCursor(flag) => {
                let grab_mode = if *flag { CursorGrabMode::Locked } else { CursorGrabMode::None };
                self.window().set_cursor_grab(grab_mode).expect("Failed to set cursor grab");
            }

            WindowEvent::SetCursorPosition(x, y) => {
                self.window()
                    .set_cursor_position(winit::dpi::Position::Physical(PhysicalPosition::new(
                        *x as i32, *y as i32,
                    )))
                    .expect("Failed to set cursor position");
            }

            WindowEvent::SetCursor(cursor) => {
                // macOS: winit builds a new NSCursor on every call, and some (move, cell)
                // are read from PDF and plist files each time; a view that sets its cursor
                // on every mouse move during a drag spent ~16% of a core in that
                // (ChipDAW's Overview drag). The window keeps the cursor it was given, so
                // repeating it changes nothing: skip it.
                #[cfg(target_os = "macos")]
                {
                    if self.last_cursor == Some(*cursor) {
                        return;
                    }
                    self.last_cursor = Some(*cursor);
                    self.last_image = None;
                }
                // A cursor set now replaces an image not built yet.
                self.pending_image = None;
                let Some(icon) = cursor_icon_to_cursor_icon(*cursor) else {
                    self.window().set_cursor_visible(false);
                    return;
                };

                if let Some(custom_icon) = self.custom_cursors.get(&icon) {
                    self.window().set_cursor(custom_icon.clone());
                } else {
                    self.window().set_cursor(icon);
                }

                self.window().set_cursor_visible(true);
            }

            WindowEvent::SetCursorImage(image) => {
                #[cfg(target_os = "macos")]
                {
                    if self.last_image.as_ref() == Some(image) {
                        return;
                    }
                    self.last_image = Some(image.clone());
                    self.last_cursor = None;
                }
                if let Some(cursor) = self.cursor_images.get(image) {
                    self.pending_image = None;
                    self.window().set_cursor(cursor.clone());
                    self.window().set_cursor_visible(true);
                } else {
                    self.pending_image = Some(image.clone());
                    CURSOR_IMAGE_PENDING.store(true, std::sync::atomic::Ordering::Relaxed);
                }
            }

            WindowEvent::SetTitle(title) => {
                if let Some(window_state) = cx.windows.get_mut(&cx.current()) {
                    window_state.window_description.title = title.clone();
                }

                if let Some(window) = &self.window {
                    window.set_title(title);
                }
            }

            WindowEvent::SetSize(size) => {
                let user_scale_factor = user_scale_factor(cx);
                let _ = self.window().request_inner_size(scaled_size(*size, user_scale_factor));
            }

            // The min/max sizes are stored so that they can be reapplied when the user scale
            // factor changes.
            WindowEvent::SetMinSize(size) => {
                if let Some(window_state) = cx.windows.get_mut(&cx.current()) {
                    window_state.window_description.min_inner_size = *size;
                }
                let user_scale_factor = user_scale_factor(cx);
                self.window()
                    .set_min_inner_size(size.map(|size| scaled_size(size, user_scale_factor)));
            }

            WindowEvent::SetMaxSize(size) => {
                if let Some(window_state) = cx.windows.get_mut(&cx.current()) {
                    window_state.window_description.max_inner_size = *size;
                }
                let user_scale_factor = user_scale_factor(cx);
                self.window()
                    .set_max_inner_size(size.map(|size| scaled_size(size, user_scale_factor)));
            }

            // Only records the requested factor; the application applies it to every window
            // after the event queue has been flushed.
            WindowEvent::SetUserScaleFactor(factor) => {
                if factor.is_finite() && *factor > 0.0 {
                    if let Some(window_state) = cx.windows.get_mut(&Entity::root()) {
                        window_state.window_description.user_scale_factor = *factor;
                    }
                }
                meta.consume();
            }

            WindowEvent::SetPosition(pos) => {
                self.window().set_outer_position(LogicalPosition::new(pos.x, pos.y));
                meta.consume();
            }

            WindowEvent::SetResizable(flag) => {
                self.window().set_resizable(*flag);
            }

            WindowEvent::SetMinimized(flag) => {
                self.window().set_minimized(*flag);
            }

            WindowEvent::SetMaximized(flag) => {
                self.window().set_maximized(*flag);
            }

            WindowEvent::SetVisible(flag) => {
                self.window().set_visible(*flag);

                meta.consume();
            }

            WindowEvent::SetDecorations(flag) => {
                self.window().set_decorations(*flag);
            }

            WindowEvent::ReloadStyles => {
                cx.reload_styles().unwrap();
            }

            WindowEvent::WindowClose => {
                self.should_close = true;

                cx.close_window();

                if let Some(callback) = &self.on_close {
                    callback(cx);
                }

                meta.consume();
            }

            WindowEvent::FocusNext => {
                cx.focus_next();
            }

            WindowEvent::FocusPrev => {
                cx.focus_prev();
            }

            WindowEvent::Redraw => {
                // macOS: hand the request to `about_to_wait`, which asks for it within
                // the frame-rate limit's slots like every other redraw. Asking the
                // window directly bypassed the limit: `Handle::modify` emits this
                // event, so a binding that modifies a view on every mouse move (a
                // drag) presented a frame per event, ~125 fps under a 60 fps cap on a
                // 320 Hz display. Elsewhere a vsync'd swap paces the frames anyway.
                #[cfg(target_os = "macos")]
                REDRAW_PENDING.store(true, std::sync::atomic::Ordering::Relaxed);
                #[cfg(not(target_os = "macos"))]
                self.window().request_redraw();
            }

            #[allow(unused_variables)]
            WindowEvent::SetEnabled(flag) => {
                #[cfg(target_os = "windows")]
                self.window().set_enable(*flag);

                self.window().focus_window();
            }

            WindowEvent::DragWindow => {
                self.window().drag_window().expect("Failed to init drag window");
                meta.consume();
            }

            WindowEvent::SetAlwaysOnTop(flag) => {
                self.window().set_window_level(if *flag {
                    WindowLevel::AlwaysOnTop
                } else {
                    WindowLevel::Normal
                });
            }

            WindowEvent::SetImeCursorArea(position, size) => {
                let position = PhysicalPosition::new(position.0 as i32, position.1 as i32);
                let size = PhysicalSize::new(size.0, size.1);
                self.window().set_ime_cursor_area(position, size);
            }

            _ => {}
        })
    }
}

impl WindowModifiers for Handle<'_, Window> {
    fn on_close(self, callback: impl Fn(&mut EventContext) + 'static) -> Self {
        self.modify(|window| window.on_close = Some(Box::new(callback)))
    }

    fn on_create(self, callback: impl Fn(&mut EventContext) + 'static) -> Self {
        self.modify(|window| window.on_create = Some(Box::new(callback)))
    }

    fn title<T: ToStringLocalized>(mut self, title: impl Res<T> + Clone + 'static) -> Self {
        let entity = self.entity();
        let initial_title = title.get_value(&self).to_string_local(&self);
        if let Some(win_state) = self.context().windows.get_mut(&entity) {
            win_state.window_description.title = initial_title;
        }

        let getter_for_locale = title.clone();

        self.context().with_current(entity, |cx| {
            title.set_or_bind(cx, move |cx, val| {
                let title_str = val.get_value(cx).to_string_local(cx);
                cx.emit(WindowEvent::SetTitle(title_str));
            });

            let locale = cx.environment().locale;
            locale.set_or_bind(cx, move |cx, _| {
                let title = getter_for_locale.get_value(cx).to_string_local(cx);
                cx.emit(WindowEvent::SetTitle(title));
            });
        });

        self
    }

    fn inner_size<S: Into<WindowSize>>(mut self, size: impl Res<S>) -> Self {
        let entity = self.entity();
        let size = size.get_value(&self).into();
        if let Some(win_state) = self.context().windows.get_mut(&entity) {
            win_state.window_description.inner_size = size;
        }

        self
    }

    fn min_inner_size<S: Into<WindowSize>>(mut self, size: impl Res<Option<S>>) -> Self {
        let entity = self.entity();
        let size = size.get_value(&self).map(|size| size.into());
        if let Some(win_state) = self.context().windows.get_mut(&entity) {
            win_state.window_description.min_inner_size = size;
        }

        self
    }

    fn max_inner_size<S: Into<WindowSize>>(mut self, size: impl Res<Option<S>>) -> Self {
        let entity = self.entity();
        let size = size.get_value(&self).map(|size| size.into());
        if let Some(win_state) = self.context().windows.get_mut(&entity) {
            win_state.window_description.max_inner_size = size;
        }

        self
    }

    fn position<P: Into<vizia_window::WindowPosition>>(mut self, position: impl Res<P>) -> Self {
        let entity = self.entity();
        let pos = Some(position.get_value(&self).into());
        if let Some(win_state) = self.context().windows.get_mut(&entity) {
            win_state.window_description.position = pos;
        }

        self
    }

    fn offset<P: Into<vizia_window::WindowPosition>>(mut self, offset: impl Res<P>) -> Self {
        let entity = self.entity();
        let offset = Some(offset.get_value(&self).into());
        if let Some(win_state) = self.context().windows.get_mut(&entity) {
            win_state.window_description.offset = offset;
        }

        self
    }

    fn anchor<P: Into<vizia_window::Anchor>>(mut self, anchor: impl Res<P>) -> Self {
        let entity = self.entity();
        let anchor = Some(anchor.get_value(&self).into());
        if let Some(win_state) = self.context().windows.get_mut(&entity) {
            win_state.window_description.anchor = anchor;
        }

        self
    }

    fn anchor_target<P: Into<vizia_window::AnchorTarget>>(
        mut self,
        anchor_target: impl Res<P>,
    ) -> Self {
        let entity = self.entity();
        let anchor_target = Some(anchor_target.get_value(&self).into());
        if let Some(win_state) = self.context().windows.get_mut(&entity) {
            win_state.window_description.anchor_target = anchor_target;
        }

        self
    }

    fn parent_anchor<P: Into<Anchor>>(mut self, parent_anchor: impl Res<P>) -> Self {
        let entity = self.entity();
        let parent_anchor = Some(parent_anchor.get_value(&self).into());
        if let Some(win_state) = self.context().windows.get_mut(&entity) {
            win_state.window_description.parent_anchor = parent_anchor;
        }

        self
    }

    fn resizable(mut self, flag: impl Res<bool>) -> Self {
        let entity = self.entity();
        let flag = flag.get_value(&self);
        if let Some(win_state) = self.context().windows.get_mut(&entity) {
            win_state.window_description.resizable = flag;
        }

        self
    }

    fn minimized(mut self, flag: impl Res<bool>) -> Self {
        let entity = self.entity();
        let flag = flag.get_value(&self);
        if let Some(win_state) = self.context().windows.get_mut(&entity) {
            win_state.window_description.minimized = flag;
        }

        self
    }

    fn maximized(mut self, flag: impl Res<bool>) -> Self {
        let entity = self.entity();
        let flag = flag.get_value(&self);
        if let Some(win_state) = self.context().windows.get_mut(&entity) {
            win_state.window_description.maximized = flag;
        }

        self
    }

    fn visible(mut self, flag: impl Res<bool>) -> Self {
        let entity = self.entity();
        let flag = flag.get_value(&self);
        if let Some(win_state) = self.context().windows.get_mut(&entity) {
            win_state.window_description.visible = flag
        }

        self
    }

    fn transparent(mut self, flag: bool) -> Self {
        let entity = self.entity();
        if let Some(win_state) = self.context().windows.get_mut(&entity) {
            win_state.window_description.transparent = flag
        }

        self
    }

    fn decorations(mut self, flag: bool) -> Self {
        let entity = self.entity();
        if let Some(win_state) = self.context().windows.get_mut(&entity) {
            win_state.window_description.decorations = flag
        }

        self
    }

    fn always_on_top(mut self, flag: bool) -> Self {
        let entity = self.entity();
        if let Some(win_state) = self.context().windows.get_mut(&entity) {
            win_state.window_description.always_on_top = flag
        }

        self
    }

    fn vsync(mut self, flag: bool) -> Self {
        let entity = self.entity();
        if let Some(win_state) = self.context().windows.get_mut(&entity) {
            win_state.window_description.vsync = flag
        }

        self
    }

    fn icon(mut self, width: u32, height: u32, image: Vec<u8>) -> Self {
        let entity = self.entity();
        if let Some(win_state) = self.context().windows.get_mut(&entity) {
            win_state.window_description.icon = Some(image);
            win_state.window_description.icon_width = width;
            win_state.window_description.icon_height = height;
        }

        self
    }

    fn enabled_window_buttons(mut self, window_buttons: WindowButtons) -> Self {
        let entity = self.entity();
        if let Some(win_state) = self.context().windows.get_mut(&entity) {
            win_state.window_description.enabled_window_buttons = window_buttons;
        }

        self
    }
}

/// Tags the window's backing store as sRGB, the space Skia renders in.
///
/// Otherwise AppKit tags the window with the colour space of the display it is
/// on. After the window moved to a display with a different profile, the
/// window server colour-matched some frames for the old display and some for
/// the new one, so the whole window flickered between two tints (measured on
/// macOS 26 / M1: 38-67 whole-window flips per 20 s at 60 fps, ~975 uncapped;
/// 0 with this; a resize on the new display also cleared it). Pinning sRGB also
/// makes colours consistent across displays (on a wide-gamut display they are
/// now converted instead of shown slightly oversaturated).
///
/// `[[view window] setColorSpace:[NSColorSpace sRGBColorSpace]]` through the
/// Objective-C runtime, so no new dependency.
#[cfg(target_os = "macos")]
fn pin_srgb_color_space(window: &winit::window::Window) {
    use std::ffi::{c_char, c_void};
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

    #[link(name = "objc", kind = "dylib")]
    unsafe extern "C" {
        fn objc_getClass(name: *const c_char) -> *mut c_void;
        fn sel_registerName(name: *const c_char) -> *mut c_void;
        fn objc_msgSend();
    }
    #[link(name = "AppKit", kind = "framework")]
    unsafe extern "C" {}

    let Ok(handle) = window.window_handle() else { return };
    let RawWindowHandle::AppKit(h) = handle.as_raw() else { return };
    // SAFETY: AppKit calls on the main thread (windows are created there),
    // with objc_msgSend cast to each method's exact signature.
    unsafe {
        let send0: unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void =
            std::mem::transmute(objc_msgSend as unsafe extern "C" fn());
        let send1: unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) =
            std::mem::transmute(objc_msgSend as unsafe extern "C" fn());
        let view = h.ns_view.as_ptr();
        let ns_window = send0(view, sel_registerName(c"window".as_ptr()));
        let class = objc_getClass(c"NSColorSpace".as_ptr());
        if ns_window.is_null() || class.is_null() {
            return;
        }
        let srgb = send0(class, sel_registerName(c"sRGBColorSpace".as_ptr()));
        if !srgb.is_null() {
            send1(ns_window, sel_registerName(c"setColorSpace:".as_ptr()), srgb);
        }
    }
}
