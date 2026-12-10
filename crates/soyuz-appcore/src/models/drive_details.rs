//! This PC's details panel and drive ejecting (frontend-agnostic).
//!
//! * **Selection**: a This PC pane has a selected drive ([`selected`] / [`select`]); a
//!   single click (or the arrow keys) selects, a double click / Enter opens
//!   (`[sidebar] drive_single_click_opens` brings back opening on one click).
//! * **Details**: while a pane shows This PC with `[sidebar] drive_details` on, the
//!   selected drive's [`soyuz_fs::health::volume_details`] is read on a worker, cached per
//!   mount and read again after [`REFRESH`]. [`view`] turns it into [`Section`]s of rows
//!   and an optional table, which both frontends draw the same way.
//! * **Eject**: [`ejectable`] says whether a mounted volume can be ejected. On Linux that
//!   is the sidebar's UDisks2 plan (`models::devices`); elsewhere a per-mount cache of
//!   [`soyuz_fs::eject::can_eject`] filled on a worker whenever the volume list changes.
//!   [`eject_volume`] (through `DeviceCmd::EjectVolume`) delegates to UDisks2 on Linux
//!   and runs [`soyuz_fs::eject::eject`] on a worker elsewhere; the result comes back as a
//!   toast on the next frame and the volume list is read again.
//!
//! Every worker is watched ([`spawn_watched`]): a drive that has not answered within
//! `[sidebar] drive_timeout_secs` ([`time_limit`]) shows as not responding, and a query
//! still waiting on a hung drive is never started again until it returns, so a failing
//! disk neither stalls the window nor piles up threads. The ejectable check runs one
//! thread per drive for the same reason.
//!
//! The blocking calls go through a [`DriveBackend`], which tests replace
//! ([`set_backend`]); `SOYUZ_FAKE_DRIVES=1` installs a demo backend with made-up drives
//! (scripted screenshots; its eject only waits, nothing touches a device).

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, unbounded};
use soyuz_core::{Location, SizeStyle, format_size};
use soyuz_fs::health::{AtaAttribute, Bus, Concern, DiskHealth, DriveDetails, NvmeLog, SmartTable, Verdict};
use soyuz_fs::{VolumeInfo, VolumeKind};

use crate::cmd::Cmd;
use crate::models::context_menu::{Entry, Item, ItemStyle, MenuIcon, Run};
use crate::models::disk_health::concern_text;
use crate::models::toasts::Toast;
use crate::state::pane::PaneId;

/// How long a details reading stays fresh while its drive is selected.
pub const REFRESH: Duration = Duration::from_secs(60);

/// How long a drive query may take before the drive shows as not responding (`[sidebar]
/// drive_timeout_secs`, 2–120 s).
pub fn time_limit(cfg: &soyuz_core::config::Sidebar) -> Duration {
    Duration::from_secs(u64::from(cfg.drive_timeout_secs.clamp(2, 120)))
}

/// Run `job` (a blocking drive query) on its own thread named `name`, then `wake`. A
/// watchdog also wakes once `limit` passes without an answer, so the page redraws and
/// shows the drive as not responding. `false`: no thread could be started.
pub(crate) fn spawn_watched(
    name: &str,
    limit: Duration,
    wake: crate::host::Wake,
    job: impl FnOnce() + Send + 'static,
) -> bool {
    let (done_tx, done_rx) = crossbeam_channel::bounded::<()>(1);
    let w = wake.clone();
    let spawned = std::thread::Builder::new().name(name.into()).spawn(move || {
        job();
        let _ = done_tx.send(());
        w();
    });
    if spawned.is_err() {
        return false;
    }
    // The watchdog ends as soon as the job does (or its sender drops on a panic).
    let _ = std::thread::Builder::new().name("soyuz-drive-watchdog".into()).spawn(move || {
        if let Err(crossbeam_channel::RecvTimeoutError::Timeout) = done_rx.recv_timeout(limit) {
            log::warn!("a drive query has not answered in {} s (drive not responding)", limit.as_secs());
            wake();
        }
    });
    true
}

/// The blocking calls behind the panel and Eject: the real `soyuz_fs`, or a fake.
#[doc(hidden)]
pub trait DriveBackend: Send + Sync {
    fn details(&self, mount: &Path) -> Option<Vec<DriveDetails>>;
    fn can_eject(&self, mount: &Path) -> bool;
    fn eject(&self, mount: &Path) -> io::Result<()>;
}

struct Real;

impl DriveBackend for Real {
    fn details(&self, mount: &Path) -> Option<Vec<DriveDetails>> {
        soyuz_fs::health::volume_details(mount)
    }
    fn can_eject(&self, mount: &Path) -> bool {
        soyuz_fs::eject::can_eject(mount)
    }
    fn eject(&self, mount: &Path) -> io::Result<()> {
        soyuz_fs::eject::eject(mount)
    }
}

/// `SOYUZ_FAKE_DRIVES=1`: made-up details (an NVMe drive for the first volume, a SATA
/// disk for the others) and every local volume ejectable; Eject waits and succeeds
/// without touching anything.
struct Demo;

impl DriveBackend for Demo {
    fn details(&self, mount: &Path) -> Option<Vec<DriveDetails>> {
        std::thread::sleep(Duration::from_millis(150));
        let text = soyuz_fs::strip_verbatim(mount).to_string_lossy().to_ascii_uppercase();
        let first = text.starts_with("C:") || mount == Path::new("/");
        Some(vec![if first { demo_nvme() } else { demo_ata() }])
    }
    fn can_eject(&self, _mount: &Path) -> bool {
        true
    }
    fn eject(&self, _mount: &Path) -> io::Result<()> {
        std::thread::sleep(Duration::from_millis(600));
        Ok(())
    }
}

