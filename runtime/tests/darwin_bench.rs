//! Reproducible local micro-benchmarks for Harmonios Darwin hot paths.
//!
//! Run with:
//!   cargo test --manifest-path runtime/Cargo.toml --release --test darwin_bench -- --ignored --nocapture

use harmonios_runtime::darwin::hid;
use harmonios_runtime::fast_hash::FxHashMap;
use harmonios_runtime::mach::Space;
use harmonios_runtime::mach_hub::{DeliveredMessage, MachHub, ProcessInbox};
use std::collections::HashMap;
use std::hint::black_box;
use std::time::Instant;

fn bench<F: FnMut()>(name: &str, iters: u64, mut f: F) {
    // Warmup
    for _ in 0..(iters / 10).clamp(1, 50_000) {
        f();
    }
    let start = Instant::now();
    for _ in 0..iters {
        f();
    }
    let elapsed = start.elapsed();
    let ns_per_op = elapsed.as_nanos() as f64 / iters as f64;
    let mops = iters as f64 / elapsed.as_secs_f64() / 1e6;
    println!(
        "{:<34} {:>8.1} ns/op  ({:>6.2} M ops/s, {} iters in {:?})",
        name, ns_per_op, mops, iters, elapsed
    );
}

fn sample_msg(dest_port: u32) -> DeliveredMessage {
    DeliveredMessage {
        dest_port,
        bytes: Vec::new(),
        ool_segments: Vec::new(),
        auxiliary: Vec::new(),
        sender_pid: 25,
        sender_uid: 501,
        sender_tid: 1,
    }
}

#[test]
#[ignore = "local benchmark; run with --release -- --ignored --nocapture"]
fn run_darwin_benchmarks() {
    println!("\n=== Harmonios Darwin Hot-Path Benchmark (release) ===");

    let space = Space::default();
    let inbox = ProcessInbox::new();
    bench("inbox_push_pop_single", 1_000_000, || {
        black_box(inbox.push(sample_msg(0x1003)));
        black_box(inbox.pop_matching(&space, 0x1003));
    });

    let mut idx = 0u32;
    bench("inbox_push_pop_16_ports", 1_000_000, || {
        let port = 0x1003 + ((idx & 15) << 8);
        idx = idx.wrapping_add(1);
        black_box(inbox.push(sample_msg(port)));
        black_box(inbox.pop_matching(&space, port));
    });

    let _ = inbox.push(sample_msg(0x2003));
    bench("inbox_has_pending_hit", 2_000_000, || {
        black_box(inbox.has_pending_for(&space, 0x2003));
    });
    bench("inbox_has_pending_miss", 2_000_000, || {
        black_box(inbox.has_pending_for(&space, 0x9903));
    });
    let _ = inbox.pop_matching(&space, 0x2003);

    // Burst enqueue/dequeue on 8 ports (models SpringBoard <-> backboardd queue)
    bench("inbox_burst_8x8", 100_000, || {
        for p in 0u32..8 {
            let port = 0x3003 + (p << 8);
            for _ in 0..8 {
                black_box(inbox.push(sample_msg(port)));
            }
        }
        for p in 0u32..8 {
            let port = 0x3003 + (p << 8);
            for _ in 0..8 {
                black_box(inbox.pop_matching(&space, port));
            }
        }
    });

    let hub = MachHub::global();
    bench("mach_hub_is_remote_port_miss", 1_000_000, || {
        black_box(hub.is_remote_port(25, 0xdead));
    });

    // Models MachHub::bindings ((pid, port) -> GlobalPortId) lookup with 2048 entries
    let mut std_map: HashMap<(u32, u32), u64> = HashMap::with_capacity(2048);
    for pid in 1u32..=32 {
        for slot in 0u32..64 {
            std_map.insert((pid, 0x103 + (slot << 8)), u64::from(pid) << 32 | u64::from(slot));
        }
    }
    let mut k = 0u32;
    bench("port_map_std_siphash_2048", 5_000_000, || {
        let pid = 1 + (k & 31);
        let slot = (k >> 5) & 63;
        k = k.wrapping_add(1);
        black_box(std_map.get(&(pid, 0x103 + (slot << 8))));
    });

    let mut fx_map: FxHashMap<(u32, u32), u64> = FxHashMap::with_capacity_and_hasher(2048, Default::default());
    for pid in 1u32..=32 {
        for slot in 0u32..64 {
            fx_map.insert((pid, 0x103 + (slot << 8)), u64::from(pid) << 32 | u64::from(slot));
        }
    }
    let mut fk = 0u32;
    bench("port_map_fxhash_2048", 5_000_000, || {
        let pid = 1 + (fk & 31);
        let slot = (fk >> 5) & 63;
        fk = fk.wrapping_add(1);
        black_box(fx_map.get(&(pid, 0x103 + (slot << 8))));
    });

    bench("hid_motion_build_all_4", 2_000_000, || {
        let acc = hid::accelerometer::build_element(1234, 7, 1, 0.76, -0.01, 0.64);
        let gyr = hid::gyroscope::build_element(1234, 8, 1, 0.1, -0.2, 0.05);
        let q = hid::device_motion::quat_from_gravity(0.76, -0.01, 0.64);
        let dm = hid::device_motion::build_event(1234, 9, q, 0.1, -0.2, 0.05);
        let ori = hid::orientation::build_host_packet(1234, 10, 3);
        black_box((acc, gyr, dm, ori));
    });
}
