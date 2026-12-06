//! Disk health without administrator rights: every query here is a `FILE_ANY_ACCESS`
//! IOCTL on a handle opened with no access rights (`\\.\C:` → its physical disks via
//! `IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS`, then `\\.\PhysicalDriveN`):
//!
//! * `IOCTL_STORAGE_QUERY_PROPERTY` / `StorageDeviceProperty`: model and bus;
//! * … / `StorageDeviceProtocolSpecificProperty`: the NVMe SMART / health log (page 2);
//! * … / `StorageDeviceTemperatureProperty`: the temperature and its warning level;
//! * `IOCTL_STORAGE_PREDICT_FAILURE`: the drive's own failure prediction, with the ATA
//!   SMART attribute table in its vendor bytes;
//! * … / `StorageDeviceSeekPenaltyProperty`: solid state or spinning; the ATA IDENTIFY
//!   data (`StorageDeviceProtocolSpecificProperty`, ATA) for the rotation rate;
//! * `IOCTL_STORAGE_GET_HOTPLUG_INFO`: hot-pluggable device or media;
//! * `IOCTL_DISK_GET_DRIVE_GEOMETRY_EX`: the capacity (the only size IOCTL that needs no
//!   read access).
//!
//! The ATA SMART thresholds need `SMART_RCV_DRIVE_DATA`, which wants a read / write
//! handle (administrator rights): tried, and left out when the disk can't be opened so.
//!
//! Each part fails on its own (a USB bridge, a RAID, a virtual disk answer some or none);
//! parsing is portable (`crate::health`).

use std::io;
use std::mem::size_of;
use std::path::Path;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{GENERIC_READ, GENERIC_WRITE};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS, OPEN_EXISTING,
};
use windows_sys::Win32::System::IO::DeviceIoControl;
use windows_sys::Win32::System::Ioctl::{
    AtaDataTypeIdentify, IOCTL_DISK_GET_DRIVE_GEOMETRY_EX, IOCTL_STORAGE_GET_HOTPLUG_INFO,
    IOCTL_STORAGE_PREDICT_FAILURE, IOCTL_STORAGE_QUERY_PROPERTY, NVMeDataTypeLogPage, PropertyStandardQuery,
    ProtocolTypeAta, ProtocolTypeNvme, SMART_RCV_DRIVE_DATA, STORAGE_PREDICT_FAILURE, STORAGE_PROPERTY_QUERY,
    STORAGE_PROTOCOL_DATA_DESCRIPTOR, STORAGE_PROTOCOL_SPECIFIC_DATA, StorageDeviceProperty,
    StorageDeviceProtocolSpecificProperty, StorageDeviceSeekPenaltyProperty, StorageDeviceTemperatureProperty,
};

use super::{Handle, last_err, wide_str};
use crate::health::{DriveDetails, RawHealth, SmartTable};

/// Open a device for IOCTLs only (no read or write access, so no admin rights).
pub(crate) fn open_device(path: &[u16]) -> io::Result<Handle> {
    open_device_with(path, 0)
}

/// Open a device with the given access rights (sharing read and write).
pub(crate) fn open_device_with(path: &[u16], access: u32) -> io::Result<Handle> {
    // SAFETY: NUL-terminated device path; no security attributes or template.
    Handle::new(unsafe {
        CreateFileW(path.as_ptr(), access, FILE_SHARE_READ | FILE_SHARE_WRITE, null(), OPEN_EXISTING, 0, null_mut())
    })
}

/// `DeviceIoControl` with byte buffers; returns the bytes written.
pub(crate) fn ioctl(h: &Handle, code: u32, input: &[u8], out: &mut [u8]) -> io::Result<usize> {
    let mut got = 0u32;
    // SAFETY: valid handle; buffers with the lengths we pass; synchronous call.
    let ok = unsafe {
        DeviceIoControl(
            h.raw(),
            code,
            if input.is_empty() { null() } else { input.as_ptr().cast() },
            input.len() as u32,
            out.as_mut_ptr().cast(),
            out.len() as u32,
            &mut got,
            null_mut(),
        )
    };
    if ok == 0 { Err(last_err()) } else { Ok(got as usize) }
}

/// The bytes of a plain-old-data struct.
pub(crate) fn bytes_of<T: Copy>(v: &T) -> Vec<u8> {
    // SAFETY: `T` is a `Copy` `#[repr(C)]` Windows struct; reading its bytes is fine.
    unsafe { std::slice::from_raw_parts((v as *const T).cast::<u8>(), size_of::<T>()) }.to_vec()
}

