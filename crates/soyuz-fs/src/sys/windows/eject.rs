//! Ejecting a volume ("safely remove") at the kernel / PnP level:
//!
//! 1. open the volume (`\\.\X:` or `\\?\Volume{…}`), flush it;
//! 2. `FSCTL_LOCK_VOLUME` (retried for about a second: open files keep it busy, which
//!    surfaces as `ErrorKind::ResourceBusy`), then `FSCTL_DISMOUNT_VOLUME`;
//! 3. `IOCTL_STORAGE_MEDIA_REMOVAL` (allow removal);
//! 4. optical drives and removable media: `IOCTL_STORAGE_EJECT_MEDIA`; disks on a
//!    hot-pluggable bus (USB, FireWire, SD, MMC): the PnP configuration manager
//!    (cfgmgr32) asks the system to remove the device that holds the disk
//!    (`CM_Request_Device_EjectW`), which reports who vetoed it.
//!
//! [`can_eject`] needs only a few `FILE_ANY_ACCESS` IOCTLs on zero-access handles.

use std::io;
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use std::time::Duration;

use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
    CM_DEVCAP_REMOVABLE, CM_DRP_CAPABILITIES, CM_GET_DEVICE_INTERFACE_LIST_PRESENT, CM_Get_DevNode_Registry_PropertyW,
    CM_Get_Device_Interface_List_SizeW, CM_Get_Device_Interface_ListW, CM_Get_Device_Interface_PropertyW,
    CM_Get_Parent, CM_LOCATE_DEVNODE_NORMAL, CM_Locate_DevNodeW, CM_Request_Device_EjectW, CR_BUFFER_SMALL, CR_SUCCESS,
    PNP_VETO_TYPE,
};
use windows_sys::Win32::Devices::Properties::{DEVPKEY_Device_InstanceId, DEVPROPTYPE};
use windows_sys::Win32::Foundation::{ERROR_ACCESS_DENIED, GENERIC_READ, GENERIC_WRITE};
use windows_sys::Win32::Storage::FileSystem::{FILE_DEVICE_CD_ROM, FILE_DEVICE_DVD, FlushFileBuffers};
use windows_sys::Win32::System::Ioctl::{
    FSCTL_DISMOUNT_VOLUME, FSCTL_LOCK_VOLUME, GUID_DEVINTERFACE_CDROM, GUID_DEVINTERFACE_DISK,
    IOCTL_STORAGE_EJECT_MEDIA, IOCTL_STORAGE_GET_DEVICE_NUMBER, IOCTL_STORAGE_MEDIA_REMOVAL,
};
use windows_sys::core::GUID;

use super::health::{device_descriptor, hotplug_info, ioctl, open_device, open_device_with, u32_at};
use super::{Handle, from_wide_nul, volume, wide_str};
use crate::health::{Bus, bus_from_storage_type};

const DRIVE_REMOVABLE: u32 = 2;
const DRIVE_REMOTE: u32 = 4;
const DRIVE_CDROM: u32 = 5;

/// Plain root with a trailing backslash (`X:\`, `C:\mnt\usb\`).
fn plain_root(mount: &Path) -> PathBuf {
    let mut s = crate::path::strip_verbatim(mount).into_os_string();
    if !s.to_string_lossy().ends_with('\\') {
        s.push("\\");
    }
    PathBuf::from(s)
}

/// The volume GUID name (`\\?\Volume{…}\`) of a mount root.
fn volume_name(root: &Path) -> Option<String> {
    use windows_sys::Win32::Storage::FileSystem::GetVolumeNameForVolumeMountPointW;
    let w = wide_str(root.as_os_str());
    let mut out = vec![0u16; 64];
    // SAFETY: NUL-terminated root; `out` holds `out.len()` UTF-16 units.
    let ok = unsafe { GetVolumeNameForVolumeMountPointW(w.as_ptr(), out.as_mut_ptr(), out.len() as u32) };
    (ok != 0).then(|| from_wide_nul(&out).to_string_lossy().to_ascii_lowercase())
}

