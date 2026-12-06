//! Disk health (SMART / NVMe health log) for the drive cards, read without administrator
//! or root rights:
//!
//! * Windows: `FILE_ANY_ACCESS` IOCTLs on the volume's physical disks
//!   (`sys::windows::health`): the NVMe health log, the temperature, the drive's failure
//!   prediction and the ATA SMART attribute table;
//! * Linux: UDisks2 (`org.freedesktop.UDisks2.Drive.Ata` / `NVMe.Controller`, which the
//!   daemon reads as root and caches) through [`crate::udisks`];
//! * elsewhere: nothing (`None`).
//!
//! [`DiskHealth::verdict`] sums it up: *failing* when the drive predicts its failure or
//! the NVMe critical warning says the spare ran out, reliability degraded or it went
//! read-only; *warning* for worn-out flash (≥ 90 % used), reallocated / pending /
//! uncorrectable sectors, media errors or a temperature over the drive's warning level.

use std::path::Path;

/// What a disk told about itself, before parsing (one per physical disk).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RawHealth {
    /// Vendor and product.
    pub model: String,
    /// Windows `STORAGE_BUS_TYPE` (0 when unknown).
    pub bus: u32,
    /// The NVMe SMART / health information log page (page 2).
    pub nvme_log: Option<[u8; 512]>,
    /// The ATA SMART data (attribute table at bytes 2..362).
    pub ata_attributes: Option<[u8; 512]>,
    /// The drive predicts its own failure (ATA SMART status).
    pub predicts_failure: Option<bool>,
    pub temperature_c: Option<i32>,
    pub temperature_warning_c: Option<i32>,
}

/// How a disk is doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Verdict {
    Good,
    Warning,
    Failing,
}

/// Why a disk is not [`Verdict::Good`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Concern {
    /// The drive predicts its failure (SMART status).
    PredictsFailure,
    /// NVMe: the spare capacity fell under its threshold.
    SpareLow,
    /// NVMe: reliability degraded (media or internal errors).
    Degraded,
    /// NVMe: the drive went read-only.
    ReadOnly,
    /// Flash wear (percent of the rated endurance used).
    WornOut(u8),
    /// Sectors remapped, waiting to be remapped or unreadable.
    BadSectors(u64),
    /// NVMe media and data integrity errors.
    MediaErrors(u64),
    /// Hotter than the drive's warning level.
    Hot(i32),
}

impl Concern {
    fn severity(&self) -> Verdict {
        match self {
            Concern::PredictsFailure | Concern::SpareLow | Concern::Degraded | Concern::ReadOnly => Verdict::Failing,
            _ => Verdict::Warning,
        }
    }
}

/// One physical disk's health.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DiskHealth {
    pub model: String,
    pub nvme: bool,
    pub temperature_c: Option<i32>,
    /// Flash wear: percent of the rated endurance used (may pass 100).
    pub percent_used: Option<u8>,
    /// NVMe: spare capacity left (%).
    pub available_spare: Option<u8>,
    pub power_on_hours: Option<u64>,
    pub power_cycles: Option<u64>,
    pub unsafe_shutdowns: Option<u64>,
    /// Bytes written over the drive's life.
    pub bytes_written: Option<u64>,
    pub bytes_read: Option<u64>,
    pub concerns: Vec<Concern>,
}

impl DiskHealth {
    pub fn verdict(&self) -> Verdict {
        self.concerns.iter().map(Concern::severity).max().unwrap_or(Verdict::Good)
    }

    /// Whether anything at all was learned (else the drive does not report health).
    pub fn known(&self) -> bool {
        self.temperature_c.is_some()
            || self.percent_used.is_some()
            || self.power_on_hours.is_some()
            || !self.concerns.is_empty()
            || self.bytes_written.is_some()
    }
}

fn le(b: &[u8]) -> u128 {
    b.iter().rev().fold(0u128, |a, &x| (a << 8) | u128::from(x))
}

fn sat(v: u128) -> u64 {
    u64::try_from(v).unwrap_or(u64::MAX)
}

/// Parse the NVMe SMART / health log (NVMe base spec, log page 02h) into the summary.
pub fn parse_nvme(log: &[u8; 512]) -> DiskHealth {
    nvme_summary(&parse_nvme_log(log))
}