#[doc(hidden)]
pub fn demo_nvme() -> DriveDetails {
    DriveDetails {
        id: "0".into(),
        model: "Samsung SSD 990 PRO 2TB".into(),
        serial: "S7DNNJ0W123456A".into(),
        firmware: "4B2QJXD7".into(),
        bus: Bus::Nvme,
        removable: false,
        size: Some(2_000_398_934_016),
        solid_state: Some(true),
        rpm: None,
        health: DiskHealth {
            model: "Samsung SSD 990 PRO 2TB".into(),
            nvme: true,
            temperature_c: Some(41),
            percent_used: Some(3),
            available_spare: Some(100),
            power_on_hours: Some(5_012),
            power_cycles: Some(812),
            unsafe_shutdowns: Some(37),
            bytes_written: Some(48_640_000_000_000),
            bytes_read: Some(61_440_000_000_000),
            concerns: Vec::new(),
        },
        smart: SmartTable::Nvme(NvmeLog {
            critical_warning: 0,
            temperature_c: Some(41),
            available_spare: 100,
            spare_threshold: 10,
            percent_used: 3,
            data_units_read: 120_000_000,
            data_units_written: 95_000_000,
            host_reads: 1_402_331_877,
            host_writes: 1_120_998_412,
            busy_minutes: 4_211,
            power_cycles: 812,
            power_on_hours: 5_012,
            unsafe_shutdowns: 37,
            media_errors: 0,
            error_log_entries: 2,
            warning_temp_minutes: 0,
            critical_temp_minutes: 0,
            sensors_c: vec![41, 52],
        }),
    }
}

#[doc(hidden)]
pub fn demo_ata() -> DriveDetails {
    let a = |id: u8, value: u8, worst: u8, threshold: u8, raw: u64, prefailure: bool| AtaAttribute {
        id,
        flags: if prefailure { 0x33 } else { 0x32 },
        value,
        worst,
        threshold: Some(threshold),
        raw,
        prefailure,
    };
    DriveDetails {
        id: "1".into(),
        model: "WDC WD40EFRX-68N32N0".into(),
        serial: "WD-WCC7K1234567".into(),
        firmware: "82.00A82".into(),
        bus: Bus::Sata,
        removable: false,
        size: Some(4_000_787_030_016),
        solid_state: Some(false),
        rpm: Some(5400),
        health: DiskHealth {
            model: "WDC WD40EFRX-68N32N0".into(),
            temperature_c: Some(34),
            power_on_hours: Some(31_204),
            power_cycles: Some(1_210),
            concerns: vec![Concern::BadSectors(8)],
            ..DiskHealth::default()
        },
        smart: SmartTable::Ata(vec![
            a(1, 200, 200, 51, 0, true),
            a(3, 186, 178, 21, 5_683, true),
            a(4, 99, 99, 0, 1_234, false),
            a(5, 199, 199, 140, 8, true),
            a(7, 200, 200, 0, 0, false),
            a(9, 58, 58, 0, 31_204, false),
            a(10, 100, 100, 0, 0, false),
            a(12, 99, 99, 0, 1_210, false),
            a(192, 200, 200, 0, 88, false),
            a(193, 196, 196, 0, 13_742, false),
            a(194, 118, 104, 0, 0x0000_002e_0014_0022, false),
            a(196, 200, 200, 0, 0, false),
            a(197, 200, 200, 0, 0, false),
            a(198, 100, 253, 0, 0, false),
            a(199, 200, 200, 0, 0, false),
            a(200, 100, 253, 0, 0, false),
        ]),
    }
}

/// A finished details reading (`None`: the drive reports nothing).
type Reading = Option<Arc<Vec<DriveDetails>>>;

enum Msg {
    Details(PathBuf, Reading),
    Ejectable(PathBuf, bool),
    Ejected { mount: PathBuf, name: String, result: Result<(), (io::ErrorKind, String)> },
}

struct State {
    backend: Option<Arc<dyn DriveBackend>>,
    details: HashMap<PathBuf, (Instant, Reading)>,
    /// Details readers still running, by mount, with their start.
    pending: HashMap<PathBuf, Instant>,
    /// `[sidebar] drive_timeout_secs`, as of the last pump.
    limit: Duration,
    ejectable: HashMap<PathBuf, bool>,
    /// Signature of the volume list last checked for ejectable drives (0: never).
    eject_sig: u64,
    /// Drives whose ejectable check is still running (one thread per drive).
    checking: HashSet<PathBuf>,
    ejecting: HashSet<PathBuf>,
    selection: HashMap<PaneId, PathBuf>,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new({
        let (tx, rx) = unbounded();
        State {
            backend: None,
            details: HashMap::new(),
            pending: HashMap::new(),
            limit: Duration::from_secs(10),
            ejectable: HashMap::new(),
            eject_sig: 0,
            checking: HashSet::new(),
            ejecting: HashSet::new(),
            selection: HashMap::new(),
            tx,
            rx,
        }
    });
}

fn backend(s: &mut State) -> Arc<dyn DriveBackend> {
    s.backend
        .get_or_insert_with(|| {
            if std::env::var_os("SOYUZ_FAKE_DRIVES").is_some_and(|v| v == "1") {
                Arc::new(Demo)
            } else {
                Arc::new(Real)
            }
        })
        .clone()
}

/// Tests: replace the blocking calls (this thread's state; caches are dropped).
#[doc(hidden)]
pub fn set_backend(b: Box<dyn DriveBackend>) {
    STATE.with_borrow_mut(|s| {
        s.backend = Some(Arc::from(b));
        s.details.clear();
        s.pending.clear();
        s.ejectable.clear();
        s.checking.clear();
        s.eject_sig = 0;
    });
}

// ---- Selection ---------------------------------------------------------------------------

/// The drive selected on pane `pane`'s This PC page.
pub fn selected(pane: PaneId) -> Option<PathBuf> {
    STATE.with_borrow(|s| s.selection.get(&pane).cloned())
}

/// Select the drive mounted at `mount` on pane `pane` (`None` clears).
pub fn select(pane: PaneId, mount: Option<PathBuf>) {
    STATE.with_borrow_mut(|s| match mount {
        Some(m) => {
            s.selection.insert(pane, m);
        }
        None => {
            s.selection.remove(&pane);
        }
    });
}

/// The index of `pane`'s selected drive in `vols`.
pub fn selected_index(pane: PaneId, vols: &[VolumeInfo]) -> Option<usize> {
    let m = selected(pane)?;
    vols.iter().position(|v| v.mount == m)
}

/// Move pane `pane`'s selection by `step` cards (`isize::MIN` / `MAX`: first / last);
/// with nothing selected, any move selects the first drive. Returns the new index.
pub fn move_selection(pane: PaneId, vols: &[VolumeInfo], step: isize) -> Option<usize> {
    if vols.is_empty() {
        return None;
    }
    let last = vols.len() as isize - 1;
    let to = match selected_index(pane, vols) {
        None => 0,
        Some(i) => match step {
            isize::MIN => 0,
            isize::MAX => last,
            d => (i as isize).saturating_add(d).clamp(0, last),
        },
    } as usize;
    select(pane, Some(vols[to].mount.clone()));
    Some(to)
}

