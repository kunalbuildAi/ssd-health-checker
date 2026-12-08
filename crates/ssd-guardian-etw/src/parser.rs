use serde::{Deserialize, Serialize};

/// ETW provider GUID for classic kernel DiskIo (`{3d6fa8d4-fe05-11d0-9dda-00c04fd7ba7c}`).
pub const DISK_IO_PROVIDER_GUID_BYTES: [u8; 16] = [
    0xd4, 0xa8, 0x6f, 0x3d, 0x05, 0xfe, 0xd0, 0x11, 0x9d, 0xda, 0x00, 0xc0, 0x4f, 0xd7, 0xba, 0x7c,
];

/// ETW provider GUID for `Microsoft-Windows-Kernel-Disk` (`{c7bde69a-e1e0-4177-b6ef-283ad1525271}`).
pub const MS_KERNEL_DISK_GUID_BYTES: [u8; 16] = [
    0x9a, 0xe6, 0xbd, 0xc7, 0xe0, 0xe1, 0x77, 0x41, 0xb6, 0xef, 0x28, 0x3a, 0xd1, 0x52, 0x52, 0x71,
];

/// ETW `DiskIo` opcodes: 10 = Read, 11 = Write, 14 = Flush.
pub const OPCODE_DISK_READ: u8 = 10;
pub const OPCODE_DISK_WRITE: u8 = 11;
pub const OPCODE_DISK_FLUSH: u8 = 14;

/// Four distinct I/O layers that must never be conflated or double-counted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EtwIoLayer {
    LogicalAppWrites,
    FileSystemIo,
    PhysicalDiskIo,
    SsdReportedLifetimeWrites,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DiskIoOp {
    Read,
    Write,
    Flush,
}

/// Decoded ETW DiskIo event ready for bounded queueing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiskIoEvent {
    pub timestamp_qpc: i64,
    pub pid: Option<u32>,
    pub issuing_thread_id: Option<u32>,
    pub disk_number: u32,
    pub transfer_size: u32,
    pub byte_offset: u64,
    pub irp_ptr: u64,
    pub op: DiskIoOp,
    pub io_layer: EtwIoLayer,
}

/// Parse a classic Windows `DiskIo_TypeGroup1` payload (52 bytes on x64, 44 bytes on x86).
/// Returns `None` for non-read/write/flush opcodes or truncated buffers.
pub fn parse_disk_io_type_group1(
    opcode: u8,
    header_pid: u32,
    timestamp_qpc: i64,
    is_64bit_ptr: bool,
    payload: &[u8],
) -> Option<DiskIoEvent> {
    let op = match opcode {
        OPCODE_DISK_READ => DiskIoOp::Read,
        OPCODE_DISK_WRITE => DiskIoOp::Write,
        OPCODE_DISK_FLUSH => DiskIoOp::Flush,
        _ => return None,
    };

    let min_len = if is_64bit_ptr { 52 } else { 44 };
    if payload.len() < min_len {
        return None;
    }

    let disk_number = u32::from_le_bytes(payload[0..4].try_into().ok()?);
    let transfer_size = u32::from_le_bytes(payload[8..12].try_into().ok()?);
    let byte_offset = u64::from_le_bytes(payload[16..24].try_into().ok()?);

    let (irp_ptr, issuing_thread_id) = if is_64bit_ptr {
        // Offsets on x64: FileObject[24..32], Irp[32..40], HighResResponseTime[40..48], IssuingThreadId[48..52]
        let irp = u64::from_le_bytes(payload[32..40].try_into().ok()?);
        let tid = u32::from_le_bytes(payload[48..52].try_into().ok()?);
        (irp, if tid == 0 { None } else { Some(tid) })
    } else {
        // Offsets on x86: FileObject[24..28], Irp[28..32], HighResResponseTime[32..40], IssuingThreadId[40..44]
        let irp = u32::from_le_bytes(payload[28..32].try_into().ok()?) as u64;
        let tid = u32::from_le_bytes(payload[40..44].try_into().ok()?);
        (irp, if tid == 0 { None } else { Some(tid) })
    };

    // In Windows ETW DiskIo, header_pid == 0xFFFFFFFF indicates DPC completion without direct header PID.
    let pid = if header_pid == u32::MAX {
        None
    } else {
        Some(header_pid)
    };

    Some(DiskIoEvent {
        timestamp_qpc,
        pid,
        issuing_thread_id,
        disk_number,
        transfer_size,
        byte_offset,
        irp_ptr,
        op,
        io_layer: EtwIoLayer::PhysicalDiskIo,
    })
}