pub(crate) fn u32_at(b: &[u8], at: usize) -> u32 {
    b.get(at..at + 4).map_or(0, |s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

fn i16_at(b: &[u8], at: usize) -> Option<i16> {
    b.get(at..at + 2).map(|s| i16::from_le_bytes([s[0], s[1]]))
}

/// The physical disk numbers under a volume root (`C:\` or a mount folder).
pub(crate) fn disks_of_volume(root: &Path) -> io::Result<Vec<u32>> {
    let h = open_device(&super::usn::device_path(root)?)?;
    let mut out = vec![0u8; 8 + 24 * 32];
    let n = ioctl(&h, IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS, &[], &mut out)?;
    // VOLUME_DISK_EXTENTS: count (u32), padding, then DISK_EXTENT { u32 disk, pad, i64, i64 }.
    let count = u32_at(&out, 0) as usize;
    let mut disks: Vec<u32> =
        (0..count).map(|i| 8 + i * 24).filter(|at| at + 4 <= n).map(|at| u32_at(&out, at)).collect();
    disks.dedup();
    Ok(disks)
}

fn query(prop: i32) -> STORAGE_PROPERTY_QUERY {
    STORAGE_PROPERTY_QUERY { PropertyId: prop, QueryType: PropertyStandardQuery, AdditionalParameters: [0] }
}

/// The parsed `STORAGE_DEVICE_DESCRIPTOR` of a disk or volume handle.
#[derive(Clone, Debug, Default)]
pub(crate) struct DeviceDescriptor {
    pub model: String,
    pub serial: String,
    pub firmware: String,
    /// `STORAGE_BUS_TYPE`.
    pub bus: u32,
    pub removable_media: bool,
}

/// `StorageDeviceProperty` (works on a zero-access disk or volume handle).
pub(crate) fn device_descriptor(h: &Handle) -> io::Result<DeviceDescriptor> {
    let mut out = vec![0u8; 1024];
    let got = ioctl(h, IOCTL_STORAGE_QUERY_PROPERTY, &bytes_of(&query(StorageDeviceProperty)), &mut out)?;
    let d = &out[..got];
    // STORAGE_DEVICE_DESCRIPTOR: RemovableMedia @10, VendorIdOffset @12, ProductIdOffset
    // @16, ProductRevisionOffset @20, SerialNumberOffset @24, BusType @28.
    let text = |off: u32| -> String {
        let off = off as usize;
        if off == 0 || off >= d.len() {
            return String::new();
        }
        let end = d[off..].iter().position(|&c| c == 0).map_or(d.len(), |e| off + e);
        String::from_utf8_lossy(&d[off..end]).trim().to_string()
    };
    let vendor = text(u32_at(d, 12));
    let product = text(u32_at(d, 16));
    Ok(DeviceDescriptor {
        model: if vendor.is_empty() || product.starts_with(&vendor) { product } else { format!("{vendor} {product}") },
        serial: text(u32_at(d, 24)).trim_end_matches('.').to_string(),
        firmware: text(u32_at(d, 20)),
        bus: u32_at(d, 28),
        removable_media: d.get(10).is_some_and(|&b| b != 0),
    })
}

/// `IOCTL_STORAGE_GET_HOTPLUG_INFO`: `(media removable, media hotplug, device hotplug)`.
pub(crate) fn hotplug_info(h: &Handle) -> io::Result<(bool, bool, bool)> {
    let mut out = [0u8; 8];
    let got = ioctl(h, IOCTL_STORAGE_GET_HOTPLUG_INFO, &[], &mut out)?;
    if got < 7 {
        return Err(io::Error::from(io::ErrorKind::UnexpectedEof));
    }
    Ok((out[4] != 0, out[5] != 0, out[6] != 0))
}

/// A protocol-specific query (`StorageDeviceProtocolSpecificProperty`): `len` bytes of
/// the NVMe log page or ATA data asked for.
fn protocol_data(h: &Handle, protocol: i32, data_type: u32, request: u32, len: usize) -> Option<Vec<u8>> {
    // The specific data replaces `AdditionalParameters` (offset 8), the payload follows it.
    let header = 8 + size_of::<STORAGE_PROTOCOL_SPECIFIC_DATA>();
    let mut input = bytes_of(&query(StorageDeviceProtocolSpecificProperty));
    input.truncate(8);
    let spec = STORAGE_PROTOCOL_SPECIFIC_DATA {
        ProtocolType: protocol,
        DataType: data_type,
        ProtocolDataRequestValue: request,
        ProtocolDataOffset: size_of::<STORAGE_PROTOCOL_SPECIFIC_DATA>() as u32,
        ProtocolDataLength: len as u32,
        ..Default::default()
    };
    input.extend(bytes_of(&spec));
    input.resize(header + len, 0);
    let mut out = vec![0u8; header + len];
    let got = ioctl(h, IOCTL_STORAGE_QUERY_PROPERTY, &input, &mut out).ok()?;
    // STORAGE_PROTOCOL_DATA_DESCRIPTOR: Version, Size, then the specific data whose
    // offset is relative to that struct.
    let base = 8;
    let off = u32_at(&out, base + 16) as usize;
    let got_len = u32_at(&out, base + 20) as usize;
    let at = base + off;
    (got_len >= len && at + len <= got && size_of::<STORAGE_PROTOCOL_DATA_DESCRIPTOR>() <= got)
        .then(|| out[at..at + len].to_vec())
}

/// Everything read from one physical disk, once: the health summary's input and the
/// details panel's.
#[derive(Clone, Debug, Default)]
pub(crate) struct DiskRead {
    pub raw: RawHealth,
    pub descriptor: DeviceDescriptor,
    /// `(media removable, media hotplug, device hotplug)`.
    pub hotplug: Option<(bool, bool, bool)>,
    pub size: Option<u64>,
    pub seek_penalty: Option<bool>,
    /// ATA IDENTIFY word 217 (rotation rate).
    pub rotation: Option<u16>,
    pub ata_thresholds: Option<[u8; 512]>,
}

/// The SMART thresholds sector (`SMART_RCV_DRIVE_DATA`, READ THRESHOLDS). Needs a read /
/// write handle, so administrator rights; `None` otherwise.
fn ata_thresholds(path: &[u16]) -> Option<[u8; 512]> {
    let h = open_device_with(path, GENERIC_READ | GENERIC_WRITE).ok()?;
    // SENDCMDINPARAMS (packed): cBufferSize u32, IDEREGS (features, sector count, sector
    // number, cyl low, cyl high, drive / head, command, reserved), bDriveNumber, 3 + 16
    // reserved bytes, bBuffer[1].
    let mut input = vec![0u8; 33];
    input[0..4].copy_from_slice(&512u32.to_le_bytes());
    input[4..12].copy_from_slice(&[0xd1, 1, 1, 0x4f, 0xc2, 0xa0, 0xb0, 0]);
    // SENDCMDOUTPARAMS: cBufferSize u32, DRIVERSTATUS (12 bytes), then the sector.
    let mut out = vec![0u8; 16 + 512];
    let got = ioctl(&h, SMART_RCV_DRIVE_DATA, &input, &mut out).ok()?;
    if got < 16 + 362 || out[4] != 0 {
        return None;
    }
    let mut t = [0u8; 512];
    let n = (got - 16).min(512);
    t[..n].copy_from_slice(&out[16..16 + n]);
    Some(t)
}

/// Read everything disk `n` tells about itself.
pub(crate) fn disk_read(n: u32) -> io::Result<DiskRead> {
    let path = wide_str(format!(r"\\.\PhysicalDrive{n}"));
    let h = open_device(&path)?;
    let mut r = DiskRead::default();
    // Model, serial, firmware, bus.
    if let Ok(d) = device_descriptor(&h) {
        r.raw.model = d.model.clone();
        r.raw.bus = d.bus;
        r.descriptor = d;
    }
    r.hotplug = hotplug_info(&h).ok();
    // Capacity: DISK_GEOMETRY_EX { DISK_GEOMETRY (24 bytes), DiskSize i64, … }.
    let mut out = [0u8; 256];
    if let Ok(got) = ioctl(&h, IOCTL_DISK_GET_DRIVE_GEOMETRY_EX, &[], &mut out)
        && got >= 32
    {
        let size = u64::from_le_bytes(out[24..32].try_into().unwrap_or_default());
        r.size = (size > 0).then_some(size);
    }
    // Seek penalty: DEVICE_SEEK_PENALTY_DESCRIPTOR { Version, Size, IncursSeekPenalty }.
    let mut out = [0u8; 12];
    if let Ok(got) =
        ioctl(&h, IOCTL_STORAGE_QUERY_PROPERTY, &bytes_of(&query(StorageDeviceSeekPenaltyProperty)), &mut out)
        && got >= 9
    {
        r.seek_penalty = Some(out[8] != 0);
    }
    // NVMe health log (page 2, 512 bytes).
    if let Some(page) = protocol_data(&h, ProtocolTypeNvme, NVMeDataTypeLogPage as u32, 2, 512) {
        let mut p = [0u8; 512];
        p.copy_from_slice(&page);
        r.raw.nvme_log = Some(p);
    }
    // Temperature.
    let mut out = vec![0u8; 512];
    if let Ok(got) =
        ioctl(&h, IOCTL_STORAGE_QUERY_PROPERTY, &bytes_of(&query(StorageDeviceTemperatureProperty)), &mut out)
    {
        // STORAGE_TEMPERATURE_DATA_DESCRIPTOR: Critical @8, Warning @10, InfoCount @12,
        // then STORAGE_TEMPERATURE_INFO[] @24 (Temperature @+2).
        let d = &out[..got];
        let count = i16_at(d, 12).unwrap_or(0);
        if count > 0 {
            r.raw.temperature_c = i16_at(d, 26).filter(|t| (-60..200).contains(t)).map(i32::from);
            r.raw.temperature_warning_c = i16_at(d, 10).filter(|t| (1..200).contains(t)).map(i32::from);
        }
    }
    // Failure prediction (+ the ATA attribute table).
    let mut out = vec![0u8; size_of::<STORAGE_PREDICT_FAILURE>()];
    if let Ok(got) = ioctl(&h, IOCTL_STORAGE_PREDICT_FAILURE, &[], &mut out)
        && got >= 4
    {
        r.raw.predicts_failure = Some(u32_at(&out, 0) != 0);
        if got >= 4 + 362 && out[4..].iter().any(|&b| b != 0) {
            let mut table = [0u8; 512];
            let k = (got - 4).min(512);
            table[..k].copy_from_slice(&out[4..4 + k]);
            r.raw.ata_attributes = Some(table);
        }
    }
    if r.raw.nvme_log.is_none() {
        // ATA IDENTIFY (word 217: rotation rate).
        if let Some(id) = protocol_data(&h, ProtocolTypeAta, AtaDataTypeIdentify as u32, 0, 512) {
            r.rotation = Some(u16::from_le_bytes([id[434], id[435]]));
        }
        if r.raw.ata_attributes.is_some() {
            r.ata_thresholds = ata_thresholds(&path);
        }
    }
    Ok(r)
}

/// The details panel's view of disk `n` (one read, see [`disk_read`]).
pub(crate) fn drive_details(n: u32) -> io::Result<DriveDetails> {
    use crate::health::{Bus, ata_rotation, bus_from_storage_type, from_raw, parse_ata_attributes, parse_nvme_log};
    let r = disk_read(n)?;
    let mut bus = bus_from_storage_type(r.descriptor.bus);
    if bus == Bus::Unknown && r.raw.nvme_log.is_some() {
        bus = Bus::Nvme;
    }
    let (media_removable, media_hotplug, device_hotplug) = r.hotplug.unwrap_or_default();
    let (ssd_ata, rpm) = r.rotation.map(ata_rotation).unwrap_or_default();
    let smart = match (&r.raw.nvme_log, &r.raw.ata_attributes) {
        (Some(log), _) => SmartTable::Nvme(parse_nvme_log(log)),
        (None, Some(t)) => SmartTable::Ata(parse_ata_attributes(t, r.ata_thresholds.as_ref())),
        (None, None) => SmartTable::None,
    };
    Ok(DriveDetails {
        id: n.to_string(),
        model: r.descriptor.model.clone(),
        serial: r.descriptor.serial.clone(),
        firmware: r.descriptor.firmware.clone(),
        bus,
        removable: r.descriptor.removable_media || media_removable || media_hotplug || device_hotplug || bus.hotplug(),
        size: r.size,
        solid_state: r.seek_penalty.map(|p| !p).or(ssd_ata).or((bus == Bus::Nvme).then_some(true)),
        rpm,
        health: from_raw(&r.raw),
        smart,
    })
}
