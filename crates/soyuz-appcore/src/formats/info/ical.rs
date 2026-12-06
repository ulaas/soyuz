//! iCalendar (RFC 5545) and vCard (2.1 / 3.0 / RFC 6350 4.0) readers.
//!
//! Content lines are unfolded (a line starting with a space or tab continues the last
//! one; vCard 2.1 quoted-printable soft breaks too), split into name, parameters (quoted
//! values may hold `:` and `;`) and value, and grouped into components by
//! `BEGIN` / `END` (nesting capped at `[viewers] max_depth`, properties at
//! `max_entities`). Times with a `TZID` are converted to local time with the file's own
//! `VTIMEZONE` rules (yearly `BYMONTH` / `BYDAY` onsets); without them they are shown as
//! written, with the zone named.

use std::collections::HashMap;
use std::time::SystemTime;

use base64::Engine as _;
use chrono::{Datelike, Duration as CDuration, NaiveDate, NaiveDateTime, NaiveTime, TimeZone, Utc, Weekday};

use super::{
    Badge, InfoDoc, InfoRow, InfoSection, PHOTO_PX, Photo, SectionKind, Tone, clean_max, clean_text, fmt_naive,
};
use crate::formats::{Caps, Format, LoadCtl, LoadError};

/// Longest description / note shown.
pub const TEXT_MAX: usize = 600;
/// Largest embedded photo decoded (encoded bytes).
pub const PHOTO_MAX_BYTES: usize = 512 << 10;

/// One content line.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Prop {
    /// Upper-case, group prefix removed (`item1.TEL` → `TEL`).
    pub name: String,
    /// Upper-case names; values as written (quotes removed).
    pub params: Vec<(String, String)>,
    pub value: String,
}

impl Prop {
    pub fn param(&self, name: &str) -> Option<&str> {
        self.params.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }

    /// Every `TYPE` value, lower-case (`TYPE=home,work`, `TYPE=cell;TYPE=pref`, 2.1 bare
    /// `TEL;CELL`).
    pub fn types(&self) -> Vec<String> {
        self.params
            .iter()
            .filter(|(k, _)| k == "TYPE")
            .flat_map(|(_, v)| v.split(','))
            .map(|t| t.trim().to_ascii_lowercase())
            .filter(|t| !t.is_empty())
            .collect()
    }

    /// The value as text (escapes resolved; quoted-printable decoded).
    pub fn text(&self) -> String {
        unescape(&self.decoded())
    }

    fn decoded(&self) -> String {
        if self.param("ENCODING").is_some_and(|e| e.eq_ignore_ascii_case("QUOTED-PRINTABLE")) {
            quoted_printable(&self.value)
        } else {
            self.value.clone()
        }
    }

    /// Structured value parts (`N`, `ADR`, `ORG`), split on unescaped `;`.
    pub fn parts(&self) -> Vec<String> {
        split_unescaped(&self.decoded(), ';').iter().map(|p| unescape(p)).collect()
    }
}

/// A component (`VCALENDAR`, `VEVENT`, `VCARD`, …).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Comp {
    pub name: String,
    pub props: Vec<Prop>,
    pub children: Vec<Comp>,
}

impl Comp {
    pub fn get(&self, name: &str) -> Option<&Prop> {
        self.props.iter().find(|p| p.name == name)
    }

    pub fn all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Prop> + 'a {
        self.props.iter().filter(move |p| p.name == name)
    }

    pub fn text(&self, name: &str) -> Option<String> {
        self.get(name).map(Prop::text).filter(|t| !t.trim().is_empty())
    }

    pub fn kids<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Comp> + 'a {
        self.children.iter().filter(move |c| c.name == name)
    }
}

fn quoted_printable(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'=' {
            let hex = |c: u8| (c as char).to_digit(16);
            if let (Some(h), Some(l)) = (b.get(i + 1).and_then(|c| hex(*c)), b.get(i + 2).and_then(|c| hex(*c))) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
            i += 1;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// RFC 5545 / 6350 text escapes.
pub fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match it.next() {
            Some('n' | 'N') => out.push('\n'),
            Some(o) => out.push(o),
            None => out.push('\\'),
        }
    }
    out
}

fn split_unescaped(s: &str, sep: char) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut esc = false;
    for c in s.chars() {
        let cur = out.last_mut().expect("never empty");
        if esc {
            cur.push('\\');
            cur.push(c);
            esc = false;
        } else if c == '\\' {
            esc = true;
        } else if c == sep {
            out.push(String::new());
        } else {
            cur.push(c);
        }
    }
    out
}

/// Logical lines: folded continuations joined, quoted-printable soft breaks too.
pub fn unfold(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut qp_soft = false;
    for raw in text.split('\n') {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        if qp_soft && let Some(last) = out.last_mut() {
            last.pop(); // the soft-break `=`
            last.push_str(line.trim_start());
            qp_soft = line.ends_with('=');
            continue;
        }
        if (line.starts_with(' ') || line.starts_with('\t')) && !out.is_empty() {
            out.last_mut().expect("checked").push_str(&line[1..]);
        } else if line.is_empty() {
            continue;
        } else {
            out.push(line.to_string());
        }
        let last = out.last().expect("pushed");
        qp_soft = last.ends_with('=') && last.to_ascii_uppercase().contains("QUOTED-PRINTABLE");
    }
    out
}