/// The NVMe SMART / health log (NVMe base spec, log page 02h), field by field.
pub fn parse_nvme_log(log: &[u8; 512]) -> NvmeLog {
    let kelvin = |k: u16| (k > 0).then(|| i32::from(k) - 273);
    NvmeLog {
        critical_warning: log[0],
        temperature_c: kelvin(u16::from_le_bytes([log[1], log[2]])),
        available_spare: log[3],
        spare_threshold: log[4],
        percent_used: log[5],
        data_units_read: le(&log[32..48]),
        data_units_written: le(&log[48..64]),
        host_reads: le(&log[64..80]),
        host_writes: le(&log[80..96]),
        busy_minutes: le(&log[96..112]),
        power_cycles: le(&log[112..128]),
        power_on_hours: le(&log[128..144]),
        unsafe_shutdowns: le(&log[144..160]),
        media_errors: le(&log[160..176]),
        error_log_entries: le(&log[176..192]),
        warning_temp_minutes: le(&log[192..196]) as u32,
        critical_temp_minutes: le(&log[196..200]) as u32,
        sensors_c: log[200..216].as_chunks::<2>().0.iter().filter_map(|c| kelvin(u16::from_le_bytes(*c))).collect(),
    }
}

/// The drive-card summary of an NVMe health log (also used for the logs UDisks2 hands
/// over field by field).
pub fn nvme_summary(l: &NvmeLog) -> DiskHealth {
    let mut h = DiskHealth { nvme: true, temperature_c: l.temperature_c, ..DiskHealth::default() };
    h.available_spare = Some(l.available_spare);
    h.percent_used = Some(l.percent_used);
    // Data units are thousands of 512-byte blocks.
    h.bytes_read = Some(sat(l.data_units_read.saturating_mul(512_000)));
    h.bytes_written = Some(sat(l.data_units_written.saturating_mul(512_000)));
    h.power_cycles = Some(sat(l.power_cycles));
    h.power_on_hours = Some(sat(l.power_on_hours));
    h.unsafe_shutdowns = Some(sat(l.unsafe_shutdowns));
    let media = sat(l.media_errors);
    if l.critical_warning & 0x01 != 0 || (l.spare_threshold > 0 && l.available_spare < l.spare_threshold) {
        h.concerns.push(Concern::SpareLow);
    }
    if l.critical_warning & 0x04 != 0 {
        h.concerns.push(Concern::Degraded);
    }
    if l.critical_warning & 0x08 != 0 {
        h.concerns.push(Concern::ReadOnly);
    }
    if l.percent_used >= 90 {
        h.concerns.push(Concern::WornOut(l.percent_used));
    }
    if media > 0 {
        h.concerns.push(Concern::MediaErrors(media));
    }
    h
}

/// The ATA SMART attribute table, entry by entry (30 slots of 12 bytes from byte 2: id,
/// flags (u16), value, worst, 6 raw bytes, reserved). `thresholds`: the SMART READ
/// THRESHOLDS sector (30 slots of 12 bytes from byte 2: id, threshold, reserved), when
/// it could be read.
pub fn parse_ata_attributes(data: &[u8; 512], thresholds: Option<&[u8; 512]>) -> Vec<AtaAttribute> {
    let threshold_of =
        |id: u8| -> Option<u8> { thresholds?[2..362].as_chunks::<12>().0.iter().find(|t| t[0] == id).map(|t| t[1]) };
    data[2..362]
        .as_chunks::<12>()
        .0
        .iter()
        .filter(|e| e[0] != 0)
        .map(|e| {
            let flags = u16::from_le_bytes([e[1], e[2]]);
            AtaAttribute {
                id: e[0],
                flags,
                value: e[3],
                worst: e[4],
                threshold: threshold_of(e[0]),
                raw: le(&e[5..11]) as u64,
                prefailure: flags & 1 != 0,
            }
        })
        .collect()
}

/// Map a Windows `STORAGE_BUS_TYPE` value to [`Bus`].
pub fn bus_from_storage_type(t: u32) -> Bus {
    match t {
        0 => Bus::Unknown,
        1 => Bus::Scsi,
        2 | 3 => Bus::Ata,
        4 => Bus::Firewire,
        7 => Bus::Usb,
        8 => Bus::Raid,
        0x0A => Bus::Sas,
        0x0B => Bus::Sata,
        0x0C => Bus::Sd,
        0x0D => Bus::Mmc,
        // Virtual, file-backed virtual (VHD), Storage Spaces.
        0x0E..=0x10 => Bus::Virtual,
        0x11 => Bus::Nvme,
        _ => Bus::Other,
    }
}

