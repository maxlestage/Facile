//! Bodies produced over time: Server-Sent Events, `stream`. What the
//! application produces waits in a [`Feed`] until the connection takes it;
//! the worker of that connection is woken when there is something.
//!
//! A feed is shared: the connection reads it (the engine holds it in the
//! tail of its response), the producers write it (a room of events, on any
//! worker; a function of the application, stepped by the worker). It ends
//! when the producer closes it, when the server stops, or when its client
//! does not read: past [`MAX_WAITING`] bytes waiting, it is given up. A
//! client that leaves drops the connection, and with it the feed: who
//! publishes finds it gone.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use mio::Waker;

use super::Fill;

/// A feed whose client lets this much wait is given up: it does not read.
pub const MAX_WAITING: usize = 4 << 20;

struct Inner {
    queue: VecDeque<Vec<u8>>,
    bytes: usize,
    /// No more will come: what waits is the end.
    closed: bool,
    /// The client did not read: what waited was dropped, the feed is over.
    lost: bool,
    /// When something was last given to it.
    last: Instant,
}

/// What a connection with a feed is woken with.
pub struct Ready {
    keys: Mutex<Vec<usize>>,
    notified: AtomicBool,
    waker: Arc<Waker>,
}

impl Ready {
    pub(super) fn new(waker: Arc<Waker>) -> Arc<Ready> {
        Arc::new(Ready { keys: Mutex::new(Vec::new()), notified: AtomicBool::new(false), waker })
    }

    fn add(&self, key: usize) {
        self.keys.lock().unwrap_or_else(|e| e.into_inner()).push(key);
        if !self.notified.swap(true, Ordering::AcqRel) {
            let _ = self.waker.wake();
        }
    }

    /// Whether feeds of this worker have something new.
    #[inline]
    pub(super) fn any(&self) -> bool {
        self.notified.load(Ordering::Acquire)
    }

