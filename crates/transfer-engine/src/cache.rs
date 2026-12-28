use domain::{AccountId, SpaceReserve};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use tokio::sync::Notify;

/// `None` means the user set no limit.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CacheLimits {
    pub total: Option<u64>,
    /// Bytes of recovery work in progress.
    pub batch: Option<u64>,
    /// Disk space that is never used.
    pub reserve: SpaceReserve,
    pub allow_oversized_alone: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReserveError {
    /// Larger than a limit, and running such items alone was not allowed.
    Oversized,
    /// Not enough disk space even with nothing else in progress.
    OutOfSpace,
    /// The free space could not be measured.
    UnknownSpace,
}

#[derive(Default)]
struct Usage {
    total: u64,
    batch: u64,
    /// Reserved but not yet on disk.
    unwritten: u64,
    holders: usize,
    accounts: HashMap<AccountId, u64>,
}

/// Free and total bytes of a disk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Disk {
    pub free: u64,
    pub total: u64,
}

/// Who asks for space, and within which limit of its own.
#[derive(Clone, Debug)]
pub struct Claim {
    pub account: AccountId,
    pub account_limit: Option<u64>,
    /// Counts against the recovery batch limit.
    pub batch: bool,
}

type Measure = Box<dyn Fn() -> Option<Disk> + Send + Sync>;

