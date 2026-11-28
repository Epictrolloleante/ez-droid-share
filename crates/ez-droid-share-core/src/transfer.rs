//! Transfer state reported to the UI.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::endpoint::DeviceType;
use crate::error::Error;
use crate::service::{Event, Shared};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Incoming,
    Outgoing,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TransferState {
    Connecting,
    /// Incoming: waiting for the user to accept or reject.
    AwaitingUser,
    /// Outgoing: waiting for the other device to accept.
    AwaitingPeer,
    InProgress,
    Done,
    Rejected,
    Cancelled,
    Failed(FailReason),
}

/// Why a transfer failed. Structured so the UI can show it in any language.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FailReason {
    Timeout,
    NotEnoughSpace,
    Unsupported,
    PeerClosed,
    /// Connection problem (details in English, for logs or the curious).
    Network(String),
    /// Anything else, with technical details in English.
    Other(String),
}

impl From<&Error> for FailReason {
    fn from(e: &Error) -> Self {
        match e {
            Error::Timeout => Self::Timeout,
            Error::NotEnoughSpace => Self::NotEnoughSpace,
            Error::Unsupported => Self::Unsupported,
            Error::PeerClosed => Self::PeerClosed,
            Error::Io(io) => Self::Network(io.to_string()),
            other => Self::Other(other.to_string()),
        }
    }
}

impl TransferState {
    pub fn is_finished(&self) -> bool {
        matches!(self, Self::Done | Self::Rejected | Self::Cancelled | Self::Failed(_))
    }
}

/// What an item in a transfer is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ItemKind {
    File,
    Text,
    Link,
    PhoneNumber,
    Address,
}

#[derive(Clone, Debug)]
pub struct TransferItem {
    /// File name; empty for text items (use `kind` to label them).
    pub name: String,
    pub kind: ItemKind,
    pub size: u64,
}

#[derive(Clone, Debug)]
pub struct ReceivedText {
    pub title: String,
    pub text: String,
    pub is_url: bool,
}

#[derive(Clone, Debug)]
pub struct Transfer {
    pub id: u64,
    pub direction: Direction,
    pub peer_name: String,
    pub peer_type: DeviceType,
    pub pin: Option<String>,
    pub items: Vec<TransferItem>,
    pub texts: Vec<ReceivedText>,
    pub saved_paths: Vec<PathBuf>,
    pub bytes_done: u64,
    pub bytes_total: u64,
    pub state: TransferState,
}

/// Holds the state and publishes it (rate-limiting progress updates).
pub(crate) struct Tracker {
    shared: Arc<Shared>,
    pub t: Transfer,
    last_emit: Instant,
}

impl Tracker {
    pub fn new(shared: Arc<Shared>, id: u64, direction: Direction, peer_name: String, peer_type: DeviceType) -> Self {
        Self {
            shared,
            t: Transfer {
                id,
                direction,
                peer_name,
                peer_type,
                pin: None,
                items: Vec::new(),
                texts: Vec::new(),
                saved_paths: Vec::new(),
                bytes_done: 0,
                bytes_total: 0,
                state: TransferState::Connecting,
            },
            last_emit: Instant::now(),
        }
    }

    pub fn emit(&mut self) {
        self.last_emit = Instant::now();
        self.shared.publish(Event::Transfer(self.t.clone()));
    }

    pub fn set_state(&mut self, state: TransferState) {
        self.t.state = state;
        self.emit();
    }

    pub fn add_progress(&mut self, n: u64) {
        self.t.bytes_done += n;
        if self.last_emit.elapsed() >= Duration::from_millis(150) {
            self.emit();
        }
    }

    pub fn finish(&mut self, res: Result<(), Error>) {
        let state = match res {
            Ok(()) if self.t.state.is_finished() => return self.emit(),
            Ok(()) => TransferState::Done,
            Err(Error::Rejected) => TransferState::Rejected,
            Err(Error::Cancelled) => TransferState::Cancelled,
            Err(e) => {
                tracing::warn!(id = self.t.id, "transfer failed: {e}");
                TransferState::Failed(FailReason::from(&e))
            }
        };
        self.set_state(state);
    }
}