    /// The connections whose feeds have something new.
    pub(super) fn take(&self) -> Vec<usize> {
        self.notified.store(false, Ordering::Release);
        std::mem::take(&mut *self.keys.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

/// A body produced over time.
pub struct Feed {
    inner: Mutex<Inner>,
    /// The worker of its connection and the connection's number, once the engine has it.
    owner: Mutex<Option<(Arc<Ready>, usize)>>,
    /// Its worker was told already, and did not read it since.
    told: AtomicBool,
    /// What is written to a feed that stays silent this long (a comment of
    /// Server-Sent Events), so that proxies keep the connection.
    keep_alive: Option<(Duration, &'static [u8])>,
    /// The counter of the feeds of its route, while it lives.
    counted: Option<Arc<AtomicUsize>>,
}

impl Drop for Feed {
    fn drop(&mut self) {
        if let Some(c) = &self.counted {
            c.fetch_sub(1, Ordering::AcqRel);
        }
    }
}

impl Feed {
    /// A new feed; `counted` is the counter of its route, already counting it.
    pub fn new(keep_alive: Option<(Duration, &'static [u8])>, counted: Option<Arc<AtomicUsize>>) -> Arc<Feed> {
        Arc::new(Feed {
            inner: Mutex::new(Inner { queue: VecDeque::new(), bytes: 0, closed: false, lost: false, last: Instant::now() }),
            owner: Mutex::new(None),
            told: AtomicBool::new(false),
            keep_alive,
            counted,
        })
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Gives bytes to the client. False when the feed is over (closed, or
    /// given up because its client did not read).
    pub fn push(&self, bytes: &[u8]) -> bool {
        {
            let mut inner = self.lock();
            if inner.closed || inner.lost {
                return false;
            }
            if inner.bytes + bytes.len() > MAX_WAITING {
                inner.lost = true;
                inner.queue.clear();
                inner.bytes = 0;
            } else if !bytes.is_empty() {
                inner.bytes += bytes.len();
                inner.queue.push_back(bytes.to_vec());
            }
            inner.last = Instant::now();
        }
        self.tell();
        true
    }

    /// No more will come: the client gets what waits, then the end.
    pub fn close(&self) {
        let was = std::mem::replace(&mut self.lock().closed, true);
        if !was {
            self.tell();
        }
    }

    /// Whether nothing more can be given to it.
    pub fn is_over(&self) -> bool {
        let inner = self.lock();
        inner.closed || inner.lost
    }

    /// How many bytes wait for the client.
    pub fn waiting(&self) -> usize {
        self.lock().bytes
    }

    fn tell(&self) {
        if self.told.swap(true, Ordering::AcqRel) {
            return;
        }
        if let Some((ready, key)) = &*self.owner.lock().unwrap_or_else(|e| e.into_inner()) {
            ready.add(*key);
        }
    }

    /// The engine took the connection's tail: the feed tells this worker about this connection.
    pub(super) fn adopt(&self, ready: &Arc<Ready>, key: usize) {
        *self.owner.lock().unwrap_or_else(|e| e.into_inner()) = Some((ready.clone(), key));
    }

    /// Writes what waits, at most `max` bytes, at the end of `out`.
    pub(super) fn take(&self, out: &mut Vec<u8>, max: usize) -> Fill {
        self.told.store(false, Ordering::Release);
        let mut inner = self.lock();
        if inner.lost {
            return Fill::End;
        }
        let mut given = 0;
        while let Some(front) = inner.queue.front_mut() {
            let room = max.saturating_sub(given);
            if room == 0 {
                break;
            }
            if front.len() <= room {
                given += front.len();
                out.extend_from_slice(front);
                inner.queue.pop_front();
            } else {
                // A large piece leaves in parts.
                out.extend_from_slice(&front[..room]);
                front.drain(..room);
                given += room;
            }
        }
        inner.bytes -= given;
        match (given, inner.closed && inner.queue.is_empty()) {
            (0, true) => Fill::End,
            (0, false) => Fill::Wait,
            _ => Fill::More,
        }
    }

    /// Once a second: a feed silent for longer than its keep-alive gets its comment.
    pub(super) fn tick(&self, now: Instant) {
        let Some((every, comment)) = self.keep_alive else { return };
        let due = {
            let inner = self.lock();
            !inner.closed && !inner.lost && inner.queue.is_empty() && now.duration_since(inner.last) >= every
        };
        if due {
            self.push(comment);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_given_leaves_in_order_then_the_end() {
        let feed = Feed::new(None, None);
        let mut out = Vec::new();
        assert_eq!(feed.take(&mut out, 100), Fill::Wait);
        assert!(feed.push(b"data: 1\n\n") && feed.push(b"data: 2\n\n"));
        assert_eq!(feed.waiting(), 18);
        assert_eq!(feed.take(&mut out, 12), Fill::More);
        assert_eq!(out, b"data: 1\n\ndat");
        assert_eq!(feed.take(&mut out, 100), Fill::More);
        assert_eq!(out, b"data: 1\n\ndata: 2\n\n");
        feed.close();
        assert!(!feed.push(b"late") && feed.is_over());
        assert_eq!(feed.take(&mut out, 100), Fill::End);
    }

    #[test]
    fn a_client_that_does_not_read_is_given_up() {
        let counter = Arc::new(AtomicUsize::new(1));
        let feed = Feed::new(None, Some(counter.clone()));
        let piece = vec![b'x'; 1 << 20];
        for _ in 0..4 {
            assert!(feed.push(&piece));
        }
        // Past what may wait: dropped, and over.
        feed.push(&piece);
        assert!(feed.is_over() && feed.waiting() == 0);
        assert_eq!(feed.take(&mut Vec::new(), 100), Fill::End);
        drop(feed);
        assert_eq!(counter.load(Ordering::Acquire), 0, "the route counts it no more");
    }

    #[test]
    fn a_silent_feed_gets_its_comment() {
        let feed = Feed::new(Some((Duration::from_millis(0), b":\n\n")), None);
        feed.tick(Instant::now() + Duration::from_millis(1));
        let mut out = Vec::new();
        assert_eq!(feed.take(&mut out, 100), Fill::More);
        assert_eq!(out, b":\n\n");
    }
}