/// One content line (`None`: not one).
pub fn parse_line(l: &str) -> Option<Prop> {
    let b = l.as_bytes();
    let end = b.iter().position(|c| *c == b';' || *c == b':')?;
    let full = l[..end].trim();
    if full.is_empty() {
        return None;
    }
    let name = full.rsplit('.').next().unwrap_or(full).to_ascii_uppercase();
    let mut params = Vec::new();
    let mut i = end;
    while i < b.len() && b[i] == b';' {
        i += 1;
        let ns = i;
        while i < b.len() && !matches!(b[i], b'=' | b';' | b':') {
            i += 1;
        }
        let pname = l[ns..i].trim().to_ascii_uppercase();
        if i < b.len() && b[i] == b'=' {
            i += 1;
            let mut val = String::new();
            loop {
                if i < b.len() && b[i] == b'"' {
                    let close = l[i + 1..].find('"').map(|p| i + 1 + p).unwrap_or(b.len());
                    val.push_str(&l[(i + 1).min(close)..close]);
                    i = (close + 1).min(b.len());
                } else {
                    let s = i;
                    while i < b.len() && !matches!(b[i], b';' | b':' | b',') {
                        i += 1;
                    }
                    val.push_str(&l[s..i]);
                }
                if i < b.len() && b[i] == b',' {
                    val.push(',');
                    i += 1;
                    continue;
                }
                break;
            }
            params.push((pname, val));
        } else if !pname.is_empty() {
            // vCard 2.1 bare parameters: `TEL;CELL`, `PHOTO;JPEG;ENCODING=BASE64`, `;BASE64`.
            match pname.as_str() {
                "BASE64" | "QUOTED-PRINTABLE" | "8BIT" | "7BIT" | "B" => params.push(("ENCODING".into(), pname)),
                _ => params.push(("TYPE".into(), pname)),
            }
        }
    }
    if i >= b.len() || b[i] != b':' {
        return None;
    }
    Some(Prop { name, params, value: l[i + 1..].to_string() })
}

/// The components of a file (top level), capped.
pub fn components(text: &str, caps: &Caps, ctl: &LoadCtl<'_>) -> Result<Vec<Comp>, LoadError> {
    let max_depth = caps.max_depth.clamp(1, 64) as usize;
    let max_props = caps.max_entities.max(1);
    let mut stack: Vec<Comp> = Vec::new();
    let mut top = Vec::new();
    let mut n = 0u64;
    for line in unfold(text) {
        n += 1;
        if n.is_multiple_of(4096) {
            ctl.check()?;
        }
        if n > max_props {
            return Err(LoadError::Limit { key: "viewers.max_entities" });
        }
        let Some(p) = parse_line(&line) else { continue };
        match p.name.as_str() {
            "BEGIN" => {
                if stack.len() >= max_depth {
                    return Err(LoadError::Limit { key: "viewers.max_depth" });
                }
                stack.push(Comp { name: p.value.trim().to_ascii_uppercase(), ..Comp::default() });
            }
            "END" => {
                let name = p.value.trim().to_ascii_uppercase();
                // Close up to the matching BEGIN (lenient about missing ENDs).
                if !stack.iter().any(|c| c.name == name) {
                    continue;
                }
                while let Some(c) = stack.pop() {
                    let done = c.name == name;
                    match stack.last_mut() {
                        Some(parent) => parent.children.push(c),
                        None => top.push(c),
                    }
                    if done {
                        break;
                    }
                }
            }
            _ => {
                if let Some(c) = stack.last_mut() {
                    c.props.push(p);
                }
            }
        }
    }
    // Unterminated components still count.
    while let Some(c) = stack.pop() {
        match stack.last_mut() {
            Some(parent) => parent.children.push(c),
            None => top.push(c),
        }
    }
    Ok(top)
}

fn decode_text(data: &[u8]) -> String {
    String::from_utf8_lossy(data.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(data)).into_owned()
}

// ---- Dates and time zones -------------------------------------------------------------

/// A DATE / DATE-TIME value.
#[derive(Clone, Debug, PartialEq)]
pub enum When {
    Date(NaiveDate),
    Utc(NaiveDateTime),
    /// Wall time in a named zone.
    Zoned(NaiveDateTime, String),
    /// Wall time anywhere.
    Floating(NaiveDateTime),
}

pub fn parse_date_time(v: &str) -> Option<(NaiveDateTime, bool, bool)> {
    let v = v.trim();
    let (v, utc) = match v.strip_suffix('Z').or_else(|| v.strip_suffix('z')) {
        Some(x) => (x, true),
        None => (v, false),
    };
    let digits = |s: &str| s.bytes().all(|c| c.is_ascii_digit());
    if v.len() == 8 && digits(v) {
        let d = NaiveDate::parse_from_str(v, "%Y%m%d").ok()?;
        return Some((d.and_time(NaiveTime::MIN), utc, true));
    }
    let (d, t) = v.split_once(['T', 't'])?;
    if d.len() != 8 || !digits(d) || t.len() < 4 || !digits(t) {
        return None;
    }
    let date = NaiveDate::parse_from_str(d, "%Y%m%d").ok()?;
    let t6 = format!("{t:0<6}");
    let time = NaiveTime::parse_from_str(&t6[..6], "%H%M%S").ok()?;
    Some((date.and_time(time), utc, false))
}

pub fn when(p: &Prop) -> Option<When> {
    let first = p.value.split(',').next().unwrap_or("");
    let (dt, utc, date_only) = parse_date_time(first)?;
    if date_only || p.param("VALUE").is_some_and(|v| v.eq_ignore_ascii_case("DATE")) {
        return Some(When::Date(dt.date()));
    }
    if utc {
        return Some(When::Utc(dt));
    }
    match p.param("TZID") {
        Some(z) if !z.trim().is_empty() => Some(When::Zoned(dt, z.trim().trim_start_matches('/').to_string())),
        _ => Some(When::Floating(dt)),
    }
}

/// `+0300`, `-0500`, `+053000` → seconds east of UTC.
fn parse_offset(s: &str) -> Option<i32> {
    let s = s.trim();
    let (sign, r) = match s.as_bytes().first()? {
        b'+' => (1, &s[1..]),
        b'-' => (-1, &s[1..]),
        _ => (1, s),
    };
    if !(r.len() == 4 || r.len() == 6) || !r.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let h: i32 = r[0..2].parse().ok()?;
    let m: i32 = r[2..4].parse().ok()?;
    let sec: i32 = if r.len() == 6 { r[4..6].parse().ok()? } else { 0 };
    if h > 23 || m > 59 || sec > 59 {
        return None;
    }
    Some(sign * (h * 3600 + m * 60 + sec))
}