/// What a click on a drive card / row does: `true` opens it (`[sidebar]
/// drive_single_click_opens`, or the panel is off so selecting shows nothing).
pub fn click_opens(cfg: &soyuz_core::config::Sidebar) -> bool {
    cfg.drive_single_click_opens || !cfg.drive_details
}

// ---- Pump --------------------------------------------------------------------------------

/// Drives that may report details (not network or RAM disks).
fn local(v: &VolumeInfo) -> bool {
    matches!(v.kind, VolumeKind::Fixed | VolumeKind::Removable | VolumeKind::Optical | VolumeKind::Unknown)
}

fn volume_sig(vols: &[VolumeInfo]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for v in vols {
        v.mount.hash(&mut h);
    }
    h.finish() | 1
}

/// Per frame (`AppCore::pump_services`): readings and eject results that arrived; the
/// ejectable check after the volume list changed; the selected drives' details.
pub fn pump(app: &mut crate::core::AppCore) {
    let mut arrived = false;
    let mut refresh_volumes = false;
    STATE.with_borrow_mut(|s| {
        while let Ok(msg) = s.rx.try_recv() {
            arrived = true;
            match msg {
                Msg::Details(mount, reading) => {
                    s.pending.remove(&mount);
                    s.details.insert(mount, (Instant::now(), reading));
                }
                Msg::Ejectable(mount, can) => {
                    s.checking.remove(&mount);
                    s.ejectable.insert(mount, can);
                }
                Msg::Ejected { mount, name, result } => {
                    s.ejecting.remove(&mount);
                    app.ui.toasts.push(eject_toast(&name, result));
                    s.ejectable.remove(&mount);
                    s.details.remove(&mount);
                    s.eject_sig = 0;
                    refresh_volumes = true;
                }
            }
        }
    });
    if refresh_volumes {
        app.services.places.refresh();
    }
    if arrived {
        (app.wake)();
    }
    let wake = app.wake.clone();
    let limit = time_limit(&app.config.sidebar);
    STATE.with_borrow_mut(|s| s.limit = limit);
    // Which volumes can be ejected (not on Linux: UDisks2 says so there): one thread per
    // drive, so a hung drive holds up only its own answer.
    if !cfg!(target_os = "linux") {
        let sig = volume_sig(&app.ui.volumes);
        STATE.with_borrow_mut(|s| {
            if s.eject_sig == sig || app.ui.volumes.is_empty() {
                return;
            }
            s.eject_sig = sig;
            let mounts: Vec<PathBuf> = app.ui.volumes.iter().filter(|v| local(v)).map(|v| v.mount.clone()).collect();
            s.ejectable.retain(|m, _| mounts.contains(m));
            for m in mounts {
                if !s.checking.insert(m.clone()) {
                    continue; // still waiting from an earlier check
                }
                let (b, tx, mount) = (backend(s), s.tx.clone(), m.clone());
                let spawned = spawn_watched("soyuz-eject-check", limit, wake.clone(), move || {
                    let can = b.can_eject(&mount);
                    let _ = tx.send(Msg::Ejectable(mount, can));
                });
                if !spawned {
                    s.checking.remove(&m);
                }
            }
        });
    }
    if !app.config.sidebar.drive_details {
        return;
    }
    let wanted: Vec<PathBuf> = app
        .ws
        .tab()
        .panes
        .iter()
        .filter(|p| matches!(p.location, Location::Computer))
        .filter_map(|p| selected(p.id))
        .filter(|m| app.ui.volumes.iter().any(|v| v.mount == *m && local(v)))
        .collect();
    STATE.with_borrow_mut(|s| {
        for mount in wanted {
            let fresh = s.details.get(&mount).is_some_and(|(at, _)| at.elapsed() < REFRESH);
            // A reader still waiting (maybe for good: a hung disk) is never doubled.
            if fresh || s.pending.contains_key(&mount) {
                continue;
            }
            s.pending.insert(mount.clone(), Instant::now());
            let (b, tx, m) = (backend(s), s.tx.clone(), mount.clone());
            let spawned = spawn_watched("soyuz-drive-details", limit, wake.clone(), move || {
                let reading = b.details(&m).filter(|d| !d.is_empty()).map(Arc::new);
                let _ = tx.send(Msg::Details(m, reading));
            });
            if !spawned {
                s.pending.remove(&mount);
            }
        }
    });
}

/// Read the details of `mount` again at the next frame.
pub fn refresh(mount: &Path) {
    STATE.with_borrow_mut(|s| {
        s.details.remove(mount);
    });
}

fn eject_toast(name: &str, result: Result<(), (io::ErrorKind, String)>) -> Toast {
    match result {
        Ok(()) => Toast::success(tr!("app-device-ejected", name = name)),
        Err((io::ErrorKind::ResourceBusy, _)) => {
            Toast::warning(tr!("drives-eject-busy", name = name)).body(tr!("drives-eject-busy-body"))
        }
        Err((_, msg)) => Toast::error(tr!("app-device-eject-failed", name = name)).body(msg),
    }
}

// ---- Eject -------------------------------------------------------------------------------

/// The UDisks2 device of `mount` when ejecting it is allowed (Linux).
fn udisks_device(mount: &Path) -> Option<(soyuz_fs::udisks::BlockDevice, Vec<soyuz_fs::udisks::BlockDevice>)> {
    let all = crate::models::devices::block_devices();
    if all.is_empty() {
        return None;
    }
    let dev = crate::models::devices::device_at(&all, mount)?;
    crate::models::devices::eject_plan(&dev, &all)?;
    Some((dev, all))
}

/// Whether the volume mounted at `mount` can be ejected (cheap: cached).
pub fn ejectable(mount: &Path) -> bool {
    if cfg!(target_os = "linux") {
        return udisks_device(mount).is_some();
    }
    STATE.with_borrow(|s| s.ejectable.get(mount).copied().unwrap_or(false))
}

/// Whether an eject of `mount` is running.
pub fn ejecting(mount: &Path) -> bool {
    if cfg!(target_os = "linux") {
        let busy = crate::models::devices::busy();
        return !busy.is_empty() && udisks_device(mount).is_some_and(|(d, _)| busy.contains_key(&d.object));
    }
    STATE.with_borrow(|s| s.ejecting.contains(mount))
}

