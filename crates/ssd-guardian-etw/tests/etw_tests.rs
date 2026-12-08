use ssd_guardian_etw::{
    parse_disk_io_type_group1, BoundedEtwQueue, DiskIoEvent, DiskIoOp, EtwDiskAggregator,
    EtwDiskCollector, EtwIoLayer, EtwSessionStatus, OPCODE_DISK_FLUSH, OPCODE_DISK_READ,
    OPCODE_DISK_WRITE,
};

fn build_type_group1_x64(
    disk_number: u32,
    transfer_size: u32,
    byte_offset: u64,
    irp_ptr: u64,
    issuing_tid: u32,
) -> Vec<u8> {
    let mut buf = vec![0u8; 52];
    buf[0..4].copy_from_slice(&disk_number.to_le_bytes());
    buf[8..12].copy_from_slice(&transfer_size.to_le_bytes());
    buf[16..24].copy_from_slice(&byte_offset.to_le_bytes());
    buf[32..40].copy_from_slice(&irp_ptr.to_le_bytes());
    buf[48..52].copy_from_slice(&issuing_tid.to_le_bytes());
    buf
}

#[test]
fn parses_disk_io_type_group1_reads_writes_flushes_and_dpc_pid() {
    let payload = build_type_group1_x64(0, 65_536, 1024 * 1024, 0xABCD_1234, 9912);
    let ev = parse_disk_io_type_group1(OPCODE_DISK_WRITE, 4321, 100_000, true, &payload)
        .expect("parse valid x64 DiskIo write");
    assert_eq!(ev.op, DiskIoOp::Write);
    assert_eq!(ev.disk_number, 0);
    assert_eq!(ev.transfer_size, 65_536);
    assert_eq!(ev.byte_offset, 1024 * 1024);
    assert_eq!(ev.irp_ptr, 0xABCD_1234);
    assert_eq!(ev.pid, Some(4321));
    assert_eq!(ev.issuing_thread_id, Some(9912));
    assert_eq!(ev.io_layer, EtwIoLayer::PhysicalDiskIo);

    // Header PID = 0xFFFFFFFF (DPC completion) leaves pid=None while keeping issuing_thread_id
    let ev_dpc = parse_disk_io_type_group1(OPCODE_DISK_READ, u32::MAX, 100_500, true, &payload)
        .expect("parse DPC DiskIo read");
    assert_eq!(ev_dpc.op, DiskIoOp::Read);
    assert_eq!(ev_dpc.pid, None);
    assert_eq!(ev_dpc.issuing_thread_id, Some(9912));

    let ev_flush = parse_disk_io_type_group1(OPCODE_DISK_FLUSH, 4321, 100_900, true, &payload)
        .expect("parse DiskIo flush");
    assert_eq!(ev_flush.op, DiskIoOp::Flush);
}

#[test]
fn aggregator_prevents_double_counting_and_separates_system_unattributed_io() {
    let mut agg = EtwDiskAggregator::new();
    let payload = build_type_group1_x64(0, 1_048_576, 4096, 0x1111, 500);
    let ev_write = parse_disk_io_type_group1(OPCODE_DISK_WRITE, 2001, 1000, true, &payload).unwrap();

    // 1. Ingest same IRP event twice -> second must be ignored!
    agg.ingest(&ev_write, Some(2001), 133_000, Some("chrome.exe"));
    agg.ingest(&ev_write, Some(2001), 133_000, Some("chrome.exe"));
    assert_eq!(agg.metrics.events_processed, 1);
    assert_eq!(agg.metrics.duplicate_events_ignored, 1);

    // 2. Logical / FileSystem layer event must NOT be added to PhysicalDiskIo totals
    let mut logical_ev = ev_write.clone();
    logical_ev.irp_ptr = 0x2222;
    logical_ev.io_layer = EtwIoLayer::LogicalAppWrites;
    agg.ingest(&logical_ev, Some(2001), 133_000, Some("chrome.exe"));

    // 3. System PID 4 and unattributed DPC (None) are tracked separately
    let p_sys = build_type_group1_x64(0, 524_288, 8192, 0x3333, 4);
    let ev_sys = parse_disk_io_type_group1(OPCODE_DISK_WRITE, 4, 2000, true, &p_sys).unwrap();
    agg.ingest(&ev_sys, Some(4), 0, Some("System"));

    let p_unattr = build_type_group1_x64(0, 262_144, 16384, 0x4444, 0);
    let ev_unattr =
        parse_disk_io_type_group1(OPCODE_DISK_WRITE, u32::MAX, 3000, true, &p_unattr).unwrap();
    agg.ingest(&ev_unattr, None, 0, None);

    let (procs, drives) = agg.snapshot_and_reset_deltas();
    assert_eq!(drives.len(), 1);
    assert_eq!(drives[0].attributed_write_bytes, 1_048_576);
    assert_eq!(drives[0].system_or_unattributed_write_bytes, 524_288 + 262_144);
    assert_eq!(
        drives[0].disk_write_bytes,
        1_048_576 + 524_288 + 262_144
    );

    let chrome = procs.iter().find(|p| p.pid == 2001).unwrap();
    assert!(!chrome.is_system_or_unattributed);
    assert_eq!(chrome.disk_write_bytes, 1_048_576);
}

