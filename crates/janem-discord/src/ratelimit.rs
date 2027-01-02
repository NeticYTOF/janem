//! Rate limits, the way discord actually enforces them.
//!
//! Every response carries `X-RateLimit-Bucket`, `X-RateLimit-Limit`,
//! `X-RateLimit-Remaining` and `X-RateLimit-Reset-After`. Requests are grouped by
//! that bucket id plus their major parameter, so a channel bucket and a guild
//! bucket never share a counter. On top of the buckets there is one global limit
//! (`X-RateLimit-Global`, and the 429 body's `global` field) that parks
//! everything at once.
//!
//! The limiter reserves a slot before the request goes out rather than after it
//! comes back, so two tasks cannot both think the last slot is theirs. A slot
//! taken and then wasted (network error) is given back with [`RateLimiter::refund`].

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// where the limiter gets the current time, so tests can move it by hand
pub trait Clock: Clone {
    /// now
    fn now(&self) -> Instant;
}

/// the real clock
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> Instant {
        Instant::now()
    }
}

/// how long a bucket that has just filled up is taken to last. the first answer out of it says
/// how long it really does
const REFILL: Duration = Duration::from_secs(1);

/// one bucket's state
#[derive(Debug, Clone, Copy)]
struct Bucket {
    limit: u32,
    remaining: u32,
    reset_at: Instant,
}

#[derive(Debug, Default)]
struct Inner {
    /// bucket id (from the header) plus major parameter -> state
    buckets: HashMap<String, Bucket>,
    /// route key -> bucket id, learned from responses
    routes: HashMap<String, String>,
    /// everything waits until this instant when the global limit trips
    global_until: Option<Instant>,
}

/// what a caller must wait before its request may go out
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reservation {
    /// the bucket key this reservation belongs to, to refund or update it
    pub key_hash: u64,
    /// zero when the request can go out now
    pub wait: Duration,
}

/// per route buckets plus the global limit
#[derive(Debug)]
pub struct RateLimiter<C: Clock = SystemClock> {
    clock: C,
    inner: Mutex<Inner>,
}

impl RateLimiter<SystemClock> {
    /// a limiter on the real clock
    pub fn new() -> Self {
        Self::with_clock(SystemClock)
    }
}

impl Default for RateLimiter<SystemClock> {
    fn default() -> Self {
        Self::new()
    }
}

impl<C: Clock> RateLimiter<C> {
    /// a limiter on a given clock
    pub fn with_clock(clock: C) -> Self {
        Self { clock, inner: Mutex::new(Inner::default()) }
    }

    fn route_key(route: &str, major: Option<u64>) -> String {
        match major {
            Some(m) => format!("{route}:{m}"),
            None => route.to_owned(),
        }
    }


    /// reserve a slot. the returned wait must be slept before sending.
    pub fn reserve(&self, route: &str, major: Option<u64>) -> Reservation {
        let now = self.clock.now();
        let route_key = Self::route_key(route, major);
        let mut inner = self.inner.lock().expect("rate limiter lock");
        let bucket_key = inner.routes.get(&route_key).cloned().unwrap_or(route_key);
        let hash = {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            bucket_key.hash(&mut h);
            h.finish()
        };

        if let Some(until) = inner.global_until {
            if until > now {
                return Reservation { key_hash: hash, wait: until - now };
            }
            inner.global_until = None;
        }

        match inner.buckets.get_mut(&bucket_key) {
            Some(bucket) if bucket.remaining == 0 && bucket.reset_at > now => {
                Reservation { key_hash: hash, wait: bucket.reset_at - now }
            }
            Some(bucket) => {
                if bucket.reset_at <= now {
                    // full again, once: without a new end to it, it would be full again for
                    // everybody who asks until the first answer is back
                    bucket.remaining = bucket.limit.max(1);
                    bucket.reset_at = now + REFILL;
                }
                bucket.remaining = bucket.remaining.saturating_sub(1);
                Reservation { key_hash: hash, wait: Duration::ZERO }
            }
            None => Reservation { key_hash: hash, wait: Duration::ZERO },
        }
    }

