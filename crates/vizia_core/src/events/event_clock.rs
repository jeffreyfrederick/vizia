//! When an input event happened, from the OS's own timestamp.

use std::time::Duration;
use web_time::Instant;

/// Maps the OS's millisecond timestamps of input events (the X server's event time, a Wayland
/// event's `time`) onto [`Instant`], so a backend can say when a press happened rather than when
/// its event loop got to it.
///
/// The OS clock's zero is unknown, so the clock keeps the earliest `Instant` that is consistent
/// with every event seen so far: each event says its OS time's zero is at most `received - os
/// time`. The event read soonest after it happened gives the tightest bound, so differences
/// between mapped times are the OS's own differences, and a mapped time is never later than when
/// the event was received.
#[derive(Debug, Default, Clone)]
pub struct EventClock {
    /// An OS time and the `Instant` it maps to.
    origin: Option<(u32, Instant)>,
}

/// A stamp further than this before receipt is not trusted (another clock, or one that jumped).
const MAX_LAG: Duration = Duration::from_secs(10);

/// Re-anchor before the OS time (u32 milliseconds, wrapping) gets half way round.
const REANCHOR_MILLIS: u32 = 1 << 30;

impl EventClock {
    /// A clock that has seen no event yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// When an event stamped `os_millis` by the OS happened, given that the event loop received
    /// it at `received`. The result is never later than `received`.
    pub fn map(&mut self, os_millis: u32, received: Instant) -> Instant {
        let Some((origin_millis, origin)) = self.origin else {
            self.origin = Some((os_millis, received));
            return received;
        };
        // Signed: an event may be stamped before the origin.
        let since_origin = os_millis.wrapping_sub(origin_millis) as i32;
        let offset = Duration::from_millis(since_origin.unsigned_abs() as u64);
        let shift = |instant: Instant, forward: bool| {
            if forward {
                instant.checked_add(offset)
            } else {
                instant.checked_sub(offset)
            }
        };
        // The origin this event alone implies, and the event's time from the current origin.
        let (Some(implied), Some(mapped)) =
            (shift(received, since_origin < 0), shift(origin, since_origin >= 0))
        else {
            self.origin = Some((os_millis, received));
            return received;
        };
        let (origin, mapped) =
            if implied < origin { (implied, received) } else { (origin, mapped) };
        if received.saturating_duration_since(mapped) > MAX_LAG {
            self.origin = Some((os_millis, received));
            return received;
        }
        self.origin = if since_origin.unsigned_abs() > REANCHOR_MILLIS {
            Some((os_millis, mapped))
        } else {
            Some((origin_millis, origin))
        };
        mapped
    }
}