fn weekday(s: &str) -> Option<Weekday> {
    Some(match s {
        "MO" => Weekday::Mon,
        "TU" => Weekday::Tue,
        "WE" => Weekday::Wed,
        "TH" => Weekday::Thu,
        "FR" => Weekday::Fri,
        "SA" => Weekday::Sat,
        "SU" => Weekday::Sun,
        _ => return None,
    })
}

/// `-1SU` → (-1, Sun); `MO` → (0, Mon).
fn nth_weekday(s: &str) -> Option<(i32, Weekday)> {
    let s = s.trim();
    if s.len() < 2 {
        return None;
    }
    let (n, d) = s.split_at(s.len() - 2);
    let wd = weekday(d)?;
    let n = if n.is_empty() || n == "+" { 0 } else { n.trim_start_matches('+').parse().ok()? };
    (-5..=5).contains(&n).then_some((n, wd))
}

/// Yearly rule: month, nth weekday (n = 0: every; -1: last), or a fixed day.
type Rule = (u32, Option<(i32, Weekday)>, Option<u32>);

/// One STANDARD / DAYLIGHT observance.
#[derive(Clone, Debug)]
struct Observance {
    start: NaiveDateTime,
    to: i32,
    /// Yearly rule: month, nth weekday (n = 0: every; -1: last), or a fixed day.
    rule: Option<Rule>,
}

impl Observance {
    /// When this observance begins in `year` (wall time of the zone before it).
    fn onset(&self, year: i32) -> Option<NaiveDateTime> {
        let Some((month, wd, day)) = self.rule else {
            return (self.start.year() == year).then_some(self.start);
        };
        if year < self.start.year() {
            return None;
        }
        let date = if let Some((n, w)) = wd {
            nth_in_month(year, month, n, w)?
        } else {
            NaiveDate::from_ymd_opt(year, month, day.unwrap_or(self.start.day()))?
        };
        Some(date.and_time(self.start.time()))
    }
}

fn nth_in_month(year: i32, month: u32, n: i32, w: Weekday) -> Option<NaiveDate> {
    if n >= 0 {
        NaiveDate::from_weekday_of_month_opt(year, month, w, n.max(1) as u8)
    } else {
        let next = if month == 12 {
            NaiveDate::from_ymd_opt(year + 1, 1, 1)?
        } else {
            NaiveDate::from_ymd_opt(year, month + 1, 1)?
        };
        let mut d = next.pred_opt()?;
        let mut left = -n;
        loop {
            if d.weekday() == w {
                left -= 1;
                if left == 0 {
                    return Some(d);
                }
            }
            d = d.pred_opt()?;
            if d.month() != month {
                return None;
            }
        }
    }
}

/// The file's `VTIMEZONE`s by `TZID`.
#[derive(Default)]
pub struct Zones(HashMap<String, Vec<Observance>>);

impl Zones {
    fn from(cal: &Comp) -> Zones {
        let mut z = HashMap::new();
        for tz in cal.kids("VTIMEZONE") {
            let Some(id) = tz.get("TZID").map(|p| p.value.trim().trim_start_matches('/').to_string()) else {
                continue;
            };
            let mut obs = Vec::new();
            for o in tz.children.iter().filter(|c| c.name == "STANDARD" || c.name == "DAYLIGHT").take(64) {
                let Some(to) = o.get("TZOFFSETTO").and_then(|p| parse_offset(&p.value)) else { continue };
                let start = o.get("DTSTART").and_then(|p| parse_date_time(&p.value)).map(|x| x.0).unwrap_or_default();
                let rule = o.get("RRULE").and_then(|r| {
                    let parts = rrule_parts(&r.value);
                    if parts.get("FREQ").map(String::as_str) != Some("YEARLY") {
                        return None;
                    }
                    let month: u32 = parts.get("BYMONTH")?.split(',').next()?.parse().ok()?;
                    let wd = parts.get("BYDAY").and_then(|d| nth_weekday(d.split(',').next()?));
                    let day = parts.get("BYMONTHDAY").and_then(|d| d.parse().ok());
                    (1..=12).contains(&month).then_some((month, wd, day))
                });
                obs.push(Observance { start, to, rule });
            }
            if !obs.is_empty() {
                z.insert(id, obs);
            }
        }
        Zones(z)
    }

    /// Seconds east of UTC in zone `id` at wall time `t` (`None`: no rules for it).
    pub fn offset(&self, id: &str, t: NaiveDateTime) -> Option<i32> {
        let obs = self.0.get(id)?;
        let mut best: Option<(NaiveDateTime, i32)> = None;
        for o in obs {
            for y in [t.year(), t.year() - 1] {
                if let Some(on) = o.onset(y)
                    && on <= t
                    && best.is_none_or(|(b, _)| on > b)
                {
                    best = Some((on, o.to));
                }
            }
        }
        best.map(|b| b.1).or_else(|| obs.iter().min_by_key(|o| o.start).map(|o| o.to))
    }
}

/// How a time was converted (the "Time zone" row).
#[derive(Clone, Debug, PartialEq)]
pub enum ZoneNote {
    None,
    Utc,
    Converted(String),
    AsWritten(String),
    Floating,
}

/// The local wall time of `w` (`None` for dates) and how it was converted.
pub fn to_local(w: &When, zones: &Zones) -> (NaiveDateTime, ZoneNote) {
    let local = |utc: NaiveDateTime| Utc.from_utc_datetime(&utc).with_timezone(&chrono::Local).naive_local();
    match w {
        When::Date(d) => (d.and_time(NaiveTime::MIN), ZoneNote::None),
        When::Utc(t) => (local(*t), ZoneNote::Utc),
        When::Zoned(t, id) => match zones.offset(id, *t) {
            Some(off) => (local(*t - CDuration::seconds(off as i64)), ZoneNote::Converted(id.clone())),
            None => match id.to_ascii_uppercase().as_str() {
                "UTC" | "GMT" | "ETC/UTC" | "ETC/GMT" | "Z" => (local(*t), ZoneNote::Utc),
                _ => (*t, ZoneNote::AsWritten(id.clone())),
            },
        },
        When::Floating(t) => (*t, ZoneNote::Floating),
    }
}

