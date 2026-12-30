//! GPS tracks and maps in the Scene2D family: GPX 1.0 / 1.1, KML (and zipped KMZ) and
//! GeoJSON, drawn by the CAD painters.
//!
//! Every parser fills one intermediate [`Doc`] (layers, lines with their segments, areas,
//! marks, all in degrees); [`build`] then projects it onto a local plane in metres
//! (equirectangular, scaled at the centre latitude; Y up, so the drawing reads like a map)
//! and adds the [`GeoInfo`] the painters need for the latitude / longitude readout, the
//! scale bar, the start / end markers and the elevation profile. Track statistics
//! (haversine distance, elevation gain / loss, times and speeds) go into the facts.
//!
//! Untrusted input: points count against `[viewers] max_entities` (the rest is dropped with
//! a warning), XML / JSON nesting against `max_depth`, a KMZ entry is read through the file
//! cap, names are cleaned of control and bidi characters and shortened, and coordinates
//! outside the globe are skipped.

use std::collections::HashMap;
use std::io::Read;

use quick_xml::XmlVersion;
use quick_xml::events::{BytesStart, Event};

use super::{Entity, INK, Layer, Rgba, Scene2D, Shape, SpatialIndex};
use crate::formats::{Caps, Format, Input, LoadCtl, LoadError};

/// Mean Earth radius (IUGG), metres.
pub const EARTH_RADIUS_M: f64 = 6_371_008.8;
/// Slower than this (m/s) between two fixes counts as standing still.
const MOVING_MPS: f64 = 0.5;
/// The window over which the maximum speed is measured (single-fix jumps are GPS noise).
const SPEED_WINDOW_S: f64 = 5.0;
/// Most characters of a name.
const MAX_NAME: usize = 200;
/// Most layers (folders, tracks); the rest share the last one.
const MAX_LAYERS: usize = 4096;
/// Most points of one elevation profile (longer tracks are thinned evenly).
const MAX_PROFILE: usize = 50_000;
/// Cancellation check interval (XML events, JSON values).
const CHECK_EVERY: u64 = 4096;
/// Tracks listed one by one in the facts.
const FACT_TRACKS: usize = 12;
/// KMZ entries looked at for the document.
const KMZ_MAX_ENTRIES: usize = 65_536;
/// Colours of lines without their own (orange, blue, green, purple, teal, magenta, amber).
const LINE_COLORS: [Rgba; 7] = [
    [0xF0, 0x6A, 0x1E, 0xFF],
    [0x2F, 0x86, 0xE8, 0xFF],
    [0x3B, 0xA5, 0x5C, 0xFF],
    [0x9B, 0x5D, 0xE5, 0xFF],
    [0x12, 0xA8, 0xB8, 0xFF],
    [0xE0, 0x3E, 0x8C, 0xFF],
    [0xE0, 0xA0, 0x10, 0xFF],
];
/// Waypoints and placemark points.
pub const WAYPOINT_COLOR: Rgba = [0xE5, 0x48, 0x3B, 0xFF];
/// Track line weight (mm; about 2 points on screen).
const TRACK_WEIGHT_MM: f32 = 0.5;
const OUTLINE_WEIGHT_MM: f32 = 0.3;

// ---------------------------------------------------------------------------------------
// The model's geographic part.

/// What a geographic scene adds to [`Scene2D`]: the projection and the tracks' profiles.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GeoInfo {
    /// Projection centre, degrees.
    pub lat0: f64,
    pub lon0: f64,
    /// Lines with their statistics (GPX tracks and routes, KML / GeoJSON line strings).
    pub tracks: Vec<GeoTrack>,
    pub waypoints: Vec<Waypoint>,
    /// `[[min_lat, min_lon], [max_lat, max_lon]]`.
    pub bounds_deg: [[f64; 2]; 2],
}

impl GeoInfo {
    /// Metres east / north of the centre per degree of longitude / latitude.
    fn k(&self) -> [f64; 2] {
        let r = EARTH_RADIUS_M * std::f64::consts::PI / 180.0;
        [r * self.lat0.to_radians().cos().max(0.01), r]
    }

    /// `(lat, lon)` → scene metres.
    pub fn project(&self, lat: f64, lon: f64) -> [f64; 2] {
        let k = self.k();
        [(lon - self.lon0) * k[0], (lat - self.lat0) * k[1]]
    }

    /// Scene metres → `(lat, lon)`.
    pub fn unproject(&self, p: [f64; 2]) -> (f64, f64) {
        let k = self.k();
        (self.lat0 + p[1] / k[1], self.lon0 + p[0] / k[0])
    }

    /// The tracks that have an elevation profile.
    pub fn profiled(&self) -> Vec<&GeoTrack> {
        self.tracks.iter().filter(|t| t.profile.len() >= 2).collect()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TrackKind {
    /// A recorded GPX track / KML `gx:Track`.
    #[default]
    Track,
    /// A planned GPX route.
    Route,
    /// A line string (KML, GeoJSON).
    Path,
}

/// One line with its statistics.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GeoTrack {
    pub name: String,
    pub layer: u32,
    pub kind: TrackKind,
    pub stats: TrackStats,
    /// Elevation along the way (points with an elevation only).
    pub profile: Vec<ProfilePoint>,
    /// First and last point, scene metres.
    pub start: [f64; 2],
    pub end: [f64; 2],
}

/// One profile sample: distance from the start (m), elevation (m), position (scene m).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ProfilePoint {
    pub d: f64,
    pub ele: f64,
    pub at: [f64; 2],
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Waypoint {
    pub name: String,
    pub layer: u32,
    pub at: [f64; 2],
}

/// Distance, elevation and time figures of one line (or of all of them).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TrackStats {
    pub points: u64,
    /// Metres along the segments (gaps between segments are not counted).
    pub distance_m: f64,
    pub gain_m: f64,
    pub loss_m: f64,
    pub min_ele: Option<f64>,
    pub max_ele: Option<f64>,
    /// First and last fix, Unix milliseconds.
    pub start_ms: Option<i64>,
    pub end_ms: Option<i64>,
    /// Seconds spent faster than 0.5 m/s.
    pub moving_s: f64,
    /// Fastest speed over a few seconds, m/s.
    pub max_speed: Option<f64>,
}

impl TrackStats {
    pub fn duration_s(&self) -> Option<f64> {
        match (self.start_ms, self.end_ms) {
            (Some(a), Some(b)) if b > a => Some((b - a) as f64 / 1000.0),
            _ => None,
        }
    }

    /// Distance over elapsed time, m/s.
    pub fn avg_speed(&self) -> Option<f64> {
        self.duration_s().map(|d| self.distance_m / d)
    }

    /// Distance over moving time, m/s.
    pub fn moving_speed(&self) -> Option<f64> {
        (self.moving_s > 0.0).then_some(self.distance_m / self.moving_s)
    }

    /// Add `o`'s figures (totals of several lines).
    pub fn merge(&mut self, o: &TrackStats) {
        self.points += o.points;
        self.distance_m += o.distance_m;
        self.gain_m += o.gain_m;
        self.loss_m += o.loss_m;
        self.moving_s += o.moving_s;
        let mn = |a: Option<f64>, b: Option<f64>| match (a, b) {
            (Some(x), Some(y)) => Some(x.min(y)),
            (x, y) => x.or(y),
        };
        let mx = |a: Option<f64>, b: Option<f64>| match (a, b) {
            (Some(x), Some(y)) => Some(x.max(y)),
            (x, y) => x.or(y),
        };
        self.min_ele = mn(self.min_ele, o.min_ele);
        self.max_ele = mx(self.max_ele, o.max_ele);
        self.max_speed = mx(self.max_speed, o.max_speed);
        self.start_ms = match (self.start_ms, o.start_ms) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        self.end_ms = match (self.end_ms, o.end_ms) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        };
    }
}

/// One fix in degrees.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Pt {
    pub lat: f64,
    pub lon: f64,
    pub ele: Option<f64>,
    /// Unix milliseconds.
    pub time: Option<i64>,
}

/// Great-circle distance in metres between two points (degrees).
pub fn haversine(lat1: f64, lon1: f64, lat2: f64, lon2: f64) -> f64 {
    let (p1, p2) = (lat1.to_radians(), lat2.to_radians());
    let dp = p2 - p1;
    let dl = (lon2 - lon1).to_radians();
    let a = (dp / 2.0).sin().powi(2) + p1.cos() * p2.cos() * (dl / 2.0).sin().powi(2);
    2.0 * EARTH_RADIUS_M * a.sqrt().clamp(0.0, 1.0).asin()
}

fn dist(a: &Pt, b: &Pt) -> f64 {
    haversine(a.lat, a.lon, b.lat, b.lon)
}

