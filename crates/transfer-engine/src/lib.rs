//! Shared by every kind of transfer: how many run at once, how fast, how much
//! temporary space they use, and how they are paused or stopped.

mod bandwidth;
mod cache;
mod control;
mod limiter;

pub use bandwidth::Bandwidth;
pub use cache::{CacheBudget, CacheLimits, Claim, Disk, Reservation, ReserveError};
pub use control::{Control, Gate, Halt};
pub use limiter::{Hint, Limiter, Permit};
