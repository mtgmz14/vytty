//! Flow control between a connection and the terminal in the window. Output is
//! counted when it is read from the network or the shell and again when the
//! terminal has drawn it (conn:ack). While more than HIGH bytes are on the way
//! nothing more is read, so the sender waits instead of the memory filling up,
//! and Ctrl+C takes effect at once.
use std::sync::{Condvar, Mutex};
use std::time::Duration;
use tokio::sync::Notify;

pub const HIGH: u64 = 512 * 1024;
pub const LOW: u64 = 128 * 1024;
/// A terminal that says nothing for this long does not block the connection
/// for good: one more read goes through.
const STALL: Duration = Duration::from_secs(10);

#[derive(Default)]
struct State {
    read: u64,
    drawn: u64,
    full: bool,
    open: bool,
}

pub struct Flow {
    state: Mutex<State>,
    room: Notify,
    room_blocking: Condvar,
}

impl Default for Flow {
    fn default() -> Self {
        Flow { state: Mutex::new(State { open: true, ..Default::default() }), room: Notify::new(), room_blocking: Condvar::new() }
    }
}

impl Flow {
    /// Counts `n` more bytes of output.
    pub fn add(&self, n: usize) {
        let mut s = self.state.lock().unwrap();
        s.read += n as u64;
        if s.read.saturating_sub(s.drawn) > HIGH {
            s.full = true;
        }
    }

    /// The terminal has drawn `total` bytes since the connection was opened
    /// (a running total: a lost message does not matter).
    pub fn drawn(&self, total: u64) {
        let mut s = self.state.lock().unwrap();
        s.drawn = s.drawn.max(total.min(s.read));
        if s.full && s.read - s.drawn <= LOW {
            s.full = false;
            drop(s);
            self.wake();
        }
    }

    /// The connection ended: nobody waits any more.
    pub fn release(&self) {
        self.state.lock().unwrap().open = false;
        self.wake();
    }

    fn wake(&self) {
        self.room.notify_waiters();
        self.room_blocking.notify_all();
    }

    fn has_room(&self) -> bool {
        let s = self.state.lock().unwrap();
        !s.full || !s.open
    }

    /// Everything read so far.
    pub fn total(&self) -> u64 {
        self.state.lock().unwrap().read
    }

    /// Waits until the terminal has caught up.
    pub async fn ready(&self) {
        loop {
            let waiting = self.room.notified();
            tokio::pin!(waiting);
            waiting.as_mut().enable();
            if self.has_room() || tokio::time::timeout(STALL, waiting).await.is_err() {
                return;
            }
        }
    }

    /// `ready` for a reader thread.
    pub fn ready_blocking(&self) {
        let mut s = self.state.lock().unwrap();
        while s.full && s.open {
            let (next, timeout) = self.room_blocking.wait_timeout(s, STALL).unwrap();
            s = next;
            if timeout.timed_out() {
                return;
            }
        }
    }

    /// The reader waits for the terminal.
    pub fn is_full(&self) -> bool {
        !self.has_room()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::time::Duration;

    #[tokio::test]
    async fn waits_until_the_terminal_catches_up() {
        let f = Arc::new(Flow::default());
        f.add(HIGH as usize);
        f.ready().await;
        f.add(1);
        assert!(tokio::time::timeout(Duration::from_millis(50), f.ready()).await.is_err(), "full");
        f.drawn(HIGH / 2);
        assert!(tokio::time::timeout(Duration::from_millis(50), f.ready()).await.is_err(), "still above the low mark");
        let f2 = f.clone();
        let blocking = std::thread::spawn(move || f2.ready_blocking());
        f.drawn(HIGH);
        f.ready().await;
        blocking.join().unwrap();
        // Totals only grow, and never past what was read.
        f.drawn(5);
        f.drawn(u64::MAX);
        f.add(HIGH as usize + 1);
        assert!(!f.has_room());
        f.release();
        f.ready().await;
        f.ready_blocking();
    }
}
