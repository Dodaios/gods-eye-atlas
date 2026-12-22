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

/// Where an address leads, as far as its host tells. A name is taken as it is: whoever runs the name
/// server decides where it really leads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// This computer.
    Loopback,
    /// The network this computer is in.
    Private,
    /// Addresses such as 169.254.169.254 hand out the credentials of a cloud to anyone who asks.
    LinkLocal,
    Internet,
}

pub fn place_of(host: &str) -> Place {
    use std::net::{IpAddr, Ipv4Addr};
    let v4 = |a: Ipv4Addr| match a {
        a if a.is_loopback() || a.is_unspecified() => Place::Loopback,
        a if a.is_link_local() => Place::LinkLocal,
        a if a.is_private() => Place::Private,
        _ => Place::Internet,
    };
    let host = host.trim_matches(['[', ']']).trim_end_matches('.').to_ascii_lowercase();
    match host.parse::<IpAddr>().map(|a| a.to_canonical()) {
        Ok(IpAddr::V4(a)) => v4(a),
        Ok(IpAddr::V6(a)) if a.is_loopback() || a.is_unspecified() => Place::Loopback,
        Ok(IpAddr::V6(a)) if a.is_unicast_link_local() => Place::LinkLocal,
        Ok(IpAddr::V6(a)) if a.is_unique_local() => Place::Private,
        Ok(IpAddr::V6(_)) => Place::Internet,
        Err(_) if host == "localhost" || host.ends_with(".localhost") => Place::Loopback,
        Err(_) if host == "metadata.google.internal" => Place::LinkLocal,
        Err(_) => Place::Internet,
    }
}

#[cfg(test)]
mod tests {
    use super::Place;

    #[test]
    fn addresses_are_told_apart() {
        for (host, place) in [
            ("127.0.0.1", Place::Loopback),
            ("[::1]", Place::Loopback),
            ("localhost.", Place::Loopback),
            ("10.0.0.1", Place::Private),
            ("[fd00::1]", Place::Private),
            ("169.254.169.254", Place::LinkLocal),
            ("[::ffff:169.254.169.254]", Place::LinkLocal),
            ("[fe80::1]", Place::LinkLocal),
            ("metadata.google.internal", Place::LinkLocal),
            ("data.example.org", Place::Internet),
            ("203.0.113.7", Place::Internet),
        ] {
            assert_eq!(super::place_of(host), place, "{host}");
        }
    }
}