/// Eject the volume mounted at `mount` (`name`: how toasts call it). Linux: the
/// sidebar's UDisks2 eject; elsewhere `soyuz_fs::eject` on a worker.
pub fn eject_volume(app: &crate::core::AppCore, mount: &Path, name: String) {
    if cfg!(target_os = "linux") {
        if let Some((dev, all)) = udisks_device(mount) {
            crate::models::devices::eject_device(&dev, &all);
        }
        return;
    }
    let wake = app.wake.clone();
    STATE.with_borrow_mut(|s| {
        if !s.ejecting.insert(mount.to_path_buf()) {
            return;
        }
        let (b, tx, m) = (backend(s), s.tx.clone(), mount.to_path_buf());
        let spawned = std::thread::Builder::new().name("soyuz-eject".into()).spawn(move || {
            let result = b.eject(&m).map_err(|e| (e.kind(), e.to_string()));
            let _ = tx.send(Msg::Ejected { mount: m, name, result });
            wake();
        });
        if spawned.is_err() {
            s.ejecting.remove(mount);
        }
    });
}

/// The command that ejects `v` (menus, buttons, keys).
pub fn eject_cmd(v: &VolumeInfo) -> Cmd {
    Cmd::Device(crate::models::devices::DeviceCmd::EjectVolume {
        mount: v.mount.clone(),
        name: crate::services::places::volume_label(v),
    })
}

/// "Eject" for a volume's menu where the platform path is not UDisks2 (the Linux device
/// menu already has its own entry): empty when `v` can't be ejected.
pub fn eject_entries(v: &VolumeInfo) -> Vec<Entry> {
    if cfg!(target_os = "linux") || !ejectable(&v.mount) {
        return Vec::new();
    }
    let busy = ejecting(&v.mount);
    vec![Entry::Item(Item {
        icon: MenuIcon::Eject,
        label: if busy { tr!("drives-ejecting").to_string() } else { tr!("app-device-eject").to_string() },
        chord: None,
        enabled: !busy,
        style: ItemStyle::Plain,
        run: (!busy).then(|| Run::Cmd(eject_cmd(v))),
        keep_open: false,
        tip: None,
    })]
}

/// The menu of a drive card / row on This PC: Open, the place entries (new tab, other
/// pane, reveal, copy path, then Add to / Remove from favorites when `favorite` says
/// whether it is one), the device entries (Linux) or Eject, Properties.
pub fn card_menu(pane: PaneId, v: &VolumeInfo, favorite: Option<bool>) -> Vec<Entry> {
    use crate::icon::IconId;
    use crate::models::context_menu::place_menu;
    let item = |icon: MenuIcon, label: &str, cmd: Cmd| {
        Entry::Item(Item {
            icon,
            label: label.to_string(),
            chord: None,
            enabled: true,
            style: ItemStyle::Plain,
            run: Some(Run::Cmd(cmd)),
            keep_open: false,
            tip: None,
        })
    };
    let mut out = vec![
        item(
            MenuIcon::Id(IconId::FolderOpen),
            tr!("app-ctx-open"),
            Cmd::Navigate { pane, location: Location::Dir(v.mount.clone()), select: None },
        ),
        Entry::Separator,
    ];
    let mut places = place_menu(&v.mount, favorite.unwrap_or(false));
    if favorite.is_none() {
        // The separator and the favorites entry close the place entries.
        places.truncate(places.len().saturating_sub(2));
    }
    out.extend(places);
    let label = crate::services::places::volume_label(v);
    if let Some((dev, all)) = cfg!(target_os = "linux")
        .then(|| {
            let all = crate::models::devices::block_devices();
            let dev = if all.is_empty() { None } else { crate::models::devices::device_at(&all, &v.mount) };
            dev.map(|d| (d, all))
        })
        .flatten()
    {
        out.push(Entry::Separator);
        out.extend(crate::models::devices::device_menu(&dev, &all, &label));
    } else {
        let eject = eject_entries(v);
        if !eject.is_empty() {
            out.push(Entry::Separator);
            out.extend(eject);
        }
    }
    out.push(Entry::Separator);
    out.push(item(
        MenuIcon::Id(IconId::Info),
        tr!("app-ctx-properties"),
        Cmd::Tree(crate::models::tree::TreeCmd::Properties(v.mount.clone())),
    ));
    out
}

// ---- The details as data -----------------------------------------------------------------

/// How a value reads.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tone {
    #[default]
    Plain,
    Good,
    Warning,
    Bad,
    Muted,
}

/// `label   value`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub label: String,
    pub value: String,
    pub tone: Tone,
}

/// A column of a [`Table`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Column {
    pub label: String,
    /// Figures: right-aligned.
    pub right: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TableRow {
    pub cells: Vec<String>,
    /// Colours the status cell (the last).
    pub tone: Tone,
}

/// The ATA attribute table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Table {
    pub columns: Vec<Column>,
    pub rows: Vec<TableRow>,
}

/// A captioned group of rows (and the SMART table).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Section {
    pub title: String,
    pub rows: Vec<Row>,
    pub table: Option<Table>,
}

/// What the panel shows for one drive.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DetailsView {
    /// The volume's name (the panel's title).
    pub title: String,
    /// "Reading drive details…" / "This drive reports no details" (under the sections).
    pub status: Option<String>,
    pub loading: bool,
    pub sections: Vec<Section>,
    pub ejectable: bool,
    pub ejecting: bool,
}

/// The panel of volume `v` from the cached reading.
pub fn view(v: &VolumeInfo) -> DetailsView {
    // `Some(reading)`: read (the reading may say "nothing"); `None`: not yet.
    let (cached, stuck): (Option<Reading>, bool) = STATE.with_borrow(|s| {
        let stuck = s.pending.get(&v.mount).is_some_and(|at| at.elapsed() >= s.limit);
        (s.details.get(&v.mount).map(|(_, r)| r.clone()), stuck)
    });
    let mut out = match &cached {
        // An older reading stays on show while a refresh hangs.
        Some(Some(drives)) => build(v, Some(drives.as_slice()), false),
        Some(None) => build(v, None, false),
        None => build(v, None, local(v) && !stuck),
    };
    if stuck {
        out.status = Some(tr!("drives-not-responding").to_string());
    } else if matches!(cached, Some(None)) || (cached.is_none() && !local(v)) {
        out.status = Some(tr!("drives-nothing").to_string());
    }
    out.ejectable = ejectable(&v.mount);
    out.ejecting = ejecting(&v.mount);
    out
}

