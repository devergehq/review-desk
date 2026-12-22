//! What the server knows that is not in the record: whether changes are taken just now,
//! whether it is stopping, and when a person last used a page.
//!
//! One value, held by the API, the handover thread and [`crate::from_app`], so that a change
//! the app asks for reaches all of them at once.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use review_desk_store::Timestamp;

/// See the module. A clone is the same value.
#[derive(Debug, Clone)]
pub struct Shared(Arc<Inner>);

#[derive(Debug)]
struct Inner {
    changes: AtomicBool,
    stopping: AtomicBool,
    last_use: Mutex<Option<Timestamp>>,
    unsent: AtomicBool,
}

impl Default for Shared {
    fn default() -> Self {
        Shared(Arc::new(Inner {
            changes: AtomicBool::new(true),
            stopping: AtomicBool::new(false),
            last_use: Mutex::new(None),
            unsent: AtomicBool::new(false),
        }))
    }
}

impl Shared {
    /// Whether a change made on the page is taken.
    pub fn changes(&self) -> bool {
        self.0.changes.load(Ordering::SeqCst)
    }

    pub fn take_changes(&self, taken: bool) {
        self.0.changes.store(taken, Ordering::SeqCst);
    }

    /// Whether anything may start that writes to the record by itself.
    pub fn may_start_work(&self) -> bool {
        self.changes() && !self.0.stopping.load(Ordering::SeqCst)
    }

    pub fn stop_starting_work(&self) {
        self.0.stopping.store(true, Ordering::SeqCst);
    }

    /// A person typed or clicked on a page, which holds text it has not sent, or does not.
    pub fn used(&self, at: Timestamp, unsent: bool) {
        *self.last_use_slot() = Some(at);
        self.0.unsent.store(unsent, Ordering::SeqCst);
    }

    /// When a person last used a page, since this start.
    pub fn last_use(&self) -> Option<Timestamp> {
        *self.last_use_slot()
    }

    pub fn unsent(&self) -> bool {
        self.0.unsent.load(Ordering::SeqCst)
    }

    fn last_use_slot(&self) -> std::sync::MutexGuard<'_, Option<Timestamp>> {
        self.0
            .last_use
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}
