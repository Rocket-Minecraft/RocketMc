//! `/tpa` style teleport requests with expiry (pure logic, no host calls).
//!
//! ```rust,ignore
//! static REQUESTS: TeleportRequests = TeleportRequests::new();
//! REQUESTS.request("Alex", "Steve", false, Duration::from_secs(60));
//! if let Some(req) = REQUESTS.accept("Steve") { /* teleport req.from to req.to */ }
//! ```

use std::{
    sync::Mutex,
    time::{Duration, Instant},
};

/// A pending request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TeleportRequest {
    /// Player who sent the request.
    pub from: String,
    /// Player who must accept.
    pub to: String,
    /// `false`: `from` goes to `to` (`/tpa`); `true`: `to` comes to `from` (`/tpahere`).
    pub here: bool,
    expires: Instant,
}

impl TeleportRequest {
    /// The player who will be moved.
    #[must_use]
    pub fn mover(&self) -> &str {
        if self.here { &self.to } else { &self.from }
    }

    /// The player they will be moved to.
    #[must_use]
    pub fn destination(&self) -> &str {
        if self.here { &self.from } else { &self.to }
    }
}

/// Pending teleport requests; each recipient has at most one.
#[derive(Default)]
pub struct TeleportRequests {
    pending: Mutex<Vec<TeleportRequest>>,
}

impl TeleportRequests {
    /// Creates an empty set (usable in a `static`).
    #[must_use]
    pub const fn new() -> Self {
        Self {
            pending: Mutex::new(Vec::new()),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<TeleportRequest>> {
        self.pending.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Sends a request, replacing any earlier one aimed at `to`.
    pub fn request(&self, from: &str, to: &str, here: bool, ttl: Duration) {
        let mut list = self.lock();
        list.retain(|r| !r.to.eq_ignore_ascii_case(to));
        list.push(TeleportRequest {
            from: from.to_string(),
            to: to.to_string(),
            here,
            expires: Instant::now() + ttl,
        });
    }

    /// Takes the live request addressed to `to`.
    pub fn accept(&self, to: &str) -> Option<TeleportRequest> {
        let mut list = self.lock();
        let index = list.iter().position(|r| r.to.eq_ignore_ascii_case(to))?;
        let request = list.remove(index);
        (Instant::now() <= request.expires).then_some(request)
    }

    /// Declines the request addressed to `to`, returning it.
    pub fn deny(&self, to: &str) -> Option<TeleportRequest> {
        self.accept(to)
    }

    /// Cancels the request `from` sent; returns whether one was pending.
    pub fn cancel_from(&self, from: &str) -> bool {
        let mut list = self.lock();
        let before = list.len();
        list.retain(|r| !r.from.eq_ignore_ascii_case(from));
        before != list.len()
    }

    /// Whether `to` has a live request.
    pub fn has_request(&self, to: &str) -> bool {
        let now = Instant::now();
        self.lock()
            .iter()
            .any(|r| r.to.eq_ignore_ascii_case(to) && now <= r.expires)
    }

    /// Forgets expired requests.
    pub fn purge_expired(&self) {
        let now = Instant::now();
        self.lock().retain(|r| now <= r.expires);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accept_direction_and_replacement() {
        let reqs = TeleportRequests::new();
        reqs.request("A", "B", false, Duration::from_secs(30));
        reqs.request("C", "B", true, Duration::from_secs(30));
        let r = reqs.accept("b").unwrap();
        assert_eq!((r.mover(), r.destination()), ("B", "C"));
        assert!(reqs.accept("B").is_none());
    }

    #[test]
    fn expiry_and_cancel() {
        let reqs = TeleportRequests::new();
        reqs.request("A", "B", false, Duration::ZERO);
        std::thread::sleep(Duration::from_millis(5));
        assert!(!reqs.has_request("B"));
        assert!(reqs.accept("B").is_none());
        reqs.request("A", "B", false, Duration::from_secs(9));
        assert!(reqs.cancel_from("a"));
        assert!(!reqs.has_request("B"));
    }
}