impl Bus {
    /// A bus whose disks are hot-pluggable (USB, FireWire, SD, MMC).
    pub fn hotplug(self) -> bool {
        matches!(self, Bus::Usb | Bus::Firewire | Bus::Sd | Bus::Mmc)
    }
}

/// ATA IDENTIFY word 217 (nominal media rotation rate): `(solid_state, rpm)`.
pub fn ata_rotation(word217: u16) -> (Option<bool>, Option<u32>) {
    match word217 {
        1 => (Some(true), None),
        0x0401..=0xfffe => (Some(false), Some(u32::from(word217))),
        _ => (None, None),
    }
}

/// Parse the ATA SMART attribute table (30 entries of 12 bytes from byte 2: id, flags,
/// value, worst, 6 raw bytes, reserved).
///
/// `gib_units`: the drive counts attributes 241 / 242 in GiB instead of 512-byte sectors
/// ([`ata_gib_units`]).
pub fn parse_ata(data: &[u8; 512], gib_units: bool) -> DiskHealth {
    let unit: u64 = if gib_units { 1 << 30 } else { 512 };
    let mut h = DiskHealth::default();
    let mut bad = 0u64;
    for e in data[2..362].as_chunks::<12>().0 {
        let id = e[0];
        if id == 0 {
            continue;
        }
        let value = e[3];
        let raw = le(&e[5..11]) as u64;
        let raw16 = u64::from(u16::from_le_bytes([e[5], e[6]]));
        match id {
            // Reallocated, pending, offline uncorrectable sectors.
            5 | 197 | 198 => bad = bad.saturating_add(raw & 0xffff_ffff),
            // Power-on hours (the low 32 bits; some drives pack minutes above).
            9 => h.power_on_hours = Some(raw & 0xffff_ffff),
            12 => h.power_cycles = Some(raw & 0xffff_ffff),
            // Temperature: the low byte of the raw value.
            194 | 190 if h.temperature_c.is_none() => {
                let t = (raw & 0xff) as i32;
                if (1..120).contains(&t) {
                    h.temperature_c = Some(t);
                }
            }
            // SSD life left (normalized: 100 = new).
            231 | 202 if h.percent_used.is_none() && value <= 100 => h.percent_used = Some(100 - value),
            // Wear leveling count (Samsung): normalized life left.
            177 if h.percent_used.is_none() && value <= 100 => h.percent_used = Some(100 - value),
            // Total LBAs written (512-byte sectors on most drives).
            241 => h.bytes_written = Some(raw.saturating_mul(unit)),
            242 => h.bytes_read = Some(raw.saturating_mul(unit)),
            174 => h.unsafe_shutdowns = Some(raw16),
            _ => {}
        }
    }
    if bad > 0 {
        h.concerns.push(Concern::BadSectors(bad));
    }
    if let Some(u) = h.percent_used.filter(|u| *u >= 90) {
        h.concerns.push(Concern::WornOut(u));
    }
    h
}

/// SSDs whose "total LBAs written" counts GiB (SanDisk, WD SATA, Kingston, Transcend), by
/// their model name; others count 512-byte sectors.
pub fn ata_gib_units(model: &str) -> bool {
    let m = model.to_ascii_lowercase();
    ["sandisk", "wdc wds", "wd blue sa", "kingston", "transcend"].iter().any(|p| m.starts_with(p))
}

/// Combine what a disk reported.
pub fn from_raw(raw: &RawHealth) -> DiskHealth {
    let mut h = match (&raw.nvme_log, &raw.ata_attributes) {
        (Some(log), _) => parse_nvme(log),
        (None, Some(ata)) => parse_ata(ata, ata_gib_units(&raw.model)),
        (None, None) => DiskHealth::default(),
    };
    h.model = raw.model.clone();
    if raw.temperature_c.is_some() {
        h.temperature_c = raw.temperature_c;
    }
    if raw.predicts_failure == Some(true) {
        h.concerns.insert(0, Concern::PredictsFailure);
    }
    if let (Some(t), Some(w)) = (h.temperature_c, raw.temperature_warning_c)
        && t >= w
    {
        h.concerns.push(Concern::Hot(t));
    }
    h
}

