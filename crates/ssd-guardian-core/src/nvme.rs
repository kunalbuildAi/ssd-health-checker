use serde::{Deserialize, Serialize};
use std::fmt;

/// Size in bytes of an NVMe Health / SMART Information Log Page (Log Page ID 02h).
pub const NVME_SMART_LOG_BYTES: usize = 512;

/// Per NVMe specification, one Data Unit equals 1,000 blocks of 512 bytes (512,000 bytes).
pub const NVME_DATA_UNIT_BYTES: u128 = 512_000;

/// Integer Kelvin-to-Celsius offset commonly used by SMART tools (0 K = unsupported).
pub const KELVIN_TO_CELSIUS_OFFSET: i32 = 273;

/// Exact thermodynamic Kelvin-to-Celsius offset.
pub const KELVIN_TO_CELSIUS_EXACT: f64 = 273.15;

/// Minimum plausible Kelvin temperature for an operational or stored SSD (-100°C).
const MIN_PLAUSIBLE_KELVIN: u16 = 173;

/// Maximum plausible Kelvin temperature before treating sensor data as corrupted (300°C).
const MAX_PLAUSIBLE_KELVIN: u16 = 573;

/// NVMe Critical Warning bitfield (Log Page 02h, Byte 0).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CriticalWarningFlags {
    pub raw: u8,
    /// Bit 0: Available spare space has fallen below the threshold.
    pub available_spare_below_threshold: bool,
    /// Bit 1: Temperature is >= an over-temperature threshold or <= an under-temperature threshold.
    pub temperature_threshold_exceeded: bool,
    /// Bit 2: NVM subsystem reliability has been degraded due to significant media/internal errors.
    pub reliability_degraded: bool,
    /// Bit 3: Media has been placed in read-only mode.
    pub media_read_only: bool,
    /// Bit 4: Volatile memory backup device has failed.
    pub volatile_memory_backup_failed: bool,
    /// Bit 5: Persistent memory region has become read-only or unreliable (NVMe 1.4+).
    pub persistent_memory_read_only: bool,
}

impl CriticalWarningFlags {
    pub fn from_raw(raw: u8) -> Self {
        Self {
            raw,
            available_spare_below_threshold: (raw & (1 << 0)) != 0,
            temperature_threshold_exceeded: (raw & (1 << 1)) != 0,
            reliability_degraded: (raw & (1 << 2)) != 0,
            media_read_only: (raw & (1 << 3)) != 0,
            volatile_memory_backup_failed: (raw & (1 << 4)) != 0,
            persistent_memory_read_only: (raw & (1 << 5)) != 0,
        }
    }

    pub fn any_active(&self) -> bool {
        self.raw != 0
    }

    pub fn active_descriptions(&self) -> Vec<&'static str> {
        let mut out = Vec::new();
        if self.available_spare_below_threshold {
            out.push("Available spare capacity fell below the manufacturer threshold");
        }
        if self.temperature_threshold_exceeded {
            out.push("Drive temperature exceeded its operating threshold");
        }
        if self.reliability_degraded {
            out.push("NVM subsystem reliability has degraded");
        }
        if self.media_read_only {
            out.push("Drive media has entered read-only protection mode");
        }
        if self.volatile_memory_backup_failed {
            out.push("Volatile memory backup capacitor or device failed");
        }
        if self.persistent_memory_read_only {
            out.push("Persistent memory region is read-only or unreliable");
        }
        if self.raw & 0b1100_0000 != 0 {
            out.push("Reserved NVMe critical warning flag bit is set");
        }
        out
    }
}

/// Errors encountered while validating or parsing raw NVMe SMART bytes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SmartParseError {
    InvalidBufferLength { expected: usize, actual: usize },
    AllBytesErasedOrCorrupted,
    OutOfRangePercentage { field: &'static str, value: u8 },
    ImplausibleTemperature { field: &'static str, kelvin: u16 },
}

impl fmt::Display for SmartParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidBufferLength { expected, actual } => {
                write!(f, "Expected {expected}-byte NVMe SMART log, got {actual} bytes")
            }
            Self::AllBytesErasedOrCorrupted => {
                write!(f, "NVMe SMART buffer contains uniform 0xFF/corrupted data")
            }
            Self::OutOfRangePercentage { field, value } => {
                write!(f, "Field '{field}' has out-of-range percentage value {value}%")
            }
            Self::ImplausibleTemperature { field, kelvin } => {
                write!(f, "Field '{field}' reported implausible temperature {kelvin} K")
            }
        }
    }
}

impl std::error::Error for SmartParseError {}