/// Statistics of a line made of `segs`.
pub fn track_stats(segs: &[Vec<Pt>]) -> TrackStats {
    let mut s = TrackStats::default();
    for seg in segs {
        s.points += seg.len() as u64;
        let mut acc = 0.0;
        // (time in seconds, distance so far) of the timed fixes: the speed window.
        let mut timed: Vec<(f64, f64)> = Vec::new();
        for (i, p) in seg.iter().enumerate() {
            if i > 0 {
                let q = &seg[i - 1];
                let d = dist(q, p);
                acc += d;
                if let (Some(a), Some(b)) = (q.ele, p.ele) {
                    let dz = b - a;
                    if dz > 0.0 {
                        s.gain_m += dz;
                    } else {
                        s.loss_m -= dz;
                    }
                }
                if let (Some(ta), Some(tb)) = (q.time, p.time) {
                    let dt = (tb - ta) as f64 / 1000.0;
                    if dt > 0.0 && d / dt >= MOVING_MPS {
                        s.moving_s += dt;
                    }
                }
            }
            if let Some(e) = p.ele {
                s.min_ele = Some(s.min_ele.map_or(e, |m| m.min(e)));
                s.max_ele = Some(s.max_ele.map_or(e, |m| m.max(e)));
            }
            if let Some(t) = p.time {
                s.start_ms = Some(s.start_ms.map_or(t, |m| m.min(t)));
                s.end_ms = Some(s.end_ms.map_or(t, |m| m.max(t)));
                timed.push((t as f64 / 1000.0, acc));
            }
        }
        s.distance_m += acc;
        let mut j = 0;
        for i in 0..timed.len() {
            j = j.max(i + 1);
            while j < timed.len() && timed[j].0 - timed[i].0 < SPEED_WINDOW_S {
                j += 1;
            }
            if j >= timed.len() {
                break;
            }
            let dt = timed[j].0 - timed[i].0;
            if dt > 0.0 && dt <= 3600.0 {
                let v = (timed[j].1 - timed[i].1) / dt;
                s.max_speed = Some(s.max_speed.map_or(v, |m: f64| m.max(v)));
            }
        }
    }
    s
}

// ---------------------------------------------------------------------------------------
// Number formatting (locale-neutral figures; the labels are localized).

/// `850 m`, `12.35 km`.
pub fn fmt_distance(m: f64) -> String {
    if !m.is_finite() {
        return "–".into();
    }
    if m.abs() < 1000.0 {
        format!("{m:.0} m")
    } else if m.abs() < 100_000.0 {
        format!("{:.2} km", m / 1000.0)
    } else {
        format!("{:.0} km", m / 1000.0)
    }
}

/// `845 m`.
pub fn fmt_ele(m: f64) -> String {
    format!("{m:.0} m")
}

/// `2:05:09` (or `5:09`).
pub fn fmt_duration(s: f64) -> String {
    let t = s.max(0.0).round() as u64;
    let (h, m, sec) = (t / 3600, t / 60 % 60, t % 60);
    if h > 0 { format!("{h}:{m:02}:{sec:02}") } else { format!("{m}:{sec:02}") }
}

/// `12.3 km/h`.
pub fn fmt_speed(mps: f64) -> String {
    format!("{:.1} km/h", mps * 3.6)
}

/// `41.01234° N, 28.97654° E`.
pub fn fmt_latlon(lat: f64, lon: f64) -> String {
    let ns = if lat < 0.0 { 'S' } else { 'N' };
    let ew = if lon < 0.0 { 'W' } else { 'E' };
    format!("{:.5}° {ns}, {:.5}° {ew}", lat.abs(), lon.abs())
}

/// `2024-05-01 08:00:00 UTC`.
pub fn fmt_time(ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(ms)
        .map_or_else(|| "–".into(), |t| t.format("%Y-%m-%d %H:%M:%S UTC").to_string())
}

/// An ISO 8601 / RFC 3339 time (a missing zone reads as UTC) → Unix milliseconds.
pub fn parse_time(s: &str) -> Option<i64> {
    let s = s.trim();
    if s.is_empty() || s.len() > 64 {
        return None;
    }
    if let Ok(t) = chrono::DateTime::parse_from_rfc3339(s) {
        return Some(t.timestamp_millis());
    }
    let s = s.trim_end_matches('Z');
    for f in ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%d %H:%M:%S%.f", "%Y-%m-%dT%H:%M"] {
        if let Ok(t) = chrono::NaiveDateTime::parse_from_str(s, f) {
            return Some(t.and_utc().timestamp_millis());
        }
    }
    chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d")
        .ok()
        .and_then(|d| d.and_hms_opt(0, 0, 0))
        .map(|t| t.and_utc().timestamp_millis())
}

// ---------------------------------------------------------------------------------------
// The intermediate document.

struct Line {
    layer: u32,
    name: String,
    kind: TrackKind,
    segs: Vec<Vec<Pt>>,
    color: Option<Rgba>,
}

struct Area {
    layer: u32,
    rings: Vec<Vec<Pt>>,
    line: Option<Rgba>,
    fill: Option<Rgba>,
}

struct Mark {
    layer: u32,
    name: String,
    pt: Pt,
}

/// What a parser read, in degrees.
struct Doc<'c> {
    caps: &'c Caps,
    layers: Vec<String>,
    layer_ix: HashMap<String, u32>,
    lines: Vec<Line>,
    areas: Vec<Area>,
    marks: Vec<Mark>,
    title: Option<String>,
    creator: Option<String>,
    /// Points kept so far (against `max_entities`).
    points: u64,
    truncated: bool,
    /// Coordinates outside the globe or not numbers.
    bad: u64,
    damaged: bool,
}

impl<'c> Doc<'c> {
    fn new(caps: &'c Caps) -> Self {
        Doc {
            caps,
            layers: Vec::new(),
            layer_ix: HashMap::new(),
            lines: Vec::new(),
            areas: Vec::new(),
            marks: Vec::new(),
            title: None,
            creator: None,
            points: 0,
            truncated: false,
            bad: 0,
            damaged: false,
        }
    }

    /// The layer called `name` (made on first use).
    fn layer(&mut self, name: &str) -> u32 {
        if let Some(&i) = self.layer_ix.get(name) {
            return i;
        }
        if self.layers.len() >= MAX_LAYERS {
            return (self.layers.len() - 1) as u32;
        }
        let i = self.layers.len() as u32;
        self.layers.push(name.to_string());
        self.layer_ix.insert(name.to_string(), i);
        i
    }

    /// Room for one more point (counts it).
    fn take_point(&mut self) -> bool {
        if self.points >= self.caps.max_entities {
            self.truncated = true;
            return false;
        }
        self.points += 1;
        true
    }

    /// A checked point (`None`: off the globe, or over the cap).
    fn point(&mut self, lat: f64, lon: f64, ele: Option<f64>, time: Option<i64>) -> Option<Pt> {
        if !(lat.is_finite() && lon.is_finite() && lat.abs() <= 90.0 && lon.abs() <= 180.0) {
            self.bad += 1;
            return None;
        }
        if !self.take_point() {
            return None;
        }
        let ele = ele.filter(|e| e.is_finite() && e.abs() < 100_000.0);
        Some(Pt { lat, lon, ele, time })
    }
}

