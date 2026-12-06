//! Standard MIDI Files (SMF formats 0, 1 and 2, also wrapped in a RIFF `RMID` file and
//! karaoke `.kar` files) drawn as a piano roll, with an own reader (no dependencies).
//!
//! **Reader.** `MThd` gives the format, the track count and the time division (ticks per
//! quarter note, or SMPTE frames × ticks per frame). Every `MTrk` chunk is a list of
//! delta-timed events: channel messages (with running status), meta events (tempo, time
//! and key signature, track name, instrument, markers, lyrics, end of track) and system
//! exclusive messages, which are skipped by their length. Variable-length quantities are
//! at most four bytes; a chunk longer than the bytes that are left is cut there (warning);
//! an unknown chunk is skipped; a track that breaks off keeps the notes read so far.
//! Counts are capped: notes at `[viewers] max_entities`, events at eight times that.
//!
//! **Time.** Ticks become seconds through the tempo map (tempo changes of every track in
//! formats 0 and 1; per track in format 2, whose tracks are independent patterns played
//! one after another). SMPTE files have a fixed tick length.
//!
//! **Scene.** x is time in seconds; y is the pitch, one row per semitone, the row height
//! chosen so a whole piece is about two and a half times wider than tall (the CAD painters
//! use one scale for both axes). Notes are filled rectangles (alpha by velocity), one
//! layer per track (or per channel when only one track has notes), coloured per layer;
//! rows of black keys are shaded, C rows carry their note name at the left edge, bar
//! lines and bar numbers come from the time signatures, markers are coloured lines with
//! their text. Everything uses the existing Scene2D primitives.

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};

use super::{Entity, INK, Layer, Rgba, Scene2D, Shape, SpatialIndex};
use super::{HAlign, VAlign};
use crate::formats::info::clean_max;
use crate::formats::{Caps, Format, LoadCtl, LoadError};

/// Most tracks read.
pub const MAX_TRACKS: usize = 1024;
/// Most bar lines drawn.
pub const MAX_BARS: usize = 10_000;
/// Most markers drawn.
pub const MAX_MARKERS: usize = 2_000;
/// Longest text kept from a meta event.
const TEXT_MAX: usize = 200;

/// The file is a MIDI file by its first bytes (`MThd`, or a RIFF `RMID` wrapper).
pub fn sniff(head: &[u8]) -> bool {
    head.starts_with(b"MThd") || (head.len() >= 12 && head.starts_with(b"RIFF") && &head[8..12] == b"RMID")
}

/// One note, in ticks.
#[derive(Clone, Debug, PartialEq)]
pub struct Note {
    pub track: u16,
    pub channel: u8,
    pub pitch: u8,
    pub velocity: u8,
    pub start: u64,
    pub end: u64,
}

/// A meta text at a tick.
#[derive(Clone, Debug, PartialEq)]
pub struct Mark {
    pub tick: u64,
    pub text: String,
}

/// What the reader found (ticks; [`Song::seconds`] maps them to time).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Song {
    pub format: u16,
    /// Tracks declared in the header.
    pub declared_tracks: u16,
    /// Ticks per quarter note (0 for SMPTE timing).
    pub ppq: u16,
    /// SMPTE: frames per second and ticks per frame.
    pub smpte: Option<(u8, u8)>,
    pub tracks: Vec<Track>,
    /// Tempo changes `(tick, microseconds per quarter)`, sorted (formats 0 / 1: all tracks),
    /// and the seconds at each.
    pub tempos: Vec<(u64, u32)>,
    pub tempo_secs: Vec<f64>,
    /// Time signatures `(tick, numerator, denominator)`.
    pub time_sigs: Vec<(u64, u8, u8)>,
    /// Key signatures `(tick, sharps (negative: flats), minor)`.
    pub key_sigs: Vec<(u64, i8, bool)>,
    pub markers: Vec<Mark>,
    pub lyrics: u64,
    pub warnings: Vec<String>,
    /// Notes were dropped at `[viewers] max_entities`.
    pub capped: bool,
}

/// One track.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Track {
    pub name: String,
    pub instrument: String,
    pub notes: Vec<Note>,
    /// First program per channel.
    pub programs: BTreeMap<u8, u8>,
    /// Format 2: this track's own tempo changes, and the seconds at each.
    pub tempos: Vec<(u64, u32)>,
    pub tempo_secs: Vec<f64>,
    /// Last tick (end of track).
    pub end: u64,
    /// Format 2: where the track starts in seconds (after the tracks before it).
    pub offset_s: f64,
}

fn bad(why: &str) -> LoadError {
    LoadError::Malformed(why.to_string())
}

fn be16(b: &[u8]) -> u16 {
    u16::from_be_bytes([b[0], b[1]])
}

fn be32(b: &[u8]) -> u32 {
    u32::from_be_bytes([b[0], b[1], b[2], b[3]])
}

/// The SMF inside a RIFF `RMID` file (its `data` chunk), or `data` itself.
fn unwrap_rmid(data: &[u8]) -> Result<&[u8], LoadError> {
    if !data.starts_with(b"RIFF") {
        return Ok(data);
    }
    let mut at = 12usize;
    while at + 8 <= data.len() {
        let id = &data[at..at + 4];
        let len = u32::from_le_bytes([data[at + 4], data[at + 5], data[at + 6], data[at + 7]]) as usize;
        let body = at + 8;
        let end = body.saturating_add(len).min(data.len());
        if id == b"data" {
            return Ok(&data[body..end]);
        }
        at = end.saturating_add(len & 1);
    }
    Err(bad("RMID without a data chunk"))
}