fn zone_text(n: &ZoneNote) -> Option<String> {
    Some(match n {
        ZoneNote::None => return None,
        ZoneNote::Utc => tr!("viewer-info-tz-utc").to_string(),
        ZoneNote::Converted(id) => tr!("viewer-info-tz-converted", zone = clean_max(id, 128)),
        ZoneNote::AsWritten(id) => tr!("viewer-info-tz-as-written", zone = clean_max(id, 128)),
        ZoneNote::Floating => tr!("viewer-info-tz-floating").to_string(),
    })
}

/// `P1DT2H30M`, `-PT15M`, `P2W` → seconds (sign kept).
pub fn parse_duration(s: &str) -> Option<i64> {
    let s = s.trim();
    let (neg, s) = match s.as_bytes().first()? {
        b'-' => (true, &s[1..]),
        b'+' => (false, &s[1..]),
        _ => (false, s),
    };
    let s = s.strip_prefix(['P', 'p'])?;
    let mut total: i64 = 0;
    let mut num = String::new();
    let mut any = false;
    for c in s.chars() {
        match c.to_ascii_uppercase() {
            '0'..='9' => num.push(c),
            'T' => {}
            u @ ('W' | 'D' | 'H' | 'M' | 'S') => {
                let n: i64 = num.parse().ok()?;
                num.clear();
                let mul = match u {
                    'W' => 604_800,
                    'D' => 86_400,
                    'H' => 3600,
                    'M' => 60,
                    _ => 1,
                };
                total = total.checked_add(n.checked_mul(mul)?)?;
                any = true;
            }
            _ => return None,
        }
    }
    (any && num.is_empty()).then_some(if neg { -total } else { total })
}

/// "1 h 30 min", "2 days".
fn human_span(secs: i64) -> String {
    let s = secs.unsigned_abs();
    let (d, h, m) = (s / 86_400, (s % 86_400) / 3600, (s % 3600) / 60);
    let mut parts = Vec::new();
    if d > 0 {
        parts.push(tr!("viewer-info-span-days", n = d));
    }
    if h > 0 {
        parts.push(tr!("viewer-info-span-hours", n = h));
    }
    if m > 0 || parts.is_empty() {
        parts.push(tr!("viewer-info-span-minutes", n = m));
    }
    parts.join(" ")
}

// ---- Recurrence -----------------------------------------------------------------------

fn rrule_parts(v: &str) -> HashMap<String, String> {
    v.split(';')
        .filter_map(|kv| kv.split_once('='))
        .map(|(k, v)| (k.trim().to_ascii_uppercase(), v.trim().to_ascii_uppercase()))
        .collect()
}

/// A readable recurrence ("Every 2 weeks on Monday, Wednesday, 10 times").
pub fn rrule_text(v: &str, zones: &Zones) -> String {
    let p = rrule_parts(v);
    let l = soyuz_core::locale::current();
    let n: u64 = p.get("INTERVAL").and_then(|i| i.parse().ok()).filter(|i| *i > 0).unwrap_or(1);
    let head = match p.get("FREQ").map(String::as_str) {
        Some("DAILY") => tr!("viewer-info-rr-daily", n = n),
        Some("WEEKLY") => tr!("viewer-info-rr-weekly", n = n),
        Some("MONTHLY") => tr!("viewer-info-rr-monthly", n = n),
        Some("YEARLY") => tr!("viewer-info-rr-yearly", n = n),
        Some("HOURLY") => tr!("viewer-info-rr-hourly", n = n),
        Some("MINUTELY") => tr!("viewer-info-rr-minutely", n = n),
        _ => return clean_max(v, 256),
    };
    let mut parts = vec![head];
    if let Some(days) = p.get("BYDAY") {
        let names: Vec<String> = days
            .split(',')
            .take(32)
            .filter_map(nth_weekday)
            .map(|(k, w)| {
                let name = soyuz_core::locale::weekday_names(l)[w.num_days_from_monday() as usize];
                match k {
                    0 => name.to_string(),
                    -1 => tr!("viewer-info-rr-last", day = name),
                    k if k > 0 => tr!("viewer-info-rr-nth", n = k as u64, day = name),
                    k => tr!("viewer-info-rr-nth-last", n = k.unsigned_abs() as u64, day = name),
                }
            })
            .collect();
        if !names.is_empty() {
            parts.push(tr!("viewer-info-rr-on", list = names.join(", ")));
        }
    }
    if let Some(d) = p.get("BYMONTHDAY") {
        parts.push(tr!("viewer-info-rr-on-day", list = clean_max(&d.replace(',', ", "), 128)));
    }
    if let Some(m) = p.get("BYMONTH") {
        let names: Vec<&str> = m
            .split(',')
            .take(12)
            .filter_map(|x| x.parse::<usize>().ok())
            .filter(|x| (1..=12).contains(x))
            .map(|x| soyuz_core::locale::month_names(l)[x - 1])
            .collect();
        if !names.is_empty() {
            parts.push(tr!("viewer-info-rr-in", list = names.join(", ")));
        }
    }
    if let Some(c) = p.get("COUNT").and_then(|c| c.parse::<u64>().ok()) {
        parts.push(tr!("viewer-info-rr-count", n = c));
    }
    if let Some(u) = p.get("UNTIL") {
        let prop = Prop { name: "UNTIL".into(), params: Vec::new(), value: u.clone() };
        if let Some(w) = when(&prop) {
            let date_only = matches!(w, When::Date(_));
            let (t, _) = to_local(&w, zones);
            parts.push(tr!("viewer-info-rr-until", date = fmt_naive(t, !date_only)));
        }
    }
    parts.join(", ")
}

