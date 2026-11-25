//! Clock and ID-generation traits for dependency injection.

use time::OffsetDateTime;
use uuid::Uuid;

/// A source of the current time.
pub trait Clock {
    /// Return the current instant.
    fn now(&self) -> OffsetDateTime;
}

/// A [`Clock`] that reads the real system clock.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> OffsetDateTime {
        OffsetDateTime::now_utc()
    }
}

/// A generator of unique identifiers.
pub trait IdGen {
    /// Produce a new [`Uuid`].
    fn new_id(&self) -> Uuid;
}

/// An [`IdGen`] backed by `Uuid::new_v4`.
#[derive(Debug, Clone, Copy, Default)]
pub struct UuidGen;

impl IdGen for UuidGen {
    fn new_id(&self) -> Uuid {
        Uuid::new_v4()
    }
}