/// The health of the physical disks under the volume mounted at `root` (one for a plain
/// partition, several for a spanned or mirrored volume). `None` when the system can't
/// tell (network, removable through a bridge without SMART, unsupported platform).
/// Blocking (device I/O): call it from a worker.
pub fn volume_health(root: &Path) -> Option<Vec<DiskHealth>> {
    #[cfg(windows)]
    {
        let disks = crate::sys::windows::health::disks_of_volume(root).ok()?;
        let out: Vec<DiskHealth> = disks
            .into_iter()
            .filter_map(|n| crate::sys::windows::health::disk_read(n).ok())
            .map(|r| from_raw(&r.raw))
            .filter(DiskHealth::known)
            .collect();
        (!out.is_empty()).then_some(out)
    }
    #[cfg(target_os = "linux")]
    {
        crate::udisks::drive_health(root).map(|h| vec![h])
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = root;
        None
    }
}

/// How a disk is attached.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Bus {
    #[default]
    Unknown,
    Nvme,
    Sata,
    Ata,
    Scsi,
    Sas,
    Usb,
    Firewire,
    Sd,
    Mmc,
    Raid,
    Virtual,
    Other,
}

/// One ATA SMART attribute (the name is looked up by `id` in the app's locale files).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AtaAttribute {
    pub id: u8,
    pub flags: u16,
    /// Normalized current value (higher is better on most attributes).
    pub value: u8,
    pub worst: u8,
    /// Failure threshold; `None` when it could not be read (Windows without admin).
    pub threshold: Option<u8>,
    /// The 48-bit raw value.
    pub raw: u64,
    /// Flag bit 0: a pre-failure attribute (else an age / usage counter).
    pub prefailure: bool,
}

/// The NVMe SMART / health log (page 02h), field by field.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NvmeLog {
    pub critical_warning: u8,
    pub temperature_c: Option<i32>,
    pub available_spare: u8,
    pub spare_threshold: u8,
    pub percent_used: u8,
    /// Thousands of 512-byte units.
    pub data_units_read: u128,
    pub data_units_written: u128,
    pub host_reads: u128,
    pub host_writes: u128,
    pub busy_minutes: u128,
    pub power_cycles: u128,
    pub power_on_hours: u128,
    pub unsafe_shutdowns: u128,
    pub media_errors: u128,
    pub error_log_entries: u128,
    pub warning_temp_minutes: u32,
    pub critical_temp_minutes: u32,
    /// Temperature sensors 1..8 that report (°C).
    pub sensors_c: Vec<i32>,
}

/// The full SMART data of a disk, when it gave any.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum SmartTable {
    #[default]
    None,
    Ata(Vec<AtaAttribute>),
    Nvme(NvmeLog),
}

/// Everything known about one physical disk under a volume (This PC's details panel).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DriveDetails {
    /// Windows `PhysicalDriveN` number; on Linux the UDisks2 drive object path's tail.
    pub id: String,
    pub model: String,
    pub serial: String,
    pub firmware: String,
    pub bus: Bus,
    /// Removable media or a hot-pluggable drive.
    pub removable: bool,
    /// Capacity in bytes, when known.
    pub size: Option<u64>,
    /// `Some(true)` = solid state (no seek penalty), `Some(false)` = spinning.
    pub solid_state: Option<bool>,
    /// Rotation rate (RPM) of a spinning disk, when reported.
    pub rpm: Option<u32>,
    /// The summary the drive cards use.
    pub health: DiskHealth,
    pub smart: SmartTable,
}

