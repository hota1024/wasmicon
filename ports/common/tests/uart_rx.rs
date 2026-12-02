//! Locks in the ESP32-P4's receive-ring watchdog (`uart_rx::StallWatch`): an
//! idle line or a guest that does not read never trips it, a descriptor the DMA
//! finished that stays invisible trips it after `STALL_US`, and a restart
//! starts it over. A watchdog that tripped on an idle line would turn every
//! honest `timeout` of `uart.port.read` into `io`
//! (docs/guest-uart-proposal.md §5.7).

use wasmicon_port::uart_rx::{STALL_US, StallWatch};

#[test]
fn an_idle_line_never_trips_it() {
    let mut w = StallWatch::new();
    for t in 0..1000u64 {
        assert!(!w.stalled(t * 10_000, false, 0));
    }
}

#[test]
fn bytes_the_guest_does_not_read_never_trip_it() {
    // The DMA finished descriptors and they are visible; the guest just has
    // not taken them, so `visible` stays where it is.
    let mut w = StallWatch::new();
    assert!(!w.stalled(0, true, 300));
    for t in 1..1000u64 {
        assert!(!w.stalled(t * 10_000, false, 300));
    }
}

#[test]
fn a_finished_descriptor_that_stays_invisible_trips_it_after_the_bound() {
    let mut w = StallWatch::new();
    assert!(!w.stalled(1_000, true, 128));
    // The DMA reports another descriptor, but nothing more becomes visible.
    assert!(!w.stalled(2_000, true, 128));
    assert!(!w.stalled(2_000 + STALL_US - 1, false, 128));
    assert!(w.stalled(2_000 + STALL_US, false, 128));
}

#[test]
fn the_clock_starts_at_the_poll_that_saw_the_mismatch() {
    // A guest that paused for a second before the mismatch does not trip it
    // at once.
    let mut w = StallWatch::new();
    assert!(!w.stalled(0, true, 5));
    assert!(!w.stalled(1_000_000, true, 5));
    assert!(!w.stalled(1_000_000 + STALL_US - 1, false, 5));
    assert!(w.stalled(1_000_000 + STALL_US, false, 5));
}

#[test]
fn a_descriptor_that_shows_up_late_clears_it() {
    let mut w = StallWatch::new();
    assert!(!w.stalled(0, true, 0));
    assert!(!w.stalled(STALL_US / 2, false, 0));
    // Visible now: the clock stops.
    assert!(!w.stalled(STALL_US / 2 + 1, false, 128));
    assert!(!w.stalled(10 * STALL_US, false, 128));
}

#[test]
fn a_restart_starts_it_over() {
    let mut w = StallWatch::new();
    assert!(!w.stalled(0, true, 0));
    assert!(w.stalled(STALL_US, false, 0));
    // The port restarts the ring and makes a new watch: `visible` counts
    // from zero again.
    w = StallWatch::new();
    assert!(!w.stalled(STALL_US + 1, false, 0));
    assert!(!w.stalled(10 * STALL_US, false, 0));
}

/// A healthy ring polled as the port does: the ring first, then the DMA's
/// status, read and cleared. `finish_at` says when a descriptor finishes
/// within poll `k`: before the ring read, between the two reads, or after
/// the status read.
#[derive(Clone, Copy)]
enum At {
    BeforeRing,
    BetweenReads,
    AfterStatus,
}

fn healthy_ring_polled(finish_at: At) {
    let mut w = StallWatch::new();
    // What the DMA has finished and the port can see, and the done bit.
    let (mut finished, mut done) = (0u64, false);
    let mut t = 0;
    for k in 0..200u64 {
        if k == 3 && matches!(finish_at, At::BeforeRing) {
            finished += 128;
            done = true;
        }
        let visible = finished;
        if k == 3 && matches!(finish_at, At::BetweenReads) {
            finished += 128;
            done = true;
        }
        let dma_done = core::mem::replace(&mut done, false);
        if k == 3 && matches!(finish_at, At::AfterStatus) {
            finished += 128;
            done = true;
        }
        assert!(!w.stalled(t, dma_done, visible), "poll {k} at {t} us");
        // Polls 1 ms apart, then the guest stops reading for a while.
        t += if k < 10 { 1_000 } else { STALL_US };
    }
}

#[test]
fn a_descriptor_finishing_at_any_point_of_a_poll_never_trips_it() {
    healthy_ring_polled(At::BeforeRing);
    healthy_ring_polled(At::BetweenReads);
    healthy_ring_polled(At::AfterStatus);
}
