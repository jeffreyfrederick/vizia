//! Files dragged from the desktop onto a window under Wayland.
//!
//! winit 0.30 implements file drag and drop on Windows, macOS and X11, but not on Wayland: there,
//! `HoveredFile` and `DroppedFile` never come. This module adds it beside winit, the way
//! `press_time.rs` reads presses: our own `wl_data_device` for each seat on winit's connection, on
//! our own event queue. The app gets the same vizia events winit's drops give elsewhere:
//! `FileHover` for each file when a drag of files enters a window, `Drop(File)` for each on the
//! drop, `FileHoverCancelled` when it leaves. Unlike the other platforms, the pointer's place over
//! the window comes with the drag (`MouseMove`), so the app can show where the drop will land.
//!
//! The protocol: a drag that enters a window offers MIME types. We accept `text/uri-list` with the
//! copy action only (a source asked to move a file deletes it afterwards) and ask for the list at
//! once, since the app wants the names during the hover. The source writes them into a pipe; a
//! short-lived thread reads it and wakes the event loop. On the drop we finish the offer.
//!
//! Only one `wl_data_device` per seat should exist in a client: compositors send a drag to only one
//! of them (weston the newest, others the oldest). vizia doesn't use the Wayland clipboard, so ours
//! is the only one; a Wayland clipboard added later must share it.
#![cfg_attr(
    not(all(
        feature = "wayland",
        unix,
        not(any(target_os = "macos", target_os = "ios", target_os = "android"))
    )),
    allow(dead_code)
)]

// A URI's path is bytes, made a path as they are: only Unix has `OsStrExt` (and only Linux and
// the BSDs have Wayland, so the parser is left out where it can't be used).
#[cfg(unix)]
use std::ffi::OsStr;
#[cfg(unix)]
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;

/// What a drag over a window means to the app, in order.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum DropEvent {
    /// A file of the drag (one event per file), when the drag's file names are known.
    Hovered { window: u64, path: PathBuf },
    /// The pointer over the window during the drag, in logical px from the window's top left.
    Moved { window: u64, x: f64, y: f64 },
    /// The drag left the window, or ended elsewhere, after `Hovered`.
    Cancelled { window: u64 },
    /// A file of the drop (one event per file).
    Dropped { window: u64, path: PathBuf },
}

/// The local files of a `text/uri-list` (RFC 2483): `file:` URIs with no host or `localhost`,
/// percent escapes decoded to bytes. Comments, other schemes and other hosts are left out.
#[cfg(unix)]
pub(crate) fn parse_uri_list(list: &[u8]) -> Vec<PathBuf> {
    list.split(|&b| b == b'\n')
        .map(|line| line.strip_suffix(b"\r").unwrap_or(line))
        .filter(|line| !line.is_empty() && !line.starts_with(b"#"))
        .filter_map(|uri| {
            let rest = uri.strip_prefix(b"file://")?;
            let rest = rest.strip_prefix(b"localhost").unwrap_or(rest);
            rest.starts_with(b"/").then(|| PathBuf::from(OsStr::from_bytes(&percent_decode(rest))))
        })
        .collect()
}

#[cfg(unix)]
fn percent_decode(s: &[u8]) -> Vec<u8> {
    fn hex(b: u8) -> Option<u8> {
        (b as char).to_digit(16).map(|d| d as u8)
    }
    let mut out = Vec::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        if s[i] == b'%' && i + 2 < s.len() {
            if let (Some(h), Some(l)) = (hex(s[i + 1]), hex(s[i + 2])) {
                out.push(h << 4 | l);
                i += 3;
                continue;
            }
        }
        out.push(s[i]);
        i += 1;
    }
    out
}

/// One drag over our windows, from enter to the drop or the leave; it knows nothing of Wayland's
/// objects, so its order can be tested.
#[derive(Debug, Default)]
pub(crate) struct DragTrack {
    drag: Option<Drag>,
}

#[derive(Debug)]
struct Drag {
    window: u64,
    pos: (f64, f64),
    /// The drag's local files, once the source has sent them.
    paths: Option<Vec<PathBuf>>,
    dropped: bool,
}

impl DragTrack {
    /// Whether a drag is over a window, or dropped and waiting for its file names.
    pub fn active(&self) -> bool {
        self.drag.is_some()
    }

    /// A drag entered `window` at (`x`, `y`); a drag before it ends.
    pub fn enter(&mut self, window: u64, x: f64, y: f64) -> Vec<DropEvent> {
        let out = self.leave();
        self.drag = Some(Drag { window, pos: (x, y), paths: None, dropped: false });
        out
    }