    /// hand a reserved slot back after a request that never reached discord
    pub fn refund(&self, route: &str, major: Option<u64>) {
        let route_key = Self::route_key(route, major);
        let mut inner = self.inner.lock().expect("rate limiter lock");
        let bucket_key = inner.routes.get(&route_key).cloned().unwrap_or(route_key);
        if let Some(bucket) = inner.buckets.get_mut(&bucket_key) {
            bucket.remaining = (bucket.remaining + 1).min(bucket.limit);
        }
    }

    /// learn the bucket from a response and store what is left
    pub fn observe(
        &self,
        route: &str,
        major: Option<u64>,
        bucket_id: Option<&str>,
        limit: Option<u32>,
        remaining: Option<u32>,
        reset_after: Option<Duration>,
    ) {
        let now = self.clock.now();
        let route_key = Self::route_key(route, major);
        let mut inner = self.inner.lock().expect("rate limiter lock");
        let mut carried = None;
        let bucket_key = match bucket_id {
            Some(id) => {
                let key = match major {
                    Some(m) => format!("{id}:{m}"),
                    None => id.to_owned(),
                };
                // a park made before this route had a bucket of its own belongs to the bucket it
                // has now, so it moves rather than sitting where nothing will read it
                if key != route_key {
                    carried = inner.buckets.remove(&route_key).filter(|stale| stale.reset_at > now);
                }
                inner.routes.insert(route_key, key.clone());
                key
            }
            None => inner.routes.get(&route_key).cloned().unwrap_or(route_key),
        };
        let entry = inner.buckets.entry(bucket_key).or_insert(Bucket {
            limit: limit.unwrap_or(1).max(1),
            remaining: remaining.unwrap_or(1),
            reset_at: now,
        });
        if let Some(l) = limit {
            entry.limit = l.max(1);
        }
        if let Some(r) = remaining {
            entry.remaining = r;
        }
        if let Some(after) = reset_after {
            entry.reset_at = now + after;
        }
        // and a park that moved here wins over what the headers just said, because a refusal is
        // newer news than a count
        if let Some(stale) = carried {
            entry.reset_at = entry.reset_at.max(stale.reset_at);
            entry.remaining = 0;
        }
    }

    /// discord said 429: park the bucket, or everything when it is global
    pub fn penalise(&self, route: &str, major: Option<u64>, retry_after: Duration, global: bool) {
        let now = self.clock.now();
        let route_key = Self::route_key(route, major);
        let mut inner = self.inner.lock().expect("rate limiter lock");
        if global {
            let until = now + retry_after;
            if inner.global_until.is_none_or(|existing| existing < until) {
                inner.global_until = Some(until);
            }
            return;
        }
        let bucket_key = inner.routes.get(&route_key).cloned().unwrap_or(route_key);
        let entry = inner.buckets.entry(bucket_key).or_insert(Bucket {
            limit: 1,
            remaining: 0,
            reset_at: now + retry_after,
        });
        entry.remaining = 0;
        entry.reset_at = now + retry_after;
    }

