// SPDX-License-Identifier: MIT

/// How handing the clipboard to a clipboard manager went.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HandOff {
    /// The manager took every type: the clipboard outlives the process.
    Saved,
    /// No clipboard manager runs: nothing outlives the process.
    NoManager,
    /// This process held no clipboard to hand over.
    NotHeld,
    /// The manager answered that it saved nothing.
    Refused,
    /// The manager didn't answer by the deadline.
    TimedOut,
    /// The X11 side is gone (shut down, or its connection failed).
    Gone,
}