    pub fn motion(&mut self, x: f64, y: f64) -> Vec<DropEvent> {
        match &mut self.drag {
            Some(d) if !d.dropped => {
                d.pos = (x, y);
                match &d.paths {
                    Some(p) if !p.is_empty() => {
                        vec![DropEvent::Moved { window: d.window, x, y }]
                    }
                    _ => vec![],
                }
            }
            _ => vec![],
        }
    }

    /// The drag's file names arrived.
    pub fn paths(&mut self, paths: Vec<PathBuf>) -> Vec<DropEvent> {
        let Some(d) = &mut self.drag else { return vec![] };
        if d.paths.is_some() {
            return vec![];
        }
        let window = d.window;
        let mut out: Vec<DropEvent> =
            paths.iter().map(|p| DropEvent::Hovered { window, path: p.clone() }).collect();
        if !paths.is_empty() {
            out.push(DropEvent::Moved { window, x: d.pos.0, y: d.pos.1 });
        }
        d.paths = Some(paths);
        if d.dropped {
            out.extend(self.drop());
        }
        out
    }

    /// The drop: the files, or nothing yet while their names are on their way.
    pub fn drop(&mut self) -> Vec<DropEvent> {
        let Some(d) = &mut self.drag else { return vec![] };
        d.dropped = true;
        let Some(paths) = &d.paths else { return vec![] };
        let window = d.window;
        let out = paths.iter().map(|p| DropEvent::Dropped { window, path: p.clone() }).collect();
        self.drag = None;
        out
    }

    /// The drag left. After a drop it's still the drop's (the names may be on their way).
    pub fn leave(&mut self) -> Vec<DropEvent> {
        match &self.drag {
            Some(d) if d.dropped => vec![],
            Some(d) => {
                let out = match &d.paths {
                    Some(p) if !p.is_empty() => vec![DropEvent::Cancelled { window: d.window }],
                    _ => vec![],
                };
                self.drag = None;
                out
            }
            None => vec![],
        }
    }
}

/// Wayland file drops for the app's windows, read beside winit.
#[derive(Default)]
pub(crate) struct WaylandDrops {
    #[cfg(all(
        feature = "wayland",
        unix,
        not(any(target_os = "macos", target_os = "ios", target_os = "android"))
    ))]
    inner: Option<wayland::Drops>,
}

/// Still attached when dropped means `detach` never ran (the event loop ended without `exiting`):
/// winit's display may be gone by now, and destroying our proxies on it would crash. Leak them
/// instead; the process is ending.
impl Drop for WaylandDrops {
    fn drop(&mut self) {
        #[cfg(all(
            feature = "wayland",
            unix,
            not(any(target_os = "macos", target_os = "ios", target_os = "android"))
        ))]
        {
            if let Some(left) = self.inner.take() {
                std::mem::forget(left);
            }
        }
    }
}

impl WaylandDrops {
    /// Starts taking drops on the display `window` is on, if it's a Wayland one (once per app).
    /// `wake` wakes the event loop when a drag's file names have been read.
    #[allow(unused_variables)]
    pub fn attach(&mut self, window: &winit::window::Window, wake: impl Fn() + Send + 'static) {
        #[cfg(all(
            feature = "wayland",
            unix,
            not(any(target_os = "macos", target_os = "ios", target_os = "android"))
        ))]
        {
            use winit::raw_window_handle::{HasDisplayHandle, RawDisplayHandle};
            if self.inner.is_some() {
                return;
            }
            let Ok(handle) = window.display_handle() else { return };
            if let RawDisplayHandle::Wayland(wl) = handle.as_raw() {
                self.inner = wayland::Drops::new(wl.display.as_ptr(), Box::new(wake));
            }
        }
    }

    /// Lets go of everything made on winit's Wayland connection. Called when the event loop is
    /// exiting, while the connection is still open: after winit's event loop is dropped the
    /// display is disconnected, and destroying our proxies then is a use after free (see
    /// `PressTimes::detach`).
    pub fn detach(&mut self) {
        #[cfg(all(
            feature = "wayland",
            unix,
            not(any(target_os = "macos", target_os = "ios", target_os = "android"))
        ))]
        {
            self.inner = None;
        }
    }

    /// What happened to drags since the last call (once per pass of the event loop).
    pub fn tick(&mut self) -> Vec<DropEvent> {
        #[cfg(all(
            feature = "wayland",
            unix,
            not(any(target_os = "macos", target_os = "ios", target_os = "android"))
        ))]
        if let Some(inner) = &mut self.inner {
            return inner.tick();
        }
        Vec::new()
    }
}