/// The panel of `v` with `drives` (`None`: not read / nothing known); `loading` adds the
/// reading note. Pure (tests).
pub fn build(v: &VolumeInfo, drives: Option<&[DriveDetails]>, loading: bool) -> DetailsView {
    let mut sections = vec![volume_section(v)];
    let many = drives.is_some_and(|d| d.len() > 1);
    for (i, d) in drives.unwrap_or_default().iter().enumerate() {
        let n = drives.map_or(0, <[_]>::len);
        sections.push(drive_section(d, many.then_some((i + 1, n))));
        sections.push(health_section(&d.health));
        if let Some(s) = smart_section(&d.smart) {
            sections.push(s);
        }
    }
    DetailsView {
        title: crate::services::places::volume_label(v),
        status: loading.then(|| tr!("drives-reading").to_string()),
        loading,
        sections,
        ejectable: false,
        ejecting: false,
    }
}

fn row(label: &str, value: impl Into<String>) -> Row {
    Row { label: label.to_string(), value: value.into(), tone: Tone::Plain }
}

fn toned(label: &str, value: impl Into<String>, tone: Tone) -> Row {
    Row { label: label.to_string(), value: value.into(), tone }
}

fn yes_no(b: bool) -> &'static str {
    if b { tr!("drives-yes") } else { tr!("drives-no") }
}

fn count(n: u64) -> String {
    soyuz_core::locale::format_decimal(n as f64, 0)
}

fn sat(n: u128) -> u64 {
    u64::try_from(n).unwrap_or(u64::MAX)
}

fn size(b: u64) -> String {
    format_size(b, SizeStyle::Decimal)
}

fn volume_section(v: &VolumeInfo) -> Section {
    let mut rows = vec![
        row(tr!("drives-name"), crate::services::places::volume_label(v)),
        row(tr!("drives-mount"), soyuz_fs::strip_verbatim(&v.mount).display().to_string()),
    ];
    if !v.fs.is_empty() {
        rows.push(row(tr!("drives-filesystem"), v.fs.clone()));
    }
    rows.push(row(tr!("drives-kind"), crate::services::places::volume_kind_label(v.kind)));
    if v.total > 0 {
        let used = v.total.saturating_sub(v.free);
        let pct = (used as f64 / v.total as f64 * 100.0).round() as u64;
        rows.push(row(tr!("drives-capacity"), size(v.total)));
        rows.push(row(tr!("drives-used"), tr!("drives-used-value", size = size(used), percent = pct)));
        let tone = match crate::services::places::usage_level(used as f32 / v.total as f32) {
            crate::services::places::UsageLevel::Danger => Tone::Bad,
            crate::services::places::UsageLevel::Warning => Tone::Warning,
            crate::services::places::UsageLevel::Normal => Tone::Plain,
        };
        rows.push(toned(tr!("drives-free"), size(v.free), tone));
    }
    rows.push(row(tr!("drives-read-only"), yes_no(v.read_only)));
    Section { title: tr!("drives-section-volume").to_string(), rows, table: None }
}

/// How a bus is called.
pub fn bus_label(b: Bus) -> &'static str {
    match b {
        Bus::Unknown => tr!("drives-bus-unknown"),
        Bus::Nvme => tr!("drives-bus-nvme"),
        Bus::Sata => tr!("drives-bus-sata"),
        Bus::Ata => tr!("drives-bus-ata"),
        Bus::Scsi => tr!("drives-bus-scsi"),
        Bus::Sas => tr!("drives-bus-sas"),
        Bus::Usb => tr!("drives-bus-usb"),
        Bus::Firewire => tr!("drives-bus-firewire"),
        Bus::Sd => tr!("drives-bus-sd"),
        Bus::Mmc => tr!("drives-bus-mmc"),
        Bus::Raid => tr!("drives-bus-raid"),
        Bus::Virtual => tr!("drives-bus-virtual"),
        Bus::Other => tr!("drives-bus-other"),
    }
}

fn drive_section(d: &DriveDetails, nth: Option<(usize, usize)>) -> Section {
    let title = match nth {
        Some((i, n)) => tr!("drives-section-drive-n", index = i, count = n),
        None => tr!("drives-section-drive").to_string(),
    };
    let mut rows = Vec::new();
    for (label, value) in
        [(tr!("drives-model"), &d.model), (tr!("drives-serial"), &d.serial), (tr!("drives-firmware"), &d.firmware)]
    {
        if !value.trim().is_empty() {
            rows.push(row(label, value.trim()));
        }
    }
    if d.bus != Bus::Unknown {
        rows.push(row(tr!("drives-bus"), bus_label(d.bus)));
    }
    match (d.solid_state, d.rpm) {
        (Some(true), _) => rows.push(row(tr!("drives-type"), tr!("drives-type-ssd"))),
        (Some(false), Some(rpm)) if rpm > 1 => {
            rows.push(row(tr!("drives-type"), tr!("drives-type-hdd-rpm", rpm = rpm)))
        }
        (Some(false), _) => rows.push(row(tr!("drives-type"), tr!("drives-type-hdd"))),
        (None, Some(rpm)) if rpm > 1 => rows.push(row(tr!("drives-type"), tr!("drives-type-hdd-rpm", rpm = rpm))),
        _ => {}
    }
    if let Some(s) = d.size.filter(|s| *s > 0) {
        rows.push(row(tr!("drives-size"), size(s)));
    }
    rows.push(row(tr!("drives-removable"), yes_no(d.removable)));
    if !d.id.is_empty() {
        rows.push(toned(tr!("drives-id"), d.id.clone(), Tone::Muted));
    }
    Section { title, rows, table: None }
}

fn concern_tone(c: &Concern) -> Tone {
    match c {
        Concern::PredictsFailure | Concern::SpareLow | Concern::Degraded | Concern::ReadOnly => Tone::Bad,
        _ => Tone::Warning,
    }
}

