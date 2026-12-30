//! Sensors (hwmon, thermal zones), GPUs (DRM sysfs, NVML) and batteries.

use std::collections::HashMap;
use std::fs;

use super::procs::EngineTotals;
use super::{nvml, read_text, read_trimmed};
use crate::sysmon::parse::hw as phw;
use crate::sysmon::parse::hw::smc::{self, Place};
use crate::sysmon::{BatteryRaw, GpuEngine, GpuRaw, SensorKind, SensorRaw};

/// Sensors and cards are listed again this often (in samples); values are read every time.
const RESCAN_TICKS: u64 = 60;

/// A sensor's fixed description; only `input` is read per sample.
struct SensorSpec {
    input: String,
    id: String,
    group: String,
    label: String,
    kind: SensorKind,
    place: Place,
    max: Option<f32>,
    critical: Option<f32>,
}

struct Card {
    id: String,
    device: String,
    name: String,
    vendor: String,
    hwmon: Option<String>,
    /// Intel clock files, whichever exists.
    clock_file: Option<String>,
    /// Apple's GPU: its driver has files of its own, and the SMC chip has the temperature.
    apple: bool,
}

pub(super) struct Hardware {
    tick: u64,
    specs: Vec<SensorSpec>,
    cards: Vec<Card>,
    /// `Some(None)`: tried, no NVML here.
    nvml: Option<Option<nvml::Nvml>>,
}

impl Hardware {
    pub(super) fn new() -> Self {
        Hardware { tick: 0, specs: Vec::new(), cards: Vec::new(), nvml: None }
    }

    fn nvml(&mut self) -> Option<&mut nvml::Nvml> {
        self.nvml.get_or_insert_with(nvml::Nvml::load).as_mut()
    }

    pub(super) fn nvml_process_usage(&mut self) -> HashMap<u32, nvml::ProcUse> {
        self.nvml().map(|n| n.process_usage()).unwrap_or_default()
    }

    /// The sensors, and how many details were left out because `all` is off.
    pub(super) fn sensors(&mut self, all: bool) -> (Vec<SensorRaw>, u32) {
        if self.tick.is_multiple_of(RESCAN_TICKS) {
            self.specs = scan_sensors();
            self.cards = scan_cards(std::mem::take(&mut self.cards));
        }
        self.tick = self.tick.wrapping_add(1);
        let (mut out, mut hidden) = (Vec::new(), 0);
        let mut blocks = smc::Blocks::default();
        for s in &self.specs {
            let detail = !matches!(s.place, Place::Shown(_));
            if detail && !all {
                hidden += 1;
                if s.place == Place::Raw {
                    continue;
                }
            }
            // Some chips answer with an error while asleep: no value, no record.
            let Some(value) = read_text(&s.input).and_then(|t| phw::hwmon_value(s.kind, &t)) else { continue };
            if let Place::Point(block) = &s.place {
                blocks.add(block, value);
            }
            if !detail || all {
                out.push(SensorRaw {
                    id: s.id.clone(),
                    group: s.group.clone(),
                    label: s.label.clone(),
                    kind: s.kind,
                    value,
                    max: s.max,
                    critical: s.critical,
                    average: None,
                    detail,
                });
            }
        }
        if self.specs.iter().any(|s| s.place != Place::Shown(None)) {
            out.extend(blocks.sensors());
            smc::sort(&mut out);
        }
        (out, hidden)
    }

    pub(super) fn gpus(&mut self, totals: &EngineTotals, sensors: &[SensorRaw]) -> Vec<GpuRaw> {
        let mut out = self.nvml().map(|n| n.gpus()).unwrap_or_default();
        let have_nvml = !out.is_empty();
        for card in &self.cards {
            // NVML already reported this adapter, and better.
            if have_nvml && card.vendor == "NVIDIA" {
                continue;
            }
            let mut g = read_card(card, totals);
            if card.apple {
                g.temperature_c = g.temperature_c.or_else(|| smc::gpu_temp(sensors));
            }
            out.push(g);
        }
        out
    }
}

fn read_num(path: &str) -> Option<u64> {
    read_trimmed(path)?.parse().ok()
}

