use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;
use tokio::time::Instant;

struct State {
    /// `None`: not limited.
    rate: Option<f64>,
    tokens: f64,
    filled_at: Instant,
}

/// Token bucket for one direction. Also counts the bytes that went through.
pub struct Bandwidth {
    state: Mutex<State>,
    total: AtomicU64,
}

impl Bandwidth {
    pub fn new(bytes_per_s: Option<u64>) -> Self {
        let rate = bytes_per_s.map(|rate| rate.max(1) as f64);
        Self { state: Mutex::new(State { rate, tokens: 0.0, filled_at: Instant::now() }), total: AtomicU64::new(0) }
    }

    /// Applies to transfers that are already running.
    pub fn set_limit(&self, bytes_per_s: Option<u64>) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        *state = State { rate: bytes_per_s.map(|rate| rate.max(1) as f64), tokens: 0.0, filled_at: Instant::now() };
    }

    /// Bytes let through since the start.
    pub fn total(&self) -> u64 {
        self.total.load(Ordering::Relaxed)
    }

    /// Takes `bytes` now, going into debt if needed, and waits the debt off in
    /// short steps so that a new limit applies quickly.
    pub async fn take(&self, bytes: usize) {
        self.total.fetch_add(bytes as u64, Ordering::Relaxed);
        let mut cost = bytes as f64;
        loop {
            let wait = {
                let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
                let Some(rate) = state.rate else { return };
                let now = Instant::now();
                // At most half a second of burst.
                state.tokens = (state.tokens + (now - state.filled_at).as_secs_f64() * rate).min(rate / 2.0);
                state.filled_at = now;
                state.tokens -= cost;
                cost = 0.0;
                if state.tokens >= 0.0 {
                    return;
                }
                Duration::from_secs_f64((-state.tokens / rate).clamp(0.001, 0.25))
            };
            tokio::time::sleep(wait).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[tokio::test(start_paused = true)]
    async fn the_rate_is_shared_and_respected() {
        let bandwidth = Arc::new(Bandwidth::new(Some(1_000_000)));
        let start = Instant::now();
        let tasks: Vec<_> = (0..4)
            .map(|_| {
                let bandwidth = bandwidth.clone();
                tokio::spawn(async move {
                    for _ in 0..25 {
                        bandwidth.take(100_000).await;
                    }
                })
            })
            .collect();
        for task in tasks {
            task.await.unwrap();
        }
        let seconds = start.elapsed().as_secs_f64();
        assert!((9.0..11.0).contains(&seconds), "{seconds}");
        assert_eq!(bandwidth.total(), 10_000_000);
    }

    #[tokio::test(start_paused = true)]
    async fn removing_the_limit_releases_waiters() {
        let bandwidth = Arc::new(Bandwidth::new(Some(1)));
        let task = tokio::spawn({
            let bandwidth = bandwidth.clone();
            async move { bandwidth.take(1_000_000).await }
        });
        tokio::time::sleep(Duration::from_secs(5)).await;
        assert!(!task.is_finished());
        bandwidth.set_limit(None);
        tokio::time::timeout(Duration::from_secs(1), task).await.unwrap().unwrap();
    }
}
