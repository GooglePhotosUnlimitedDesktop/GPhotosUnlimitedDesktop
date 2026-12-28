use domain::Concurrency;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};
use tokio::sync::Notify;

/// Feedback about finished work.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hint {
    Success,
    /// The server asked to slow down.
    RateLimited,
    Trouble,
}

struct State {
    mode: Concurrency,
    active: usize,
    /// Current allowance. Fractional so it grows by one per round of successes.
    allowed: f64,
    last_cut: Option<Instant>,
}

/// Number of operations allowed at once. It adapts to the server and can be
/// changed while operations run: nothing is interrupted, new work waits.
///
/// There is no built-in maximum. *Automatic* starts from a hardware hint and
/// keeps growing while work succeeds; *Custom* is the user's number; and
/// *Unlimited* admits everything until the server pushes back.
pub struct Limiter {
    state: Mutex<State>,
    changed: Notify,
    start: f64,
}

/// Unlimited has no ceiling; this only stands for "more than any queue holds".
const UNBOUNDED: f64 = usize::MAX as f64;
/// One burst of refusals counts as a single signal.
const CUT_INTERVAL: Duration = Duration::from_secs(2);

impl Limiter {
    pub fn new(mode: Concurrency, start: usize) -> Arc<Self> {
        let start = start.max(1) as f64;
        let state = State { mode, active: 0, allowed: Self::ceiling(mode).min(start), last_cut: None };
        let limiter = Self { state: Mutex::new(state), changed: Notify::new(), start };
        limiter.set_mode(mode);
        Arc::new(limiter)
    }

    fn ceiling(mode: Concurrency) -> f64 {
        match mode {
            Concurrency::Custom(count) => f64::from(count.max(1)),
            Concurrency::Automatic | Concurrency::Unlimited => UNBOUNDED,
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn set_mode(&self, mode: Concurrency) {
        {
            let mut state = self.lock();
            state.mode = mode;
            state.allowed = match mode {
                Concurrency::Automatic => self.start,
                Concurrency::Custom(_) | Concurrency::Unlimited => Self::ceiling(mode),
            };
        }
        self.changed.notify_waiters();
    }

    pub fn report(&self, hint: Hint) {
        {
            let mut state = self.lock();
            match hint {
                Hint::Success => {
                    let step = if state.allowed < 1e6 { 1.0 / state.allowed } else { 0.0 };
                    // Only grow when the allowance is actually in use.
                    if state.active as f64 + 1.0 >= state.allowed.floor() {
                        state.allowed = (state.allowed + step).min(Self::ceiling(state.mode));
                    }
                }
                Hint::RateLimited | Hint::Trouble => {
                    if state.last_cut.is_some_and(|at| at.elapsed() < CUT_INTERVAL) {
                        return;
                    }
                    let factor = if hint == Hint::RateLimited { 0.5 } else { 0.8 };
                    // From the real load: halving "unlimited" would change nothing.
                    let load = state.allowed.min(state.active.max(1) as f64);
                    state.allowed = (load * factor).max(1.0);
                    state.last_cut = Some(Instant::now());
                }
            }
        }
        self.changed.notify_waiters();
    }

    pub fn try_acquire(self: &Arc<Self>) -> Option<Permit> {
        let mut state = self.lock();
        if (state.active as f64) < state.allowed.floor() {
            state.active += 1;
            return Some(Permit(self.clone()));
        }
        None
    }

    pub async fn acquire(self: &Arc<Self>) -> Permit {
        loop {
            let changed = self.changed.notified();
            tokio::pin!(changed);
            // Registered before looking, so a release in between is not missed.
            changed.as_mut().enable();
            if let Some(permit) = self.try_acquire() {
                return permit;
            }
            changed.await;
        }
    }

    pub fn active(&self) -> usize {
        self.lock().active
    }

    /// `None` when nothing limits it at the moment.
    pub fn allowed(&self) -> Option<usize> {
        let allowed = self.lock().allowed;
        (allowed < 1e12).then_some(allowed as usize)
    }
}

pub struct Permit(Arc<Limiter>);

impl Drop for Permit {
    fn drop(&mut self) {
        self.0.lock().active -= 1;
        self.0.changed.notify_waiters();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_is_exact_and_unlimited_has_no_ceiling() {
        let limiter = Limiter::new(Concurrency::Custom(300), 4);
        let permits: Vec<_> = std::iter::from_fn(|| limiter.try_acquire()).collect();
        assert_eq!(permits.len(), 300);
        limiter.set_mode(Concurrency::Unlimited);
        let more: Vec<_> = (0..5000).map(|_| limiter.try_acquire().unwrap()).collect();
        assert_eq!(limiter.active(), 5300);
        drop((permits, more));
        assert_eq!(limiter.active(), 0);
    }

    #[test]
    fn rate_limits_cut_the_real_load_once_per_burst() {
        let limiter = Limiter::new(Concurrency::Unlimited, 4);
        let permits: Vec<_> = (0..100).map(|_| limiter.try_acquire().unwrap()).collect();
        limiter.report(Hint::RateLimited);
        limiter.report(Hint::RateLimited);
        assert_eq!(limiter.allowed(), Some(50));
        assert!(limiter.try_acquire().is_none());
        drop(permits);
        for _ in 0..50 {
            let _busy: Vec<_> = std::iter::from_fn(|| limiter.try_acquire()).collect();
            limiter.report(Hint::Success);
        }
        assert!(limiter.allowed().unwrap() > 50 || limiter.allowed() == Some(50));
    }

    #[test]
    fn automatic_grows_past_its_start() {
        let limiter = Limiter::new(Concurrency::Automatic, 2);
        for _ in 0..200 {
            let _busy: Vec<_> = std::iter::from_fn(|| limiter.try_acquire()).collect();
            limiter.report(Hint::Success);
        }
        assert!(limiter.allowed().unwrap() > 10);
    }

    #[tokio::test]
    async fn waiters_wake_when_the_limit_rises() {
        let limiter = Limiter::new(Concurrency::Custom(1), 1);
        let _held = limiter.acquire().await;
        let waiting = tokio::spawn({
            let limiter = limiter.clone();
            async move { limiter.acquire().await }
        });
        tokio::task::yield_now().await;
        assert!(!waiting.is_finished());
        limiter.set_mode(Concurrency::Custom(2));
        tokio::time::timeout(Duration::from_secs(1), waiting).await.unwrap().unwrap();
    }
}
