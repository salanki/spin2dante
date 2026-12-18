//! spin2dante's change to the upstream async Unix datagram client.
use super::{client_socket_path, ClockOverlay, OverlayReceiveError, OVERLAY_SIZE_BYTES};
use std::{path::PathBuf, time::Duration};
use tokio::{
    net::UnixDatagram,
    sync::watch,
    time::{sleep, timeout, timeout_at, Instant},
};

// Statime normally exports at least once per second, but its clock-step
// guard intentionally withholds updates for five seconds.
const STALE: Duration = Duration::from_secs(10);
const RETRY: Duration = Duration::from_millis(250);
const REMINDER: Duration = Duration::from_secs(60);

// The outer select can cancel us during registration, receive or backoff.
// Only remove a path we actually bound, never another client's socket.
struct BoundPath(PathBuf);
impl Drop for BoundPath {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

pub(super) async fn receive(
    path: PathBuf,
    tx: watch::Sender<Option<ClockOverlay>>,
    mut on_error: Box<dyn FnMut(OverlayReceiveError) + Send>,
) {
    let mut last_update = Instant::now();
    let mut warn_at = last_update + STALE;
    let mut stale = false;
    let mut counter = 0;
    let mut buf = [0; OVERLAY_SIZE_BYTES + 1];

    loop {
        if Instant::now() >= warn_at {
            log::warn!(
                "clock updates stale for {}s on {}, retrying registration (client {})",
                last_update.elapsed().as_secs(), path.display(), std::env::temp_dir().display()
            );
            stale = true;
            warn_at = Instant::now() + REMINDER;
        }

        // A replacement server has no record of the old subscription.
        // Rebind and send the empty registration datagram even when the
        // previous socket never returned an error. Bound the send too, as
        // multiple zones can fill the server queue during startup.
        let local = client_socket_path(counter);
        counter += 1;
        if let Ok(socket) = UnixDatagram::bind(&local) {
            let bound = BoundPath(local);
            if socket.connect(&path).is_ok()
                && matches!(timeout(STALE, socket.send(&[])).await, Ok(Ok(0)))
            {
                let mut deadline = Instant::now() + STALE;
                while Instant::now() < deadline {
                    let Ok(Ok(size)) = timeout_at(deadline, socket.recv(&mut buf)).await else {
                        break;
                    };
                    let overlay = match ClockOverlay::decode(&buf[..size]) {
                        Ok(v) if size == OVERLAY_SIZE_BYTES && v.freq_scale.is_finite() => v,
                        Ok(_) => {
                            on_error(OverlayReceiveError::UnexpectedData);
                            continue;
                        }
                        Err(e) => {
                            on_error(e);
                            continue;
                        }
                    };
                    if tx.borrow().is_none() {
                        log::info!(
                            "first clock update on {} (client {})",
                            path.display(), bound.0.display()
                        );
                    }
                    if stale {
                        log::info!(
                            "clock updates restored after {:.1}s on {} (client {})",
                            last_update.elapsed().as_secs_f32(), path.display(), bound.0.display()
                        );
                        stale = false;
                    }
                    last_update = Instant::now();
                    deadline = last_update + STALE;
                    warn_at = deadline;
                    // Keep the last calibration during short outages. The
                    // existing audio thread picks up the next valid update.
                    tx.send_replace(Some(overlay));
                }
            }
        }
        sleep(RETRY).await;
    }
}
