//! Whether the AccessKit adapter is live, so whether tree updates are sent to it.
//!
//! AccessKit asks for the whole tree when assistive technology (a screen reader) turns on
//! (`InitialTreeRequested`) and says when it went away (`AccessibilityDeactivated`; on Linux
//! the AT-SPI `IsEnabled` property going false). Turning a screen reader off must not stop the
//! app: updates stop until the next request, which gets a fresh full tree.

#[derive(Debug, Default)]
pub(crate) struct AccessState {
    live: bool,
}

impl AccessState {
    /// The full tree was handed to the adapter: send the updates that follow it.
    pub(crate) fn initial_tree_sent(&mut self) {
        self.live = true;
    }

    /// Assistive technology went away: send nothing until the tree is requested again.
    pub(crate) fn deactivated(&mut self) {
        self.live = false;
    }

    pub(crate) fn sends_updates(&self) -> bool {
        self.live
    }
}