/// A variable-length quantity at `*pos` (at most four bytes).
fn vlq(b: &[u8], pos: &mut usize) -> Option<u32> {
    let mut v = 0u32;
    for i in 0..4 {
        let x = *b.get(*pos)?;
        *pos += 1;
        v = (v << 7) | (x & 0x7F) as u32;
        if x & 0x80 == 0 {
            return Some(v);
        }
        if i == 3 {
            return None;
        }
    }
    None
}

/// Read the file into a [`Song`].
pub fn read(data: &[u8], caps: &Caps, ctl: &LoadCtl<'_>) -> Result<Song, LoadError> {
    let data = unwrap_rmid(data)?;
    if data.len() < 14 || !data.starts_with(b"MThd") {
        return Err(bad("no MThd header"));
    }
    let hlen = be32(&data[4..8]) as usize;
    if hlen < 6 || 8 + hlen > data.len() {
        return Err(bad("short MThd header"));
    }
    let mut song = Song { format: be16(&data[8..10]), declared_tracks: be16(&data[10..12]), ..Song::default() };
    let div = be16(&data[12..14]);
    if div & 0x8000 != 0 {
        let fps = (-((div >> 8) as u8 as i8) as i16).clamp(0, 255) as u8;
        let tpf = (div & 0xFF) as u8;
        if fps == 0 || tpf == 0 {
            return Err(bad("bad SMPTE division"));
        }
        song.smpte = Some((fps, tpf));
    } else {
        if div == 0 {
            return Err(bad("zero ticks per quarter note"));
        }
        song.ppq = div;
    }
    if song.format > 2 {
        song.warnings.push(tr!("viewer-cad-midi-warn-format", format = song.format as u64).to_string());
    }
    let max_notes = usize::try_from(caps.max_entities).unwrap_or(usize::MAX).max(1);
    let max_events = max_notes.saturating_mul(8);
    let mut events = 0usize;
    let mut notes = 0usize;
    let mut at = 8 + hlen;
    let mut cut = false;
    while at + 8 <= data.len() {
        ctl.check()?;
        let id = &data[at..at + 4];
        let len = be32(&data[at + 4..at + 8]) as usize;
        let body = at + 8;
        let end = body.saturating_add(len);
        let end = if end > data.len() {
            cut = true;
            data.len()
        } else {
            end
        };
        at = end;
        if id != b"MTrk" {
            continue;
        }
        if song.tracks.len() >= MAX_TRACKS {
            song.warnings.push(tr!("viewer-cad-midi-warn-tracks", count = MAX_TRACKS as u64).to_string());
            break;
        }
        let idx = song.tracks.len() as u16;
        let t = read_track(&data[body..end], idx, &mut song, &mut events, max_events, &mut notes, max_notes, ctl)?;
        song.tracks.push(t);
        if events >= max_events {
            break;
        }
    }
    if cut {
        song.warnings.push(tr!("viewer-cad-midi-warn-cut").to_string());
    }
    if song.tracks.is_empty() {
        return Err(bad("no MTrk chunks"));
    }
    if song.capped {
        song.warnings.push(tr!("viewer-cad-midi-warn-capped", count = max_notes as u64).to_string());
    }
    song.tempos.sort_by_key(|t| t.0);
    song.tempo_secs = song.tempo_secs(&song.tempos);
    for i in 0..song.tracks.len() {
        song.tracks[i].tempos.sort_by_key(|t| t.0);
        let secs = song.tempo_secs(&song.tracks[i].tempos);
        song.tracks[i].tempo_secs = secs;
    }
    song.time_sigs.sort_by_key(|t| t.0);
    song.key_sigs.sort_by_key(|t| t.0);
    song.markers.sort_by_key(|m| m.tick);
    if song.format == 2 {
        let mut offset = 0.0;
        for i in 0..song.tracks.len() {
            song.tracks[i].offset_s = offset;
            let end = song.tracks[i].end;
            offset += song.track_seconds(i, end);
        }
    }
    Ok(song)
}