fn read_card(card: &Card, totals: &EngineTotals) -> GpuRaw {
    let dev = &card.device;
    let mut engines: Vec<GpuEngine> = totals
        .iter()
        .filter(|((d, _), _)| *d == card.id)
        .map(|((_, e), pct)| GpuEngine { name: e.clone(), percent: pct.min(100.0) })
        .collect();
    engines.sort_by(|a, b| a.name.cmp(&b.name));
    let busy = read_num(&format!("{dev}/gpu_busy_percent")).map(|v| v.min(100) as f32);
    let percent = busy.or_else(|| engines.iter().map(|e| e.percent).reduce(f32::max));
    let mut g = GpuRaw {
        id: card.id.clone(),
        name: card.name.clone(),
        vendor: card.vendor.clone(),
        percent,
        engines,
        mem_used: read_num(&format!("{dev}/mem_info_vram_used")),
        mem_total: read_num(&format!("{dev}/mem_info_vram_total")),
        shared_used: read_num(&format!("{dev}/mem_info_gtt_used")),
        ..GpuRaw::default()
    };
    if let Some(h) = &card.hwmon {
        g.temperature_c =
            read_text(&format!("{h}/temp1_input")).and_then(|s| phw::hwmon_value(SensorKind::Temperature, &s));
        g.power_w = read_text(&format!("{h}/power1_input"))
            .or_else(|| read_text(&format!("{h}/power1_average")))
            .and_then(|s| phw::hwmon_value(SensorKind::Power, &s));
        g.fan_rpm = read_num(&format!("{h}/fan1_input")).map(|v| v as u32);
        // hwmon reports these in hertz.
        g.clock_mhz = read_num(&format!("{h}/freq1_input")).map(|v| (v / 1_000_000) as u32);
        g.mem_clock_mhz = read_num(&format!("{h}/freq2_input")).map(|v| (v / 1_000_000) as u32);
    }
    if g.clock_mhz.is_none() {
        g.clock_mhz = card.clock_file.as_ref().and_then(|f| read_num(f)).map(|v| v as u32);
    }
    if card.apple {
        // The load in `agx_stats` stays 0 on a working GPU, so the clients' engines give it.
        g.clock_mhz = g.clock_mhz.or_else(|| {
            let hz = phw::stat_value(&read_text(&format!("{dev}/agx_stats"))?, "achieved_frequency_hz")?;
            Some((hz / 1_000_000) as u32)
        });
        // Unified memory: what programs hold, of the most the driver lets the GPU have.
        if let Some(t) = read_text(&format!("{dev}/gpu_memory")) {
            g.mem_used = g.mem_used.or_else(|| phw::stat_value(&t, "user_committed"));
            g.mem_total = g.mem_total.or_else(|| phw::stat_value(&t, "limit"));
        }
    }
    g
}

fn dir_names(dir: &str) -> Vec<String> {
    let Ok(rd) = fs::read_dir(dir) else { return Vec::new() };
    let mut v: Vec<String> = rd.flatten().filter_map(|e| e.file_name().into_string().ok()).collect();
    v.sort();
    v
}

fn link_name(path: &str) -> Option<String> {
    Some(fs::read_link(path).ok()?.file_name()?.to_string_lossy().into_owned())
}

fn scan_sensors() -> Vec<SensorSpec> {
    let mut out = Vec::new();
    let chips: Vec<(String, String)> = dir_names("/sys/class/hwmon")
        .into_iter()
        .map(|d| {
            let dir = format!("/sys/class/hwmon/{d}");
            let chip = read_trimmed(&format!("{dir}/name")).unwrap_or_else(|| d.clone());
            (dir, chip)
        })
        .collect();
    let apple = chips.iter().any(|(_, c)| smc::is_chip(c));
    for (dir, chip) in &chips {
        let device = link_name(&format!("{dir}/device")).unwrap_or_default();
        // Two drives of one kind print identical labels: name the device then.
        let twins = chips.iter().filter(|(_, c)| c == chip).count() > 1;
        let names = dir_names(dir);
        for ch in phw::hwmon_channels(names.iter().map(String::as_str)) {
            let extra = |suffix: &str| {
                read_text(&format!("{dir}/{}_{suffix}", ch.prefix))
                    .and_then(|s| phw::hwmon_value(ch.kind, &s))
                    .filter(|v| *v > 0.0)
            };
            let base = read_trimmed(&format!("{dir}/{}_label", ch.prefix)).unwrap_or_else(|| ch.prefix.clone());
            let place = if smc::is_chip(chip) { smc::place(ch.kind, &base) } else { Place::Shown(None) };
            out.push(SensorSpec {
                input: format!("{dir}/{}", ch.input),
                id: format!("hwmon:{chip}:{device}:{}", ch.prefix),
                group: match &place {
                    Place::Shown(g) => g.map_or_else(|| chip.clone(), str::to_owned),
                    p => smc::detail_group(ch.kind, p),
                },
                label: if twins && !device.is_empty() { format!("{base} ({device})") } else { base },
                kind: ch.kind,
                place,
                max: extra("max"),
                critical: extra("crit"),
            });
        }
    }
    for zone in dir_names("/sys/class/thermal") {
        if !zone.starts_with("thermal_zone") {
            continue;
        }
        let dir = format!("/sys/class/thermal/{zone}");
        let name = read_trimmed(&format!("{dir}/type")).unwrap_or_else(|| "thermal".to_owned());
        let id = format!("thermal:{zone}");
        // Beside the SMC chip the zones only repeat its CPU, GPU and battery temperatures.
        let (group, label, place) =
            if apple { (smc::THERMAL_ZONES.to_owned(), name, Place::Raw) } else { (name, zone, Place::Shown(None)) };
        out.push(SensorSpec {
            input: format!("{dir}/temp"),
            id,
            group,
            label,
            kind: SensorKind::Temperature,
            place,
            max: None,
            critical: None,
        });
    }
    out
}

