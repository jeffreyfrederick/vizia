//! When a mouse press happened, by the OS's own event time where winit doesn't pass it on.
//!
//! winit 0.30 hands a press to the app without the OS's timestamp, so the app can only tell when
//! its event loop *read* the press. During a slow frame the loop reads nothing: a press that came
//! 300 ms after the one before it is read only when the frame ends, maybe 900 ms after, and a
//! double-click splits into two clicks. The OS stamps each press when it happens (the X server's
//! event time, a Wayland event's `time`). This module reads those stamps beside winit:
//!
//! - X11: winit reads its events through Xlib, and libXi converts each XInput2 event as Xlib
//!   reads it off the wire. We chain our own converter after libXi's for the XInput opcode
//!   (`XESetWireToEventCookie`) and note each button press's window, button and time, in the
//!   order Xlib reads them, which is the order winit hands them on.
//! - Wayland: we make our own `wl_pointer` for each seat on winit's connection, on our own event
//!   queue. The compositor sends every pointer of the client the same events, so ours get the
//!   same presses, with their time, in the same order.
//!
//! When the app gets a press from winit, it takes the oldest noted press with the same window and
//! button (anything older was skipped by winit, such as wheel clicks), and maps its time onto the
//! app's clock with an [`EventClock`]. When there is none, it uses the time the press was received.
//! Other platforms use the time received for now.

// The queue and button maps are used only where there is a source.
#![cfg_attr(
    not(all(
        any(feature = "x11", feature = "wayland"),
        unix,
        not(any(target_os = "macos", target_os = "ios", target_os = "android"))
    )),
    allow(dead_code)
)]

use std::collections::VecDeque;
use vizia_core::events::EventClock;
use vizia_core::prelude::Instant;
use winit::event::MouseButton;
use winit::window::{Window, WindowId};

/// Presses noted beside winit, oldest first.
#[derive(Debug, Default)]
pub(crate) struct PressQueue {
    presses: VecDeque<NotedPress>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct NotedPress {
    /// winit's id of the window: the X window, or the Wayland surface's proxy pointer.
    pub window: u64,
    pub button: MouseButton,
    /// The OS's time of the press, in milliseconds.
    pub os_millis: u32,
}

/// More than this many presses winit never asked for are old: drop the oldest.
const MAX_NOTED: usize = 64;

impl PressQueue {
    pub fn note(&mut self, press: NotedPress) {
        if self.presses.len() == MAX_NOTED {
            self.presses.pop_front();
        }
        self.presses.push_back(press);
    }

    /// The OS time of winit's press on `window` with `button`: the oldest noted one that matches.
    /// Presses noted before it were not handed on by winit, so they are dropped too.
    pub fn take(&mut self, window: u64, button: MouseButton) -> Option<u32> {
        let at = self.presses.iter().position(|p| p.window == window && p.button == button)?;
        let press = self.presses[at];
        self.presses.drain(..=at);
        Some(press.os_millis)
    }
}

/// Stamps winit's presses with when they happened.
#[derive(Default)]
pub(crate) struct PressTimes {
    clock: EventClock,
    #[cfg(all(
        feature = "wayland",
        unix,
        not(any(target_os = "macos", target_os = "ios", target_os = "android"))
    ))]
    wayland: Option<wayland::Presses>,
}

/// Still attached when dropped means `detach` never ran (the event loop ended without `exiting`):
/// winit's display may be gone by now, and destroying our proxies on it would crash. Leak them
/// instead; the process is ending.
impl Drop for PressTimes {
    fn drop(&mut self) {
        #[cfg(all(
            feature = "wayland",
            unix,
            not(any(target_os = "macos", target_os = "ios", target_os = "android"))
        ))]
        {
            if let Some(left) = self.wayland.take() {
                std::mem::forget(left);
            }
        }
    }
}