#[test]
fn aggregator_handles_concurrent_processes_pid_reuse_and_termination() {
    let mut agg = EtwDiskAggregator::new();
    for i in 0..8u32 {
        let p = build_type_group1_x64(0, 100_000, i as u64 * 4096, 0x5000 + i as u64, 100 + i);
        let ev = parse_disk_io_type_group1(OPCODE_DISK_WRITE, 3000 + i, 100 + i as i64, true, &p).unwrap();
        agg.ingest(&ev, Some(3000 + i), 1000 + i as u64, Some(&format!("worker_{i}.exe")));
    }

    // PID 3000 terminates, then PID 3000 is reused with a new creation time!
    agg.mark_process_terminated(3000, 1000);
    let p_reused = build_type_group1_x64(0, 250_000, 99_999, 0x9999, 888);
    let ev_reused = parse_disk_io_type_group1(OPCODE_DISK_WRITE, 3000, 500, true, &p_reused).unwrap();
    agg.ingest(&ev_reused, Some(3000), 9999, Some("new_app.exe"));

    let (procs, _) = agg.snapshot_and_reset_deltas();
    assert_eq!(agg.metrics.processes_terminated, 1);
    let old_p = procs
        .iter()
        .find(|p| p.pid == 3000 && p.creation_time_ft == 1000)
        .unwrap();
    assert!(old_p.terminated);
    assert_eq!(old_p.disk_write_bytes, 100_000);

    let new_p = procs
        .iter()
        .find(|p| p.pid == 3000 && p.creation_time_ft == 9999)
        .unwrap();
    assert!(!new_p.terminated);
    assert_eq!(new_p.process_name, "new_app.exe");
    assert_eq!(new_p.disk_write_bytes, 250_000);
}

#[test]
fn bounded_etw_queue_drops_gracefully_under_burst_without_unbounded_memory() {
    let q = BoundedEtwQueue::new(16);
    let ev = DiskIoEvent {
        timestamp_qpc: 1,
        pid: Some(1234),
        issuing_thread_id: Some(1),
        disk_number: 0,
        transfer_size: 4096,
        byte_offset: 0,
        irp_ptr: 1,
        op: DiskIoOp::Write,
        io_layer: EtwIoLayer::PhysicalDiskIo,
    };

    let mut accepted = 0;
    for i in 0..100 {
        let mut e = ev.clone();
        e.irp_ptr = i + 1;
        if q.try_push(e) {
            accepted += 1;
        }
    }

    assert_eq!(accepted, 16);
    assert_eq!(q.current_depth(), 16);
    assert_eq!(q.dropped_count(), 84);
}

#[cfg(windows)]
#[test]
fn windows_etw_session_reports_privilege_status_cleanly_without_bypass() {
    let collector = EtwDiskCollector::start_kernel_disk_session();
    match collector.status() {
        EtwSessionStatus::ActiveRealTime => {
            let snap = collector.snapshot();
            assert_eq!(snap.status, EtwSessionStatus::ActiveRealTime);
        }
        EtwSessionStatus::AccessDenied { win32_error, detail } => {
            assert!(*win32_error == 5 || *win32_error == 1314);
            assert!(detail.contains("Performance Log Users"));
        }
        other => panic!("Unexpected ETW session status: {other:?}"),
    }
}

#[test]
fn high_burst_concurrent_etw_queue_and_aggregator_never_crash() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::thread;

    let queue = Arc::new(BoundedEtwQueue::new(2048));
    let done = Arc::new(AtomicBool::new(false));
    let mut producers = Vec::new();
    for t in 0..4u32 {
        let q = Arc::clone(&queue);
        producers.push(thread::spawn(move || {
            for i in 0..25_000u64 {
                let ev = DiskIoEvent {
                    timestamp_qpc: (t as i64) * 100_000 + i as i64,
                    pid: Some(5000 + t),
                    issuing_thread_id: Some(100 + t),
                    disk_number: 0,
                    transfer_size: 4096,
                    byte_offset: i * 4096,
                    irp_ptr: (t as u64) * 100_000 + i + 1,
                    op: DiskIoOp::Write,
                    io_layer: EtwIoLayer::PhysicalDiskIo,
                };
                q.try_push(ev);
            }
        }));
    }

    let rx = queue.take_receiver().expect("receiver");
    let q_cons = Arc::clone(&queue);
    let done_cons = Arc::clone(&done);
    let consumer = thread::spawn(move || {
        let mut agg = EtwDiskAggregator::new();
        loop {
            match rx.try_recv() {
                Ok(ev) => {
                    q_cons.decrement_depth();
                    agg.ingest(&ev, ev.pid, 133_000, Some("burst_worker.exe"));
                }
                Err(_) if done_cons.load(Ordering::Acquire) => break,
                Err(_) => thread::yield_now(),
            }
        }
        agg
    });

    for p in producers {
        p.join().unwrap();
    }
    done.store(true, Ordering::Release);
    let agg = consumer.join().unwrap();
    assert_eq!(agg.metrics.events_processed + queue.dropped_count(), 100_000);
    assert!(agg.metrics.events_processed > 0);
}