/// Control and bidi-override characters removed, line breaks folded, length capped.
fn name(s: &str) -> String {
    let s: String = s
        .chars()
        .map(|c| if c == '\n' || c == '\r' || c == '\t' { ' ' } else { c })
        .filter(|&c| !(c.is_control() || matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')))
        .take(MAX_NAME)
        .collect();
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn non_empty(s: String) -> Option<String> {
    (!s.is_empty()).then_some(s)
}

// ---------------------------------------------------------------------------------------
// Entry point.

/// Parse `input` as GPX, KML, KMZ or GeoJSON.
pub fn load(format: Format, input: Input<'_>, caps: &Caps, ctl: &LoadCtl<'_>) -> Result<Scene2D, LoadError> {
    let data = input.read_capped(caps.max_file_bytes)?;
    let mut doc = Doc::new(caps);
    match format {
        Format::Gpx => gpx(&data, &mut doc, ctl)?,
        Format::Kml => kml(&data, &mut doc, ctl)?,
        Format::Kmz => {
            let kml_bytes = kmz_document(&data, caps)?;
            kml(&kml_bytes, &mut doc, ctl)?
        }
        Format::GeoJson => geojson(&data, &mut doc, ctl)?,
        other => return Err(LoadError::Unsupported(other)),
    }
    build(format, doc, ctl)
}

// ---------------------------------------------------------------------------------------
// XML driver.

fn local(name: &str) -> &str {
    name.rsplit_once(':').map_or(name, |(_, l)| l)
}

fn attr(e: &BytesStart<'_>, key: &str) -> Option<String> {
    e.attributes().with_checks(false).flatten().find(|a| local(a.key.as_ref()) == key).map(|a| {
        a.normalized_value(XmlVersion::Implicit1_0).map(|v| v.into_owned()).unwrap_or_else(|_| a.value.to_string())
    })
}

/// Element callbacks: `parents` is the open elements above (the element itself excluded).
trait Sink {
    fn start(&mut self, doc: &mut Doc<'_>, tag: &str, e: &BytesStart<'_>, parents: &[String]);
    fn end(&mut self, doc: &mut Doc<'_>, tag: &str, text: &str, parents: &[String]);
}

/// Stream `data` into `sink`; `root` is the required root element. XML errors after the
/// root mark the document damaged and keep what was read.
fn drive(data: &[u8], root: &str, doc: &mut Doc<'_>, ctl: &LoadCtl<'_>, sink: &mut impl Sink) -> Result<(), LoadError> {
    let mut xml = quick_xml::Reader::from_reader(data);
    {
        let c = xml.config_mut();
        c.check_end_names = false;
        c.trim_text(false);
    }
    let max_depth = doc.caps.max_depth as usize;
    let mut stack: Vec<String> = Vec::new();
    let mut text = String::new();
    let mut seen_root = false;
    let mut events = 0u64;
    let mut buf = Vec::new();
    loop {
        buf.clear();
        events += 1;
        if events.is_multiple_of(CHECK_EVERY) {
            ctl.check()?;
        }
        let ev = match xml.read_event_into(&mut buf) {
            Ok(ev) => ev,
            Err(_) => {
                if !seen_root {
                    return Err(LoadError::Malformed(tr!("viewer-geo-not-xml", root = root).to_string()));
                }
                doc.damaged = true;
                break;
            }
        };
        match ev {
            Event::Eof => break,
            Event::Start(ref e) | Event::Empty(ref e) => {
                let tag = local(e.name().as_ref()).to_string();
                if !seen_root {
                    if !tag.eq_ignore_ascii_case(root) {
                        return Err(LoadError::Malformed(tr!("viewer-geo-not-xml", root = root).to_string()));
                    }
                    seen_root = true;
                }
                if stack.len() >= max_depth {
                    return Err(LoadError::Limit { key: "viewers.max_depth" });
                }
                text.clear();
                sink.start(doc, &tag, e, &stack);
                if matches!(ev, Event::Empty(_)) {
                    sink.end(doc, &tag, "", &stack);
                } else {
                    stack.push(tag);
                }
            }
            Event::End(_) => {
                if let Some(tag) = stack.pop() {
                    sink.end(doc, &tag, &text, &stack);
                }
                text.clear();
            }
            Event::Text(t) => text.push_str(&t.xml10_content()),
            Event::CData(t) => text.push_str(&t.xml10_content()),
            Event::GeneralRef(g) => {
                if let Ok(Some(ch)) = g.resolve_char_ref() {
                    text.push(ch);
                } else {
                    text.push_str(match &*g {
                        "amp" => "&",
                        "lt" => "<",
                        "gt" => ">",
                        "quot" => "\"",
                        "apos" => "'",
                        _ => "",
                    });
                }
            }
            _ => {}
        }
    }
    if !seen_root {
        return Err(LoadError::Malformed(tr!("viewer-geo-not-xml", root = root).to_string()));
    }
    Ok(())
}

fn num(s: &str) -> Option<f64> {
    s.trim().parse::<f64>().ok().filter(|v| v.is_finite())
}

// ---------------------------------------------------------------------------------------
// GPX.

#[derive(Default)]
struct GpxPoint {
    lat: f64,
    lon: f64,
    ele: Option<f64>,
    time: Option<i64>,
    name: String,
}

#[derive(Default)]
struct Gpx {
    pt: Option<GpxPoint>,
    /// The open track / route: name, segments.
    line: Option<(String, Vec<Vec<Pt>>)>,
    tracks: usize,
    routes: usize,
}

impl Sink for Gpx {
    fn start(&mut self, doc: &mut Doc<'_>, tag: &str, e: &BytesStart<'_>, _parents: &[String]) {
        match tag {
            "gpx" => doc.creator = attr(e, "creator").map(|c| name(&c)).and_then(non_empty),
            "wpt" | "rtept" | "trkpt" => {
                let lat = attr(e, "lat").and_then(|v| num(&v)).unwrap_or(f64::NAN);
                let lon = attr(e, "lon").and_then(|v| num(&v)).unwrap_or(f64::NAN);
                self.pt = Some(GpxPoint { lat, lon, ..Default::default() });
            }
            "trk" | "rte" => self.line = Some((String::new(), vec![Vec::new()])),
            "trkseg" => {
                if let Some((_, segs)) = &mut self.line
                    && segs.last().is_some_and(|s| !s.is_empty())
                {
                    segs.push(Vec::new());
                }
            }
            _ => {}
        }
    }

    fn end(&mut self, doc: &mut Doc<'_>, tag: &str, text: &str, parents: &[String]) {
        let parent = parents.last().map(String::as_str).unwrap_or("");
        match tag {
            "name" => {
                if let Some(p) = &mut self.pt {
                    p.name = name(text);
                } else if matches!(parent, "trk" | "rte") {
                    if let Some((n, _)) = &mut self.line {
                        *n = name(text);
                    }
                } else if matches!(parent, "gpx" | "metadata") && doc.title.is_none() {
                    doc.title = non_empty(name(text));
                }
            }
            "ele" => {
                if let Some(p) = &mut self.pt {
                    p.ele = num(text);
                }
            }
            "time" => {
                if let Some(p) = &mut self.pt {
                    p.time = parse_time(text);
                }
            }
            "wpt" => {
                if let Some(p) = self.pt.take()
                    && let Some(pt) = doc.point(p.lat, p.lon, p.ele, p.time)
                {
                    let layer = doc.layer(tr!("viewer-geo-layer-waypoints"));
                    doc.marks.push(Mark { layer, name: p.name, pt });
                }
            }
            "rtept" | "trkpt" => {
                if let Some(p) = self.pt.take()
                    && let Some(pt) = doc.point(p.lat, p.lon, p.ele, p.time)
                    && let Some((_, segs)) = &mut self.line
                    && let Some(s) = segs.last_mut()
                {
                    s.push(pt);
                }
            }
            "trk" | "rte" => {
                if let Some((n, mut segs)) = self.line.take() {
                    segs.retain(|s| !s.is_empty());
                    let (kind, n) = if tag == "trk" {
                        self.tracks += 1;
                        (
                            TrackKind::Track,
                            non_empty(n)
                                .unwrap_or_else(|| tr!("viewer-geo-track-n", n = self.tracks as u64).to_string()),
                        )
                    } else {
                        self.routes += 1;
                        (
                            TrackKind::Route,
                            non_empty(n)
                                .unwrap_or_else(|| tr!("viewer-geo-route-n", n = self.routes as u64).to_string()),
                        )
                    };
                    if !segs.is_empty() {
                        let layer = doc.layer(&n);
                        doc.lines.push(Line { layer, name: n, kind, segs, color: None });
                    }
                }
            }
            _ => {}
        }
    }
}

fn gpx(data: &[u8], doc: &mut Doc<'_>, ctl: &LoadCtl<'_>) -> Result<(), LoadError> {
    drive(data, "gpx", doc, ctl, &mut Gpx::default())
}

// ---------------------------------------------------------------------------------------
// KML.

enum KGeom {
    Point(Pt),
    Line(Vec<Pt>, TrackKind),
    Polygon(Vec<Vec<Pt>>),
}

/// A KML style's line and polygon colours.
type StyleColors = (Option<Rgba>, Option<Rgba>);

#[derive(Default)]
struct Placemark {
    name: String,
    style_url: Option<String>,
    style: StyleColors,
    geoms: Vec<KGeom>,
    /// The open polygon's rings.
    rings: Option<Vec<Vec<Pt>>>,
}

#[derive(Default)]
struct Kml {
    /// Open folders' names.
    folders: Vec<Option<String>>,
    doc_name: Option<String>,
    pm: Option<Placemark>,
    /// The open `<Style>`: its id and colours (line, polygon).
    style: Option<(Option<String>, StyleColors)>,
    styles: HashMap<String, StyleColors>,
    /// StyleMap id → the "normal" style url.
    maps: HashMap<String, String>,
    map_id: Option<String>,
    pair: (Option<String>, Option<String>),
    when: Vec<Option<i64>>,
    coords: Vec<Pt>,
    /// Placemarks waiting for their style (resolved at the end): line index → style url.
    pending: Vec<(PendingKind, usize, String)>,
}

#[derive(Clone, Copy)]
enum PendingKind {
    Line,
    Area,
}

/// KML `aabbggrr` → RGBA.
fn kml_color(s: &str) -> Option<Rgba> {
    let s = s.trim().trim_start_matches('#');
    if s.len() != 8 || !s.is_ascii() {
        return None;
    }
    let b = |i: usize| u8::from_str_radix(&s[i..i + 2], 16).ok();
    Some([b(6)?, b(4)?, b(2)?, b(0)?])
}

/// `lon,lat[,alt]` tuples separated by white space (spaces after commas tolerated).
fn kml_coords(text: &str, doc: &mut Doc<'_>) -> Vec<Pt> {
    let mut out = Vec::new();
    let mut tuple = String::new();
    let flush = |tuple: &mut String, out: &mut Vec<Pt>, doc: &mut Doc<'_>| {
        if tuple.is_empty() {
            return;
        }
        let mut it = tuple.split(',').map(num);
        let (lon, lat, alt) = (it.next().flatten(), it.next().flatten(), it.next().flatten());
        match (lat, lon) {
            (Some(lat), Some(lon)) => {
                if let Some(p) = doc.point(lat, lon, alt, None) {
                    out.push(p);
                }
            }
            _ => doc.bad += 1,
        }
        tuple.clear();
    };
    for tok in text.split_whitespace() {
        let joins = tuple.ends_with(',') || tok.starts_with(',');
        if !joins {
            flush(&mut tuple, &mut out, doc);
        }
        tuple.push_str(tok);
    }
    flush(&mut tuple, &mut out, doc);
    out
}

/// Altitudes that are all zero (clamped to the ground) are no elevation.
fn drop_flat(pts: &mut [Pt]) {
    if pts.iter().all(|p| p.ele.is_none_or(|e| e == 0.0)) {
        pts.iter_mut().for_each(|p| p.ele = None);
    }
}

impl Kml {
    fn layer_name(&self) -> String {
        let path: Vec<&str> = self.folders.iter().flatten().map(String::as_str).filter(|s| !s.is_empty()).collect();
        if !path.is_empty() {
            return path.join(" / ");
        }
        self.doc_name.clone().unwrap_or_else(|| tr!("viewer-geo-layer-placemarks").to_string())
    }
}

impl Sink for Kml {
    fn start(&mut self, _doc: &mut Doc<'_>, tag: &str, e: &BytesStart<'_>, _parents: &[String]) {
        match tag {
            "Folder" => self.folders.push(None),
            "Placemark" => self.pm = Some(Placemark::default()),
            "Polygon" => {
                if let Some(pm) = &mut self.pm {
                    pm.rings = Some(Vec::new());
                }
            }
            "Style" => self.style = Some((attr(e, "id"), (None, None))),
            "StyleMap" => self.map_id = attr(e, "id"),
            "Pair" => self.pair = (None, None),
            "Track" => {
                self.when.clear();
                self.coords.clear();
            }
            _ => {}
        }
    }

    fn end(&mut self, doc: &mut Doc<'_>, tag: &str, text: &str, parents: &[String]) {
        let parent = parents.last().map(String::as_str).unwrap_or("");
        match tag {
            "name" => match parent {
                "Placemark" => {
                    if let Some(pm) = &mut self.pm {
                        pm.name = name(text);
                    }
                }
                "Folder" => {
                    if let Some(f) = self.folders.last_mut()
                        && f.is_none()
                    {
                        *f = Some(name(text));
                    }
                }
                "Document" if self.doc_name.is_none() => {
                    self.doc_name = non_empty(name(text));
                    if doc.title.is_none() {
                        doc.title = self.doc_name.clone();
                    }
                }
                _ => {}
            },
            "coordinates" => {
                if self.pm.is_none() {
                    return;
                }
                let mut pts = kml_coords(text, doc);
                drop_flat(&mut pts);
                let Some(pm) = &mut self.pm else { return };
                match parent {
                    "Point" => {
                        if let Some(p) = pts.first() {
                            pm.geoms.push(KGeom::Point(*p));
                        }
                    }
                    "LineString" if !pts.is_empty() => pm.geoms.push(KGeom::Line(pts, TrackKind::Path)),
                    "LinearRing" => {
                        if let Some(r) = &mut pm.rings {
                            if pts.len() >= 2
                                && pts.first().map(|p| (p.lat, p.lon)) == pts.last().map(|p| (p.lat, p.lon))
                            {
                                pts.pop();
                            }
                            if !pts.is_empty() {
                                r.push(pts);
                            }
                        } else if !pts.is_empty() {
                            // A bare ring is drawn as a closed line.
                            pm.geoms.push(KGeom::Polygon(vec![pts]));
                        }
                    }
                    _ => {}
                }
            }
            "Polygon" => {
                if let Some(pm) = &mut self.pm
                    && let Some(r) = pm.rings.take()
                    && !r.is_empty()
                {
                    pm.geoms.push(KGeom::Polygon(r));
                }
            }
            "when" if parent == "Track" => self.when.push(parse_time(text)),
            "coord" if parent == "Track" => {
                let mut it = text.split_whitespace().map(num);
                let (lon, lat, alt) = (it.next().flatten(), it.next().flatten(), it.next().flatten());
                match (lat, lon) {
                    (Some(lat), Some(lon)) => {
                        let n = self.coords.len();
                        let t = self.when.get(n).copied().flatten();
                        if let Some(p) = doc.point(lat, lon, alt, t) {
                            self.coords.push(p);
                        }
                    }
                    _ => doc.bad += 1,
                }
            }
            "Track" => {
                let mut pts = std::mem::take(&mut self.coords);
                drop_flat(&mut pts);
                if let Some(pm) = &mut self.pm
                    && !pts.is_empty()
                {
                    pm.geoms.push(KGeom::Line(pts, TrackKind::Track));
                }
            }
            "color" => {
                if let Some((_, st)) = &mut self.style {
                    match parent {
                        "LineStyle" => st.0 = kml_color(text),
                        "PolyStyle" => st.1 = kml_color(text),
                        _ => {}
                    }
                }
            }
            "Style" => {
                if let Some((id, st)) = self.style.take() {
                    if parent == "Placemark" {
                        if let Some(pm) = &mut self.pm {
                            pm.style = st;
                        }
                    } else if let Some(id) = id
                        && self.styles.len() < 10_000
                    {
                        self.styles.insert(id, st);
                    }
                }
            }
            "styleUrl" => match parent {
                "Placemark" => {
                    if let Some(pm) = &mut self.pm {
                        pm.style_url = Some(text.trim().to_string());
                    }
                }
                "Pair" => self.pair.1 = Some(text.trim().to_string()),
                _ => {}
            },
            "key" if parent == "Pair" => self.pair.0 = Some(text.trim().to_string()),
            "Pair" => {
                if self.pair.0.as_deref() == Some("normal")
                    && let (Some(id), Some(url)) = (&self.map_id, self.pair.1.take())
                    && self.maps.len() < 10_000
                {
                    self.maps.insert(id.clone(), url);
                }
            }
            "Folder" => {
                self.folders.pop();
            }
            "Placemark" => {
                if let Some(pm) = self.pm.take() {
                    self.finish(doc, pm);
                }
            }
            _ => {}
        }
    }
}

impl Kml {
    fn finish(&mut self, doc: &mut Doc<'_>, pm: Placemark) {
        let layer = doc.layer(&self.layer_name());
        let mut segs = Vec::new();
        let mut kind = TrackKind::Path;
        for g in pm.geoms {
            match g {
                KGeom::Point(pt) => doc.marks.push(Mark { layer, name: pm.name.clone(), pt }),
                KGeom::Line(pts, k) => {
                    if k == TrackKind::Track {
                        kind = k;
                    }
                    segs.push(pts);
                }
                KGeom::Polygon(rings) => {
                    if let Some(u) = &pm.style_url {
                        self.pending.push((PendingKind::Area, doc.areas.len(), u.clone()));
                    }
                    doc.areas.push(Area { layer, rings, line: pm.style.0, fill: pm.style.1 });
                }
            }
        }
        if !segs.is_empty() {
            if let Some(u) = &pm.style_url {
                self.pending.push((PendingKind::Line, doc.lines.len(), u.clone()));
            }
            let n = non_empty(pm.name)
                .unwrap_or_else(|| tr!("viewer-geo-line-n", n = doc.lines.len() as u64 + 1).to_string());
            doc.lines.push(Line { layer, name: n, kind, segs, color: pm.style.0 });
        }
    }

    /// Styles referenced by url (`#id`, through a StyleMap's "normal" pair).
    fn resolve(&self, doc: &mut Doc<'_>) {
        let look = |url: &str| -> Option<StyleColors> {
            let mut id = url.rsplit_once('#').map_or(url, |(_, i)| i);
            for _ in 0..4 {
                if let Some(st) = self.styles.get(id) {
                    return Some(*st);
                }
                let next = self.maps.get(id)?;
                id = next.rsplit_once('#').map_or(next.as_str(), |(_, i)| i);
            }
            None
        };
        for (k, i, url) in &self.pending {
            let Some(st) = look(url) else { continue };
            match k {
                PendingKind::Line => {
                    if let Some(l) = doc.lines.get_mut(*i)
                        && l.color.is_none()
                    {
                        l.color = st.0;
                    }
                }
                PendingKind::Area => {
                    if let Some(a) = doc.areas.get_mut(*i) {
                        a.line = a.line.or(st.0);
                        a.fill = a.fill.or(st.1);
                    }
                }
            }
        }
    }
}

fn kml(data: &[u8], doc: &mut Doc<'_>, ctl: &LoadCtl<'_>) -> Result<(), LoadError> {
    let mut k = Kml::default();
    drive(data, "kml", doc, ctl, &mut k)?;
    k.resolve(doc);
    Ok(())
}

/// The KML document inside a KMZ: `doc.kml` at the top, else the first `.kml` entry with a
/// safe relative name. Read through the file cap.
fn kmz_document(data: &[u8], caps: &Caps) -> Result<Vec<u8>, LoadError> {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(data))
        .map_err(|_| LoadError::Malformed(tr!("viewer-geo-kmz-not-zip").to_string()))?;
    let mut pick: Option<usize> = None;
    for i in 0..zip.len().min(KMZ_MAX_ENTRIES) {
        let Ok(f) = zip.by_index_raw(i) else { continue };
        if f.is_dir() || f.enclosed_name().is_none() {
            continue;
        }
        let n = f.name().map(|n| n.to_ascii_lowercase()).unwrap_or_default();
        if n == "doc.kml" {
            pick = Some(i);
            break;
        }
        if pick.is_none() && n.ends_with(".kml") {
            pick = Some(i);
        }
    }
    let Some(i) = pick else { return Err(LoadError::Malformed(tr!("viewer-geo-kmz-no-kml").to_string())) };
    let f = zip.by_index(i).map_err(|_| LoadError::Malformed(tr!("viewer-geo-kmz-no-kml").to_string()))?;
    let cap = caps.max_file_bytes;
    if f.size() > cap {
        return Err(LoadError::TooLarge { len: f.size(), cap });
    }
    let mut out = Vec::new();
    f.take(cap + 1).read_to_end(&mut out).map_err(|e| LoadError::Malformed(e.to_string()))?;
    if out.len() as u64 > cap {
        return Err(LoadError::TooLarge { len: out.len() as u64, cap });
    }
    Ok(out)
}

// ---------------------------------------------------------------------------------------
// GeoJSON.

/// The deepest `[` / `{` nesting of `data` (strings skipped).
fn json_depth(data: &[u8]) -> usize {
    let (mut depth, mut max, mut in_str, mut esc) = (0usize, 0usize, false, false);
    for &b in data {
        if in_str {
            if esc {
                esc = false;
            } else if b == b'\\' {
                esc = true;
            } else if b == b'"' {
                in_str = false;
            }
            continue;
        }
        match b {
            b'"' => in_str = true,
            b'[' | b'{' => {
                depth += 1;
                max = max.max(depth);
            }
            b']' | b'}' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    max
}

use serde_json::Value;

struct Json<'a, 'c, 'l> {
    doc: &'a mut Doc<'c>,
    ctl: &'a LoadCtl<'l>,
    seen: u64,
}

fn hex_color(v: Option<&Value>) -> Option<Rgba> {
    let s = v?.as_str()?.trim().trim_start_matches('#');
    if !s.is_ascii() {
        return None;
    }
    let b = |i: usize, n: usize| u8::from_str_radix(&s[i..i + n], 16).ok();
    match s.len() {
        6 => Some([b(0, 2)?, b(2, 2)?, b(4, 2)?, 0xFF]),
        3 => Some([b(0, 1)? * 17, b(1, 1)? * 17, b(2, 1)? * 17, 0xFF]),
        _ => None,
    }
}

impl Json<'_, '_, '_> {
    fn tick(&mut self) -> Result<(), LoadError> {
        self.seen += 1;
        if self.seen.is_multiple_of(CHECK_EVERY) {
            self.ctl.check()?;
        }
        Ok(())
    }

    fn pt(&mut self, v: &Value, time: Option<&Value>) -> Result<Option<Pt>, LoadError> {
        self.tick()?;
        let Some(a) = v.as_array() else {
            self.doc.bad += 1;
            return Ok(None);
        };
        let n = |i: usize| a.get(i).and_then(Value::as_f64);
        let (Some(lon), Some(lat)) = (n(0), n(1)) else {
            self.doc.bad += 1;
            return Ok(None);
        };
        let t = time.and_then(|t| match t {
            Value::String(s) => parse_time(s),
            Value::Number(n) => n.as_i64(),
            _ => None,
        });
        Ok(self.doc.point(lat, lon, n(2), t))
    }

    fn pts(&mut self, v: &Value, times: Option<&Value>) -> Result<Vec<Pt>, LoadError> {
        let mut out = Vec::new();
        let times = times.and_then(Value::as_array);
        for (i, p) in v.as_array().map(Vec::as_slice).unwrap_or(&[]).iter().enumerate() {
            if let Some(p) = self.pt(p, times.and_then(|t| t.get(i)))? {
                out.push(p);
            }
        }
        Ok(out)
    }

    fn rings(&mut self, v: &Value) -> Result<Vec<Vec<Pt>>, LoadError> {
        let mut out = Vec::new();
        for r in v.as_array().map(Vec::as_slice).unwrap_or(&[]) {
            let mut pts = self.pts(r, None)?;
            if pts.len() >= 2 && pts.first().map(|p| (p.lat, p.lon)) == pts.last().map(|p| (p.lat, p.lon)) {
                pts.pop();
            }
            if !pts.is_empty() {
                out.push(pts);
            }
        }
        Ok(out)
    }

    /// One geometry with the feature's name, colours and `coordTimes`.
    fn geometry(&mut self, g: &Value, props: Option<&Value>, depth: u32) -> Result<(), LoadError> {
        if depth > 16 {
            return Ok(());
        }
        let label = props
            .and_then(|p| ["name", "title", "Name", "NAME", "label"].iter().find_map(|k| p.get(*k)))
            .map(|v| match v {
                Value::String(s) => name(s),
                Value::Number(n) => n.to_string(),
                _ => String::new(),
            })
            .unwrap_or_default();
        let stroke = hex_color(props.and_then(|p| p.get("stroke")));
        let fill = hex_color(props.and_then(|p| p.get("fill"))).map(|mut c| {
            c[3] = 0x50;
            c
        });
        let times = props.and_then(|p| p.get("coordTimes"));
        let coords = g.get("coordinates");
        let ty = g.get("type").and_then(Value::as_str).unwrap_or("");
        let line = |me: &mut Self, segs: Vec<Vec<Pt>>| {
            let mut segs: Vec<Vec<Pt>> = segs.into_iter().filter(|s| !s.is_empty()).collect();
            if segs.is_empty() {
                return;
            }
            for s in &mut segs {
                drop_flat(s);
            }
            let layer = me.doc.layer(tr!("viewer-geo-layer-lines"));
            let n = non_empty(label.clone())
                .unwrap_or_else(|| tr!("viewer-geo-line-n", n = me.doc.lines.len() as u64 + 1).to_string());
            me.doc.lines.push(Line { layer, name: n, kind: TrackKind::Path, segs, color: stroke });
        };
        match ty {
            "Point" => {
                if let Some(c) = coords
                    && let Some(pt) = self.pt(c, None)?
                {
                    let layer = self.doc.layer(tr!("viewer-geo-layer-points"));
                    self.doc.marks.push(Mark { layer, name: label.clone(), pt });
                }
            }
            "MultiPoint" => {
                let pts = coords.map(|c| self.pts(c, None)).transpose()?.unwrap_or_default();
                let layer = self.doc.layer(tr!("viewer-geo-layer-points"));
                for pt in pts {
                    self.doc.marks.push(Mark { layer, name: label.clone(), pt });
                }
            }
            "LineString" => {
                let pts = coords.map(|c| self.pts(c, times)).transpose()?.unwrap_or_default();
                line(self, vec![pts]);
            }
            "MultiLineString" => {
                let mut segs = Vec::new();
                for (i, s) in coords.and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]).iter().enumerate() {
                    segs.push(self.pts(s, times.and_then(|t| t.get(i)))?);
                }
                line(self, segs);
            }
            "Polygon" | "MultiPolygon" => {
                let polys: Vec<&Value> = if ty == "Polygon" {
                    coords.into_iter().collect()
                } else {
                    coords.and_then(Value::as_array).map(|a| a.iter().collect()).unwrap_or_default()
                };
                let layer = self.doc.layer(tr!("viewer-geo-layer-areas"));
                for p in polys {
                    let rings = self.rings(p)?;
                    if !rings.is_empty() {
                        self.doc.areas.push(Area { layer, rings, line: stroke, fill });
                    }
                }
            }
            "GeometryCollection" => {
                for c in g.get("geometries").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]) {
                    self.geometry(c, props, depth + 1)?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn object(&mut self, v: &Value, depth: u32) -> Result<(), LoadError> {
        if depth > 16 {
            return Ok(());
        }
        match v.get("type").and_then(Value::as_str) {
            Some("FeatureCollection") => {
                if self.doc.title.is_none() {
                    self.doc.title = v.get("name").and_then(Value::as_str).map(name).and_then(non_empty);
                }
                for f in v.get("features").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]) {
                    self.object(f, depth + 1)?;
                }
            }
            Some("Feature") => {
                if let Some(g) = v.get("geometry").filter(|g| !g.is_null()) {
                    self.geometry(g, v.get("properties"), depth + 1)?;
                }
            }
            Some(_) => self.geometry(v, None, depth + 1)?,
            None => {}
        }
        Ok(())
    }
}

