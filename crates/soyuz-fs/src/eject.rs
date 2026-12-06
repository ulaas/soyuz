//! Ejecting removable drives ("safely remove"): flush, lock and dismount the volume,
//! then eject the media or ask the system to remove the device. Windows only for now;
//! on Linux the app goes through UDisks2 (`crate::udisks::eject` / `power_off`).

use std::io;
use std::path::Path;

/// Whether the volume mounted at `mount` sits on media or a device that can be ejected
/// (removable media, optical, a USB / FireWire / SD / MMC disk) and is not the system
/// drive. Blocking (device I/O): call it from a worker.
pub fn can_eject(mount: &Path) -> bool {
    let _ = mount;
    false
}

/// Eject the volume mounted at `mount`. Fails with `ErrorKind::ResourceBusy` when files
/// on it are open, `Unsupported` where the platform has no implementation. Blocking.
pub fn eject(mount: &Path) -> io::Result<()> {
    let _ = mount;
    Err(io::Error::new(io::ErrorKind::Unsupported, "eject is not implemented on this platform"))
}