/// Hands out temporary disk space before anything is downloaded, so the limit
/// holds at every moment and not only on average.
pub struct CacheBudget {
    limits: Mutex<CacheLimits>,
    usage: Mutex<Usage>,
    changed: Notify,
    disk: Measure,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl CacheBudget {
    /// `disk` measures the cache's disk. `None` stops new work: space that
    /// cannot be measured is not assumed to exist.
    pub fn new(limits: CacheLimits, disk: impl Fn() -> Option<Disk> + Send + Sync + 'static) -> Arc<Self> {
        Arc::new(Self { limits: Mutex::new(limits), usage: Mutex::default(), changed: Notify::new(), disk: Box::new(disk) })
    }

    pub fn set_limits(&self, limits: CacheLimits) {
        *lock(&self.limits) = limits;
        self.changed.notify_waiters();
    }

    /// Bytes reserved now.
    pub fn in_use(&self) -> u64 {
        lock(&self.usage).total
    }

    /// `Ok(None)`: not now, but room can still appear.
    pub fn try_reserve(self: &Arc<Self>, bytes: u64, claim: &Claim) -> Result<Option<Reservation>, ReserveError> {
        let limits = *lock(&self.limits);
        let disk = (self.disk)().ok_or(ReserveError::UnknownSpace)?;
        let mut usage = lock(&self.usage);
        let over = |limit: Option<u64>, used: u64| limit.is_some_and(|limit| used.saturating_add(bytes) > limit);
        let batch_limit = limits.batch.filter(|_| claim.batch);
        let own = usage.accounts.get(&claim.account).copied().unwrap_or(0);
        let alone = usage.holders == 0;
        if over(limits.total, 0) || over(batch_limit, 0) || over(claim.account_limit, 0) {
            if !limits.allow_oversized_alone {
                return Err(ReserveError::Oversized);
            }
            if !alone {
                return Ok(None);
            }
        } else if over(limits.total, usage.total) || over(batch_limit, usage.batch) || over(claim.account_limit, own) {
            return Ok(None);
        }
        let usable = disk.free.saturating_sub(limits.reserve.bytes(disk.total));
        if usage.unwritten.saturating_add(bytes) > usable {
            return if alone { Err(ReserveError::OutOfSpace) } else { Ok(None) };
        }
        usage.total += bytes;
        usage.unwritten += bytes;
        usage.batch += if claim.batch { bytes } else { 0 };
        *usage.accounts.entry(claim.account.clone()).or_default() += bytes;
        usage.holders += 1;
        Ok(Some(Reservation { budget: self.clone(), bytes, unwritten: bytes, claim: claim.clone() }))
    }

    pub async fn reserve(self: &Arc<Self>, bytes: u64, claim: &Claim) -> Result<Reservation, ReserveError> {
        loop {
            let changed = self.changed.notified();
            tokio::pin!(changed);
            changed.as_mut().enable();
            if let Some(reservation) = self.try_reserve(bytes, claim)? {
                return Ok(reservation);
            }
            // Free disk space can also change without us noticing.
            let _ = tokio::time::timeout(Duration::from_secs(15), changed).await;
        }
    }
}

/// Space held by one item. Released on drop, after its files were removed.
pub struct Reservation {
    budget: Arc<CacheBudget>,
    bytes: u64,
    unwritten: u64,
    claim: Claim,
}

impl Reservation {
    /// Tells the budget that part of the space now shows up as used on disk.
    pub fn wrote(&mut self, bytes: u64) {
        let bytes = bytes.min(self.unwritten);
        self.unwritten -= bytes;
        lock(&self.budget.usage).unwritten -= bytes;
    }
}

impl Drop for Reservation {
    fn drop(&mut self) {
        {
            let mut usage = lock(&self.budget.usage);
            usage.total -= self.bytes;
            usage.unwritten -= self.unwritten;
            usage.batch -= if self.claim.batch { self.bytes } else { 0 };
            usage.holders -= 1;
            if let Some(own) = usage.accounts.get_mut(&self.claim.account) {
                *own -= self.bytes;
            }
        }
        self.budget.changed.notify_waiters();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn budget(limits: CacheLimits, free: u64) -> Arc<CacheBudget> {
        CacheBudget::new(limits, move || Some(Disk { free, total: 1 << 40 }))
    }

    fn limits(total: Option<u64>, batch: Option<u64>) -> CacheLimits {
        CacheLimits { total, batch, reserve: SpaceReserve::Custom(0), allow_oversized_alone: false }
    }

    fn claim(batch: bool) -> Claim {
        Claim { account: AccountId::from_stored("a"), account_limit: None, batch }
    }

    #[test]
    fn limits_hold_at_every_moment() {
        let budget = budget(limits(Some(100), Some(60)), 1 << 40);
        let first = budget.try_reserve(50, &claim(true)).unwrap().unwrap();
        assert!(budget.try_reserve(20, &claim(true)).unwrap().is_none(), "batch limit");
        let second = budget.try_reserve(50, &claim(false)).unwrap().unwrap();
        assert!(budget.try_reserve(1, &claim(false)).unwrap().is_none(), "total limit");
        drop(first);
        assert!(budget.try_reserve(50, &claim(true)).unwrap().is_some());
        drop(second);
        assert_eq!(budget.in_use(), 0);
    }

    #[test]
    fn an_account_limit_does_not_hold_back_others() {
        let budget = budget(limits(None, None), 1 << 40);
        let own = Claim { account_limit: Some(50), ..claim(false) };
        let _held = budget.try_reserve(40, &own).unwrap().unwrap();
        assert!(budget.try_reserve(20, &own).unwrap().is_none());
        let other = Claim { account: AccountId::from_stored("b"), ..own };
        assert!(budget.try_reserve(20, &other).unwrap().is_some());
    }

    #[test]
    fn oversized_items_need_permission_and_run_alone() {
        let budget = budget(limits(Some(100), None), 1 << 40);
        assert_eq!(budget.try_reserve(500, &claim(false)).err(), Some(ReserveError::Oversized));
        budget.set_limits(CacheLimits { allow_oversized_alone: true, ..limits(Some(100), None) });
        let small = budget.try_reserve(1, &claim(false)).unwrap().unwrap();
        assert!(budget.try_reserve(500, &claim(false)).unwrap().is_none());
        drop(small);
        let _large = budget.try_reserve(500, &claim(false)).unwrap().unwrap();
        assert!(budget.try_reserve(1, &claim(false)).unwrap().is_none());
    }

    #[test]
    fn no_limit_still_respects_the_disk() {
        let budget = budget(CacheLimits { reserve: SpaceReserve::Custom(40), ..limits(None, None) }, 100);
        assert_eq!(budget.try_reserve(61, &claim(true)).err(), Some(ReserveError::OutOfSpace));
        let mut first = budget.try_reserve(40, &claim(true)).unwrap().unwrap();
        assert!(budget.try_reserve(30, &claim(true)).unwrap().is_none());
        // Once on disk it is part of the measured free space instead.
        first.wrote(40);
        assert!(budget.try_reserve(30, &claim(true)).unwrap().is_some());
    }

    #[test]
    fn an_unmeasurable_disk_starts_nothing() {
        let budget = CacheBudget::new(limits(None, None), || None);
        assert_eq!(budget.try_reserve(1, &claim(false)).err(), Some(ReserveError::UnknownSpace));
    }
}