fn geojson(data: &[u8], doc: &mut Doc<'_>, ctl: &LoadCtl<'_>) -> Result<(), LoadError> {
    if json_depth(data) > doc.caps.max_depth as usize {
        return Err(LoadError::Limit { key: "viewers.max_depth" });
    }
    let data = data.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(data);
    let v: Value = serde_json::from_slice(data)
        .map_err(|e| LoadError::Malformed(tr!("viewer-geo-bad-json", line = e.line() as u64).to_string()))?;
    if v.get("type").and_then(Value::as_str).is_none() {
        return Err(LoadError::Malformed(tr!("viewer-geo-not-geojson").to_string()));
    }
    Json { doc, ctl, seen: 0 }.object(&v, 0)
}

// ---------------------------------------------------------------------------------------
// Projection, entities, facts.

fn build(format: Format, doc: Doc<'_>, ctl: &LoadCtl<'_>) -> Result<Scene2D, LoadError> {
    ctl.check()?;
    let mut lo = [f64::INFINITY; 2];
    let mut hi = [f64::NEG_INFINITY; 2];
    let mut grow = |p: &Pt| {
        lo = [lo[0].min(p.lat), lo[1].min(p.lon)];
        hi = [hi[0].max(p.lat), hi[1].max(p.lon)];
    };
    doc.lines.iter().flat_map(|l| l.segs.iter().flatten()).for_each(&mut grow);
    doc.areas.iter().flat_map(|a| a.rings.iter().flatten()).for_each(&mut grow);
    doc.marks.iter().for_each(|m| grow(&m.pt));
    let mut s = Scene2D::empty(format);
    s.units = "m".into();
    let warn = |s: &mut Scene2D| {
        if doc.truncated {
            s.warnings.push(tr!("viewer-geo-warn-truncated", count = doc.points).to_string());
        }
        if doc.bad > 0 {
            s.warnings.push(tr!("viewer-geo-warn-bad-coords", count = doc.bad).to_string());
        }
        if doc.damaged {
            s.warnings.push(tr!("viewer-geo-warn-damaged").to_string());
        }
    };
    if !lo[0].is_finite() {
        if let Some(t) = &doc.title {
            s.facts.push((tr!("viewer-geo-fact-name").to_string(), t.clone()));
        }
        warn(&mut s);
        return Ok(s);
    }
    let mut geo = GeoInfo {
        lat0: (lo[0] + hi[0]) / 2.0,
        lon0: (lo[1] + hi[1]) / 2.0,
        bounds_deg: [lo, hi],
        ..Default::default()
    };
    let proj = |g: &GeoInfo, p: &Pt| g.project(p.lat, p.lon);
    s.layers = doc
        .layers
        .iter()
        .map(|n| Layer { name: n.clone(), color: INK, visible: true, frozen: false, entities: 0 })
        .collect();
    let mut colored = vec![false; s.layers.len()];
    let mut push = |s: &mut Scene2D, layer: u32, color: Rgba, weight_mm: f32, shape: Shape| {
        if let Some(l) = s.layers.get_mut(layer as usize) {
            l.entities += 1;
            if !colored[layer as usize] {
                colored[layer as usize] = true;
                l.color = [color[0], color[1], color[2], 0xFF];
            }
        }
        s.entities.push(Entity { layer, color, weight_mm, shape });
    };
    // Areas first, so lines and points draw over them.
    for a in &doc.areas {
        let loops: Vec<Vec<[f64; 2]>> = a.rings.iter().map(|r| r.iter().map(|p| proj(&geo, p)).collect()).collect();
        let line = a.line.map(|mut c| {
            c[3] = c[3].max(0x60);
            c
        });
        let line = line.unwrap_or(LINE_COLORS[1]);
        let fill = a.fill.unwrap_or([line[0], line[1], line[2], 0x40]);
        if loops.iter().any(|l| l.len() >= 3) {
            let tris = super::geom::triangulate(&loops);
            push(&mut s, a.layer, fill, 0.0, Shape::Fill { loops: loops.clone(), tris, hatch: true });
        }
        for l in loops {
            push(&mut s, a.layer, line, OUTLINE_WEIGHT_MM, Shape::Polyline { points: l, closed: true });
        }
    }
    ctl.check()?;
    let mut totals = TrackStats::default();
    let (mut n_tracks, mut n_routes, mut n_paths) = (0u64, 0u64, 0u64);
    for (i, l) in doc.lines.iter().enumerate() {
        let color = l.color.map_or(LINE_COLORS[i % LINE_COLORS.len()], |mut c| {
            c[3] = c[3].max(0x60);
            c
        });
        for seg in &l.segs {
            let pts: Vec<[f64; 2]> = seg.iter().map(|p| proj(&geo, p)).collect();
            let shape = if pts.len() == 1 {
                Shape::Point { at: pts[0] }
            } else {
                Shape::Polyline { points: pts, closed: false }
            };
            push(&mut s, l.layer, color, TRACK_WEIGHT_MM, shape);
        }
        let stats = track_stats(&l.segs);
        totals.merge(&stats);
        match l.kind {
            TrackKind::Track => n_tracks += 1,
            TrackKind::Route => n_routes += 1,
            TrackKind::Path => n_paths += 1,
        }
        let all = || l.segs.iter().flatten();
        let with_ele = all().filter(|p| p.ele.is_some()).count();
        let stride = with_ele.div_ceil(MAX_PROFILE).max(1);
        let mut profile = Vec::with_capacity(with_ele.min(MAX_PROFILE));
        let (mut d, mut k) = (0.0, 0usize);
        for seg in &l.segs {
            for (j, p) in seg.iter().enumerate() {
                if j > 0 {
                    d += dist(&seg[j - 1], p);
                }
                if let Some(e) = p.ele {
                    if k.is_multiple_of(stride) {
                        profile.push(ProfilePoint { d, ele: e, at: proj(&geo, p) });
                    }
                    k += 1;
                }
            }
        }
        let first = all().next().map(|p| proj(&geo, p)).unwrap_or_default();
        let last = all().last().map(|p| proj(&geo, p)).unwrap_or_default();
        geo.tracks.push(GeoTrack {
            name: l.name.clone(),
            layer: l.layer,
            kind: l.kind,
            stats,
            profile,
            start: first,
            end: last,
        });
    }
    ctl.check()?;
    for m in &doc.marks {
        let at = proj(&geo, &m.pt);
        push(&mut s, m.layer, WAYPOINT_COLOR, 0.0, Shape::Point { at });
        geo.waypoints.push(Waypoint { name: m.name.clone(), layer: m.layer, at });
    }
    // Bounds in metres; a lone point gets a few hundred metres around it.
    let mut b = [[f64::INFINITY; 2], [f64::NEG_INFINITY; 2]];
    for e in &s.entities {
        let bx = super::shape_box(&e.shape);
        b = [[b[0][0].min(bx[0]), b[0][1].min(bx[1])], [b[1][0].max(bx[2]), b[1][1].max(bx[3])]];
    }
    if b[0][0].is_finite() {
        if b[1][0] - b[0][0] < 1.0 && b[1][1] - b[0][1] < 1.0 {
            b = [[b[0][0] - 250.0, b[0][1] - 250.0], [b[1][0] + 250.0, b[1][1] + 250.0]];
        }
        s.bounds = Some(b);
    }
    s.index = SpatialIndex::build(&s.entities, s.bounds);
    facts(&mut s, &doc, &geo, &totals, [n_tracks, n_routes, n_paths]);
    warn(&mut s);
    s.geo = Some(geo);
    Ok(s)
}