impl PressTimes {
    /// Starts noting presses on the display `window` is on (once per app).
    pub fn attach(&mut self, window: &Window) {
        #[cfg(all(
            any(feature = "x11", feature = "wayland"),
            unix,
            not(any(target_os = "macos", target_os = "ios", target_os = "android"))
        ))]
        {
            use winit::raw_window_handle::{HasDisplayHandle, RawDisplayHandle};
            let Ok(handle) = window.display_handle() else { return };
            match handle.as_raw() {
                #[cfg(feature = "x11")]
                RawDisplayHandle::Xlib(xlib) => {
                    if let Some(display) = xlib.display {
                        x11::attach(display.as_ptr());
                    }
                }
                #[cfg(feature = "wayland")]
                RawDisplayHandle::Wayland(wl) => {
                    if self.wayland.is_none() {
                        self.wayland = wayland::Presses::new(wl.display.as_ptr());
                    }
                }
                _ => {}
            }
        }
        #[cfg(not(all(
            any(feature = "x11", feature = "wayland"),
            unix,
            not(any(target_os = "macos", target_os = "ios", target_os = "android"))
        )))]
        let _ = window;
    }

    /// When winit's press on `window` with `button`, received at `received`, happened.
    pub fn pressed(&mut self, window: WindowId, button: MouseButton, received: Instant) -> Instant {
        match self.os_millis(u64::from(window), button) {
            Some(os_millis) => self.clock.map(os_millis, received),
            None => received,
        }
    }

    #[allow(unused_variables)]
    fn os_millis(&mut self, window: u64, button: MouseButton) -> Option<u32> {
        #[cfg(all(
            feature = "wayland",
            unix,
            not(any(target_os = "macos", target_os = "ios", target_os = "android"))
        ))]
        if let Some(wayland) = &mut self.wayland {
            return wayland.take(window, button);
        }
        #[cfg(all(
            feature = "x11",
            unix,
            not(any(target_os = "macos", target_os = "ios", target_os = "android"))
        ))]
        if let Some(os_millis) = x11::take(window, button) {
            return Some(os_millis);
        }
        None
    }

    /// Lets go of everything made on the OS's connection. Called when the event loop is exiting,
    /// while winit's connection is still open: `Presses` holds a second handle on winit's Wayland
    /// display, and dropping it destroys our proxies on that display. Once winit's event loop is
    /// dropped the display is disconnected, and destroying them then is a use after free (a
    /// SIGSEGV in `wl_proxy_destroy` at exit). Presses are stamped with the time received after.
    pub fn detach(&mut self) {
        #[cfg(all(
            feature = "wayland",
            unix,
            not(any(target_os = "macos", target_os = "ios", target_os = "android"))
        ))]
        {
            self.wayland = None;
        }
    }

    /// Called once per pass of the event loop: reads what the OS sent our side meanwhile, so
    /// nothing piles up between presses.
    pub fn tick(&mut self) {
        #[cfg(all(
            feature = "wayland",
            unix,
            not(any(target_os = "macos", target_os = "ios", target_os = "android"))
        ))]
        if let Some(wayland) = &mut self.wayland {
            wayland.dispatch();
        }
    }
}

/// winit's button for an X button number (as in winit's X11 backend; 4 to 7 are the wheel).
#[cfg_attr(
    not(all(
        feature = "x11",
        unix,
        not(any(target_os = "macos", target_os = "ios", target_os = "android"))
    )),
    allow(dead_code)
)]
pub(crate) fn x11_button(detail: u32) -> Option<MouseButton> {
    Some(match detail {
        1 => MouseButton::Left,
        2 => MouseButton::Middle,
        3 => MouseButton::Right,
        4..=7 => return None,
        8 => MouseButton::Back,
        9 => MouseButton::Forward,
        x => MouseButton::Other(x as u16),
    })
}

/// winit's button for a Linux input button code (as in winit's Wayland backend).
#[cfg_attr(
    not(all(
        feature = "wayland",
        unix,
        not(any(target_os = "macos", target_os = "ios", target_os = "android"))
    )),
    allow(dead_code)
)]
pub(crate) fn wayland_button(code: u32) -> MouseButton {
    match code {
        0x110 => MouseButton::Left,
        0x111 => MouseButton::Right,
        0x112 => MouseButton::Middle,
        0x113 | 0x116 => MouseButton::Back,
        0x114 | 0x115 => MouseButton::Forward,
        code => MouseButton::Other(code as u16),
    }
}