// ---- iCalendar ------------------------------------------------------------------------

fn organizer(p: &Prop) -> String {
    let name = p.param("CN").map(|c| c.trim().to_string()).filter(|c| !c.is_empty());
    let addr = p.value.trim();
    let addr = addr.strip_prefix("mailto:").or_else(|| addr.strip_prefix("MAILTO:")).unwrap_or(addr);
    match name {
        Some(n) if !addr.is_empty() => clean_max(&format!("{n} <{addr}>"), 512),
        Some(n) => clean_max(&n, 512),
        None => clean_max(addr, 512),
    }
}

struct Built {
    sort: Option<NaiveDateTime>,
    section: InfoSection,
}

fn time_rows(s: &mut InfoSection, c: &Comp, zones: &Zones, now: NaiveDateTime) -> Option<NaiveDateTime> {
    let start = c.get("DTSTART").and_then(when);
    let end = c.get("DTEND").and_then(when);
    let mut note = ZoneNote::None;
    let mut sort = None;
    let mut past = false;
    if let Some(w) = &start {
        let all_day = matches!(w, When::Date(_));
        let (t, n) = to_local(w, zones);
        sort = Some(t);
        note = n;
        s.row(tr!("viewer-info-k-starts"), fmt_naive(t, !all_day));
        if all_day {
            s.row(tr!("viewer-info-k-all-day"), tr!("viewer-info-yes")).tone = Tone::Muted;
        }
        let end_t = match &end {
            Some(e) => {
                let (et, en) = to_local(e, zones);
                if note == ZoneNote::None {
                    note = en;
                }
                if matches!(e, When::Date(_)) {
                    // DTEND of an all-day event is exclusive: show its last day.
                    let last = et - CDuration::days(1);
                    if last > t {
                        s.row(tr!("viewer-info-k-ends"), fmt_naive(last, false));
                    }
                } else {
                    s.row(tr!("viewer-info-k-ends"), fmt_naive(et, true));
                }
                Some(et)
            }
            None => c.get("DURATION").and_then(|d| parse_duration(&d.value)).map(|secs| {
                s.row(tr!("viewer-info-k-duration"), human_span(secs));
                t + CDuration::seconds(secs)
            }),
        };
        past = end_t.unwrap_or(t) < now;
    }
    if let Some(z) = zone_text(&note) {
        s.row(tr!("viewer-info-k-time-zone"), z).tone = Tone::Muted;
    }
    if past && s.badge.is_none() {
        s.badge = Some(Badge { text: tr!("viewer-info-badge-past").into(), tone: Tone::Muted });
    }
    sort
}

fn common_rows(s: &mut InfoSection, c: &Comp, zones: &Zones) {
    if let Some(l) = c.text("LOCATION") {
        s.row(tr!("viewer-info-k-location"), clean_text(&l, 512));
    }
    if let Some(r) = c.get("RRULE") {
        s.row(tr!("viewer-info-k-repeats"), rrule_text(&r.value, zones));
        if s.badge.is_none() {
            s.badge = Some(Badge { text: tr!("viewer-info-badge-repeats").into(), tone: Tone::Normal });
        }
    }
    let ex: usize = c.all("EXDATE").map(|p| p.value.split(',').count()).sum();
    if ex > 0 {
        s.row(tr!("viewer-info-k-exceptions"), tr!("viewer-info-dates", count = ex as u64)).tone = Tone::Muted;
    }
    if let Some(st) = c.text("STATUS") {
        let up = st.trim().to_ascii_uppercase();
        let (t, tone) = match up.as_str() {
            "CONFIRMED" => (tr!("viewer-info-st-confirmed").to_string(), Tone::Good),
            "TENTATIVE" => (tr!("viewer-info-st-tentative").to_string(), Tone::Warning),
            "CANCELLED" => (tr!("viewer-info-st-cancelled").to_string(), Tone::Danger),
            "COMPLETED" => (tr!("viewer-info-st-completed").to_string(), Tone::Good),
            "NEEDS-ACTION" => (tr!("viewer-info-st-needs-action").to_string(), Tone::Warning),
            "IN-PROCESS" => (tr!("viewer-info-st-in-process").to_string(), Tone::Normal),
            _ => (clean_max(&st, 64), Tone::Normal),
        };
        s.row(tr!("viewer-info-k-status"), t.clone()).tone = tone;
        if up == "CANCELLED" {
            s.badge = Some(Badge { text: t, tone: Tone::Danger });
        }
    }
    if let Some(o) = c.get("ORGANIZER") {
        s.opt(tr!("viewer-info-k-organizer"), organizer(o));
    }
    let att: Vec<String> = c.all("ATTENDEE").take(51).map(organizer).filter(|a| !a.is_empty()).collect();
    if !att.is_empty() {
        let total = c.all("ATTENDEE").count();
        let mut lines: Vec<String> = att.into_iter().take(50).collect();
        if total > 50 {
            lines.push(tr!("viewer-info-more", count = (total - 50) as u64));
        }
        s.row(tr!("viewer-info-k-attendees"), lines.join("\n"));
    }
    if let Some(u) = c.text("URL") {
        s.rows.push(InfoRow::new(tr!("viewer-info-k-url"), clean_max(u.trim(), 2048)).linked());
    }
    if let Some(d) = c.text("DESCRIPTION") {
        s.opt(tr!("viewer-info-k-description"), clean_text(&d, TEXT_MAX));
    }
    if let Some(cat) = c.text("CATEGORIES") {
        s.row(tr!("viewer-info-k-categories"), clean_max(&cat.replace(',', ", "), 512)).tone = Tone::Muted;
    }
    for a in c.kids("VALARM").take(8) {
        if let Some(t) = a.get("TRIGGER") {
            let txt = match parse_duration(&t.value) {
                Some(0) => tr!("viewer-info-alarm-at-start").to_string(),
                Some(s) if s < 0 => tr!("viewer-info-alarm-before", time = human_span(s)),
                Some(s) => tr!("viewer-info-alarm-after", time = human_span(s)),
                None => match when(t) {
                    Some(w) => {
                        let (lt, _) = to_local(&w, zones);
                        fmt_naive(lt, true)
                    }
                    None => clean_max(&t.value, 64),
                },
            };
            s.row(tr!("viewer-info-k-reminder"), txt).tone = Tone::Muted;
        }
    }
}