/// Whether `root` is the volume holding the Windows directory.
fn is_system_volume(root: &Path) -> bool {
    let Some(sys) = std::env::var_os("SystemRoot").or_else(|| std::env::var_os("windir")) else {
        return false;
    };
    let Ok(sys_root) = volume::volume_path_name(Path::new(&sys)) else { return false };
    let a = plain_root(&sys_root);
    if a.as_os_str().eq_ignore_ascii_case(root.as_os_str()) {
        return true;
    }
    matches!((volume_name(&a), volume_name(root)), (Some(x), Some(y)) if x == y)
}

/// `IOCTL_STORAGE_GET_DEVICE_NUMBER`: `(device type, device number)`.
fn device_number(h: &Handle) -> io::Result<(u32, u32)> {
    let mut out = [0u8; 12];
    let got = ioctl(h, IOCTL_STORAGE_GET_DEVICE_NUMBER, &[], &mut out)?;
    if got < 8 {
        return Err(io::Error::from(io::ErrorKind::UnexpectedEof));
    }
    Ok((u32_at(&out, 0), u32_at(&out, 4)))
}

/// What the volume sits on, from zero-access queries: `(bus, removable media, hotplug)`.
fn volume_media(dev: &[u16]) -> Option<(Bus, bool, bool)> {
    let h = open_device(dev).ok()?;
    let d = device_descriptor(&h).ok();
    let hp = hotplug_info(&h).ok();
    if d.is_none() && hp.is_none() {
        return None;
    }
    let bus = d.as_ref().map_or(Bus::Unknown, |d| bus_from_storage_type(d.bus));
    let removable = d.as_ref().is_some_and(|d| d.removable_media) || hp.is_some_and(|h| h.0);
    let hotplug = hp.is_some_and(|h| h.1 || h.2);
    Some((bus, removable, hotplug))
}

/// See [`crate::eject::can_eject`].
pub(crate) fn can_eject(mount: &Path) -> bool {
    let root = plain_root(mount);
    if root.to_string_lossy().starts_with(r"\\") {
        return false;
    }
    let kind = volume::drive_type(&root);
    if kind == DRIVE_REMOTE || is_system_volume(&root) {
        return false;
    }
    if kind == DRIVE_CDROM || kind == DRIVE_REMOVABLE {
        return true;
    }
    let Ok(dev) = super::usn::device_path(&root) else { return false };
    volume_media(&dev).is_some_and(|(bus, removable, hotplug)| removable || hotplug || bus.hotplug())
}

fn busy(why: &str) -> io::Error {
    io::Error::new(io::ErrorKind::ResourceBusy, why.to_string())
}