#[allow(clippy::too_many_arguments)]
fn read_track(
    b: &[u8],
    idx: u16,
    song: &mut Song,
    events: &mut usize,
    max_events: usize,
    notes: &mut usize,
    max_notes: usize,
    ctl: &LoadCtl<'_>,
) -> Result<Track, LoadError> {
    let mut t = Track::default();
    let mut pos = 0usize;
    let mut tick = 0u64;
    let mut running: Option<u8> = None;
    let mut open: HashMap<(u8, u8), VecDeque<(u64, u8)>> = HashMap::new();
    let format2 = song.format == 2;
    let broken = loop {
        if pos >= b.len() {
            break false;
        }
        *events += 1;
        if *events > max_events {
            song.capped = true;
            break false;
        }
        if (*events).is_multiple_of(4096) {
            ctl.check()?;
        }
        let Some(delta) = vlq(b, &mut pos) else { break true };
        tick = tick.saturating_add(delta as u64);
        let Some(&first) = b.get(pos) else { break true };
        let status = if first & 0x80 != 0 {
            pos += 1;
            first
        } else {
            match running {
                Some(s) => s,
                None => break true,
            }
        };
        match status {
            0x80..=0xEF => {
                running = Some(status);
                let n = if matches!(status & 0xF0, 0xC0 | 0xD0) { 1 } else { 2 };
                let Some(d) = b.get(pos..pos + n) else { break true };
                pos += n;
                let ch = status & 0x0F;
                match status & 0xF0 {
                    0x90 if d[1] > 0 => open.entry((ch, d[0] & 0x7F)).or_default().push_back((tick, d[1])),
                    0x80 | 0x90 => {
                        if let Some((start, vel)) = open.get_mut(&(ch, d[0] & 0x7F)).and_then(VecDeque::pop_front) {
                            push_note(&mut t, song, notes, max_notes, idx, ch, d[0] & 0x7F, vel, start, tick);
                        }
                    }
                    0xC0 => {
                        t.programs.entry(ch).or_insert(d[0] & 0x7F);
                    }
                    _ => {}
                }
            }
            0xF0 | 0xF7 => {
                running = None;
                let Some(len) = vlq(b, &mut pos) else { break true };
                pos = pos.saturating_add(len as usize);
                if pos > b.len() {
                    break true;
                }
            }
            0xFF => {
                running = None;
                let Some(&ty) = b.get(pos) else { break true };
                pos += 1;
                let Some(len) = vlq(b, &mut pos) else { break true };
                let Some(d) = b.get(pos..pos.saturating_add(len as usize)) else { break true };
                pos += len as usize;
                let text = || clean_max(String::from_utf8_lossy(d).trim(), TEXT_MAX);
                match ty {
                    0x2F => break false,
                    0x51 if d.len() >= 3 => {
                        let us = ((d[0] as u32) << 16) | ((d[1] as u32) << 8) | d[2] as u32;
                        if us > 0 {
                            if format2 {
                                t.tempos.push((tick, us));
                            } else {
                                song.tempos.push((tick, us));
                            }
                        }
                    }
                    0x58 if d.len() >= 2 && d[0] > 0 && d[1] <= 6 && song.time_sigs.len() < MAX_BARS => {
                        song.time_sigs.push((tick, d[0], 1u8 << d[1]));
                    }
                    0x59 if d.len() >= 2 && song.key_sigs.len() < 256 => {
                        song.key_sigs.push((tick, (d[0] as i8).clamp(-7, 7), d[1] == 1));
                    }
                    0x03 if t.name.is_empty() => t.name = text(),
                    0x04 if t.instrument.is_empty() => t.instrument = text(),
                    0x06 | 0x07 if song.markers.len() < MAX_MARKERS => {
                        let s = text();
                        if !s.is_empty() {
                            song.markers.push(Mark { tick, text: s });
                        }
                    }
                    0x05 => song.lyrics += 1,
                    _ => {}
                }
            }
            // System common / real-time bytes have no place in a file: stop the track.
            _ => break true,
        }
    };
    if broken {
        song.warnings.push(tr!("viewer-cad-midi-warn-broken-track", track = (idx as u64) + 1).to_string());
    }
    t.end = tick;
    // Notes still sounding at the end of the track end there.
    let mut left: Vec<((u8, u8), (u64, u8))> =
        open.into_iter().flat_map(|(k, q)| q.into_iter().map(move |v| (k, v))).collect();
    left.sort_by_key(|(k, v)| (v.0, *k));
    for ((ch, pitch), (start, vel)) in left {
        push_note(&mut t, song, notes, max_notes, idx, ch, pitch, vel, start, tick.max(start));
    }
    t.notes.sort_by_key(|n| (n.start, n.pitch));
    Ok(t)
}

#[allow(clippy::too_many_arguments)]
fn push_note(
    t: &mut Track,
    song: &mut Song,
    notes: &mut usize,
    max_notes: usize,
    track: u16,
    channel: u8,
    pitch: u8,
    velocity: u8,
    start: u64,
    end: u64,
) {
    if *notes >= max_notes {
        song.capped = true;
        return;
    }
    *notes += 1;
    t.notes.push(Note { track, channel, pitch, velocity, start, end });
}

impl Song {
    /// Seconds per tick at `us` microseconds per quarter.
    fn tick_s(&self, us: u32) -> f64 {
        match self.smpte {
            Some((fps, tpf)) => 1.0 / (fps as f64 * tpf as f64),
            None => us as f64 / 1e6 / self.ppq.max(1) as f64,
        }
    }

    fn tempo_map(&self, track: usize) -> (&[(u64, u32)], &[f64]) {
        if self.format == 2 {
            self.tracks.get(track).map_or((&[][..], &[][..]), |t| (&t.tempos[..], &t.tempo_secs[..]))
        } else {
            (&self.tempos, &self.tempo_secs)
        }
    }

    /// Seconds at each change of a sorted tempo map (from 120 BPM at tick 0).
    fn tempo_secs(&self, map: &[(u64, u32)]) -> Vec<f64> {
        let mut out = Vec::with_capacity(map.len());
        let (mut s, mut at, mut us) = (0.0, 0u64, 500_000u32);
        for &(t, u) in map {
            s += (t - at) as f64 * self.tick_s(us);
            out.push(s);
            at = t;
            us = u;
        }
        out
    }

    /// Seconds from the start of track `track` to `tick` (its tempo map applied; a binary
    /// search, so many tempo changes stay cheap).
    pub fn track_seconds(&self, track: usize, tick: u64) -> f64 {
        let (map, secs) = self.tempo_map(track);
        let i = map.partition_point(|&(t, _)| t < tick);
        match i.checked_sub(1) {
            Some(j) if j < secs.len() => secs[j] + (tick - map[j].0) as f64 * self.tick_s(map[j].1),
            _ => tick as f64 * self.tick_s(500_000),
        }
    }

    /// Seconds from the start of the piece to `tick` of track `track`.
    pub fn seconds(&self, track: usize, tick: u64) -> f64 {
        let off = if self.format == 2 { self.tracks.get(track).map_or(0.0, |t| t.offset_s) } else { 0.0 };
        off + self.track_seconds(track, tick)
    }

    /// The length of the piece in seconds.
    pub fn duration(&self) -> f64 {
        if self.format == 2 {
            return self.tracks.last().map_or(0.0, |t| t.offset_s + self.track_seconds(self.tracks.len() - 1, t.end));
        }
        let end = self.tracks.iter().map(|t| t.end).max().unwrap_or(0);
        self.seconds(0, end)
    }

    pub fn note_count(&self) -> usize {
        self.tracks.iter().map(|t| t.notes.len()).sum()
    }
}