#[cfg(all(
    feature = "wayland",
    unix,
    not(any(target_os = "macos", target_os = "ios", target_os = "android"))
))]
mod wayland {
    use super::{parse_uri_list, DragTrack, DropEvent};
    use std::io::Read;
    use std::os::fd::AsFd;
    use std::os::raw::c_void;
    use std::os::unix::net::UnixStream;
    use std::path::PathBuf;
    use std::sync::mpsc::{channel, Receiver, TryRecvError};
    use std::sync::{Arc, Mutex};
    use wayland_backend::client::Backend;
    use wayland_client::protocol::wl_data_device_manager::DndAction;
    use wayland_client::protocol::{
        wl_data_device, wl_data_device_manager, wl_data_offer, wl_registry, wl_seat,
    };
    use wayland_client::{
        event_created_child, Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum,
    };

    const URI_LIST: &str = "text/uri-list";
    /// More than this is no list of files.
    const MAX_LIST: u64 = 1 << 20;

    type Wake = Arc<dyn Fn() + Send + Sync>;

    pub(super) struct Drops {
        queue: EventQueue<State>,
        state: State,
    }

    struct State {
        manager: Option<wl_data_device_manager::WlDataDeviceManager>,
        seats: Vec<(wl_seat::WlSeat, Option<wl_data_device::WlDataDevice>)>,
        /// The offer of the drag over a window, its enter's serial and its last action, while it
        /// lasts.
        offer: Option<(wl_data_offer::WlDataOffer, u32, Option<DndAction>)>,
        /// The drag was dropped on a window (its offer is finished when done).
        dropped: bool,
        /// The file names on their way from the drag's source.
        reading: Option<Receiver<Vec<PathBuf>>>,
        track: DragTrack,
        out: Vec<DropEvent>,
        wake: Wake,
    }

    /// The MIME types an offer announced (they come before its enter).
    #[derive(Default)]
    struct Mimes(Mutex<Vec<String>>);

    impl Drops {
        pub fn new(display: *mut c_void, wake: Box<dyn Fn() + Send>) -> Option<Self> {
            // Safety: winit's display outlives the app's windows, and so this.
            let backend = unsafe { Backend::from_foreign_display(display.cast()) };
            let connection = Connection::from_backend(backend);
            let mut queue = connection.new_event_queue();
            let _registry = connection.display().get_registry(&queue.handle(), ());
            let wake = Mutex::new(wake);
            let mut state = State {
                manager: None,
                seats: Vec::new(),
                offer: None,
                dropped: false,
                reading: None,
                track: DragTrack::default(),
                out: Vec::new(),
                wake: Arc::new(move || {
                    if let Ok(wake) = wake.lock() {
                        wake()
                    }
                }),
            };
            // The globals, then the seats' capabilities.
            queue.roundtrip(&mut state).ok()?;
            state.manager.as_ref()?;
            state.add_devices(&queue.handle());
            queue.roundtrip(&mut state).ok()?;
            Some(Self { queue, state })
        }

        pub fn tick(&mut self) -> Vec<DropEvent> {
            let _ = self.queue.dispatch_pending(&mut self.state);
            let state = &mut self.state;
            if let Some(rx) = &state.reading {
                let paths = match rx.try_recv() {
                    Ok(paths) => Some(paths),
                    Err(TryRecvError::Disconnected) => Some(Vec::new()),
                    Err(TryRecvError::Empty) => None,
                };
                if let Some(paths) = paths {
                    state.reading = None;
                    if paths.is_empty() {
                        // Nothing we can open: refuse the drop.
                        if let Some((offer, serial, _)) = &state.offer {
                            offer.accept(*serial, None);
                        }
                    }
                    let events = state.track.paths(paths);
                    state.out.extend(events);
                    state.end_if_done();
                }
            }
            std::mem::take(&mut state.out)
        }
    }

    impl State {
        fn add_devices(&mut self, qh: &QueueHandle<Self>) {
            let Some(manager) = &self.manager else { return };
            for (seat, device) in &mut self.seats {
                if device.is_none() {
                    *device = Some(manager.get_data_device(seat, qh, ()));
                }
            }
        }

        /// The offer is done with once the drag is (dropped and its files given, or gone).
        fn end_if_done(&mut self) {
            if self.track.active() {
                return;
            }
            self.reading = None;
            if let Some((offer, _, action)) = self.offer.take() {
                // `finish` only after a drop that was accepted with an action.
                if self.dropped && offer.version() >= 3 && action == Some(DndAction::Copy) {
                    offer.finish();
                }
                offer.destroy();
            }
            self.dropped = false;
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
            match event {
                wl_registry::Event::Global { name, interface, version } => {
                    if interface == wl_seat::WlSeat::interface().name {
                        let seat =
                            registry.bind::<wl_seat::WlSeat, _, _>(name, version.min(5), qh, ());
                        state.seats.push((seat, None));
                        state.add_devices(qh);
                    } else if interface
                        == wl_data_device_manager::WlDataDeviceManager::interface().name
                        && state.manager.is_none()
                    {
                        state.manager = Some(registry.bind(name, version.min(3), qh, ()));
                    }
                }
                wl_registry::Event::GlobalRemove { .. } => {}
                _ => {}
            }
        }
    }

