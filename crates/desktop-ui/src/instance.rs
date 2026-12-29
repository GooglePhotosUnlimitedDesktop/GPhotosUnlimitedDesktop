//! One running application per data folder. A second start brings the first
//! one to the front instead of opening the same database twice.

use std::fs::{File, TryLockError};
use std::io::{self, Write as _};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::Path;
use std::time::Duration;

/// Held for as long as the application runs.
pub struct Instance {
    _lock: File,
    calls: Option<TcpListener>,
}

/// Waits for the instance that has the folder to end, which an update makes it
/// do.
pub fn wait_for_the_former(data: &Path, longest: Duration) {
    let start = std::time::Instant::now();
    let Ok(lock) = File::options().write(true).open(data.join("instance.lock")) else { return };
    while lock.try_lock().is_err() && start.elapsed() < longest {
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// `None` when another instance has the folder; it was asked to show itself.
pub fn claim(data: &Path) -> io::Result<Option<Instance>> {
    std::fs::create_dir_all(data)?;
    let lock = File::options().create(true).truncate(false).write(true).open(data.join("instance.lock"))?;
    let address = data.join("instance.port");
    match lock.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => {
            if let Some(port) = std::fs::read_to_string(address).ok().and_then(|text| text.trim().parse().ok()) {
                let first = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
                let _ = TcpStream::connect_timeout(&first, Duration::from_secs(1));
            }
            return Ok(None);
        }
        Err(TryLockError::Error(error)) => return Err(error),
    }
    // Without it the application works, but cannot be called to the front.
    let calls = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).and_then(|listener| {
        File::create(address)?.write_all(listener.local_addr()?.port().to_string().as_bytes())?;
        Ok(listener)
    });
    Ok(Some(Instance { _lock: lock, calls: calls.ok() }))
}

impl Instance {
    /// Runs `show` every time another start calls. Nothing is read from the
    /// connection: the only thing it can do is show the window.
    pub fn on_call(&mut self, show: impl Fn() + Send + 'static) {
        if let Some(calls) = self.calls.take() {
            std::thread::spawn(move || calls.incoming().flatten().for_each(|_| show()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn the_second_start_calls_the_first() {
        let folder = tempfile::tempdir().unwrap();
        let mut first = claim(folder.path()).unwrap().unwrap();
        let (sender, calls) = mpsc::channel();
        first.on_call(move || {
            let _ = sender.send(());
        });
        assert!(claim(folder.path()).unwrap().is_none());
        calls.recv_timeout(Duration::from_secs(5)).unwrap();
        let end = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            drop(first);
        });
        wait_for_the_former(folder.path(), Duration::from_secs(20));
        end.join().unwrap();
        assert!(claim(folder.path()).unwrap().is_some());
    }
}