/// General MIDI program names (program 0..=127).
pub const GM_PROGRAMS: [&str; 128] = [
    "Acoustic Grand Piano",
    "Bright Acoustic Piano",
    "Electric Grand Piano",
    "Honky-tonk Piano",
    "Electric Piano 1",
    "Electric Piano 2",
    "Harpsichord",
    "Clavinet",
    "Celesta",
    "Glockenspiel",
    "Music Box",
    "Vibraphone",
    "Marimba",
    "Xylophone",
    "Tubular Bells",
    "Dulcimer",
    "Drawbar Organ",
    "Percussive Organ",
    "Rock Organ",
    "Church Organ",
    "Reed Organ",
    "Accordion",
    "Harmonica",
    "Tango Accordion",
    "Acoustic Guitar (nylon)",
    "Acoustic Guitar (steel)",
    "Electric Guitar (jazz)",
    "Electric Guitar (clean)",
    "Electric Guitar (muted)",
    "Overdriven Guitar",
    "Distortion Guitar",
    "Guitar Harmonics",
    "Acoustic Bass",
    "Electric Bass (finger)",
    "Electric Bass (pick)",
    "Fretless Bass",
    "Slap Bass 1",
    "Slap Bass 2",
    "Synth Bass 1",
    "Synth Bass 2",
    "Violin",
    "Viola",
    "Cello",
    "Contrabass",
    "Tremolo Strings",
    "Pizzicato Strings",
    "Orchestral Harp",
    "Timpani",
    "String Ensemble 1",
    "String Ensemble 2",
    "Synth Strings 1",
    "Synth Strings 2",
    "Choir Aahs",
    "Voice Oohs",
    "Synth Voice",
    "Orchestra Hit",
    "Trumpet",
    "Trombone",
    "Tuba",
    "Muted Trumpet",
    "French Horn",
    "Brass Section",
    "Synth Brass 1",
    "Synth Brass 2",
    "Soprano Sax",
    "Alto Sax",
    "Tenor Sax",
    "Baritone Sax",
    "Oboe",
    "English Horn",
    "Bassoon",
    "Clarinet",
    "Piccolo",
    "Flute",
    "Recorder",
    "Pan Flute",
    "Blown Bottle",
    "Shakuhachi",
    "Whistle",
    "Ocarina",
    "Lead 1 (square)",
    "Lead 2 (sawtooth)",
    "Lead 3 (calliope)",
    "Lead 4 (chiff)",
    "Lead 5 (charang)",
    "Lead 6 (voice)",
    "Lead 7 (fifths)",
    "Lead 8 (bass + lead)",
    "Pad 1 (new age)",
    "Pad 2 (warm)",
    "Pad 3 (polysynth)",
    "Pad 4 (choir)",
    "Pad 5 (bowed)",
    "Pad 6 (metallic)",
    "Pad 7 (halo)",
    "Pad 8 (sweep)",
    "FX 1 (rain)",
    "FX 2 (soundtrack)",
    "FX 3 (crystal)",
    "FX 4 (atmosphere)",
    "FX 5 (brightness)",
    "FX 6 (goblins)",
    "FX 7 (echoes)",
    "FX 8 (sci-fi)",
    "Sitar",
    "Banjo",
    "Shamisen",
    "Koto",
    "Kalimba",
    "Bagpipe",
    "Fiddle",
    "Shanai",
    "Tinkle Bell",
    "Agogo",
    "Steel Drums",
    "Woodblock",
    "Taiko Drum",
    "Melodic Tom",
    "Synth Drum",
    "Reverse Cymbal",
    "Guitar Fret Noise",
    "Breath Noise",
    "Seashore",
    "Bird Tweet",
    "Telephone Ring",
    "Helicopter",
    "Applause",
    "Gunshot",
];

/// The instrument of `program` on `channel` (channel 10 is percussion in General MIDI).
pub fn instrument(channel: u8, program: u8) -> String {
    if channel == 9 {
        tr!("viewer-cad-midi-percussion").to_string()
    } else {
        GM_PROGRAMS[(program & 0x7F) as usize].to_string()
    }
}

const NOTE_NAMES: [&str; 12] = ["C", "C♯", "D", "D♯", "E", "F", "F♯", "G", "G♯", "A", "A♯", "B"];

/// `C4` for 60.
pub fn note_name(pitch: u8) -> String {
    format!("{}{}", NOTE_NAMES[(pitch % 12) as usize], pitch as i32 / 12 - 1)
}

fn is_black(pitch: u8) -> bool {
    matches!(pitch % 12, 1 | 3 | 6 | 8 | 10)
}

/// `C major`, `A minor` (`sf`: sharps, negative for flats).
pub fn key_name(sf: i8, minor: bool) -> String {
    const MAJOR: [&str; 15] = ["C♭", "G♭", "D♭", "A♭", "E♭", "B♭", "F", "C", "G", "D", "A", "E", "B", "F♯", "C♯"];
    const MINOR: [&str; 15] = ["A♭", "E♭", "B♭", "F", "C", "G", "D", "A", "E", "B", "F♯", "C♯", "G♯", "D♯", "A♯"];
    let i = (sf.clamp(-7, 7) + 7) as usize;
    if minor {
        tr!("viewer-cad-midi-key-minor", key = MINOR[i]).to_string()
    } else {
        tr!("viewer-cad-midi-key-major", key = MAJOR[i]).to_string()
    }
}

/// `3:07.5`.
pub fn fmt_duration(s: f64) -> String {
    let s = if s.is_finite() { s.max(0.0) } else { 0.0 };
    let m = (s / 60.0).floor();
    format!("{}:{:04.1}", m as u64, s - m * 60.0)
}

