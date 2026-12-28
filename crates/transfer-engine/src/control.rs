use crate::Bandwidth;
use photos_client::{ByteGate, Stopped};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};
use tokio::sync::watch;

/// Why a running transfer has to end. Pausing also ends the task: its
/// progress is on disk, and a paused transfer should not hold a connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Halt {
    Pause,
    Cancel,
    /// The application is closing: the transfer returns to the queue.
    Shutdown,
}

/// Handle of one running transfer.
pub struct Control {
    halt: watch::Sender<Option<Halt>>,
    done: AtomicU64,
    expected: AtomicU64,
    moved_at: Mutex<Instant>,
    parked: AtomicBool,
}

impl Control {
    pub fn new(expected: u64) -> Arc<Self> {
        Arc::new(Self {
            halt: watch::Sender::new(None),
            done: AtomicU64::new(0),
            expected: AtomicU64::new(expected),
            moved_at: Mutex::new(Instant::now()),
            parked: AtomicBool::new(false),
        })
    }

    /// A later request replaces an earlier one, except that nothing replaces
    /// a cancellation.
    pub fn halt(&self, reason: Halt) {
        self.halt.send_modify(|current| {
            if *current != Some(Halt::Cancel) {
                *current = Some(reason);
            }
        });
    }

    pub fn halted(&self) -> Option<Halt> {
        *self.halt.borrow()
    }

    /// Resolves once the transfer has to end.
    pub async fn wait_halt(&self) -> Halt {
        let mut receiver = self.halt.subscribe();
        match receiver.wait_for(Option::is_some).await {
            Ok(reason) => reason.unwrap_or(Halt::Shutdown),
            Err(_) => Halt::Shutdown,
        }
    }

    /// Bytes of the current stage.
    pub fn progress(&self) -> (u64, u64) {
        (self.done.load(Ordering::Relaxed), self.expected.load(Ordering::Relaxed))
    }

    pub fn start_stage(&self, expected: u64, done: u64) {
        self.done.store(done, Ordering::Relaxed);
        self.expected.store(expected, Ordering::Relaxed);
        self.touch();
    }

    fn touch(&self) {
        *self.moved_at.lock().unwrap_or_else(PoisonError::into_inner) = Instant::now();
    }

    /// Time since the last byte or stage. A long one means it is stuck.
    pub fn quiet_for(&self) -> Duration {
        self.moved_at.lock().unwrap_or_else(PoisonError::into_inner).elapsed()
    }

    /// A parked transfer only waits for time to pass, so others may start.
    pub fn set_parked(&self, parked: bool) {
        self.parked.store(parked, Ordering::Relaxed);
        self.touch();
    }

    pub fn is_parked(&self) -> bool {
        self.parked.load(Ordering::Relaxed)
    }

    pub fn advance(&self, bytes: u64) {
        self.done.fetch_add(bytes, Ordering::Relaxed);
        self.touch();
    }
}

/// Speed limit, progress and stopping for the bytes of one transfer.
pub struct Gate {
    control: Arc<Control>,
    bandwidth: Arc<Bandwidth>,
}

impl Gate {
    pub fn new(control: Arc<Control>, bandwidth: Arc<Bandwidth>) -> Self {
        Self { control, bandwidth }
    }
}

#[async_trait::async_trait]
impl ByteGate for Gate {
    async fn pass(&self, bytes: usize) -> Result<(), Stopped> {
        tokio::select! {
            biased;
            _ = self.control.wait_halt() => Err(Stopped),
            () = self.bandwidth.take(bytes) => {
                self.control.advance(bytes as u64);
                Ok(())
            }
        }
    }

    fn restart(&self) {
        let (_, expected) = self.control.progress();
        self.control.start_stage(expected, 0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn stopping_interrupts_a_throttled_transfer() {
        let control = Control::new(10);
        let gate = Gate::new(control.clone(), Arc::new(Bandwidth::new(Some(1))));
        let task = tokio::spawn(async move { gate.pass(1_000_000).await });
        tokio::time::sleep(Duration::from_secs(1)).await;
        control.halt(Halt::Cancel);
        control.halt(Halt::Pause);
        assert_eq!(control.halted(), Some(Halt::Cancel));
        assert_eq!(tokio::time::timeout(Duration::from_secs(1), task).await.unwrap().unwrap(), Err(Stopped));
    }
}