/// One line's summary: `12.35 km · ↑ 450 m ↓ 420 m · 2:31:00`.
pub fn summary(t: &TrackStats) -> String {
    let mut parts = vec![fmt_distance(t.distance_m)];
    if t.min_ele.is_some() {
        parts.push(format!("↑ {} ↓ {}", fmt_ele(t.gain_m), fmt_ele(t.loss_m)));
    }
    if let Some(d) = t.duration_s() {
        parts.push(fmt_duration(d));
    }
    parts.join(" · ")
}

fn facts(s: &mut Scene2D, doc: &Doc<'_>, geo: &GeoInfo, t: &TrackStats, counts: [u64; 3]) {
    let mut f = |k: String, v: String| s.facts.push((k, v));
    if let Some(n) = &doc.title {
        f(tr!("viewer-geo-fact-name").to_string(), n.clone());
    }
    if let Some(c) = &doc.creator {
        f(tr!("viewer-geo-fact-creator").to_string(), c.clone());
    }
    let [tracks, routes, paths] = counts;
    if tracks > 0 {
        f(tr!("viewer-geo-fact-tracks").to_string(), tracks.to_string());
    }
    if routes > 0 {
        f(tr!("viewer-geo-fact-routes").to_string(), routes.to_string());
    }
    if paths > 0 {
        f(tr!("viewer-geo-fact-lines").to_string(), paths.to_string());
    }
    if !doc.marks.is_empty() {
        f(tr!("viewer-geo-fact-waypoints").to_string(), doc.marks.len().to_string());
    }
    if !doc.areas.is_empty() {
        f(tr!("viewer-geo-fact-areas").to_string(), doc.areas.len().to_string());
    }
    if t.points > 0 {
        f(tr!("viewer-geo-fact-points").to_string(), t.points.to_string());
        f(tr!("viewer-geo-fact-distance").to_string(), fmt_distance(t.distance_m));
    }
    if let (Some(a), Some(b)) = (t.min_ele, t.max_ele) {
        f(tr!("viewer-geo-fact-elevation").to_string(), format!("{} – {}", fmt_ele(a), fmt_ele(b)));
        f(tr!("viewer-geo-fact-gain").to_string(), fmt_ele(t.gain_m));
        f(tr!("viewer-geo-fact-loss").to_string(), fmt_ele(t.loss_m));
    }
    if let Some(a) = t.start_ms {
        f(tr!("viewer-geo-fact-start").to_string(), fmt_time(a));
    }
    if let Some(b) = t.end_ms {
        f(tr!("viewer-geo-fact-end").to_string(), fmt_time(b));
    }
    if let Some(d) = t.duration_s() {
        f(tr!("viewer-geo-fact-duration").to_string(), fmt_duration(d));
    }
    if t.moving_s > 0.0 {
        f(tr!("viewer-geo-fact-moving").to_string(), fmt_duration(t.moving_s));
    }
    if let Some(v) = t.avg_speed() {
        f(tr!("viewer-geo-fact-avg-speed").to_string(), fmt_speed(v));
    }
    if let Some(v) = t.moving_speed() {
        f(tr!("viewer-geo-fact-moving-speed").to_string(), fmt_speed(v));
    }
    if let Some(v) = t.max_speed {
        f(tr!("viewer-geo-fact-max-speed").to_string(), fmt_speed(v));
    }
    let [lo, hi] = geo.bounds_deg;
    f(
        tr!("viewer-geo-fact-bounds").to_string(),
        format!("{} – {}", fmt_latlon(lo[0], lo[1]), fmt_latlon(hi[0], hi[1])),
    );
    if geo.tracks.len() > 1 {
        for g in geo.tracks.iter().take(FACT_TRACKS) {
            f(g.name.clone(), summary(&g.stats));
        }
        if geo.tracks.len() > FACT_TRACKS {
            f(
                "…".into(),
                tr!("viewer-geo-fact-more-lines", count = (geo.tracks.len() - FACT_TRACKS) as u64).to_string(),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn load_as(f: Format, data: &[u8]) -> Scene2D {
        load(f, Input::Bytes(data), &Caps::default(), &LoadCtl::default()).unwrap()
    }

    fn fact<'a>(s: &'a Scene2D, key: &str) -> Option<&'a str> {
        s.facts.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }

    fn pt(lat: f64, lon: f64, ele: Option<f64>, t: Option<i64>) -> Pt {
        Pt { lat, lon, ele, time: t.map(|s| s * 1000) }
    }

    #[test]
    fn haversine_matches_known_distances() {
        // One degree of latitude on the mean sphere: R·π/180.
        let d = haversine(0.0, 0.0, 1.0, 0.0);
        assert!((d - 111_195.08).abs() < 0.5, "{d}");
        // Paris (Notre-Dame) to London (Charing Cross): about 343.6 km on the sphere.
        let d = haversine(48.8530, 2.3499, 51.5073, -0.1277);
        assert!((d - 343_600.0).abs() < 1_500.0, "{d}");
        assert_eq!(haversine(10.0, 20.0, 10.0, 20.0), 0.0);
        // Antipodes: half the circumference.
        let d = haversine(0.0, 0.0, 0.0, 180.0);
        assert!((d - EARTH_RADIUS_M * std::f64::consts::PI).abs() < 1.0);
    }

    #[test]
    fn stats_count_climbs_times_and_speeds() {
        // Four fixes 0.001° of latitude apart (≈ 111.2 m), every 60 s, then a 10-minute stop.
        let seg = vec![
            pt(0.0, 0.0, Some(100.0), Some(0)),
            pt(0.001, 0.0, Some(110.0), Some(60)),
            pt(0.002, 0.0, Some(105.0), Some(120)),
            pt(0.003, 0.0, Some(120.0), Some(180)),
            pt(0.003, 0.0, Some(120.0), Some(780)),
        ];
        let s = track_stats(&[seg]);
        assert_eq!(s.points, 5);
        assert!((s.distance_m - 333.585).abs() < 0.1, "{}", s.distance_m);
        assert_eq!((s.gain_m, s.loss_m), (25.0, 5.0));
        assert_eq!((s.min_ele, s.max_ele), (Some(100.0), Some(120.0)));
        assert_eq!(s.duration_s(), Some(780.0));
        assert_eq!(s.moving_s, 180.0, "the stop does not count");
        let v = s.max_speed.unwrap();
        assert!((v - 111.195 / 60.0).abs() < 0.01, "{v}");
        assert!((s.moving_speed().unwrap() - 333.585 / 180.0).abs() < 1e-3);
        assert!((s.avg_speed().unwrap() - 333.585 / 780.0).abs() < 1e-3);
        // A gap between segments is not distance.
        let two = track_stats(&[vec![pt(0.0, 0.0, None, None)], vec![pt(1.0, 0.0, None, None)]]);
        assert_eq!(two.distance_m, 0.0);
        assert_eq!(fmt_distance(850.4), "850 m");
        assert_eq!(fmt_distance(12_345.0), "12.35 km");
        assert_eq!(fmt_duration(7509.0), "2:05:09");
        assert_eq!(fmt_duration(309.0), "5:09");
        assert_eq!(fmt_speed(10.0), "36.0 km/h");
        assert_eq!(fmt_latlon(41.0, -28.5), "41.00000° N, 28.50000° W");
        assert_eq!(parse_time("2024-05-01T08:00:00Z"), Some(1_714_550_400_000));
        assert_eq!(parse_time("2024-05-01T10:00:00+02:00"), Some(1_714_550_400_000));
        assert_eq!(parse_time("2024-05-01T08:00:00.500"), Some(1_714_550_400_500));
        assert_eq!(parse_time("yesterday"), None);
        assert_eq!(fmt_time(1_714_550_400_000), "2024-05-01 08:00:00 UTC");
    }

    const GPX: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<gpx version="1.1" creator="Test &amp; Co" xmlns="http://www.topografix.com/GPX/1/1">
  <metadata><name>Morning hike</name></metadata>
  <wpt lat="41.0005" lon="29.0005"><ele>150</ele><name>Spring &#x26; view</name></wpt>
  <wpt lat="95" lon="29"><name>Off the globe</name></wpt>
  <trk><name>Up</name>
    <trkseg>
      <trkpt lat="41.000" lon="29.000"><ele>100</ele><time>2024-05-01T08:00:00Z</time></trkpt>
      <trkpt lat="41.001" lon="29.000"><ele>130</ele><time>2024-05-01T08:01:00Z</time></trkpt>
    </trkseg>
    <trkseg>
      <trkpt lat="41.002" lon="29.000"><ele>120</ele><time>2024-05-01T08:05:00Z</time></trkpt>
      <trkpt lat="41.003" lon="29.000"><ele>160</ele><time>2024-05-01T08:06:00Z</time></trkpt>
    </trkseg>
  </trk>
  <trk><trkseg><trkpt lat="41.003" lon="29.001"/><trkpt lat="41.003" lon="29.002"/></trkseg></trk>
  <rte><name>Plan</name><rtept lat="41.0" lon="29.0"/><rtept lat="41.003" lon="29.0"/></rte>
</gpx>"#;

    #[test]
    fn gpx_tracks_routes_and_waypoints() {
        let s = load_as(Format::Gpx, GPX.as_bytes());
        let names: Vec<&str> = s.layers.iter().map(|l| l.name.as_str()).collect();
        assert_eq!(names, ["Waypoints", "Up", "Track 2", "Plan"]);
        let g = s.geo.as_ref().unwrap();
        assert_eq!(g.waypoints.len(), 1);
        assert_eq!(g.waypoints[0].name, "Spring & view");
        assert_eq!(g.tracks.len(), 3);
        let up = &g.tracks[0];
        assert_eq!((up.kind, up.stats.points), (TrackKind::Track, 4));
        // Two segments of 0.001° each; the gap between them is not walked.
        assert!((up.stats.distance_m - 2.0 * 111.195).abs() < 0.1, "{}", up.stats.distance_m);
        assert_eq!((up.stats.gain_m, up.stats.loss_m), (70.0, 0.0), "the drop across the gap is not counted");
        assert_eq!(up.profile.len(), 4);
        assert!((up.profile[3].d - up.stats.distance_m).abs() < 1e-9);
        assert_eq!(g.tracks[2].kind, TrackKind::Route);
        assert!(g.tracks[1].profile.is_empty());
        // The projection: north is up, the start is south of the end.
        assert!(up.start[1] < up.end[1]);
        let (lat, lon) = g.unproject(up.end);
        assert!((lat - 41.003).abs() < 1e-9 && (lon - 29.0).abs() < 1e-9);
        assert_eq!(fact(&s, "Name"), Some("Morning hike"));
        assert_eq!(fact(&s, "Created by"), Some("Test & Co"));
        assert_eq!(fact(&s, "Tracks"), Some("2"));
        assert_eq!(fact(&s, "Routes"), Some("1"));
        assert_eq!(fact(&s, "Elevation"), Some("100 m – 160 m"));
        assert_eq!(fact(&s, "Duration"), Some("6:00"));
        assert_eq!(fact(&s, "Start"), Some("2024-05-01 08:00:00 UTC"));
        assert!(fact(&s, "Up").is_some_and(|v| v.contains("↑ 70 m")), "{:?}", s.facts);
        assert!(s.warnings.iter().any(|w| w.contains("outside the globe")), "{:?}", s.warnings);
        assert_eq!(s.units, "m");
        let [lo, hi] = s.bounds.unwrap();
        assert!(hi[1] - lo[1] > 300.0 && hi[1] - lo[1] < 400.0);
        // Points, polylines; the index covers them all.
        assert_eq!(s.index.boxes.len(), s.entities.len());
    }

    const KML: &str = r##"<?xml version="1.0" encoding="UTF-8"?>
<kml xmlns="http://www.opengis.net/kml/2.2" xmlns:gx="http://www.google.com/kml/ext/2.2">
<Document><name>Trip</name>
  <Style id="red"><LineStyle><color>ff0000ff</color><width>3</width></LineStyle><PolyStyle><color>7f00ff00</color></PolyStyle></Style>
  <StyleMap id="redmap"><Pair><key>normal</key><styleUrl>#red</styleUrl></Pair><Pair><key>highlight</key><styleUrl>#none</styleUrl></Pair></StyleMap>
  <Placemark><name>Loose pin</name><Point><coordinates>10.0,50.0,0</coordinates></Point></Placemark>
  <Folder><name>Day 1</name>
    <Placemark><name>Road</name><styleUrl>#redmap</styleUrl>
      <LineString><coordinates>
        10.0,50.0,200 10.001,50.0,210
        10.002, 50.0, 205
      </coordinates></LineString>
    </Placemark>
    <Folder><name>Lakes</name>
      <Placemark><name>Lake</name><styleUrl>#red</styleUrl><MultiGeometry>
        <Polygon><outerBoundaryIs><LinearRing><coordinates>10,50 10.01,50 10.01,50.01 10,50.01 10,50</coordinates></LinearRing></outerBoundaryIs>
          <innerBoundaryIs><LinearRing><coordinates>10.004,50.004 10.006,50.004 10.006,50.006 10.004,50.004</coordinates></LinearRing></innerBoundaryIs></Polygon>
        <Point><coordinates>10.005,50.005</coordinates></Point>
      </MultiGeometry></Placemark>
    </Folder>
  </Folder>
  <Placemark><name>Ride</name><gx:Track>
    <when>2024-06-01T10:00:00Z</when><when>2024-06-01T10:00:10Z</when><when>2024-06-01T10:00:20Z</when>
    <gx:coord>10.0 50.0 0</gx:coord><gx:coord>10.001 50.0 0</gx:coord><gx:coord>10.002 50.0 0</gx:coord>
  </gx:Track></Placemark>
</Document></kml>"##;

    #[test]
    fn kml_folders_styles_polygons_and_gx_tracks() {
        let s = load_as(Format::Kml, KML.as_bytes());
        let names: Vec<&str> = s.layers.iter().map(|l| l.name.as_str()).collect();
        assert_eq!(names, ["Trip", "Day 1", "Day 1 / Lakes"]);
        let g = s.geo.as_ref().unwrap();
        assert_eq!(g.waypoints.iter().map(|w| w.name.as_str()).collect::<Vec<_>>(), ["Loose pin", "Lake"]);
        let road = g.tracks.iter().find(|t| t.name == "Road").unwrap();
        assert_eq!(road.stats.points, 3, "a space after a comma still parses");
        assert_eq!(road.profile.len(), 3);
        // The road takes its colour through the StyleMap: KML aabbggrr ff0000ff is red.
        let red = s.entities.iter().find(|e| e.layer == 1).unwrap();
        assert_eq!(red.color, [0xFF, 0, 0, 0xFF]);
        // The lake: a fill (translucent green from PolyStyle) and two outlines.
        let lake: Vec<&Entity> = s.entities.iter().filter(|e| e.layer == 2).collect();
        assert!(matches!(&lake[0].shape, Shape::Fill { loops, tris, .. } if loops.len() == 2 && !tris.is_empty()));
        assert_eq!(lake[0].color, [0, 0xFF, 0, 0x7F]);
        let ride = g.tracks.iter().find(|t| t.name == "Ride").unwrap();
        assert_eq!(ride.kind, TrackKind::Track);
        assert_eq!(ride.stats.duration_s(), Some(20.0));
        assert!(ride.profile.is_empty(), "altitudes all zero are no elevation");
        assert!(ride.stats.max_speed.is_some());
        assert_eq!(fact(&s, "Name"), Some("Trip"));
        assert_eq!(fact(&s, "Areas"), Some("1"));
    }

    #[test]
    fn kmz_reads_doc_kml() {
        use std::io::Write;
        let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let o = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        w.start_file("files/icon.png", o).unwrap();
        w.write_all(b"\x89PNG").unwrap();
        w.start_file("../evil.kml", o).unwrap();
        w.write_all(b"<kml><Placemark><Point><coordinates>1,1</coordinates></Point></Placemark></kml>").unwrap();
        w.start_file("doc.kml", o).unwrap();
        w.write_all(KML.as_bytes()).unwrap();
        let bytes = w.finish().unwrap().into_inner();
        let s = load_as(Format::Kmz, &bytes);
        assert_eq!(s.format, Format::Kmz);
        assert_eq!(s.layers.len(), 3);
        // Only an unsafe name: no document.
        let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        w.start_file("../evil.kml", o).unwrap();
        w.write_all(b"<kml/>").unwrap();
        let bytes = w.finish().unwrap().into_inner();
        assert!(matches!(
            load(Format::Kmz, Input::Bytes(&bytes), &Caps::default(), &LoadCtl::default()),
            Err(LoadError::Malformed(_))
        ));
        assert!(matches!(
            load(Format::Kmz, Input::Bytes(b"<kml/>"), &Caps::default(), &LoadCtl::default()),
            Err(LoadError::Malformed(_))
        ));
    }

    const GEOJSON: &str = r##"{"type":"FeatureCollection","name":"Walks","features":[
      {"type":"Feature","properties":{"name":"Loop","stroke":"#00f"},
       "geometry":{"type":"LineString","coordinates":[[2.0,45.0,300],[2.001,45.0,320],[2.002,45.0,310]]}},
      {"type":"Feature","properties":{"title":"Timed","coordTimes":[["2024-01-01T00:00:00Z","2024-01-01T00:01:00Z"]]},
       "geometry":{"type":"MultiLineString","coordinates":[[[2.0,45.001],[2.001,45.001]],[[2.002,45.001],[2.003,45.001]]]}},
      {"type":"Feature","properties":{"name":7},"geometry":{"type":"Point","coordinates":[2.0005,45.0005]}},
      {"type":"Feature","properties":null,"geometry":{"type":"MultiPolygon","coordinates":[
        [[[2,45],[2.003,45],[2.003,45.002],[2,45]]], [[[2.01,45.01],[2.02,45.01],[2.02,45.02],[2.01,45.01]]]]}},
      {"type":"Feature","geometry":null},
      {"type":"Feature","geometry":{"type":"GeometryCollection","geometries":[{"type":"Point","coordinates":[2.001,45.002]}]}}
    ]}"##;

    #[test]
    fn geojson_features_and_geometries() {
        let s = load_as(Format::GeoJson, GEOJSON.as_bytes());
        let g = s.geo.as_ref().unwrap();
        assert_eq!(g.tracks.len(), 2);
        assert_eq!(g.tracks[0].name, "Loop");
        assert_eq!(g.tracks[0].profile.len(), 3);
        assert_eq!((g.tracks[0].stats.gain_m, g.tracks[0].stats.loss_m), (20.0, 10.0));
        assert_eq!(g.tracks[1].name, "Timed");
        assert_eq!(g.tracks[1].stats.duration_s(), Some(60.0));
        assert_eq!(g.waypoints.len(), 2);
        assert_eq!(g.waypoints[0].name, "7");
        let blue = s.entities.iter().find(|e| matches!(e.shape, Shape::Polyline { closed: false, .. })).unwrap();
        assert_eq!(blue.color, [0, 0, 0xFF, 0xFF]);
        assert_eq!(s.entities.iter().filter(|e| matches!(e.shape, Shape::Fill { .. })).count(), 2);
        assert_eq!(fact(&s, "Name"), Some("Walks"));
        let names: Vec<&str> = s.layers.iter().map(|l| l.name.as_str()).collect();
        assert_eq!(names, ["Lines", "Points", "Areas"]);
        // A bare geometry is a document too.
        let one = load_as(Format::GeoJson, br#"{"type":"Point","coordinates":[1,2]}"#);
        assert_eq!(one.geo.unwrap().waypoints.len(), 1);
        assert!(one.bounds.is_some_and(|[lo, hi]| hi[0] - lo[0] >= 400.0), "a lone point gets room");
    }

    #[test]
    fn hostile_input_is_bounded() {
        let caps = Caps { max_depth: 6, ..Caps::default() };
        let deep = format!("{}{}", "[".repeat(50), "]".repeat(50));
        let r = load(Format::GeoJson, Input::Bytes(deep.as_bytes()), &caps, &LoadCtl::default());
        assert!(matches!(r, Err(LoadError::Limit { key: "viewers.max_depth" })), "{r:?}");
        let deep = format!("<kml>{}{}</kml>", "<Folder>".repeat(20), "</Folder>".repeat(20));
        let r = load(Format::Kml, Input::Bytes(deep.as_bytes()), &caps, &LoadCtl::default());
        assert!(matches!(r, Err(LoadError::Limit { .. })), "{r:?}");
        // The points cap keeps the first points.
        let mut gpx = String::from("<gpx><trk><trkseg>");
        for i in 0..100 {
            gpx.push_str(&format!("<trkpt lat=\"{}\" lon=\"0\"/>", i as f64 * 0.001));
        }
        gpx.push_str("</trkseg></trk></gpx>");
        let caps = Caps { max_entities: 10, ..Caps::default() };
        let s = load(Format::Gpx, Input::Bytes(gpx.as_bytes()), &caps, &LoadCtl::default()).unwrap();
        assert_eq!(s.geo.unwrap().tracks[0].stats.points, 10);
        assert!(s.warnings.iter().any(|w| w.contains("10")));
        // Wrong roots, damage, junk.
        assert!(matches!(load_as_err(Format::Gpx, b"<kml/>"), LoadError::Malformed(_)));
        assert!(matches!(load_as_err(Format::Kml, b"not xml at all"), LoadError::Malformed(_)));
        assert!(matches!(load_as_err(Format::GeoJson, b"{\"a\":1}"), LoadError::Malformed(_)));
        assert!(matches!(load_as_err(Format::GeoJson, b"{"), LoadError::Malformed(_)));
        let cut = &GPX.as_bytes()[..GPX.find("<trkseg>").unwrap() + 120];
        let s = load_as(Format::Gpx, cut);
        assert!(s.geo.is_some());
        // An empty but valid document: a facts card.
        let e = load_as(Format::Gpx, b"<gpx><metadata><name>Nothing</name></metadata></gpx>");
        assert!(e.bounds.is_none() && e.geo.is_none());
        assert_eq!(fact(&e, "Name"), Some("Nothing"));
        // Bidi overrides and control characters leave names.
        let n = load_as(
            Format::Gpx,
            "<gpx><wpt lat=\"1\" lon=\"1\"><name>a\u{202E}b&#7;c\n d</name></wpt></gpx>".as_bytes(),
        );
        assert_eq!(n.geo.unwrap().waypoints[0].name, "abc d");
        for junk in [&b"\xff\xfe<\x00g"[..], b"<gpx><trk><trkseg><trkpt lat=\"nan\" lon=\"inf\"/>", b"[1,2,3]", b""] {
            for f in [Format::Gpx, Format::Kml, Format::Kmz, Format::GeoJson] {
                let _ = load(f, Input::Bytes(junk), &Caps::default(), &LoadCtl::default());
            }
        }
    }

    fn load_as_err(f: Format, data: &[u8]) -> LoadError {
        load(f, Input::Bytes(data), &Caps::default(), &LoadCtl::default()).unwrap_err()
    }

    #[test]
    fn projection_round_trips_in_metres() {
        let g = GeoInfo { lat0: 60.0, lon0: 10.0, ..Default::default() };
        let p = g.project(60.0, 11.0);
        // At 60° N a degree of longitude is half a degree of latitude.
        assert!((p[0] - 111_195.08 / 2.0).abs() < 1.0 && p[1].abs() < 1e-9, "{p:?}");
        let (lat, lon) = g.unproject(g.project(61.5, 9.25));
        assert!((lat - 61.5).abs() < 1e-9 && (lon - 9.25).abs() < 1e-9);
    }
}