/// Layer colours (distinct hues that read on dark and light backgrounds).
const PALETTE: [Rgba; 12] = [
    [0x4E, 0x9B, 0xF5, 255],
    [0xF2, 0x8C, 0x38, 255],
    [0x3F, 0xB9, 0x7A, 255],
    [0xE0, 0x56, 0x6B, 255],
    [0x9B, 0x7B, 0xF0, 255],
    [0xD8, 0xB6, 0x2E, 255],
    [0x2F, 0xB8, 0xC4, 255],
    [0xE0, 0x74, 0xC8, 255],
    [0x8B, 0xC3, 0x4A, 255],
    [0xC9, 0x8A, 0x5B, 255],
    [0x6F, 0x8F, 0xD8, 255],
    [0xB0, 0xB0, 0xB0, 255],
];
/// Shading of black-key rows and bar lines (grey, mostly transparent).
const SHADE: Rgba = [128, 128, 128, 34];
const GRID: Rgba = [128, 128, 128, 90];
/// Markers use the ink colour: none of the layer colours.
const MARKER: Rgba = INK;

/// Parse a MIDI file into a piano-roll scene.
pub fn parse(data: &[u8], caps: &Caps, ctl: &LoadCtl<'_>) -> Result<Scene2D, LoadError> {
    let song = read(data, caps, ctl)?;
    ctl.check()?;
    Ok(scene(&song))
}

fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Shape {
    let l = vec![[x0, y0], [x1, y0], [x1, y1], [x0, y1]];
    let tris = vec![l[0], l[1], l[2], l[0], l[2], l[3]];
    Shape::Fill { loops: vec![l], tris, hatch: false }
}

fn text(at: [f64; 2], height: f64, s: String, h: HAlign, v: VAlign) -> Shape {
    Shape::Text { at, height, rotation: 0.0, text: s, h, v }
}

/// Build the piano roll of `song`.
pub fn scene(song: &Song) -> Scene2D {
    let mut s = Scene2D::empty(Format::Midi);
    let duration = song.duration();
    let all = song.tracks.iter().flat_map(|t| t.notes.iter());
    let (lo, hi) = all.fold((127u8, 0u8), |(lo, hi), n| (lo.min(n.pitch), hi.max(n.pitch)));
    let have_notes = lo <= hi;
    let (lo, hi) = if have_notes { (lo.saturating_sub(2), (hi + 2).min(127)) } else { (48, 72) };
    let span = (hi - lo) as f64 + 1.0;
    let width = duration.max(1.0);
    // One row per semitone, sized so the piece is about 2.5 times wider than tall.
    let row = (width / (span * 2.5)).clamp(0.01, 2.0);
    let y = |p: u8| (p - lo) as f64 * row;
    let top = span * row;

    // Layers: keys, bars, markers, then the notes (per track, or per channel).
    let tracks_with_notes = song.tracks.iter().filter(|t| !t.notes.is_empty()).count();
    let by_channel = tracks_with_notes <= 1;
    s.layers.push(Layer {
        name: tr!("viewer-cad-midi-layer-keys").into(),
        color: GRID,
        visible: true,
        ..Layer::default()
    });
    s.layers.push(Layer {
        name: tr!("viewer-cad-midi-layer-bars").into(),
        color: GRID,
        visible: true,
        ..Layer::default()
    });
    s.layers.push(Layer {
        name: tr!("viewer-cad-midi-layer-markers").into(),
        color: MARKER,
        visible: true,
        ..Layer::default()
    });
    const KEYS: u32 = 0;
    const BARS: u32 = 1;
    const MARKS: u32 = 2;
    let ent = |s: &mut Scene2D, layer: u32, color: Rgba, shape: Shape| {
        s.entities.push(Entity { layer, color, weight_mm: 0.0, shape });
        if let Some(l) = s.layers.get_mut(layer as usize) {
            l.entities += 1;
        }
    };

    // Key rows: black keys shaded, C rows labelled at the left.
    let label_h = row * 0.7;
    for p in lo..=hi {
        if is_black(p) {
            ent(&mut s, KEYS, SHADE, rect(0.0, y(p), width, y(p) + row));
        }
        if p % 12 == 0 {
            ent(&mut s, KEYS, GRID, Shape::Polyline { points: vec![[0.0, y(p)], [width, y(p)]], closed: false });
            ent(
                &mut s,
                KEYS,
                INK,
                text([-row * 0.4, y(p) + row / 2.0], label_h, note_name(p), HAlign::Right, VAlign::Middle),
            );
        }
    }

    // Bar lines and numbers (not for SMPTE timing: no beats).
    if song.smpte.is_none() && song.ppq > 0 {
        let end = song.tracks.iter().map(|t| t.end).max().unwrap_or(0);
        let sigs: Vec<(u64, u8, u8)> = if song.time_sigs.is_empty() { vec![(0, 4, 4)] } else { song.time_sigs.clone() };
        let mut tick = 0u64;
        let mut bar = 1u64;
        let mut si = 0usize;
        while tick <= end && (bar as usize) <= MAX_BARS {
            while si + 1 < sigs.len() && sigs[si + 1].0 <= tick {
                si += 1;
            }
            let (_, num, den) = sigs[si];
            let len = (song.ppq as u64 * 4 * num as u64 / den.max(1) as u64).max(1);
            let x = song.seconds(0, tick);
            ent(&mut s, BARS, GRID, Shape::Polyline { points: vec![[x, 0.0], [x, top]], closed: false });
            ent(
                &mut s,
                BARS,
                INK,
                text([x + row * 0.2, top + row * 0.3], row * 0.8, bar.to_string(), HAlign::Left, VAlign::Bottom),
            );
            tick = tick.saturating_add(len);
            bar += 1;
        }
    }

    // Markers.
    for m in song.markers.iter().take(MAX_MARKERS) {
        let x = song.seconds(0, m.tick);
        ent(&mut s, MARKS, MARKER, Shape::Polyline { points: vec![[x, 0.0], [x, top + row * 2.0]], closed: false });
        ent(
            &mut s,
            MARKS,
            MARKER,
            text([x + row * 0.2, top + row * 2.0], row * 0.9, m.text.clone(), HAlign::Left, VAlign::Top),
        );
    }

    // Notes.
    let mut layer_of: BTreeMap<(u16, u8), u32> = BTreeMap::new();
    let mut keys: BTreeSet<(u16, u8)> = BTreeSet::new();
    for t in &song.tracks {
        for n in &t.notes {
            keys.insert(if by_channel { (0, n.channel) } else { (n.track, 0) });
        }
    }
    for (i, k) in keys.iter().enumerate() {
        let color = PALETTE[i % PALETTE.len()];
        let name = if by_channel {
            let prog = song.tracks.iter().find_map(|t| t.programs.get(&k.1).copied()).unwrap_or(0);
            tr!("viewer-cad-midi-layer-channel", channel = k.1 as u64 + 1, instrument = instrument(k.1, prog))
                .to_string()
        } else {
            let t = &song.tracks[k.0 as usize];
            if t.name.is_empty() {
                tr!("viewer-cad-midi-layer-track", track = k.0 as u64 + 1).to_string()
            } else {
                t.name.clone()
            }
        };
        layer_of.insert(*k, s.layers.len() as u32);
        s.layers.push(Layer { name, color, visible: true, ..Layer::default() });
    }
    let min_w = row * 0.15;
    for t in &song.tracks {
        for n in &t.notes {
            let k = if by_channel { (0, n.channel) } else { (n.track, 0) };
            let layer = layer_of[&k];
            let mut c = s.layers[layer as usize].color;
            c[3] = 150 + (n.velocity.min(127) as u32 * 105 / 127) as u8;
            let x0 = song.seconds(n.track as usize, n.start);
            let x1 = song.seconds(n.track as usize, n.end).max(x0 + min_w);
            let yy = y(n.pitch);
            ent(&mut s, layer, c, rect(x0, yy + row * 0.08, x1, yy + row * 0.92));
        }
    }

    let left = -row * 0.4 - label_h * 3.0;
    s.bounds = Some([[left, -row * 0.5], [width, top + row * 3.0]]);
    s.index = SpatialIndex::build(&s.entities, s.bounds);
    s.facts = facts(song, duration);
    s.warnings = song.warnings.clone();
    s
}

