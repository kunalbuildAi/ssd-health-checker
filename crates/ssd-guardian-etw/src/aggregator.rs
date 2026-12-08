use crate::parser::{DiskIoEvent, DiskIoOp, EtwIoLayer};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet, VecDeque};

const MAX_DEDUP_RING: usize = 4096;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct DedupKey {
    disk_number: u32,
    byte_offset: u64,
    irp_ptr: u64,
    op: u8,
    timestamp_qpc: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EtwProcessStats {
    pub pid: u32,
    pub creation_time_ft: u64,
    pub process_name: String,
    pub associated_disk: Option<u32>,
    pub disk_read_bytes: u64,
    pub disk_write_bytes: u64,
    pub is_system_or_unattributed: bool,
    pub terminated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EtwDriveStats {
    pub disk_number: u32,
    pub disk_read_bytes: u64,
    pub disk_write_bytes: u64,
    pub flush_count: u64,
    pub attributed_write_bytes: u64,
    pub system_or_unattributed_write_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AggregatorMetrics {
    pub events_processed: u64,
    pub duplicate_events_ignored: u64,
    pub pid_reuses_detected: u64,
    pub processes_terminated: u64,
}

/// Aggregates ETW `PhysicalDiskIo` events per `(pid, creation_time_ft)` and per `disk_number`
/// with IRP deduplication, PID reuse handling, and explicit unattributed/system separation.
pub struct EtwDiskAggregator {
    processes: HashMap<(u32, u64), EtwProcessStats>,
    active_pid_ct: HashMap<u32, u64>,
    drives: HashMap<u32, EtwDriveStats>,
    dedup_set: HashSet<DedupKey>,
    dedup_order: VecDeque<DedupKey>,
    pub metrics: AggregatorMetrics,
}

impl EtwDiskAggregator {
    pub fn new() -> Self {
        Self {
            processes: HashMap::new(),
            active_pid_ct: HashMap::new(),
            drives: HashMap::new(),
            dedup_set: HashSet::new(),
            dedup_order: VecDeque::new(),
            metrics: AggregatorMetrics {
                events_processed: 0,
                duplicate_events_ignored: 0,
                pid_reuses_detected: 0,
                processes_terminated: 0,
            },
        }
    }

    /// Ingest a decoded ETW event with resolved `(pid, creation_time_ft, process_name)`.
    /// Notice: `LogicalAppWrites` or `FileSystemIo` events are NOT added to `PhysicalDiskIo` drive totals,
    /// preventing double-counting across layers.
    pub fn ingest(
        &mut self,
        ev: &DiskIoEvent,
        resolved_pid: Option<u32>,
        creation_time_ft: u64,
        process_name: Option<&str>,
    ) {
        let op_byte = match ev.op {
            DiskIoOp::Read => 10,
            DiskIoOp::Write => 11,
            DiskIoOp::Flush => 14,
        };
        let key = DedupKey {
            disk_number: ev.disk_number,
            byte_offset: ev.byte_offset,
            irp_ptr: ev.irp_ptr,
            op: op_byte,
            timestamp_qpc: ev.timestamp_qpc,
        };
        if ev.irp_ptr != 0 && self.dedup_set.contains(&key) {
            self.metrics.duplicate_events_ignored += 1;
            return;
        }
        if ev.irp_ptr != 0 {
            if self.dedup_order.len() >= MAX_DEDUP_RING {
                if let Some(old) = self.dedup_order.pop_front() {
                    self.dedup_set.remove(&old);
                }
            }
            self.dedup_set.insert(key.clone());
            self.dedup_order.push_back(key);
        }

        self.metrics.events_processed += 1;

        if ev.io_layer != EtwIoLayer::PhysicalDiskIo {
            return;
        }

        let drive = self.drives.entry(ev.disk_number).or_insert(EtwDriveStats {
            disk_number: ev.disk_number,
            disk_read_bytes: 0,
            disk_write_bytes: 0,
            flush_count: 0,
            attributed_write_bytes: 0,
            system_or_unattributed_write_bytes: 0,
        });

        let (pid, ct, name, is_unattributed) = match resolved_pid {
            Some(0) | Some(4) | None => (
                resolved_pid.unwrap_or(0),
                0,
                match resolved_pid {
                    Some(4) => "System (Kernel)".to_string(),
                    _ => "Unattributed / Kernel I/O".to_string(),
                },
                true,
            ),
            Some(p) => (
                p,
                creation_time_ft,
                process_name.unwrap_or("Unknown Process").to_string(),
                false,
            ),
        };

        if !is_unattributed {
            if let Some(&prev_ct) = self.active_pid_ct.get(&pid) {
                if prev_ct != ct {
                    if let Some(old_proc) = self.processes.get_mut(&(pid, prev_ct)) {
                        old_proc.terminated = true;
                    }
                    self.metrics.pid_reuses_detected += 1;
                }
            }
            self.active_pid_ct.insert(pid, ct);
        }

        let proc_entry = self
            .processes
            .entry((pid, ct))
            .or_insert_with(|| EtwProcessStats {
                pid,
                creation_time_ft: ct,
                process_name: name,
                associated_disk: Some(ev.disk_number),
                disk_read_bytes: 0,
                disk_write_bytes: 0,
                is_system_or_unattributed: is_unattributed,
                terminated: false,
            });

        let bytes = ev.transfer_size as u64;
        match ev.op {
            DiskIoOp::Read => {
                drive.disk_read_bytes = drive.disk_read_bytes.saturating_add(bytes);
                proc_entry.disk_read_bytes = proc_entry.disk_read_bytes.saturating_add(bytes);
            }
            DiskIoOp::Write => {
                drive.disk_write_bytes = drive.disk_write_bytes.saturating_add(bytes);
                proc_entry.disk_write_bytes = proc_entry.disk_write_bytes.saturating_add(bytes);
                if is_unattributed {
                    drive.system_or_unattributed_write_bytes =
                        drive.system_or_unattributed_write_bytes.saturating_add(bytes);
                } else {
                    drive.attributed_write_bytes =
                        drive.attributed_write_bytes.saturating_add(bytes);
                }
            }
            DiskIoOp::Flush => {
                drive.flush_count = drive.flush_count.saturating_add(1);
            }
        }
    }

    pub fn mark_process_terminated(&mut self, pid: u32, creation_time_ft: u64) {
        if let Some(p) = self.processes.get_mut(&(pid, creation_time_ft)) {
            if !p.terminated {
                p.terminated = true;
                self.metrics.processes_terminated += 1;
            }
        }
        if self.active_pid_ct.get(&pid) == Some(&creation_time_ft) {
            self.active_pid_ct.remove(&pid);
        }
    }

    pub fn snapshot_and_reset_deltas(&mut self) -> (Vec<EtwProcessStats>, Vec<EtwDriveStats>) {
        let mut procs: Vec<EtwProcessStats> = self.processes.values().cloned().collect();
        procs.sort_by(|a, b| b.disk_write_bytes.cmp(&a.disk_write_bytes));
        let drives: Vec<EtwDriveStats> = self.drives.values().cloned().collect();

        // Reset counters for next interval while retaining active PID identities.
        self.processes.retain(|_, p| !p.terminated);
        for p in self.processes.values_mut() {
            p.disk_read_bytes = 0;
            p.disk_write_bytes = 0;
        }
        for d in self.drives.values_mut() {
            d.disk_read_bytes = 0;
            d.disk_write_bytes = 0;
            d.flush_count = 0;
            d.attributed_write_bytes = 0;
            d.system_or_unattributed_write_bytes = 0;
        }
        (procs, drives)
    }
}

impl Default for EtwDiskAggregator {
    fn default() -> Self {
        Self::new()
    }
}