fn health_section(h: &DiskHealth) -> Section {
    let mut rows = Vec::new();
    if h.known() {
        let (word, tone) = match h.verdict() {
            Verdict::Good => (tr!("views-health-good"), Tone::Good),
            Verdict::Warning => (tr!("views-health-warning"), Tone::Warning),
            Verdict::Failing => (tr!("views-health-failing"), Tone::Bad),
        };
        rows.push(toned(tr!("drives-status"), word, tone));
        for c in &h.concerns {
            rows.push(toned(tr!("drives-concern"), concern_text(c), concern_tone(c)));
        }
        if let Some(t) = h.temperature_c {
            rows.push(row(tr!("drives-temperature"), tr!("views-health-temp", celsius = t)));
        }
        if let Some(u) = h.percent_used {
            rows.push(row(tr!("drives-wear"), tr!("drives-percent", percent = u)));
        }
        if let Some(hours) = h.power_on_hours {
            rows.push(row(tr!("drives-power-on"), hours_text(hours)));
        }
        if let Some(c) = h.power_cycles {
            rows.push(row(tr!("drives-power-cycles"), count(c)));
        }
        if let Some(b) = h.bytes_written {
            rows.push(row(tr!("drives-written"), size(b)));
        }
        if let Some(b) = h.bytes_read {
            rows.push(row(tr!("drives-read"), size(b)));
        }
    } else {
        rows.push(toned(tr!("drives-status"), tr!("drives-health-unknown"), Tone::Muted));
    }
    Section { title: tr!("drives-section-health").to_string(), rows, table: None }
}

/// "31,204 h (1,300 days)".
fn hours_text(hours: u64) -> String {
    tr!("drives-hours", hours = count(hours), days = count(hours / 24))
}

fn smart_section(t: &SmartTable) -> Option<Section> {
    match t {
        SmartTable::None => None,
        SmartTable::Ata(attrs) if attrs.is_empty() => None,
        SmartTable::Ata(attrs) => Some(Section {
            title: tr!("drives-section-smart").to_string(),
            rows: Vec::new(),
            table: Some(ata_table(attrs)),
        }),
        SmartTable::Nvme(log) => {
            Some(Section { title: tr!("drives-section-nvme").to_string(), rows: nvme_rows(log), table: None })
        }
    }
}

/// The name of ATA attribute `id` ("Reallocated sectors"), or "Attribute 123".
pub fn ata_name(id: u8) -> String {
    let key = format!("drives-ata-{id}");
    // i18n-dynamic: drives-ata-
    if crate::i18n::has(&key) { crate::i18n::t_dyn(&key).to_string() } else { tr!("drives-ata-unknown", id = id) }
}

/// The raw value of attribute `a`, read the way the attribute counts.
pub fn ata_raw(a: &AtaAttribute) -> String {
    let raw = a.raw;
    match a.id {
        // Temperature: the low byte; some drives pack the lowest / highest above it.
        190 | 194 => {
            let t = raw & 0xff;
            let (lo, hi) = ((raw >> 16) & 0xff, (raw >> 32) & 0xff);
            if lo > 0 && lo <= t && t <= hi && hi < 150 {
                tr!("drives-raw-temp-range", celsius = t, low = lo, high = hi)
            } else {
                tr!("views-health-temp", celsius = t)
            }
        }
        // Power-on hours: the low 32 bits (some drives pack minutes above).
        9 => tr!("drives-raw-hours", hours = count(raw & 0xffff_ffff)),
        // Counters in the low 32 bits.
        5 | 12 | 196 | 197 | 198 | 199 => count(raw & 0xffff_ffff),
        _ => count(raw),
    }
}

/// An attribute's state: failing now (at or under its threshold), failed in the past,
/// a sector counter above zero, or fine.
pub fn ata_status(a: &AtaAttribute) -> (&'static str, Tone) {
    let thr = a.threshold.filter(|t| *t > 0);
    match thr {
        Some(t) if a.value <= t => {
            if a.prefailure {
                (tr!("drives-attr-failing"), Tone::Bad)
            } else {
                (tr!("drives-attr-worn"), Tone::Warning)
            }
        }
        Some(t) if a.worst <= t => (tr!("drives-attr-failed-before"), Tone::Warning),
        _ if matches!(a.id, 5 | 196 | 197 | 198) && a.raw & 0xffff_ffff > 0 => {
            (tr!("drives-attr-watch"), Tone::Warning)
        }
        _ => (tr!("drives-attr-ok"), Tone::Good),
    }
}

fn ata_table(attrs: &[AtaAttribute]) -> Table {
    let col = |label: &str, right: bool| Column { label: label.to_string(), right };
    Table {
        columns: vec![
            col(tr!("drives-col-id"), true),
            col(tr!("drives-col-attribute"), false),
            col(tr!("drives-col-current"), true),
            col(tr!("drives-col-worst"), true),
            col(tr!("drives-col-threshold"), true),
            col(tr!("drives-col-raw"), true),
            col(tr!("drives-col-status"), false),
        ],
        rows: attrs
            .iter()
            .filter(|a| a.id != 0)
            .map(|a| {
                let (status, tone) = ata_status(a);
                TableRow {
                    cells: vec![
                        a.id.to_string(),
                        ata_name(a.id),
                        a.value.to_string(),
                        a.worst.to_string(),
                        a.threshold.map_or_else(|| "\u{2014}".to_string(), |t| t.to_string()),
                        ata_raw(a),
                        status.to_string(),
                    ],
                    tone,
                }
            })
            .collect(),
    }
}

/// The NVMe critical warning bits, in words (empty: none).
pub fn critical_warnings(bits: u8) -> Vec<&'static str> {
    let names = [
        tr!("drives-nvme-warn-spare"),
        tr!("drives-nvme-warn-temperature"),
        tr!("drives-nvme-warn-reliability"),
        tr!("drives-nvme-warn-read-only"),
        tr!("drives-nvme-warn-backup"),
        tr!("drives-nvme-warn-pmr"),
    ];
    names.iter().enumerate().filter(|(i, _)| bits & (1 << i) != 0).map(|(_, n)| *n).collect()
}

/// "1 h 10 min" for minutes.
fn minutes_text(m: u64) -> String {
    if m < 60 {
        tr!("drives-minutes", minutes = m)
    } else {
        tr!("drives-hours-minutes", hours = count(m / 60), minutes = m % 60)
    }
}