    /// how long everything is parked, for the status line
    pub fn global_wait(&self) -> Duration {
        let now = self.clock.now();
        let inner = self.inner.lock().expect("rate limiter lock");
        match inner.global_until {
            Some(until) if until > now => until - now,
            _ => Duration::ZERO,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    /// a clock tests can move by hand
    #[derive(Debug, Clone)]
    struct TestClock(Arc<Mutex<Instant>>);

    impl TestClock {
        fn new() -> Self {
            Self(Arc::new(Mutex::new(Instant::now())))
        }
        fn advance(&self, d: Duration) {
            let mut now = self.0.lock().unwrap();
            *now += d;
        }
    }

    impl Clock for TestClock {
        fn now(&self) -> Instant {
            *self.0.lock().unwrap()
        }
    }

    #[test]
    fn an_unknown_route_goes_straight_through() {
        let limiter = RateLimiter::with_clock(TestClock::new());
        let r = limiter.reserve("POST /channels/{id}/messages", Some(1));
        assert_eq!(r.wait, Duration::ZERO);
    }

    #[test]
    fn a_known_bucket_runs_out_and_then_waits() {
        let clock = TestClock::new();
        let limiter = RateLimiter::with_clock(clock.clone());
        limiter.observe(
            "POST /channels/{id}/messages",
            Some(1),
            Some("abc"),
            Some(2),
            Some(1),
            Some(Duration::from_secs(5)),
        );
        // one slot left: goes through, then the next one waits
        assert_eq!(limiter.reserve("POST /channels/{id}/messages", Some(1)).wait, Duration::ZERO);
        let blocked = limiter.reserve("POST /channels/{id}/messages", Some(1));
        assert!(blocked.wait > Duration::ZERO);
        // after the reset it is free again
        clock.advance(Duration::from_secs(6));
        assert_eq!(limiter.reserve("POST /channels/{id}/messages", Some(1)).wait, Duration::ZERO);
    }

    #[test]
    fn everybody_who_waited_does_not_go_at_once() {
        let clock = TestClock::new();
        let limiter = RateLimiter::with_clock(clock.clone());
        let route = "PUT /reactions";
        limiter.observe(route, Some(1), Some("abc"), Some(2), Some(0), Some(Duration::from_secs(5)));
        let ask = || (0..6).filter(|_| limiter.reserve(route, Some(1)).wait.is_zero()).count();
        assert_eq!(ask(), 0);
        clock.advance(Duration::from_secs(5));
        assert_eq!(ask(), 2, "there is room for two");
        clock.advance(Duration::from_secs(1));
        assert_eq!(ask(), 2, "and for two more after that");
    }

    #[test]
    fn a_global_limit_parks_every_route() {
        let limiter = RateLimiter::with_clock(TestClock::new());
        limiter.penalise("POST /channels/{id}/messages", Some(1), Duration::from_secs(3), true);
        let other = limiter.reserve("GET /users/@me", None);
        assert!(other.wait >= Duration::from_secs(2));
        assert!(limiter.global_wait() > Duration::ZERO);
    }

    #[test]
    fn buckets_are_separate_per_major_parameter() {
        let limiter = RateLimiter::with_clock(TestClock::new());
        limiter.observe(
            "POST /channels/{id}/messages",
            Some(1),
            Some("abc"),
            Some(1),
            Some(0),
            Some(Duration::from_secs(10)),
        );
        // channel 1 is empty, channel 2 is untouched
        assert!(limiter.reserve("POST /channels/{id}/messages", Some(1)).wait > Duration::ZERO);
        assert_eq!(limiter.reserve("POST /channels/{id}/messages", Some(2)).wait, Duration::ZERO);
    }

    #[test]
    fn an_edit_or_a_delete_is_not_throttled_by_a_read() {
        let limiter = RateLimiter::with_clock(TestClock::new());
        let read = crate::rest::Route::Message.key();
        let edit = crate::rest::Route::MessageEdit.key();
        let delete = crate::rest::Route::MessageDelete.key();
        assert_ne!(read, edit, "discord counts these apart");
        assert_ne!(read, delete);
        assert_ne!(
            crate::rest::Route::Pins.key(),
            crate::rest::Route::PinChange.key(),
            "reading the pin list is not pinning"
        );

        // the bucket for reading one message runs dry
        limiter.observe(read, Some(1), None, Some(1), Some(0), Some(Duration::from_secs(10)));
        assert!(limiter.reserve(read, Some(1)).wait > Duration::ZERO);
        // and the writes to that same message are not held up by it
        assert_eq!(limiter.reserve(edit, Some(1)).wait, Duration::ZERO, "an edit is not a read");
        assert_eq!(
            limiter.reserve(delete, Some(1)).wait,
            Duration::ZERO,
            "a delete is not a read"
        );
    }

    #[test]
    fn sending_a_message_is_not_throttled_by_reading_the_channel() {
        let limiter = RateLimiter::with_clock(TestClock::new());
        let read = crate::rest::Route::ChannelMessages.key();
        let send = crate::rest::Route::MessageSend.key();
        assert_ne!(read, send, "discord counts sending apart from reading");

        // a channel's history is being paged through and its bucket is empty
        limiter.observe(read, Some(1), None, Some(1), Some(0), Some(Duration::from_secs(10)));
        assert!(limiter.reserve(read, Some(1)).wait > Duration::ZERO);
        // a message still goes out straight away
        assert_eq!(limiter.reserve(send, Some(1)).wait, Duration::ZERO, "a send is not a read");

        assert_ne!(
            crate::rest::Route::Reactions.key(),
            crate::rest::Route::ReactionRemove.key(),
            "taking a reaction off is counted apart from putting it on"
        );
    }

    #[test]
    fn refund_gives_a_slot_back() {
        let limiter = RateLimiter::with_clock(TestClock::new());
        limiter.observe(
            "POST /channels/{id}/messages",
            Some(1),
            Some("abc"),
            Some(1),
            Some(1),
            Some(Duration::from_secs(5)),
        );
        assert_eq!(limiter.reserve("POST /channels/{id}/messages", Some(1)).wait, Duration::ZERO);
        assert!(limiter.reserve("POST /channels/{id}/messages", Some(1)).wait > Duration::ZERO);
        limiter.refund("POST /channels/{id}/messages", Some(1));
        assert_eq!(limiter.reserve("POST /channels/{id}/messages", Some(1)).wait, Duration::ZERO);
    }

    #[test]
    fn a_park_made_before_the_bucket_was_known_moves_to_the_bucket_when_it_is() {
        let clock = TestClock::new();
        let limiter = RateLimiter::with_clock(clock.clone());
        let route = "POST /channels/{id}/messages";
        // a 429 that carried no bucket header: the park lands under the route key
        limiter.penalise(route, Some(1), Duration::from_secs(10), false);
        assert!(limiter.reserve(route, Some(1)).wait > Duration::ZERO);
        // the next answer teaches the real bucket, and the park goes with it
        limiter.observe(route, Some(1), Some("abc"), Some(5), Some(5), Some(Duration::from_secs(1)));
        assert!(
            limiter.reserve(route, Some(1)).wait > Duration::from_secs(5),
            "the park has to move to the bucket it belongs to"
        );
        clock.advance(Duration::from_secs(11));
        assert_eq!(limiter.reserve(route, Some(1)).wait, Duration::ZERO, "and end when the park does");
    }

    #[test]
    fn a_bucket_refusal_parks_that_bucket_and_not_everything() {
        let clock = TestClock::new();
        let limiter = RateLimiter::with_clock(clock.clone());
        let route = "POST /channels/{id}/messages";
        limiter.observe(route, Some(1), Some("abc"), Some(5), Some(5), Some(Duration::from_secs(10)));
        // a 429 that is not global empties its own bucket for the time discord named
        limiter.penalise(route, Some(1), Duration::from_secs(4), false);
        assert!(limiter.reserve(route, Some(1)).wait > Duration::from_secs(3));
        // and leaves every other route where it was
        assert_eq!(limiter.reserve("GET /users/@me", None).wait, Duration::ZERO);
        assert_eq!(limiter.global_wait(), Duration::ZERO, "a bucket refusal is not a global one");
        // once the wait it asked for has passed, the bucket is free again
        clock.advance(Duration::from_secs(5));
        assert_eq!(limiter.reserve(route, Some(1)).wait, Duration::ZERO);
    }

    #[test]
    fn a_global_wait_comes_back_to_zero_when_it_is_over() {
        let clock = TestClock::new();
        let limiter = RateLimiter::with_clock(clock.clone());
        limiter.penalise("GET /users/@me", None, Duration::from_secs(3), true);
        assert!(limiter.global_wait() > Duration::from_secs(2));
        clock.advance(Duration::from_secs(4));
        assert_eq!(limiter.global_wait(), Duration::ZERO, "the park is over, so nothing is parked");
        assert_eq!(limiter.reserve("GET /users/@me", None).wait, Duration::ZERO);
    }
}