#[cfg(all(
    feature = "x11",
    unix,
    not(any(target_os = "macos", target_os = "ios", target_os = "android"))
))]
mod x11 {
    use super::{x11_button, NotedPress, PressQueue};
    use std::os::raw::{c_int, c_void};
    use std::sync::{Mutex, OnceLock};
    use winit::event::MouseButton;
    use x11_dl::xinput2::{XIDeviceEvent, XIPointerEmulated, XI_ButtonPress};
    use x11_dl::xlib::{xEvent, Display, XGenericEventCookie, Xlib};

    type WireToCookie =
        unsafe extern "C" fn(*mut Display, *mut XGenericEventCookie, *mut xEvent) -> c_int;

    struct Hook {
        display: usize,
        opcode: c_int,
        /// libXi's converter, which ours runs first.
        previous: WireToCookie,
    }

    static HOOK: OnceLock<Option<Hook>> = OnceLock::new();
    static PRESSES: Mutex<PressQueue> =
        Mutex::new(PressQueue { presses: std::collections::VecDeque::new() });

    pub(super) fn attach(display: *mut c_void) {
        HOOK.get_or_init(|| unsafe { install(display as *mut Display) });
    }

    pub(super) fn take(window: u64, button: MouseButton) -> Option<u32> {
        HOOK.get()?.as_ref()?;
        PRESSES.lock().ok()?.take(window, button)
    }

    /// Chains our converter after libXi's. Runs on the event loop's thread, from inside a winit
    /// callback, so no other Xlib call is reading events meanwhile.
    unsafe fn install(display: *mut Display) -> Option<Hook> {
        let xlib = Xlib::open().ok()?;
        let (mut opcode, mut event, mut error) = (0, 0, 0);
        let name = b"XInputExtension\0".as_ptr() as *const std::os::raw::c_char;
        let found =
            unsafe { (xlib.XQueryExtension)(display, name, &mut opcode, &mut event, &mut error) };
        if found == 0 {
            return None;
        }
        let previous = unsafe { (xlib.XESetWireToEventCookie)(display, opcode, Some(convert)) };
        let Some(previous) = previous else {
            // Nobody converts XInput2 events (winit always uses them): put things back.
            unsafe { (xlib.XESetWireToEventCookie)(display, opcode, None) };
            return None;
        };
        // Xlib stays loaded: winit has it open for as long as the display lives.
        std::mem::forget(xlib);
        Some(Hook { display: display as usize, opcode, previous })
    }

    /// Xlib calls this for each XInput2 event it reads, before anyone handles it.
    unsafe extern "C" fn convert(
        display: *mut Display,
        cookie: *mut XGenericEventCookie,
        wire: *mut xEvent,
    ) -> c_int {
        // HOOK is set right after Xlib takes our converter; nothing reads events in between.
        let Some(Some(hook)) = HOOK.get() else { return 0 };
        let converted = unsafe { (hook.previous)(display, cookie, wire) };
        if converted == 0 || cookie.is_null() || display as usize != hook.display {
            return converted;
        }
        let cookie = unsafe { &*cookie };
        if cookie.extension != hook.opcode
            || cookie.evtype != XI_ButtonPress
            || cookie.data.is_null()
        {
            return converted;
        }
        let event = unsafe { &*(cookie.data as *const XIDeviceEvent) };
        // winit drops presses emulated from touch, and turns 4 to 7 into wheel events.
        if event.flags & XIPointerEmulated != 0 {
            return converted;
        }
        if let Some(button) = x11_button(event.detail as u32) {
            if let Ok(mut presses) = PRESSES.lock() {
                presses.note(NotedPress {
                    window: event.event as u64,
                    button,
                    os_millis: event.time as u32,
                });
            }
        }
        converted
    }
}