/// See [`crate::eject::eject`].
pub(crate) fn eject(mount: &Path) -> io::Result<()> {
    let root = plain_root(mount);
    if root.to_string_lossy().starts_with(r"\\") || volume::drive_type(&root) == DRIVE_REMOTE {
        return Err(io::Error::new(io::ErrorKind::Unsupported, "network volumes can't be ejected"));
    }
    if is_system_volume(&root) {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, "the system volume can't be ejected"));
    }
    let kind = volume::drive_type(&root);
    let dev = super::usn::device_path(&root)?;
    // What it sits on, read before the volume goes away.
    let (bus, removable, hotplug) = volume_media(&dev).unwrap_or((Bus::Unknown, false, false));
    let number = open_device(&dev).and_then(|h| device_number(&h)).ok();
    let optical = kind == DRIVE_CDROM || number.is_some_and(|(t, _)| t == FILE_DEVICE_CD_ROM || t == FILE_DEVICE_DVD);
    let pnp = !optical && (hotplug || bus.hotplug());
    let media = optical || removable || kind == DRIVE_REMOVABLE;
    if !pnp && !media {
        // Checked before anything is dismounted.
        return Err(io::Error::new(io::ErrorKind::Unsupported, "this drive can't be ejected"));
    }

    {
        let h = match open_device_with(&dev, GENERIC_READ | GENERIC_WRITE) {
            Ok(h) => h,
            Err(e) if e.raw_os_error() == Some(ERROR_ACCESS_DENIED as i32) => open_device_with(&dev, GENERIC_READ)?,
            Err(e) => return Err(e),
        };
        // SAFETY: valid volume handle. Fails harmlessly on a read-only handle.
        unsafe { FlushFileBuffers(h.raw()) };
        let mut locked = false;
        for _ in 0..10 {
            if ioctl(&h, FSCTL_LOCK_VOLUME, &[], &mut []).is_ok() {
                locked = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        if !locked {
            return Err(busy("the volume is in use (files on it are open)"));
        }
        ioctl(&h, FSCTL_DISMOUNT_VOLUME, &[], &mut [])?;
        // PREVENT_MEDIA_REMOVAL { PreventMediaRemoval: FALSE }. Not every device takes it.
        let _ = ioctl(&h, IOCTL_STORAGE_MEDIA_REMOVAL, &[0u8], &mut []);
        if !pnp {
            return ioctl(&h, IOCTL_STORAGE_EJECT_MEDIA, &[], &mut []).map(|_| ());
        }
        // The handle closes here: the PnP removal below asks the volume's handles to close.
    }
    let (dev_type, n) = number.ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "the disk was not found"))?;
    let guid = if dev_type == FILE_DEVICE_CD_ROM || dev_type == FILE_DEVICE_DVD {
        GUID_DEVINTERFACE_CDROM
    } else {
        GUID_DEVINTERFACE_DISK
    };
    let inst = disk_instance(&guid, dev_type, n)?;
    match request_eject(&inst) {
        Ok(()) => Ok(()),
        // The device would not go, but its media can (a card reader).
        Err(e) if removable && e.kind() != io::ErrorKind::ResourceBusy => {
            let h = open_device_with(&dev, GENERIC_READ).map_err(|_| e)?;
            ioctl(&h, IOCTL_STORAGE_EJECT_MEDIA, &[], &mut []).map(|_| ())
        }
        Err(e) => Err(e),
    }
}

fn cm_err(what: &str, cr: u32) -> io::Error {
    io::Error::other(format!("{what} failed (configuration manager error {cr})"))
}

/// The present device interfaces of a class (NUL-separated list).
fn interfaces(guid: &GUID) -> io::Result<Vec<Vec<u16>>> {
    for _ in 0..4 {
        let mut len = 0u32;
        // SAFETY: out pointer to a u32; class GUID pointer; no device id filter.
        let cr = unsafe {
            CM_Get_Device_Interface_List_SizeW(&mut len, guid, std::ptr::null(), CM_GET_DEVICE_INTERFACE_LIST_PRESENT)
        };
        if cr != CR_SUCCESS {
            return Err(cm_err("listing disks", cr));
        }
        let mut buf = vec![0u16; len as usize + 1];
        // SAFETY: `buf` holds `buf.len()` UTF-16 units.
        let cr = unsafe {
            CM_Get_Device_Interface_ListW(
                guid,
                std::ptr::null(),
                buf.as_mut_ptr(),
                buf.len() as u32,
                CM_GET_DEVICE_INTERFACE_LIST_PRESENT,
            )
        };
        if cr == CR_BUFFER_SMALL {
            continue;
        }
        if cr != CR_SUCCESS {
            return Err(cm_err("listing disks", cr));
        }
        return Ok(buf
            .split(|&c| c == 0)
            .filter(|s| !s.is_empty())
            .map(|s| s.iter().copied().chain(std::iter::once(0)).collect())
            .collect());
    }
    Err(cm_err("listing disks", CR_BUFFER_SMALL))
}

/// The device instance id of the disk (or optical drive) with this device number.
fn disk_instance(guid: &GUID, dev_type: u32, n: u32) -> io::Result<Vec<u16>> {
    for iface in interfaces(guid)? {
        let Ok(h) = open_device(&iface) else { continue };
        if device_number(&h).ok() != Some((dev_type, n)) {
            continue;
        }
        let mut buf = vec![0u16; 512];
        let mut size = (buf.len() * 2) as u32;
        let mut ty: DEVPROPTYPE = 0;
        // SAFETY: NUL-terminated interface path; `buf` holds `size` bytes.
        let cr = unsafe {
            CM_Get_Device_Interface_PropertyW(
                iface.as_ptr(),
                &DEVPKEY_Device_InstanceId,
                &mut ty,
                buf.as_mut_ptr().cast(),
                &mut size,
                0,
            )
        };
        if cr != CR_SUCCESS {
            return Err(cm_err("reading the disk's device id", cr));
        }
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        buf.truncate(end);
        buf.push(0);
        return Ok(buf);
    }
    Err(io::Error::new(io::ErrorKind::NotFound, "the disk's device was not found"))
}