/// The card whose device has this DRM node (`renderD128` → `card0`); the node when unknown.
pub(super) fn card_of_node(node: &str) -> String {
    dir_names(&format!("/sys/class/drm/{node}/device/drm"))
        .into_iter()
        .find(|n| phw::is_drm_card(n))
        .unwrap_or_else(|| node.to_owned())
}

fn scan_cards(old: Vec<Card>) -> Vec<Card> {
    let mut names: HashMap<String, String> = old.into_iter().map(|c| (c.id, c.name)).collect();
    let mut out = Vec::new();
    let mut display_only = Vec::new();
    for card in dir_names("/sys/class/drm") {
        if !phw::is_drm_card(&card) {
            continue;
        }
        let base = format!("/sys/class/drm/{card}");
        let device = format!("{base}/device");
        let Some(uevent) = read_text(&format!("{device}/uevent")) else { continue };
        let driver = phw::uevent_value(&uevent, "DRIVER").unwrap_or("").to_owned();
        // Software-only DRM devices are no GPU a person would want to monitor.
        if matches!(driver.as_str(), "vgem" | "vkms" | "faux_driver") {
            continue;
        }
        let pdev = phw::uevent_value(&uevent, "PCI_SLOT_NAME").map(str::to_owned);
        let pci_id = phw::uevent_value(&uevent, "PCI_ID");
        let vendor_id = pci_id.and_then(|p| p.split(':').next()).map(str::to_ascii_lowercase);
        let device_id = pci_id.and_then(|p| p.split(':').nth(1)).map(str::to_ascii_lowercase);
        let apple = phw::uevent_value(&uevent, "OF_COMPATIBLE_0").is_some_and(|c| c.starts_with("apple,agx"));
        let vendor = match &vendor_id {
            Some(v) => phw::pci_vendor_name(v).to_owned(),
            None if apple => "Apple".to_owned(),
            None => String::new(),
        };
        let id = pdev.clone().unwrap_or_else(|| card.clone());
        let name = names.remove(&id).unwrap_or_else(|| {
            read_trimmed(&format!("{device}/product_name"))
                .or_else(|| pci_name(vendor_id.as_deref()?, device_id.as_deref()?))
                // The GPU is part of the chip and goes by its name.
                .or_else(|| apple.then(|| phw::apple_chip(&read_text("/proc/device-tree/model")?))?)
                .unwrap_or_else(|| if vendor.is_empty() { driver.clone() } else { format!("{vendor} {driver}") })
        });
        let hwmon = dir_names(&format!("{device}/hwmon")).into_iter().next().map(|h| format!("{device}/hwmon/{h}"));
        let clock_file = [
            format!("{base}/gt_cur_freq_mhz"),
            format!("{base}/gt/gt0/rps_cur_freq_mhz"),
            format!("{device}/tile0/gt0/freq0/act_freq"),
        ]
        .into_iter()
        .find(|p| std::path::Path::new(p).exists());
        // Beside a GPU, systems on a chip have a display controller as a card of its own: it
        // only shows pictures, draws nothing and has no figures.
        let draws = pdev.is_some() || dir_names(&format!("{device}/drm")).iter().any(|n| n.starts_with("renderD"));
        let card = Card { id, device, name, vendor, hwmon, clock_file, apple };
        if draws { &mut out } else { &mut display_only }.push(card);
    }
    if out.is_empty() { display_only } else { out }
}

fn pci_name(vendor: &str, device: &str) -> Option<String> {
    let text = ["/usr/share/hwdata/pci.ids", "/usr/share/misc/pci.ids"].iter().find_map(|p| read_text(p))?;
    phw::pci_ids_lookup(&text, vendor, device)
}

pub(super) fn batteries() -> Vec<BatteryRaw> {
    let names = dir_names("/sys/class/power_supply");
    let events: Vec<(String, String)> = names
        .into_iter()
        .filter_map(|n| {
            let t = read_text(&format!("/sys/class/power_supply/{n}/uevent"))?;
            Some((n, t))
        })
        .collect();
    let on_ac = events.iter().any(|(_, t)| phw::uevent_is_mains_online(t));
    events.iter().filter_map(|(n, t)| phw::parse_battery_uevent(n, t, on_ac)).collect()
}