fn event(c: &Comp, zones: &Zones, now: NaiveDateTime) -> Built {
    let title =
        c.text("SUMMARY").map(|t| clean_max(t.trim(), 512)).unwrap_or_else(|| tr!("viewer-info-untitled").into());
    let mut s = InfoSection::new(SectionKind::Event, title);
    if c.text("STATUS").is_some_and(|x| x.trim().eq_ignore_ascii_case("CANCELLED")) {
        s.badge = Some(Badge { text: tr!("viewer-info-st-cancelled").into(), tone: Tone::Danger });
    }
    let sort = time_rows(&mut s, c, zones, now);
    common_rows(&mut s, c, zones);
    Built { sort, section: s }
}

fn todo(c: &Comp, zones: &Zones) -> Built {
    let title =
        c.text("SUMMARY").map(|t| clean_max(t.trim(), 512)).unwrap_or_else(|| tr!("viewer-info-untitled").into());
    let mut s = InfoSection::new(SectionKind::Todo, title);
    let mut sort = None;
    if let Some(w) = c.get("DTSTART").and_then(when) {
        let (t, _) = to_local(&w, zones);
        s.row(tr!("viewer-info-k-starts"), fmt_naive(t, !matches!(w, When::Date(_))));
        sort = Some(t);
    }
    if let Some(w) = c.get("DUE").and_then(when) {
        let (t, n) = to_local(&w, zones);
        s.row(tr!("viewer-info-k-due"), fmt_naive(t, !matches!(w, When::Date(_))));
        sort = sort.or(Some(t));
        if let Some(z) = zone_text(&n) {
            s.row(tr!("viewer-info-k-time-zone"), z).tone = Tone::Muted;
        }
    }
    if let Some(w) = c.get("COMPLETED").and_then(when) {
        let (t, _) = to_local(&w, zones);
        s.row(tr!("viewer-info-k-completed"), fmt_naive(t, true)).tone = Tone::Good;
        s.badge = Some(Badge { text: tr!("viewer-info-st-completed").into(), tone: Tone::Good });
    }
    if let Some(p) = c.text("PERCENT-COMPLETE") {
        s.row(tr!("viewer-info-k-progress"), format!("{}%", clean_max(p.trim(), 8)));
    }
    if let Some(p) = c.text("PRIORITY").and_then(|p| p.trim().parse::<u8>().ok()).filter(|p| *p > 0) {
        let t = match p {
            1..=4 => tr!("viewer-info-prio-high"),
            5 => tr!("viewer-info-prio-medium"),
            _ => tr!("viewer-info-prio-low"),
        };
        s.row(tr!("viewer-info-k-priority"), t);
    }
    common_rows(&mut s, c, zones);
    Built { sort, section: s }
}

/// An `.ics` file (`now`: marks past events).
pub fn load_ics(data: &[u8], caps: &Caps, ctl: &LoadCtl<'_>, now: SystemTime) -> Result<InfoDoc, LoadError> {
    let text = decode_text(data);
    let comps = components(&text, caps, ctl)?;
    let cals: Vec<&Comp> = comps.iter().filter(|c| c.name == "VCALENDAR").collect();
    if cals.is_empty() {
        return Err(LoadError::Malformed(tr!("viewer-info-no-calendar").into()));
    }
    let now_local: chrono::DateTime<chrono::Local> = now.into();
    let now_naive = now_local.naive_local();
    let mut doc = InfoDoc::new(Format::Ics);
    let mut events = Vec::new();
    let mut todos = Vec::new();
    let mut summary = InfoSection::new(SectionKind::Calendar, tr!("viewer-info-calendar"));
    for cal in &cals {
        ctl.check()?;
        let zones = Zones::from(cal);
        if let Some(n) = cal.text("X-WR-CALNAME") {
            summary.title = clean_max(n.trim(), 256);
        }
        if let Some(p) = cal.text("PRODID")
            && let Some(r) = summary.opt(tr!("viewer-info-k-product"), clean_max(&p, 256))
        {
            r.tone = Tone::Muted;
        }
        if let Some(m) = cal.text("METHOD")
            && let Some(r) = summary.opt(tr!("viewer-info-k-method"), clean_max(&m, 64))
        {
            r.tone = Tone::Muted;
        }
        if let Some(z) = cal.text("X-WR-TIMEZONE") {
            summary.opt(tr!("viewer-info-k-time-zone"), clean_max(&z, 128));
        }
        if let Some(d) = cal.text("X-WR-CALDESC") {
            summary.opt(tr!("viewer-info-k-description"), clean_text(&d, TEXT_MAX));
        }
        for (i, e) in cal.kids("VEVENT").enumerate() {
            if i % 1024 == 0 {
                ctl.check()?;
            }
            events.push(event(e, &zones, now_naive));
        }
        for t in cal.kids("VTODO") {
            todos.push(todo(t, &zones));
        }
    }
    events.sort_by_key(|e| e.sort);
    let (ne, nt) = (events.len(), todos.len());
    summary.rows.insert(0, InfoRow::new(tr!("viewer-info-k-events"), ne.to_string()));
    if nt > 0 {
        summary.rows.insert(1, InfoRow::new(tr!("viewer-info-k-todos"), nt.to_string()));
    }
    let first = events.iter().filter_map(|e| e.sort).min();
    let last = events.iter().filter_map(|e| e.sort).max();
    if let (Some(a), Some(b)) = (first, last) {
        let range = if a.date() == b.date() {
            fmt_naive(a, false)
        } else {
            format!("{} – {}", fmt_naive(a, false), fmt_naive(b, false))
        };
        summary.rows.push(InfoRow::new(tr!("viewer-info-k-range"), range));
    }
    let upcoming = events.iter().find(|e| e.sort.is_some_and(|t| t >= now_naive));
    doc.facts.push((tr!("viewer-info-calendar").into(), summary.title.clone()));
    doc.facts.push((tr!("viewer-info-k-events").into(), ne.to_string()));
    if nt > 0 {
        doc.facts.push((tr!("viewer-info-k-todos").into(), nt.to_string()));
    }
    if let Some(u) = upcoming {
        let at = u.section.rows.first().map(|r| r.value.as_str()).unwrap_or("");
        doc.facts.push((tr!("viewer-info-k-next").into(), format!("{} · {at}", u.section.title)));
    }
    doc.sections.push(summary);
    doc.sections.extend(events.into_iter().map(|b| b.section));
    doc.sections.extend(todos.into_iter().map(|b| b.section));
    super::cap_sections(&mut doc, caps.max_entities);
    doc.source = Some(super::source_text(data));
    Ok(doc)
}