fn nvme_rows(l: &NvmeLog) -> Vec<Row> {
    let mut rows = Vec::new();
    let warns = critical_warnings(l.critical_warning);
    if warns.is_empty() {
        rows.push(toned(tr!("drives-nvme-critical"), tr!("drives-nvme-critical-none"), Tone::Good));
    } else {
        rows.push(toned(tr!("drives-nvme-critical"), warns.join(", "), Tone::Bad));
    }
    if let Some(t) = l.temperature_c {
        rows.push(row(tr!("drives-temperature"), tr!("views-health-temp", celsius = t)));
    }
    for (i, t) in l.sensors_c.iter().enumerate() {
        rows.push(row(&tr!("drives-nvme-sensor", index = i + 1), tr!("views-health-temp", celsius = *t)));
    }
    let spare_tone =
        if l.spare_threshold > 0 && l.available_spare < l.spare_threshold { Tone::Bad } else { Tone::Plain };
    rows.push(toned(tr!("drives-nvme-spare"), tr!("drives-percent", percent = l.available_spare), spare_tone));
    rows.push(row(tr!("drives-nvme-spare-threshold"), tr!("drives-percent", percent = l.spare_threshold)));
    let used_tone = if l.percent_used >= 90 { Tone::Warning } else { Tone::Plain };
    rows.push(toned(tr!("drives-nvme-used"), tr!("drives-percent", percent = l.percent_used), used_tone));
    // Data units are thousands of 512-byte blocks.
    rows.push(row(tr!("drives-nvme-data-read"), size(sat(l.data_units_read.saturating_mul(512_000)))));
    rows.push(row(tr!("drives-nvme-data-written"), size(sat(l.data_units_written.saturating_mul(512_000)))));
    rows.push(row(tr!("drives-nvme-host-reads"), count(sat(l.host_reads))));
    rows.push(row(tr!("drives-nvme-host-writes"), count(sat(l.host_writes))));
    rows.push(row(tr!("drives-nvme-busy"), minutes_text(sat(l.busy_minutes))));
    rows.push(row(tr!("drives-power-cycles"), count(sat(l.power_cycles))));
    rows.push(row(tr!("drives-power-on"), hours_text(sat(l.power_on_hours))));
    rows.push(row(tr!("drives-nvme-unsafe"), count(sat(l.unsafe_shutdowns))));
    let media_tone = if l.media_errors > 0 { Tone::Warning } else { Tone::Plain };
    rows.push(toned(tr!("drives-nvme-media-errors"), count(sat(l.media_errors)), media_tone));
    rows.push(row(tr!("drives-nvme-error-log"), count(sat(l.error_log_entries))));
    let warn_tone = |m: u32| if m > 0 { Tone::Warning } else { Tone::Plain };
    rows.push(toned(
        tr!("drives-nvme-warn-time"),
        minutes_text(u64::from(l.warning_temp_minutes)),
        warn_tone(l.warning_temp_minutes),
    ));
    rows.push(toned(
        tr!("drives-nvme-crit-time"),
        minutes_text(u64::from(l.critical_temp_minutes)),
        warn_tone(l.critical_temp_minutes),
    ));
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vol(mount: &str, kind: VolumeKind) -> VolumeInfo {
        VolumeInfo {
            mount: PathBuf::from(mount),
            label: "Data".into(),
            fs: "NTFS".into(),
            kind,
            total: 1_000_000_000_000,
            free: 250_000_000_000,
            read_only: false,
            device: soyuz_core::entry::DeviceId(0),
            supports: Default::default(),
        }
    }

    fn section<'a>(v: &'a DetailsView, title: &str) -> &'a Section {
        v.sections.iter().find(|s| s.title == title).unwrap_or_else(|| panic!("no {title}: {v:#?}"))
    }

    fn value<'a>(s: &'a Section, label: &str) -> &'a Row {
        s.rows.iter().find(|r| r.label == label).unwrap_or_else(|| panic!("no {label}: {s:#?}"))
    }

    #[test]
    fn volume_only_while_loading() {
        let v = build(&vol("D:\\", VolumeKind::Fixed), None, true);
        assert_eq!(v.sections.len(), 1);
        assert_eq!(v.status.as_deref(), Some(tr!("drives-reading")));
        let s = section(&v, tr!("drives-section-volume"));
        assert_eq!(value(s, tr!("drives-filesystem")).value, "NTFS");
        assert!(value(s, tr!("drives-used")).value.contains("75"), "{s:?}");
        assert_eq!(value(s, tr!("drives-read-only")).value, tr!("drives-no"));
    }

    #[test]
    fn nvme_rows_decode_the_log() {
        let mut d = demo_nvme();
        if let SmartTable::Nvme(l) = &mut d.smart {
            l.critical_warning = 0b0000_0101;
            l.media_errors = 3;
            l.busy_minutes = 70;
        }
        let v = build(&vol("C:\\", VolumeKind::Fixed), Some(std::slice::from_ref(&d)), false);
        assert!(v.status.is_none());
        let drive = section(&v, tr!("drives-section-drive"));
        assert_eq!(value(drive, tr!("drives-bus")).value, tr!("drives-bus-nvme"));
        assert_eq!(value(drive, tr!("drives-type")).value, tr!("drives-type-ssd"));
        let n = section(&v, tr!("drives-section-nvme"));
        let crit = value(n, tr!("drives-nvme-critical"));
        assert_eq!(crit.tone, Tone::Bad);
        assert!(
            crit.value.contains(tr!("drives-nvme-warn-spare"))
                && crit.value.contains(tr!("drives-nvme-warn-reliability"))
        );
        assert!(!crit.value.contains(tr!("drives-nvme-warn-temperature")));
        // 95,000,000 units × 512,000 bytes = 48.64 TB.
        assert!(value(n, tr!("drives-nvme-data-written")).value.contains("48.6"), "{n:?}");
        assert_eq!(value(n, tr!("drives-nvme-media-errors")).tone, Tone::Warning);
        assert!(value(n, tr!("drives-nvme-busy")).value.contains("10"));
        assert!(n.rows.iter().any(|r| r.label == tr!("drives-nvme-sensor", index = 2usize)));
        let h = section(&v, tr!("drives-section-health"));
        assert_eq!(value(h, tr!("drives-status")).tone, Tone::Good);
    }

    #[test]
    fn ata_table_names_and_raw_values() {
        let d = demo_ata();
        let v = build(&vol("E:\\", VolumeKind::Fixed), Some(std::slice::from_ref(&d)), false);
        let t = section(&v, tr!("drives-section-smart")).table.as_ref().expect("table");
        assert_eq!(t.columns.len(), 7);
        let by_id = |id: &str| t.rows.iter().find(|r| r.cells[0] == id).unwrap();
        assert_eq!(by_id("5").cells[1], tr!("drives-ata-5"));
        assert_eq!(by_id("5").tone, Tone::Warning, "8 reallocated sectors");
        assert_eq!(by_id("1").tone, Tone::Good);
        assert!(by_id("194").cells[5].contains("34") && by_id("194").cells[5].contains("20"), "{:?}", by_id("194"));
        assert!(by_id("9").cells[5].contains("31,204") || by_id("9").cells[5].contains("31.204"));
        let drive = section(&v, tr!("drives-section-drive"));
        assert_eq!(value(drive, tr!("drives-type")).value, tr!("drives-type-hdd-rpm", rpm = 5400u32));
        let h = section(&v, tr!("drives-section-health"));
        assert_eq!(value(h, tr!("drives-status")).tone, Tone::Warning);
        assert_eq!(ata_name(123), tr!("drives-ata-unknown", id = 123u8));
        let failing =
            AtaAttribute { id: 5, value: 30, worst: 30, threshold: Some(36), prefailure: true, ..Default::default() };
        assert_eq!(ata_status(&failing).1, Tone::Bad);
        let past = AtaAttribute { id: 3, value: 90, worst: 20, threshold: Some(21), ..Default::default() };
        assert_eq!(ata_status(&past).0, tr!("drives-attr-failed-before"));
        let unknown = AtaAttribute { id: 3, value: 90, worst: 90, threshold: None, ..Default::default() };
        assert_eq!(ata_status(&unknown).1, Tone::Good);
        assert_eq!(
            ata_raw(&AtaAttribute { id: 194, raw: 0x2a, ..Default::default() }),
            tr!("views-health-temp", celsius = 42u64)
        );
    }

    #[test]
    fn several_drives_are_numbered() {
        let both = [demo_nvme(), demo_ata()];
        let v = build(&vol("F:\\", VolumeKind::Fixed), Some(&both), false);
        assert!(v.sections.iter().any(|s| s.title == tr!("drives-section-drive-n", index = 2usize, count = 2usize)));
    }

    #[test]
    fn selection_moves_and_clamps() {
        let vols = [vol("C:\\", VolumeKind::Fixed), vol("D:\\", VolumeKind::Fixed), vol("E:\\", VolumeKind::Removable)];
        let p = PaneId(7);
        assert_eq!(selected_index(p, &vols), None);
        assert_eq!(move_selection(p, &vols, 1), Some(0), "the first move selects the first drive");
        assert_eq!(move_selection(p, &vols, 5), Some(2));
        assert_eq!(move_selection(p, &vols, -1), Some(1));
        assert_eq!(move_selection(p, &vols, isize::MIN), Some(0));
        assert_eq!(move_selection(p, &vols, isize::MAX), Some(2));
        select(p, None);
        assert_eq!(selected(p), None);
    }

    struct Fake;
    impl DriveBackend for Fake {
        fn details(&self, _: &Path) -> Option<Vec<DriveDetails>> {
            Some(vec![demo_ata()])
        }
        fn can_eject(&self, m: &Path) -> bool {
            m == Path::new("E:\\")
        }
        fn eject(&self, _: &Path) -> io::Result<()> {
            Err(io::Error::new(io::ErrorKind::ResourceBusy, "busy"))
        }
    }

    #[test]
    fn eject_toasts() {
        let t = eject_toast("USB (E:)", Err((io::ErrorKind::ResourceBusy, "x".into())));
        assert_eq!(t.title, tr!("drives-eject-busy", name = "USB (E:)"));
        let t = eject_toast("USB (E:)", Ok(()));
        assert_eq!(t.title, tr!("app-device-ejected", name = "USB (E:)"));
        let t = eject_toast("USB (E:)", Err((io::ErrorKind::Other, "boom".into())));
        assert_eq!(t.body.as_deref(), Some("boom"));
    }

    #[test]
    fn backend_fills_the_caches() {
        set_backend(Box::new(Fake));
        let m = PathBuf::from("E:\\");
        // Simulate what the pump's workers send.
        let b = STATE.with_borrow_mut(backend);
        let map: HashMap<PathBuf, bool> = [(m.clone(), b.can_eject(&m)), (PathBuf::from("C:\\"), false)].into();
        STATE.with_borrow_mut(|s| {
            s.ejectable = map;
            s.details.insert(m.clone(), (Instant::now(), b.details(&m).map(Arc::new)));
        });
        if !cfg!(target_os = "linux") {
            assert!(ejectable(&m) && !ejectable(Path::new("C:\\")));
            let entries = eject_entries(&vol("E:\\", VolumeKind::Removable));
            assert_eq!(entries.len(), 1);
            let menu = card_menu(PaneId(1), &vol("E:\\", VolumeKind::Removable), None);
            assert!(menu.iter().any(|e| matches!(e, Entry::Item(i) if i.icon == MenuIcon::Eject)));
        }
        let v = view(&vol("E:\\", VolumeKind::Removable));
        assert!(v.sections.iter().any(|s| s.table.is_some()));
        assert!(!v.loading);
        assert_eq!(b.eject(&m).unwrap_err().kind(), io::ErrorKind::ResourceBusy);
    }

    #[test]
    fn a_drive_past_the_time_limit_is_not_responding() {
        set_backend(Box::new(Fake));
        let v = vol("G:\\", VolumeKind::Fixed);
        STATE.with_borrow_mut(|s| {
            s.limit = Duration::from_secs(10);
            s.pending.insert(v.mount.clone(), Instant::now());
        });
        assert!(view(&v).loading, "still within the limit: reading");
        STATE.with_borrow_mut(|s| {
            s.pending.insert(v.mount.clone(), Instant::now() - Duration::from_secs(11));
        });
        let dv = view(&v);
        assert!(!dv.loading);
        assert_eq!(dv.status.as_deref(), Some(tr!("drives-not-responding").as_ref()));
        // The answer arrives late: the panel fills in.
        STATE.with_borrow_mut(|s| {
            s.pending.remove(&v.mount);
            s.details.insert(v.mount.clone(), (Instant::now(), Some(Arc::new(vec![demo_ata()]))));
        });
        assert!(view(&v).status.is_none());
    }

    #[test]
    fn the_watchdog_wakes_for_a_hung_query() {
        let (wake_tx, wake_rx) = crossbeam_channel::unbounded::<()>();
        let wake: crate::host::Wake = Arc::new(move || {
            let _ = wake_tx.send(());
        });
        let (release_tx, release_rx) = crossbeam_channel::bounded::<()>(1);
        assert!(spawn_watched("test-hung-drive", Duration::from_millis(50), wake, move || {
            let _ = release_rx.recv();
        }));
        // The job hangs: only the watchdog can wake the frontend.
        assert!(wake_rx.recv_timeout(Duration::from_secs(5)).is_ok());
        release_tx.send(()).unwrap();
        assert!(wake_rx.recv_timeout(Duration::from_secs(5)).is_ok(), "the job wakes once it answers");
    }
}
