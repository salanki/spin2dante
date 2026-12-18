use inferno_aoip::device_server::MediaClock;
use std::time::Duration;
use tokio::time::{advance, sleep};
use usrvclock::{AsyncClient, ClockOverlay, Server};

#[tokio::test(start_paused = true)]
async fn live_bridge_recovers_from_clock_server_replacement() {
    let path = std::env::temp_dir().join(format!("spin-clock-test-{}", std::process::id()));
    let mut server = Server::new(path.clone()).unwrap();
    let client = AsyncClient::start(path.clone(), Box::new(|e| panic!("{e:?}")));
    let mut updates = client.subscribe();
    // Also check that Inferno actually consumes the patched crate.
    let mut media = MediaClock::new(false);
    let mut calibration = ClockOverlay {
        clock_id: 1,
        last_sync: 100,
        shift: 200,
        freq_scale: 0.0,
    };

    for generation in 0..3 {
        if generation > 0 {
            drop(server);
            // One immediate replacement and one extended outage with no path.
            if generation == 2 {
                advance(Duration::from_secs(12)).await;
                sleep(Duration::from_millis(500)).await;
            }
            server = Server::new(path.clone()).unwrap();
            assert_eq!(*updates.borrow(), Some(calibration));
            calibration.shift += 1;
        }
        for _ in 0..120 {
            server.send(calibration);
            sleep(Duration::from_millis(100)).await;
            if updates.has_changed().unwrap() {
                break;
            }
        }
        assert!(updates.has_changed().unwrap(), "no update from server {generation}");
        media.update_overlay(updates.borrow_and_update().unwrap());
        assert_eq!(media.get_overlay(), &Some(calibration));

        // A normal Statime guard interval must preserve the registration.
        sleep(Duration::from_secs(5)).await;
        calibration.last_sync += 1;
        server.send(calibration);
        sleep(Duration::from_millis(100)).await;
        assert_eq!(*updates.borrow_and_update(), Some(calibration));
    }
    client.stop().await.unwrap();
}