fn capabilities(node: u32) -> u32 {
    let mut caps = 0u32;
    let mut len = 4u32;
    // SAFETY: a u32 buffer of `len` bytes; the registry type is not wanted.
    let cr = unsafe {
        CM_Get_DevNode_Registry_PropertyW(
            node,
            CM_DRP_CAPABILITIES,
            null_mut(),
            (&mut caps as *mut u32).cast(),
            &mut len,
            0,
        )
    };
    if cr == CR_SUCCESS { caps } else { 0 }
}

/// What vetoed a removal (`PNP_VETO_TYPE`).
pub(crate) fn veto_reason(t: PNP_VETO_TYPE) -> &'static str {
    match t {
        1 => "a legacy device",
        2 => "a pending close",
        3 => "an application",
        4 => "a service",
        5 => "an open handle",
        6 => "another device",
        7 => "a driver",
        8 => "an illegal device request",
        9 => "insufficient power",
        10 => "a device that can't be disabled",
        11 => "a legacy driver",
        12 => "insufficient rights",
        13 => "the device was already removed",
        _ => "an unknown reason",
    }
}

/// Ask PnP to remove the device holding the disk: the nearest device at or above the disk
/// that is marked removable (else the disk's parent).
fn request_eject(instance: &[u16]) -> io::Result<()> {
    let mut node = 0u32;
    // SAFETY: NUL-terminated instance id; out pointer to a u32.
    let cr = unsafe { CM_Locate_DevNodeW(&mut node, instance.as_ptr(), CM_LOCATE_DEVNODE_NORMAL) };
    if cr != CR_SUCCESS {
        return Err(cm_err("finding the disk's device", cr));
    }
    let mut target = None;
    let mut cur = node;
    for _ in 0..8 {
        if capabilities(cur) & CM_DEVCAP_REMOVABLE != 0 {
            target = Some(cur);
            break;
        }
        let mut parent = 0u32;
        // SAFETY: out pointer to a u32; a devnode from the configuration manager.
        if unsafe { CM_Get_Parent(&mut parent, cur, 0) } != CR_SUCCESS {
            break;
        }
        cur = parent;
    }
    let target = match target {
        Some(t) => t,
        None => {
            let mut parent = 0u32;
            // SAFETY: as above.
            let cr = unsafe { CM_Get_Parent(&mut parent, node, 0) };
            if cr != CR_SUCCESS {
                return Err(cm_err("finding the disk's parent device", cr));
            }
            parent
        }
    };
    let mut last = io::Error::other("the device was not removed");
    for _ in 0..3 {
        let mut veto: PNP_VETO_TYPE = 0;
        let mut name = vec![0u16; 260];
        // SAFETY: out pointer to the veto type; `name` holds `name.len()` UTF-16 units.
        let cr = unsafe { CM_Request_Device_EjectW(target, &mut veto, name.as_mut_ptr(), name.len() as u32, 0) };
        if cr == CR_SUCCESS && veto == 0 {
            return Ok(());
        }
        let who = from_wide_nul(&name).to_string_lossy().into_owned();
        let kind = match veto {
            2..=5 => io::ErrorKind::ResourceBusy,
            12 => io::ErrorKind::PermissionDenied,
            _ => io::ErrorKind::Other,
        };
        let text = if veto != 0 {
            if who.is_empty() {
                format!("removal was blocked by {}", veto_reason(veto))
            } else {
                format!("removal was blocked by {}: {who}", veto_reason(veto))
            }
        } else {
            format!("the device was not removed (configuration manager error {cr})")
        };
        last = io::Error::new(kind, text);
        std::thread::sleep(Duration::from_millis(300));
    }
    Err(last)
}
