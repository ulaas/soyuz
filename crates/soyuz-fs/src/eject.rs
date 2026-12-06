//! Ejecting removable drives ("safely remove"): flush, lock and dismount the volume,
//! then eject the media or ask the system to remove the device. Windows only for now;
//! on Linux the app goes through UDisks2 (`crate::udisks::eject` / `power_off`).

use std::io;
use std::path::Path;

/// Whether the volume mounted at `mount` sits on media or a device that can be ejected
/// (removable media, optical, a USB / FireWire / SD / MMC disk) and is not the system
/// drive or a network volume. Cheap (a few IOCTLs on handles opened with no access
/// rights) but blocking device I/O: call it from a worker. Always `false` off Windows
/// (Linux goes through UDisks2's `Ejectable` / `CanPowerOff`).
pub fn can_eject(mount: &Path) -> bool {
    #[cfg(windows)]
    {
        crate::sys::windows::eject::can_eject(mount)
    }
    #[cfg(not(windows))]
    {
        let _ = mount;
        false
    }
}

/// Eject the volume mounted at `mount`. Fails with `ErrorKind::ResourceBusy` when files
/// on it are open (or an application vetoes the removal; the message names it),
/// `PermissionDenied` for the system volume, `Unsupported` for a fixed or network drive
/// and where the platform has no implementation. Blocking (up to a few seconds).
///
/// Windows: flush, lock (retried for about a second), dismount, allow media removal,
/// then eject the media (optical, removable media) or have the PnP manager remove the
/// USB / FireWire / SD device.
pub fn eject(mount: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        crate::sys::windows::eject::eject(mount)
    }
    #[cfg(not(windows))]
    {
        let _ = mount;
        Err(io::Error::new(io::ErrorKind::Unsupported, "eject is not implemented on this platform"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unejectable_paths() {
        // A path that is not a volume and the system drive are never ejectable.
        assert!(!can_eject(Path::new("/definitely/not/a/volume")));
        #[cfg(windows)]
        {
            let sys = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
            assert!(!can_eject(Path::new(&format!("{sys}\\"))));
            assert_eq!(eject(Path::new(&format!("{sys}\\"))).unwrap_err().kind(), io::ErrorKind::PermissionDenied);
            assert!(!can_eject(Path::new(r"\\server\share")));
        }
        #[cfg(not(windows))]
        assert_eq!(eject(Path::new("/")).unwrap_err().kind(), io::ErrorKind::Unsupported);
    }

    /// `SOYUZ_EJECT_TEST=<mount>`: really eject that volume (set by hand, for a USB stick
    /// you are ready to unplug).
    #[test]
    #[ignore]
    fn real_eject() {
        let Some(m) = std::env::var_os("SOYUZ_EJECT_TEST") else { return };
        let m = std::path::PathBuf::from(m);
        println!("can_eject {}: {}", m.display(), can_eject(&m));
        println!("eject => {:?}", eject(&m));
    }
}