    impl Dispatch<wl_seat::WlSeat, ()> for State {
        fn event(
            _: &mut Self,
            _: &wl_seat::WlSeat,
            _: wl_seat::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }

    impl Dispatch<wl_data_device_manager::WlDataDeviceManager, ()> for State {
        fn event(
            _: &mut Self,
            _: &wl_data_device_manager::WlDataDeviceManager,
            _: wl_data_device_manager::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }

    impl Dispatch<wl_data_device::WlDataDevice, ()> for State {
        fn event(
            state: &mut Self,
            _: &wl_data_device::WlDataDevice,
            event: wl_data_device::Event,
            _: &(),
            conn: &Connection,
            _: &QueueHandle<Self>,
        ) {
            match event {
                wl_data_device::Event::Enter { serial, surface, x, y, id } => {
                    // A drag before this one is over.
                    let events = state.track.leave();
                    state.out.extend(events);
                    state.dropped = false;
                    state.track = DragTrack::default();
                    state.end_if_done();
                    let Some(offer) = id else { return };
                    let has_files = offer
                        .data::<Mimes>()
                        .and_then(|m| m.0.lock().ok().map(|m| m.iter().any(|t| t == URI_LIST)))
                        .unwrap_or(false);
                    if !has_files {
                        offer.accept(serial, None);
                        offer.destroy();
                        return;
                    }
                    // winit's window id is the surface's proxy pointer (a decoration's
                    // subsurface matches no window, and the app ignores it).
                    let window = surface.id().as_ptr() as u64;
                    offer.accept(serial, Some(URI_LIST.into()));
                    if offer.version() >= 3 {
                        offer.set_actions(DndAction::Copy, DndAction::Copy);
                    }
                    state.reading = read_list(&offer, conn, state.wake.clone());
                    let events = state.track.enter(window, x, y);
                    state.out.extend(events);
                    state.offer = Some((offer, serial, None));
                }
                wl_data_device::Event::Motion { x, y, .. } => {
                    let events = state.track.motion(x, y);
                    state.out.extend(events);
                }
                wl_data_device::Event::Drop => {
                    if state.offer.is_some() {
                        state.dropped = true;
                    }
                    let events = state.track.drop();
                    state.out.extend(events);
                    state.end_if_done();
                }
                wl_data_device::Event::Leave => {
                    let events = state.track.leave();
                    state.out.extend(events);
                    state.end_if_done();
                }
                wl_data_device::Event::Selection { id } => {
                    // The clipboard isn't ours to read.
                    if let Some(offer) = id {
                        offer.destroy();
                    }
                }
                _ => {}
            }
        }

        event_created_child!(State, wl_data_device::WlDataDevice, [
            wl_data_device::EVT_DATA_OFFER_OPCODE => (wl_data_offer::WlDataOffer, Mimes::default()),
        ]);
    }

    impl Dispatch<wl_data_offer::WlDataOffer, Mimes> for State {
        fn event(
            state: &mut Self,
            offer: &wl_data_offer::WlDataOffer,
            event: wl_data_offer::Event,
            mimes: &Mimes,
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            match event {
                wl_data_offer::Event::Offer { mime_type } => {
                    if let Ok(mut m) = mimes.0.lock() {
                        m.push(mime_type);
                    }
                }
                wl_data_offer::Event::Action { dnd_action: WEnum::Value(action) } => {
                    if let Some((current, _, last)) = &mut state.offer {
                        if current.id() == offer.id() {
                            *last = Some(action);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    /// Asks the source for the drag's file list and reads it on a short-lived thread, which wakes
    /// the event loop when it's done.
    fn read_list(
        offer: &wl_data_offer::WlDataOffer,
        conn: &Connection,
        wake: Wake,
    ) -> Option<Receiver<Vec<PathBuf>>> {
        let (reader, writer) = UnixStream::pair().ok()?;
        offer.receive(URI_LIST.into(), writer.as_fd());
        // Our end of the writer closes, so the read ends when the source closes its copy.
        drop(writer);
        let _ = conn.flush();
        let (tx, rx) = channel();
        std::thread::Builder::new()
            .name("wayland-drop".into())
            .spawn(move || {
                let mut list = Vec::new();
                let _ = reader.take(MAX_LIST).read_to_end(&mut list);
                let _ = tx.send(parse_uri_list(&list));
                wake();
            })
            .ok()?;
        Some(rx)
    }
}