/// Parsed representation of NVMe SMART / Health Information Log Page (02h).
///
/// Missing or unimplemented sensors (such as 0 Kelvin) are represented as `None`
/// so they are never confused with a literal `0°C` or `0` measurement.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NvmeRawSmartLog {
    pub critical_warning: CriticalWarningFlags,
    pub composite_temperature_kelvin: Option<u16>,
    pub available_spare_pct: u8,
    pub available_spare_threshold_pct: u8,
    pub percentage_used: u8,
    pub data_units_read: u128,
    pub data_units_written: u128,
    pub host_read_commands: u128,
    pub host_write_commands: u128,
    pub controller_busy_time_minutes: u128,
    pub power_cycles: u128,
    pub power_on_hours: u128,
    pub unsafe_shutdowns: u128,
    pub media_errors: u128,
    pub error_info_log_entries: u128,
    pub warning_composite_temp_time_minutes: u32,
    pub critical_composite_temp_time_minutes: u32,
    pub temperature_sensors_kelvin: [Option<u16>; 8],
}

impl NvmeRawSmartLog {
    /// Parse and validate a 512-byte NVMe Log Page 02h buffer.
    pub fn parse(bytes: &[u8]) -> Result<Self, SmartParseError> {
        if bytes.len() != NVME_SMART_LOG_BYTES {
            return Err(SmartParseError::InvalidBufferLength {
                expected: NVME_SMART_LOG_BYTES,
                actual: bytes.len(),
            });
        }

        if bytes.iter().all(|&b| b == 0xFF) {
            return Err(SmartParseError::AllBytesErasedOrCorrupted);
        }

        let critical_warning = CriticalWarningFlags::from_raw(bytes[0]);

        let raw_comp_temp = read_u16_le(bytes, 1);
        let composite_temperature_kelvin = validate_kelvin("composite_temperature", raw_comp_temp)?;

        let available_spare_pct = bytes[3];
        if available_spare_pct > 100 {
            return Err(SmartParseError::OutOfRangePercentage {
                field: "available_spare",
                value: available_spare_pct,
            });
        }

        let available_spare_threshold_pct = bytes[4];
        if available_spare_threshold_pct > 100 {
            return Err(SmartParseError::OutOfRangePercentage {
                field: "available_spare_threshold",
                value: available_spare_threshold_pct,
            });
        }

        // Per NVMe spec, Percentage Used is 0..=255 (values >100 mean rated endurance exceeded).
        let percentage_used = bytes[5];

        let data_units_read = read_u128_le(bytes, 32);
        let data_units_written = read_u128_le(bytes, 48);
        let host_read_commands = read_u128_le(bytes, 64);
        let host_write_commands = read_u128_le(bytes, 80);
        let controller_busy_time_minutes = read_u128_le(bytes, 96);
        let power_cycles = read_u128_le(bytes, 112);
        let power_on_hours = read_u128_le(bytes, 128);
        let unsafe_shutdowns = read_u128_le(bytes, 144);
        let media_errors = read_u128_le(bytes, 160);
        let error_info_log_entries = read_u128_le(bytes, 176);
        let warning_composite_temp_time_minutes = read_u32_le(bytes, 192);
        let critical_composite_temp_time_minutes = read_u32_le(bytes, 196);

        let mut temperature_sensors_kelvin = [None; 8];
        let sensor_names = [
            "temperature_sensor_1",
            "temperature_sensor_2",
            "temperature_sensor_3",
            "temperature_sensor_4",
            "temperature_sensor_5",
            "temperature_sensor_6",
            "temperature_sensor_7",
            "temperature_sensor_8",
        ];
        for (idx, name) in sensor_names.iter().enumerate() {
            let k = read_u16_le(bytes, 200 + idx * 2);
            temperature_sensors_kelvin[idx] = validate_kelvin(name, k)?;
        }

        Ok(Self {
            critical_warning,
            composite_temperature_kelvin,
            available_spare_pct,
            available_spare_threshold_pct,
            percentage_used,
            data_units_read,
            data_units_written,
            host_read_commands,
            host_write_commands,
            controller_busy_time_minutes,
            power_cycles,
            power_on_hours,
            unsafe_shutdowns,
            media_errors,
            error_info_log_entries,
            warning_composite_temp_time_minutes,
            critical_composite_temp_time_minutes,
            temperature_sensors_kelvin,
        })
    }

    /// Encode this structured log back into a spec-compliant 512-byte little-endian buffer.
    pub fn to_bytes(&self) -> [u8; NVME_SMART_LOG_BYTES] {
        let mut buf = [0u8; NVME_SMART_LOG_BYTES];
        buf[0] = self.critical_warning.raw;
        write_u16_le(&mut buf, 1, self.composite_temperature_kelvin.unwrap_or(0));
        buf[3] = self.available_spare_pct;
        buf[4] = self.available_spare_threshold_pct;
        buf[5] = self.percentage_used;

        write_u128_le(&mut buf, 32, self.data_units_read);
        write_u128_le(&mut buf, 48, self.data_units_written);
        write_u128_le(&mut buf, 64, self.host_read_commands);
        write_u128_le(&mut buf, 80, self.host_write_commands);
        write_u128_le(&mut buf, 96, self.controller_busy_time_minutes);
        write_u128_le(&mut buf, 112, self.power_cycles);
        write_u128_le(&mut buf, 128, self.power_on_hours);
        write_u128_le(&mut buf, 144, self.unsafe_shutdowns);
        write_u128_le(&mut buf, 160, self.media_errors);
        write_u128_le(&mut buf, 176, self.error_info_log_entries);
        write_u32_le(&mut buf, 192, self.warning_composite_temp_time_minutes);
        write_u32_le(&mut buf, 196, self.critical_composite_temp_time_minutes);

        for (idx, sensor) in self.temperature_sensors_kelvin.iter().enumerate() {
            write_u16_le(&mut buf, 200 + idx * 2, sensor.unwrap_or(0));
        }

        buf
    }
}