// ---- vCard ----------------------------------------------------------------------------

fn type_label(types: &[String]) -> String {
    let mut out: Vec<String> = Vec::new();
    for t in types {
        let l = match t.as_str() {
            "home" => tr!("viewer-info-type-home").to_string(),
            "work" => tr!("viewer-info-type-work").to_string(),
            "cell" | "mobile" | "iphone" => tr!("viewer-info-type-mobile").to_string(),
            "fax" => tr!("viewer-info-type-fax").to_string(),
            "pager" => tr!("viewer-info-type-pager").to_string(),
            "main" => tr!("viewer-info-type-main").to_string(),
            "pref" => tr!("viewer-info-type-preferred").to_string(),
            "other" => tr!("viewer-info-type-other").to_string(),
            "voice" | "internet" | "x400" | "msg" | "text" | "postal" | "parcel" | "dom" | "intl" => continue,
            o => clean_max(o, 32),
        };
        if !out.contains(&l) {
            out.push(l);
        }
    }
    out.join(", ")
}

fn keyed(base: &str, p: &Prop) -> String {
    let mut types = p.types();
    if p.param("PREF").is_some() && !types.iter().any(|t| t == "pref") {
        types.push("pref".into());
    }
    let label = type_label(&types);
    if label.is_empty() { base.to_string() } else { format!("{base} ({label})") }
}

/// `19850412`, `1985-04-12`, `--0412`, `--04-12`, `19850412T000000Z` → a readable date.
fn vcard_date(v: &str) -> String {
    let v = v.trim();
    let digits: String = v.chars().take_while(|c| *c != 'T').filter(char::is_ascii_digit).collect();
    if v.starts_with("--") && digits.len() == 4 {
        let (m, d) = (digits[..2].parse::<u32>().unwrap_or(0), digits[2..].parse::<u32>().unwrap_or(0));
        if let Some(date) = NaiveDate::from_ymd_opt(2000, m, d) {
            let l = soyuz_core::locale::current();
            return format!("{} {}", date.day(), soyuz_core::locale::month_names(l)[date.month0() as usize]);
        }
    }
    if digits.len() == 8
        && let Ok(d) = NaiveDate::parse_from_str(&digits, "%Y%m%d")
    {
        return fmt_naive(d.and_time(NaiveTime::MIN), false);
    }
    clean_max(v, 64)
}

/// Decode a small embedded photo (`None` if missing, linked, too big or not a picture).
fn photo(p: &Prop) -> Option<Photo> {
    let v = p.value.trim();
    let b64 = if let Some(rest) = v.strip_prefix("data:") {
        let (meta, data) = rest.split_once(',')?;
        if !meta.to_ascii_lowercase().contains(";base64") {
            return None;
        }
        data
    } else if p.param("ENCODING").is_some_and(|e| e.eq_ignore_ascii_case("b") || e.eq_ignore_ascii_case("BASE64")) {
        v
    } else {
        return None;
    };
    if b64.len() > PHOTO_MAX_BYTES * 4 / 3 + 64 {
        return None;
    }
    let clean: String = b64.chars().filter(|c| !c.is_whitespace()).collect();
    let bytes = base64::engine::general_purpose::STANDARD_PAD_INDIFFERENT.decode(clean.as_bytes()).ok()?;
    decode_photo(&bytes)
}

/// Decode `bytes` as a picture, refusing big images, scaled to [`PHOTO_PX`].
pub fn decode_photo(bytes: &[u8]) -> Option<Photo> {
    if bytes.len() > PHOTO_MAX_BYTES {
        return None;
    }
    let mut r = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().ok()?;
    let mut lim = image::Limits::default();
    lim.max_image_width = Some(4096);
    lim.max_image_height = Some(4096);
    lim.max_alloc = Some(64 << 20);
    r.limits(lim);
    let img = r.decode().ok()?;
    let img = if img.width() > PHOTO_PX || img.height() > PHOTO_PX { img.thumbnail(PHOTO_PX, PHOTO_PX) } else { img };
    let rgba = img.to_rgba8();
    Some(Photo { width: rgba.width(), height: rgba.height(), rgba: rgba.into_raw() })
}