/// The physical disks under the volume mounted at `root`, with every detail and the
/// full SMART table each gave. `None` when nothing is known. Blocking (device I/O):
/// call it from a worker.
pub fn volume_details(root: &Path) -> Option<Vec<DriveDetails>> {
    #[cfg(windows)]
    {
        let disks = crate::sys::windows::health::disks_of_volume(root).ok()?;
        let out: Vec<DriveDetails> =
            disks.into_iter().filter_map(|n| crate::sys::windows::health::drive_details(n).ok()).collect();
        (!out.is_empty()).then_some(out)
    }
    #[cfg(target_os = "linux")]
    {
        crate::udisks::drive_details(root).map(|d| vec![d])
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = root;
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nvme_log() -> [u8; 512] {
        let mut l = [0u8; 512];
        l[1..3].copy_from_slice(&(273u16 + 41).to_le_bytes());
        l[3] = 100;
        l[4] = 10;
        l[5] = 3;
        l[48..56].copy_from_slice(&20_000_000u64.to_le_bytes()); // 10.24 TB written
        l[112] = 42;
        l[128..136].copy_from_slice(&5000u64.to_le_bytes());
        l[144] = 7;
        l
    }

    #[test]
    fn nvme_health_log() {
        let h = parse_nvme(&nvme_log());
        assert_eq!(h.temperature_c, Some(41));
        assert_eq!(h.percent_used, Some(3));
        assert_eq!(h.available_spare, Some(100));
        assert_eq!(h.bytes_written, Some(10_240_000_000_000));
        assert_eq!((h.power_cycles, h.power_on_hours, h.unsafe_shutdowns), (Some(42), Some(5000), Some(7)));
        assert_eq!(h.verdict(), Verdict::Good);
        let mut l = nvme_log();
        l[0] = 0x04;
        l[5] = 95;
        l[160] = 2;
        let h = parse_nvme(&l);
        assert_eq!(h.concerns, vec![Concern::Degraded, Concern::WornOut(95), Concern::MediaErrors(2)]);
        assert_eq!(h.verdict(), Verdict::Failing);
        let mut l = nvme_log();
        l[3] = 5;
        assert_eq!(parse_nvme(&l).concerns, vec![Concern::SpareLow]);
    }

    fn attr(t: &mut [u8; 512], slot: usize, id: u8, value: u8, raw: u64) {
        let at = 2 + slot * 12;
        t[at] = id;
        t[at + 3] = value;
        t[at + 5..at + 11].copy_from_slice(&raw.to_le_bytes()[..6]);
    }

    #[test]
    fn ata_attributes_and_prediction() {
        let mut t = [0u8; 512];
        attr(&mut t, 0, 9, 99, 12_345);
        attr(&mut t, 1, 194, 70, 0x0028_0012_001e); // 30 °C (min / max packed above)
        attr(&mut t, 2, 241, 99, 1_000_000);
        attr(&mut t, 3, 5, 100, 0);
        attr(&mut t, 4, 231, 97, 0);
        let h = parse_ata(&t, false);
        assert_eq!(h.power_on_hours, Some(12_345));
        assert_eq!(h.temperature_c, Some(30));
        assert_eq!(h.bytes_written, Some(512_000_000));
        assert_eq!(parse_ata(&t, true).bytes_written, Some(1_000_000 << 30));
        assert!(ata_gib_units("SanDisk SSD PLUS 2000GB") && !ata_gib_units("Samsung SSD 860 EVO 1TB"));
        assert_eq!(h.percent_used, Some(3));
        assert_eq!(h.verdict(), Verdict::Good);
        attr(&mut t, 3, 5, 100, 8);
        attr(&mut t, 5, 197, 100, 2);
        let raw = RawHealth {
            model: "Disk".into(),
            ata_attributes: Some(t),
            predicts_failure: Some(true),
            temperature_c: Some(61),
            temperature_warning_c: Some(60),
            ..RawHealth::default()
        };
        let h = from_raw(&raw);
        assert_eq!(h.concerns, vec![Concern::PredictsFailure, Concern::BadSectors(10), Concern::Hot(61)]);
        assert_eq!(h.verdict(), Verdict::Failing);
        assert!(!from_raw(&RawHealth::default()).known());
    }

    #[test]
    fn nvme_log_fields() {
        let mut l = nvme_log();
        l[0] = 0x02;
        l[32..40].copy_from_slice(&1_234u64.to_le_bytes());
        l[64..72].copy_from_slice(&5_000_000u64.to_le_bytes());
        l[80..88].copy_from_slice(&6_000_000u64.to_le_bytes());
        l[96..104].copy_from_slice(&321u64.to_le_bytes());
        l[160] = 1;
        l[176..184].copy_from_slice(&77u64.to_le_bytes());
        l[192..196].copy_from_slice(&12u32.to_le_bytes());
        l[196..200].copy_from_slice(&3u32.to_le_bytes());
        l[200..202].copy_from_slice(&(273u16 + 38).to_le_bytes());
        // Sensor 2 absent (0), sensor 3 present.
        l[204..206].copy_from_slice(&(273u16 + 55).to_le_bytes());
        // A 128-bit counter past u64.
        l[63] = 1;
        let n = parse_nvme_log(&l);
        assert_eq!(n.critical_warning, 2);
        assert_eq!(n.temperature_c, Some(41));
        assert_eq!((n.available_spare, n.spare_threshold, n.percent_used), (100, 10, 3));
        assert_eq!(n.data_units_read, 1_234);
        assert_eq!(n.data_units_written, 20_000_000 + (1u128 << 120));
        assert_eq!((n.host_reads, n.host_writes, n.busy_minutes), (5_000_000, 6_000_000, 321));
        assert_eq!((n.power_cycles, n.power_on_hours, n.unsafe_shutdowns), (42, 5000, 7));
        assert_eq!((n.media_errors, n.error_log_entries), (1, 77));
        assert_eq!((n.warning_temp_minutes, n.critical_temp_minutes), (12, 3));
        assert_eq!(n.sensors_c, vec![38, 55]);
        // The summary saturates the huge counter and still flags the media error.
        let h = nvme_summary(&n);
        assert_eq!(h.bytes_written, Some(u64::MAX));
        assert_eq!(h.concerns, vec![Concern::MediaErrors(1)]);
        assert_eq!(parse_nvme_log(&[0u8; 512]).temperature_c, None);
    }

    #[test]
    fn ata_attribute_table() {
        let mut t = [0u8; 512];
        attr(&mut t, 0, 5, 100, 8);
        t[2 + 1] = 0x33; // flags: pre-failure
        attr(&mut t, 1, 9, 99, 0x0000_1234_5678);
        t[2 + 12 + 1] = 0x32;
        t[2 + 12 + 4] = 97; // worst
        attr(&mut t, 3, 194, 70, 30); // slot 2 empty
        let a = parse_ata_attributes(&t, None);
        assert_eq!(a.len(), 3);
        assert_eq!(
            a[0],
            AtaAttribute { id: 5, flags: 0x33, value: 100, worst: 0, threshold: None, raw: 8, prefailure: true }
        );
        assert_eq!((a[1].id, a[1].worst, a[1].raw, a[1].prefailure), (9, 97, 0x1234_5678, false));
        assert_eq!(a[2].id, 194);
        let mut th = [0u8; 512];
        th[2] = 5;
        th[3] = 36;
        th[2 + 12] = 194;
        th[3 + 12] = 0;
        let a = parse_ata_attributes(&t, Some(&th));
        assert_eq!(a.iter().map(|x| x.threshold).collect::<Vec<_>>(), vec![Some(36), None, Some(0)]);
    }

    #[test]
    fn bus_and_rotation() {
        assert_eq!(bus_from_storage_type(0x11), Bus::Nvme);
        assert_eq!(bus_from_storage_type(7), Bus::Usb);
        assert_eq!(bus_from_storage_type(0x0B), Bus::Sata);
        assert_eq!(bus_from_storage_type(0x0F), Bus::Virtual);
        assert_eq!(bus_from_storage_type(0x7f), Bus::Other);
        assert!(Bus::Usb.hotplug() && Bus::Sd.hotplug() && !Bus::Nvme.hotplug());
        assert_eq!(ata_rotation(1), (Some(true), None));
        assert_eq!(ata_rotation(7200), (Some(false), Some(7200)));
        assert_eq!(ata_rotation(0), (None, None));
        assert_eq!(ata_rotation(0xffff), (None, None));
    }

    /// This machine's drives: details, health and whether each volume can be ejected
    /// (read-only; `cargo test -p soyuz-fs --lib health::tests::probe -- --ignored --nocapture`).
    #[test]
    #[ignore]
    fn probe() {
        for v in crate::volumes() {
            println!("{} ({:?}, {}): can_eject {}", v.mount.display(), v.kind, v.fs, crate::eject::can_eject(&v.mount));
            match volume_details(&v.mount) {
                None => println!("  details: none"),
                Some(ds) => {
                    for d in ds {
                        println!(
                            "  #{} {:?} serial {:?} fw {:?} bus {:?} removable {} size {:?} ssd {:?} rpm {:?}",
                            d.id, d.model, d.serial, d.firmware, d.bus, d.removable, d.size, d.solid_state, d.rpm
                        );
                        println!("    health {:?} => {:?}", d.health, d.health.verdict());
                        match &d.smart {
                            SmartTable::None => println!("    smart: none"),
                            SmartTable::Nvme(n) => println!("    nvme {n:?}"),
                            SmartTable::Ata(a) => {
                                for x in a {
                                    println!("    ata {x:?}");
                                }
                            }
                        }
                    }
                }
            }
            println!("  summary => {:?}", volume_health(&v.mount));
        }
    }
}