#[cfg(all(
    feature = "wayland",
    unix,
    not(any(target_os = "macos", target_os = "ios", target_os = "android"))
))]
mod wayland {
    use super::{wayland_button, NotedPress, PressQueue};
    use std::os::raw::c_void;
    use wayland_backend::client::Backend;
    use wayland_client::protocol::{wl_pointer, wl_registry, wl_seat};
    use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum};
    use winit::event::MouseButton;

    /// Our own pointers on winit's connection, on our own queue.
    pub(super) struct Presses {
        queue: EventQueue<State>,
        state: State,
    }

    #[derive(Default)]
    struct State {
        seats: Vec<(wl_seat::WlSeat, Option<wl_pointer::WlPointer>)>,
        /// The surface each pointer is over (winit's window id: the surface's proxy pointer).
        over: Vec<(wl_pointer::WlPointer, u64)>,
        presses: PressQueue,
    }

    impl Presses {
        pub fn new(display: *mut c_void) -> Option<Self> {
            // Safety: winit's display outlives the app's windows, and so this.
            let backend = unsafe { Backend::from_foreign_display(display.cast()) };
            let connection = Connection::from_backend(backend);
            let mut queue = connection.new_event_queue();
            let _registry = connection.display().get_registry(&queue.handle(), ());
            let mut state = State::default();
            // The seats, then their pointers.
            queue.roundtrip(&mut state).ok()?;
            queue.roundtrip(&mut state).ok()?;
            Some(Self { queue, state })
        }

        pub fn take(&mut self, window: u64, button: MouseButton) -> Option<u32> {
            self.dispatch();
            if let found @ Some(_) = self.state.presses.take(window, button) {
                return found;
            }
            // winit's read may have stopped short of ours: read what is there, without waiting.
            if let Some(guard) = self.queue.prepare_read() {
                let _ = guard.read();
            }
            self.dispatch();
            self.state.presses.take(window, button)
        }

        pub fn dispatch(&mut self) {
            let _ = self.queue.dispatch_pending(&mut self.state);
        }
    }

    impl Dispatch<wl_registry::WlRegistry, ()> for State {
        fn event(
            state: &mut Self,
            registry: &wl_registry::WlRegistry,
            event: wl_registry::Event,
            _: &(),
            _: &Connection,
            qh: &QueueHandle<Self>,
        ) {
            if let wl_registry::Event::Global { name, interface, version } = event {
                if interface == wl_seat::WlSeat::interface().name {
                    let seat = registry.bind::<wl_seat::WlSeat, _, _>(name, version.min(5), qh, ());
                    state.seats.push((seat, None));
                }
            }
        }
    }

    impl Dispatch<wl_seat::WlSeat, ()> for State {
        fn event(
            state: &mut Self,
            seat: &wl_seat::WlSeat,
            event: wl_seat::Event,
            _: &(),
            _: &Connection,
            qh: &QueueHandle<Self>,
        ) {
            let wl_seat::Event::Capabilities { capabilities: WEnum::Value(capabilities) } = event
            else {
                return;
            };
            let has_pointer = capabilities.contains(wl_seat::Capability::Pointer);
            let Some((_, pointer)) = state.seats.iter_mut().find(|(s, _)| s.id() == seat.id())
            else {
                return;
            };
            match (has_pointer, pointer.take()) {
                (true, None) => *pointer = Some(seat.get_pointer(qh, ())),
                (true, Some(kept)) => *pointer = Some(kept),
                (false, Some(gone)) => {
                    state.over.retain(|(p, _)| p.id() != gone.id());
                    if gone.version() >= 3 {
                        gone.release();
                    }
                }
                (false, None) => {}
            }
        }
    }

    impl Dispatch<wl_pointer::WlPointer, ()> for State {
        fn event(
            state: &mut Self,
            pointer: &wl_pointer::WlPointer,
            event: wl_pointer::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            match event {
                wl_pointer::Event::Enter { surface, .. } => {
                    state.over.retain(|(p, _)| p.id() != pointer.id());
                    state.over.push((pointer.clone(), surface.id().as_ptr() as u64));
                }
                wl_pointer::Event::Leave { .. } => {
                    state.over.retain(|(p, _)| p.id() != pointer.id())
                }
                wl_pointer::Event::Button {
                    time,
                    button,
                    state: WEnum::Value(wl_pointer::ButtonState::Pressed),
                    ..
                } => {
                    // Over a decoration's subsurface the window id doesn't match: winit makes
                    // those frame clicks, not presses, and `take` never asks for them.
                    if let Some((_, window)) =
                        state.over.iter().find(|(p, _)| p.id() == pointer.id())
                    {
                        state.presses.note(NotedPress {
                            window: *window,
                            button: wayland_button(button),
                            os_millis: time,
                        });
                    }
                }
                _ => {}
            }
        }
    }
}