fn contact(c: &Comp) -> InfoSection {
    let n = c.get("N").map(Prop::parts).unwrap_or_default();
    let get = |i: usize| n.get(i).map(|s| s.trim().replace(',', " ")).unwrap_or_default();
    // N: family; given; additional; prefix; suffix.
    let composed: String =
        [get(3), get(1), get(2), get(0), get(4)].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ");
    let org = c.get("ORG").map(|p| {
        p.parts().into_iter().map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" · ")
    });
    let title = c
        .text("FN")
        .map(|f| f.trim().to_string())
        .filter(|f| !f.is_empty())
        .or_else(|| (!composed.is_empty()).then(|| composed.clone()))
        .or_else(|| org.clone().filter(|o| !o.is_empty()))
        .or_else(|| c.text("EMAIL"))
        .map(|t| clean_max(&t, 256))
        .unwrap_or_else(|| tr!("viewer-info-unnamed").into());
    let mut s = InfoSection::new(SectionKind::Contact, title.clone());
    if !composed.is_empty() && composed != title {
        s.row(tr!("viewer-info-k-name"), clean_max(&composed, 256));
    }
    if let Some(nick) = c.text("NICKNAME") {
        s.row(tr!("viewer-info-k-nickname"), clean_max(&nick, 256));
    }
    if let Some(o) = org.filter(|o| !o.is_empty()) {
        s.row(tr!("viewer-info-k-organization"), clean_max(&o, 512));
    }
    if let Some(t) = c.text("TITLE") {
        s.row(tr!("viewer-info-k-job-title"), clean_max(&t, 256));
    }
    if let Some(t) = c.text("ROLE") {
        s.row(tr!("viewer-info-k-role"), clean_max(&t, 256));
    }
    for p in c.all("TEL").take(64) {
        let v = p.text();
        let v = v.trim().strip_prefix("tel:").unwrap_or(v.trim()).to_string();
        if !v.is_empty() {
            s.row(&keyed(tr!("viewer-info-k-phone"), p), clean_max(&v, 128)).mono = true;
        }
    }
    for p in c.all("EMAIL").take(64) {
        let v = p.text();
        if !v.trim().is_empty() {
            s.row(&keyed(tr!("viewer-info-k-email"), p), clean_max(v.trim(), 256));
        }
    }
    for p in c.all("ADR").take(32) {
        let a = p.parts();
        let g = |i: usize| a.get(i).map(|x| x.trim().to_string()).unwrap_or_default();
        // pobox; extended; street; locality; region; code; country.
        let street = [g(2), g(1), g(0)].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(", ");
        let city = [g(5), g(3)].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" ");
        let lines: Vec<String> =
            [street, city, g(4), g(6)].into_iter().filter(|x| !x.is_empty()).map(|x| clean_max(&x, 256)).collect();
        if !lines.is_empty() {
            s.row(&keyed(tr!("viewer-info-k-address"), p), lines.join("\n"));
        }
    }
    if let Some(b) = c.get("BDAY") {
        s.row(tr!("viewer-info-k-birthday"), vcard_date(&b.value));
    }
    if let Some(b) = c.get("ANNIVERSARY") {
        s.row(tr!("viewer-info-k-anniversary"), vcard_date(&b.value));
    }
    for p in c.all("URL").take(16) {
        let v = p.text();
        if !v.trim().is_empty() {
            s.rows.push(InfoRow::new(tr!("viewer-info-k-url"), clean_max(v.trim(), 2048)).linked());
        }
    }
    for p in c.all("IMPP").take(16) {
        s.opt(tr!("viewer-info-k-chat"), clean_max(p.text().trim(), 256));
    }
    if let Some(cat) = c.text("CATEGORIES") {
        s.row(tr!("viewer-info-k-categories"), clean_max(&cat.replace(',', ", "), 512)).tone = Tone::Muted;
    }
    if let Some(note) = c.text("NOTE") {
        s.opt(tr!("viewer-info-k-note"), clean_text(&note, TEXT_MAX));
    }
    if let Some(p) = c.get("PHOTO") {
        match photo(p) {
            Some(ph) => s.photo = Some(ph),
            None => {
                let v = p.value.trim();
                if super::is_web_link(v) {
                    s.rows
                        .push(InfoRow::new(tr!("viewer-info-k-photo"), clean_max(v, 2048)).linked().tone(Tone::Muted));
                } else {
                    s.row(tr!("viewer-info-k-photo"), tr!("viewer-info-photo-skipped")).tone = Tone::Muted;
                }
            }
        }
    }
    s
}

/// A `.vcf` file (one or more cards).
pub fn load_vcf(data: &[u8], caps: &Caps, ctl: &LoadCtl<'_>) -> Result<InfoDoc, LoadError> {
    let text = decode_text(data);
    let comps = components(&text, caps, ctl)?;
    let mut doc = InfoDoc::new(Format::Vcf);
    let mut versions: Vec<String> = Vec::new();
    for (i, c) in comps.iter().filter(|c| c.name == "VCARD").enumerate() {
        if i % 256 == 0 {
            ctl.check()?;
        }
        if let Some(v) = c.get("VERSION").map(|v| v.value.trim().to_string())
            && !versions.contains(&v)
            && versions.len() < 4
        {
            versions.push(clean_max(&v, 8));
        }
        doc.sections.push(contact(c));
    }
    if doc.sections.is_empty() {
        return Err(LoadError::Malformed(tr!("viewer-info-no-cards").into()));
    }
    doc.facts.push((tr!("viewer-info-k-contacts").into(), doc.sections.len().to_string()));
    doc.facts.push((tr!("viewer-info-k-first").into(), doc.sections[0].title.clone()));
    if !versions.is_empty() {
        doc.facts.push((tr!("viewer-info-k-vcard-version").into(), versions.join(", ")));
    }
    super::cap_sections(&mut doc, caps.max_entities);
    doc.source = Some(super::source_text(&redact_photos(&text)));
    Ok(doc)
}

/// The source view without the (long) base64 photo lines.
fn redact_photos(text: &str) -> Vec<u8> {
    let mut out = String::with_capacity(text.len().min(super::MAX_SOURCE_BYTES));
    let mut skipping = false;
    for line in text.lines() {
        if skipping && (line.starts_with(' ') || line.starts_with('\t')) {
            continue;
        }
        skipping = false;
        let up = line.to_ascii_uppercase();
        if (up.starts_with("PHOTO") || up.starts_with("LOGO")) && line.len() > 64 {
            out.push_str(&line[..line.char_indices().nth(60).map(|(i, _)| i).unwrap_or(line.len())]);
            out.push_str("…\n");
            skipping = true;
            continue;
        }
        out.push_str(line);
        out.push('\n');
    }
    out.into_bytes()
}