fn validate_kelvin(field: &'static str, kelvin: u16) -> Result<Option<u16>, SmartParseError> {
    if kelvin == 0 {
        // Per NVMe spec: a value of 0 indicates the sensor is not implemented / unsupported.
        return Ok(None);
    }
    if !(MIN_PLAUSIBLE_KELVIN..=MAX_PLAUSIBLE_KELVIN).contains(&kelvin) {
        return Err(SmartParseError::ImplausibleTemperature { field, kelvin });
    }
    Ok(Some(kelvin))
}

fn read_u16_le(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes([bytes[offset], bytes[offset + 1]])
}

fn read_u32_le(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes([
        bytes[offset],
        bytes[offset + 1],
        bytes[offset + 2],
        bytes[offset + 3],
    ])
}

fn read_u128_le(bytes: &[u8], offset: usize) -> u128 {
    let mut arr = [0u8; 16];
    arr.copy_from_slice(&bytes[offset..offset + 16]);
    u128::from_le_bytes(arr)
}

fn write_u16_le(buf: &mut [u8], offset: usize, value: u16) {
    buf[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
}

fn write_u32_le(buf: &mut [u8], offset: usize, value: u32) {
    buf[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

fn write_u128_le(buf: &mut [u8], offset: usize, value: u128) {
    buf[offset..offset + 16].copy_from_slice(&value.to_le_bytes());
}

/// Convert NVMe Data Units (1,000 * 512 bytes each) into exact bytes.
pub fn data_units_to_bytes(units: u128) -> u128 {
    units.saturating_mul(NVME_DATA_UNIT_BYTES)
}

/// Convert exact bytes into NVMe Data Units (rounded to nearest unit).
pub fn bytes_to_data_units_rounded(bytes: u128) -> u128 {
    (bytes.saturating_add(NVME_DATA_UNIT_BYTES / 2)) / NVME_DATA_UNIT_BYTES
}

/// Convert exact bytes into SI decimal gigabytes (1 GB = 1,000,000,000 bytes).
pub fn bytes_to_decimal_gb(bytes: u128) -> f64 {
    bytes as f64 / 1_000_000_000.0
}

/// Convert exact bytes into SI decimal terabytes (1 TB = 1,000,000,000,000 bytes).
pub fn bytes_to_decimal_tb(bytes: u128) -> f64 {
    bytes as f64 / 1_000_000_000_000.0
}

/// Convert exact bytes into binary gibibytes (1 GiB = 1,073,741,824 bytes).
pub fn bytes_to_binary_gib(bytes: u128) -> f64 {
    bytes as f64 / 1_073_741_824.0
}

/// Convert exact bytes into rounded binary gibibytes (matching CrystalDiskInfo's "GB" display convention).
pub fn bytes_to_binary_gib_rounded(bytes: u128) -> u64 {
    ((bytes.saturating_add(1_073_741_824 / 2)) / 1_073_741_824) as u64
}

/// Convert exact bytes into binary tebibytes (1 TiB = 1,099,511,627,776 bytes).
pub fn bytes_to_binary_tib(bytes: u128) -> f64 {
    bytes as f64 / 1_099_511_627_776.0
}

/// Convert Kelvin to integer Celsius (matching CrystalDiskInfo's K - 273 convention).
/// Returns `None` when Kelvin is `0` (sensor unsupported).
pub fn kelvin_to_celsius_int(kelvin: u16) -> Option<i32> {
    if kelvin == 0 {
        None
    } else {
        Some(kelvin as i32 - KELVIN_TO_CELSIUS_OFFSET)
    }
}

/// Convert Kelvin to exact floating-point Celsius (`K - 273.15`).
/// Returns `None` when Kelvin is `0` (sensor unsupported).
pub fn kelvin_to_celsius_exact(kelvin: u16) -> Option<f64> {
    if kelvin == 0 {
        None
    } else {
        Some(kelvin as f64 - KELVIN_TO_CELSIUS_EXACT)
    }
}

/// Convert integer Celsius to Kelvin (clamping non-positive Kelvin to 1 K minimum).
pub fn celsius_to_kelvin_int(celsius: i32) -> u16 {
    (celsius + KELVIN_TO_CELSIUS_OFFSET).clamp(1, u16::MAX as i32) as u16
}

/// Derive SMART Health percentage from NVMe Percentage Used (`100 - percentage_used`, clamped at 0).
pub fn derive_health_percent(percentage_used: u8) -> u8 {
    100u8.saturating_sub(percentage_used)
}
