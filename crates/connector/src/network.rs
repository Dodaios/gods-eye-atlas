use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::sync::watch;

/// The process-wide switch for network use. Every outgoing request holds a clone; switching to
/// offline aborts requests in flight and refuses new ones.
#[derive(Clone)]
pub struct NetworkPolicy {
    offline: Arc<watch::Sender<bool>>,
}

impl NetworkPolicy {
    pub fn new(offline: bool) -> Self {
        NetworkPolicy { offline: Arc::new(watch::Sender::new(offline)) }
    }

    pub fn is_offline(&self) -> bool {
        *self.offline.borrow()
    }

    pub fn set_offline(&self, offline: bool) {
        self.offline.send_replace(offline);
    }

    /// Resolves once the network is switched off.
    pub async fn went_offline(&self) {
        let mut rx = self.offline.subscribe();
        // The sender lives as long as `self`, so an error cannot occur here.
        let _ = rx.wait_for(|off| *off).await;
    }

    pub fn subscribe(&self) -> watch::Receiver<bool> {
        self.offline.subscribe()
    }
}

/// Counts what actually went over the wire, for budgets and the activity journal.
#[derive(Default)]
pub struct Usage {
    requests: AtomicU64,
    bytes: AtomicU64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct UsageSnapshot {
    pub requests: u64,
    pub bytes: u64,
}

impl Usage {
    pub(crate) fn add_request(&self) {
        self.requests.fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn add_bytes(&self, n: usize) {
        self.bytes.fetch_add(n as u64, Ordering::Relaxed);
    }

    pub fn snapshot(&self) -> UsageSnapshot {
        UsageSnapshot { requests: self.requests.load(Ordering::Relaxed), bytes: self.bytes.load(Ordering::Relaxed) }
    }
}