fn facts(song: &Song, duration: f64) -> Vec<(String, String)> {
    let mut f = Vec::new();
    let fmt = match song.format {
        0 => tr!("viewer-cad-midi-format-0"),
        1 => tr!("viewer-cad-midi-format-1"),
        2 => tr!("viewer-cad-midi-format-2"),
        _ => "?",
    };
    f.push((tr!("viewer-cad-midi-fact-format").to_string(), format!("{} ({fmt})", song.format)));
    // A title: the first track's name in formats 0 / 1 when that track has no notes, or the
    // only track's name.
    if song.format != 2
        && let Some(t) = song.tracks.first()
        && !t.name.is_empty()
        && (t.notes.is_empty() || song.tracks.len() == 1)
    {
        f.push((tr!("viewer-cad-midi-fact-title").to_string(), t.name.clone()));
    }
    f.push((tr!("viewer-cad-midi-fact-tracks").to_string(), song.tracks.len().to_string()));
    let division = match song.smpte {
        Some((fps, tpf)) => tr!("viewer-cad-midi-smpte", fps = fps as u64, ticks = tpf as u64).to_string(),
        None => tr!("viewer-cad-midi-ppq", ppq = song.ppq as u64).to_string(),
    };
    f.push((tr!("viewer-cad-midi-fact-division").to_string(), division));
    f.push((tr!("viewer-cad-midi-fact-duration").to_string(), fmt_duration(duration)));
    if song.smpte.is_none() {
        let mut maps: Vec<u32> = if song.format == 2 {
            song.tracks.iter().flat_map(|t| t.tempos.iter().map(|x| x.1)).collect()
        } else {
            song.tempos.iter().map(|x| x.1).collect()
        };
        let starts_default = if song.format == 2 { true } else { song.tempos.first().is_none_or(|t| t.0 > 0) };
        if starts_default {
            maps.insert(0, 500_000);
        }
        let bpm = |us: u32| 60_000_000.0 / us.max(1) as f64;
        let lo = maps.iter().map(|u| bpm(*u)).fold(f64::INFINITY, f64::min);
        let hi = maps.iter().map(|u| bpm(*u)).fold(0.0, f64::max);
        let tempo = if (hi - lo).abs() < 0.05 {
            tr!("viewer-cad-midi-bpm", bpm = format!("{lo:.0}")).to_string()
        } else {
            tr!(
                "viewer-cad-midi-bpm-range",
                lo = format!("{lo:.0}"),
                hi = format!("{hi:.0}"),
                changes = maps.len() as u64 - 1
            )
            .to_string()
        };
        f.push((tr!("viewer-cad-midi-fact-tempo").to_string(), tempo));
    }
    let mut sigs: Vec<String> = Vec::new();
    for (_, n, d) in &song.time_sigs {
        let s = format!("{n}/{d}");
        if !sigs.contains(&s) {
            sigs.push(s);
        }
        if sigs.len() >= 6 {
            break;
        }
    }
    f.push((
        tr!("viewer-cad-midi-fact-time-signature").to_string(),
        if sigs.is_empty() { "4/4".to_string() } else { sigs.join(", ") },
    ));
    if let Some((_, sf, mi)) = song.key_sigs.first() {
        f.push((tr!("viewer-cad-midi-fact-key").to_string(), key_name(*sf, *mi)));
    }
    f.push((tr!("viewer-cad-midi-fact-notes").to_string(), song.note_count().to_string()));
    let mut inst: Vec<String> = Vec::new();
    let mut note_chs: BTreeSet<u8> = BTreeSet::new();
    for t in &song.tracks {
        note_chs.extend(t.notes.iter().map(|n| n.channel));
    }
    for ch in &note_chs {
        let prog = song.tracks.iter().find_map(|t| t.programs.get(ch).copied()).unwrap_or(0);
        let name = instrument(*ch, prog);
        if !inst.contains(&name) {
            inst.push(name);
        }
    }
    if !inst.is_empty() {
        f.push((tr!("viewer-cad-midi-fact-instruments").to_string(), inst.join("\n")));
    }
    if !song.markers.is_empty() {
        f.push((tr!("viewer-cad-midi-fact-markers").to_string(), song.markers.len().to_string()));
    }
    if song.lyrics > 0 {
        f.push((tr!("viewer-cad-midi-fact-lyrics").to_string(), song.lyrics.to_string()));
    }
    f
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A minimal SMF writer for tests.
    pub(crate) struct Smf {
        pub format: u16,
        pub div: u16,
        pub tracks: Vec<Vec<u8>>,
    }

    pub(crate) fn v(mut x: u32) -> Vec<u8> {
        let mut out = vec![(x & 0x7F) as u8];
        x >>= 7;
        while x > 0 {
            out.insert(0, 0x80 | (x & 0x7F) as u8);
            x >>= 7;
        }
        out
    }

    impl Smf {
        pub(crate) fn bytes(&self) -> Vec<u8> {
            let mut b = b"MThd".to_vec();
            b.extend(6u32.to_be_bytes());
            b.extend(self.format.to_be_bytes());
            b.extend((self.tracks.len() as u16).to_be_bytes());
            b.extend(self.div.to_be_bytes());
            for t in &self.tracks {
                b.extend(b"MTrk");
                b.extend((t.len() as u32).to_be_bytes());
                b.extend(t);
            }
            b
        }
    }

    /// Track bytes from `(delta, event bytes)` pairs (end of track appended).
    pub(crate) fn track(ev: &[(u32, &[u8])]) -> Vec<u8> {
        let mut t = Vec::new();
        for (d, e) in ev {
            t.extend(v(*d));
            t.extend_from_slice(e);
        }
        t.extend([0, 0xFF, 0x2F, 0]);
        t
    }

    fn meta(ty: u8, d: &[u8]) -> Vec<u8> {
        let mut m = vec![0xFF, ty];
        m.extend(v(d.len() as u32));
        m.extend_from_slice(d);
        m
    }

    pub(crate) fn sample() -> Vec<u8> {
        let tempo = meta(0x51, &[0x07, 0xA1, 0x20]); // 500000 µs = 120 BPM
        let ts = meta(0x58, &[3, 2, 24, 8]); // 3/4
        let ks = meta(0x59, &[0xFE, 0]); // B♭ major
        let name = meta(0x03, b"Song\x1B[31m");
        let mark = meta(0x06, b"Verse");
        let conductor = track(&[(0, &name), (0, &tempo), (0, &ts), (0, &ks), (960, &mark)]);
        let piano_name = meta(0x03, b"Piano");
        let sysex = [0xF0, 0x05, 0x7E, 0x7F, 0x09, 0x01, 0xF7];
        // Running status: the second note on and the note offs reuse 0x90.
        let piano = track(&[
            (0, &piano_name),
            (0, &[0xC0, 0]),
            (0, &sysex),
            (0, &[0x90, 60, 100]),
            (0, &[64, 90]),
            (480, &[60, 0]),
            (0, &[64, 0]),
            (0, &[0x99, 36, 120]),
            (240, &[0x89, 36, 0]),
        ]);
        Smf { format: 1, div: 480, tracks: vec![conductor, piano] }.bytes()
    }

    #[test]
    fn reads_format_1_with_running_status_and_meta() {
        let caps = Caps::default();
        let song = read(&sample(), &caps, &LoadCtl::default()).unwrap();
        assert_eq!((song.format, song.ppq, song.tracks.len()), (1, 480, 2));
        assert_eq!(song.tempos, vec![(0, 500_000)]);
        assert_eq!(song.time_sigs, vec![(0, 3, 4)]);
        assert_eq!(song.key_sigs, vec![(0, -2, false)]);
        assert_eq!(song.markers, vec![Mark { tick: 960, text: "Verse".into() }]);
        assert!(!song.tracks[0].name.chars().any(char::is_control), "{:?}", song.tracks[0].name);
        let n = &song.tracks[1].notes;
        assert_eq!(n.len(), 3);
        assert_eq!((n[0].pitch, n[0].start, n[0].end), (60, 0, 480));
        assert_eq!((n[1].pitch, n[1].velocity), (64, 90));
        assert_eq!((n[2].channel, n[2].pitch, n[2].start, n[2].end), (9, 36, 480, 720));
        // 960 ticks at 480 PPQ and 120 BPM: one second.
        assert!((song.seconds(1, 960) - 1.0).abs() < 1e-9);
        assert!((song.duration() - 1.0).abs() < 1e-9, "{}", song.duration());
        assert!(song.warnings.is_empty(), "{:?}", song.warnings);
    }

    #[test]
    fn builds_a_piano_roll_with_facts() {
        let s = parse(&sample(), &Caps::default(), &LoadCtl::default()).unwrap();
        assert_eq!(s.format, Format::Midi);
        let notes = s.entities.iter().filter(|e| e.layer >= 3).count();
        assert_eq!(notes, 3);
        // Two tracks but only one with notes: layers per channel (piano and drums).
        assert_eq!(s.layers.len(), 5);
        assert!(s.layers[3].name.contains("Acoustic Grand Piano"), "{}", s.layers[3].name);
        let [lo, hi] = s.bounds.unwrap();
        assert!(lo[0] < 0.0 && hi[0] >= 1.0 && hi[1] > lo[1]);
        let fact = |k: &str| s.facts.iter().find(|(a, _)| a == k).map(|(_, v)| v.clone());
        assert_eq!(fact(tr!("viewer-cad-midi-fact-notes")).as_deref(), Some("3"));
        assert_eq!(fact(tr!("viewer-cad-midi-fact-time-signature")).as_deref(), Some("3/4"));
        assert!(fact(tr!("viewer-cad-midi-fact-tempo")).unwrap().contains("120"));
        assert!(fact(tr!("viewer-cad-midi-fact-key")).unwrap().contains("B♭"));
        assert!(fact(tr!("viewer-cad-midi-fact-instruments")).unwrap().contains('\n'));
        assert_eq!(s.index.boxes.len(), s.entities.len());
        // Bar lines in 3/4: 1440 ticks per bar over 960 ticks → bar 1 only.
        assert_eq!(s.entities.iter().filter(|e| e.layer == 1 && matches!(e.shape, Shape::Polyline { .. })).count(), 1);
    }

    #[test]
    fn tempo_changes_and_format_2_and_smpte() {
        // Format 0: 120 BPM for one beat, then 60 BPM for one beat → 0.5 s + 1 s.
        let t60 = meta(0x51, &[0x0F, 0x42, 0x40]);
        let tr0 = track(&[(0, &[0x90, 60, 64]), (480, &t60), (480, &[0x80, 60, 0])]);
        let song = read(
            &Smf { format: 0, div: 480, tracks: vec![tr0.clone()] }.bytes(),
            &Caps::default(),
            &LoadCtl::default(),
        )
        .unwrap();
        assert!((song.duration() - 1.5).abs() < 1e-9, "{}", song.duration());
        let s = scene(&song);
        assert!(s.facts.iter().any(|(_, v)| v.contains("60") && v.contains("120")), "{:?}", s.facts);
        // Format 2: the patterns play one after another.
        let song = read(
            &Smf { format: 2, div: 480, tracks: vec![tr0.clone(), tr0] }.bytes(),
            &Caps::default(),
            &LoadCtl::default(),
        )
        .unwrap();
        assert!((song.tracks[1].offset_s - 1.5).abs() < 1e-9);
        assert!((song.duration() - 3.0).abs() < 1e-9);
        // SMPTE 25 fps × 40 ticks = 1000 ticks per second.
        let div = ((-25i8 as u8 as u16) << 8) | 40;
        let tr = track(&[(0, &[0x90, 60, 64]), (2000, &[0x80, 60, 0])]);
        let song =
            read(&Smf { format: 0, div, tracks: vec![tr] }.bytes(), &Caps::default(), &LoadCtl::default()).unwrap();
        assert_eq!(song.smpte, Some((25, 40)));
        assert!((song.duration() - 2.0).abs() < 1e-9);
    }

    #[test]
    fn rmid_wrapper_and_sniff() {
        let smf = sample();
        let mut riff = b"RIFF".to_vec();
        riff.extend(((smf.len() + 12) as u32).to_le_bytes());
        riff.extend(b"RMIDdata");
        riff.extend((smf.len() as u32).to_le_bytes());
        riff.extend(&smf);
        assert!(sniff(&riff) && sniff(&smf) && !sniff(b"RIFF\0\0\0\0WAVEfmt "));
        assert_eq!(read(&riff, &Caps::default(), &LoadCtl::default()).unwrap().note_count(), 3);
    }

    #[test]
    fn caps_and_hostile_input() {
        let caps = Caps { max_entities: 2, ..Caps::default() };
        let song = read(&sample(), &caps, &LoadCtl::default()).unwrap();
        assert!(song.note_count() <= 2 && song.capped);
        // Truncations at every length, bit flips and garbage never panic.
        let data = sample();
        for n in 0..data.len() {
            let _ = parse(&data[..n], &Caps::default(), &LoadCtl::default());
        }
        for i in 0..data.len() {
            let mut d = data.clone();
            d[i] ^= 0xFF;
            let _ = parse(&d, &Caps::default(), &LoadCtl::default());
        }
        // A huge declared chunk length, an endless VLQ and a data byte without status.
        let mut d = b"MThd\0\0\0\x06\0\x01\0\x01\x01\xE0MTrk\xFF\xFF\xFF\xFF".to_vec();
        d.extend([0xFF, 0xFF, 0xFF, 0xFF, 0x7F]);
        let r = parse(&d, &Caps::default(), &LoadCtl::default()).unwrap();
        assert!(!r.warnings.is_empty());
        let d = Smf { format: 0, div: 96, tracks: vec![vec![0, 0x40, 0x40]] }.bytes();
        assert!(!parse(&d, &Caps::default(), &LoadCtl::default()).unwrap().warnings.is_empty());
        assert!(parse(b"MThd\0\0\0\x06\0\0\0\x01\0\0", &Caps::default(), &LoadCtl::default()).is_err(), "zero PPQ");
        assert!(parse(b"not midi", &Caps::default(), &LoadCtl::default()).is_err());
        // A cancelled load stops.
        let gone = || true;
        assert_eq!(parse(&data, &Caps::default(), &LoadCtl::new(&gone)), Err(LoadError::Cancelled));
    }

    #[test]
    fn names() {
        assert_eq!(note_name(60), "C4");
        assert_eq!(note_name(0), "C-1");
        assert_eq!(fmt_duration(187.5), "3:07.5");
        assert_eq!(instrument(0, 40), "Violin");
        assert!(key_name(0, true).contains('A'));
    }
}
