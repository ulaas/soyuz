//! Spreadsheet number formats, best effort: the General format, dates and times from
//! serial numbers (1900 and 1904 date systems, Excel's 1900 leap-year quirk), percent,
//! thousands separators, fixed decimals, scientific notation, literal prefixes and
//! suffixes (currency signs), and the positive / negative / zero sections. Fractions,
//! conditions and text sections fall back to General.

use chrono::{Datelike, NaiveDate};

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
const DAYS: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];

/// A number in the General format: integers as they are, others with up to ten
/// significant digits, very large or small ones in scientific notation (`1.23457E+11`).
pub fn general(n: f64) -> String {
    if !n.is_finite() {
        return "#NUM!".into();
    }
    if n == 0.0 {
        return "0".into();
    }
    let a = n.abs();
    if n == n.trunc() && a < 1e11 {
        return format!("{}", n as i64);
    }
    if !(1e-9..1e11).contains(&a) {
        return scientific(n, 5);
    }
    let int_digits = a.log10().floor() as i32 + 1;
    let dec = if int_digits > 0 { 10 - int_digits } else { 10 - int_digits.min(0) - 1 }.clamp(0, 15) as usize;
    trim_zeros(format!("{n:.dec$}"))
}

fn trim_zeros(s: String) -> String {
    if !s.contains('.') {
        return s;
    }
    let t = s.trim_end_matches('0').trim_end_matches('.');
    if t.is_empty() || t == "-" { "0".into() } else { t.to_string() }
}

/// `1.23457E+11` with `decimals` mantissa digits.
fn scientific(n: f64, decimals: usize) -> String {
    let s = format!("{n:.decimals$E}");
    match s.split_once('E') {
        Some((m, e)) => {
            let (sign, digits) = match e.strip_prefix('-') {
                Some(d) => ('-', d),
                None => ('+', e),
            };
            format!("{m}E{sign}{digits:0>2}")
        }
        None => s,
    }
}

/// A date / time from serial `v` without a format code: `2024-03-15`, `13:45:00` or
/// `2024-03-15 13:45`.
pub fn default_datetime(v: f64, is_1904: bool) -> Option<String> {
    let p = Parts::from_serial(v, is_1904)?;
    let whole = v.fract() == 0.0;
    Some(if v.abs() < 1.0 && !whole {
        format!("{:02}:{:02}:{:02}", p.hour, p.min, p.sec)
    } else if whole {
        format!("{:04}-{:02}-{:02}", p.year, p.month, p.day)
    } else {
        format!("{:04}-{:02}-{:02} {:02}:{:02}", p.year, p.month, p.day, p.hour, p.min)
    })
}

/// Date and time parts of a serial number.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Parts {
    year: i32,
    month: u32,
    day: u32,
    /// 0 = Monday.
    weekday: u32,
    hour: u32,
    min: u32,
    sec: u32,
    /// Fraction of a second.
    frac: f64,
    /// Elapsed time (for `[h]`, `[mm]`, `[ss]`), in seconds.
    total_secs: f64,
}

impl Parts {
    fn from_serial(v: f64, is_1904: bool) -> Option<Parts> {
        if !v.is_finite() || !(0.0..2_958_466.0).contains(&v) {
            return None;
        }
        let mut days = v.floor() as i64;
        let ms = ((v - v.floor()) * 86_400_000.0).round() as i64;
        let (mut secs, frac) = (ms / 1000, (ms % 1000) as f64 / 1000.0);
        if secs >= 86_400 {
            days += 1;
            secs -= 86_400;
        }
        let (year, month, day, weekday) = if is_1904 {
            let d = NaiveDate::from_ymd_opt(1904, 1, 1)?.checked_add_days(chrono::Days::new(days as u64))?;
            (d.year(), d.month(), d.day(), d.weekday().num_days_from_monday())
        } else if days == 0 {
            // Excel's "January 0, 1900".
            (1900, 1, 0, 5)
        } else if days == 60 {
            // The 1900 leap-year bug: February 29, 1900 (a Wednesday in Excel's world).
            (1900, 2, 29, 2)
        } else {
            let base =
                if days < 60 { NaiveDate::from_ymd_opt(1899, 12, 31)? } else { NaiveDate::from_ymd_opt(1899, 12, 30)? };
            let d = base.checked_add_days(chrono::Days::new(days as u64))?;
            (d.year(), d.month(), d.day(), d.weekday().num_days_from_monday())
        };
        Some(Parts {
            year,
            month,
            day,
            weekday,
            hour: (secs / 3600) as u32,
            min: ((secs / 60) % 60) as u32,
            sec: (secs % 60) as u32,
            frac,
            total_secs: v * 86_400.0,
        })
    }
}

/// One piece of a format section.
#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Lit(String),
    /// `0`, `#` or `?`.
    Digit(char),
    Dot,
    Comma,
    Percent,
    /// `E+` / `E-`.
    Exp,
    /// `/`: fractions are not rendered.
    Slash,
    /// A date / time code (`yyyy`, `mm`, `h`, `AM/PM`, `[h]`).
    Date(String),
}

/// Split a format code into sections (`;` outside quotes and brackets).
fn sections(code: &str) -> Vec<&str> {
    let (mut out, mut start, mut quoted, mut bracket, mut escaped) = (Vec::new(), 0, false, false, false);
    for (i, c) in code.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match c {
            '\\' if !quoted => escaped = true,
            '"' => quoted = !quoted,
            '[' if !quoted => bracket = true,
            ']' if !quoted => bracket = false,
            ';' if !quoted && !bracket => {
                out.push(&code[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(&code[start..]);
    out
}

fn tokens(section: &str) -> Option<Vec<Tok>> {
    let cs: Vec<char> = section.chars().collect();
    let mut out = Vec::new();
    let lit = |out: &mut Vec<Tok>, s: &str| match out.last_mut() {
        Some(Tok::Lit(l)) => l.push_str(s),
        _ => out.push(Tok::Lit(s.to_string())),
    };
    let mut i = 0;
    while i < cs.len() {
        let c = cs[i];
        match c {
            '"' => {
                let end = cs[i + 1..].iter().position(|x| *x == '"').map_or(cs.len(), |p| i + 1 + p);
                lit(&mut out, &cs[i + 1..end.min(cs.len())].iter().collect::<String>());
                i = end + 1;
                continue;
            }
            '\\' => {
                if let Some(n) = cs.get(i + 1) {
                    lit(&mut out, &n.to_string());
                }
                i += 2;
                continue;
            }
            '_' => {
                // Space as wide as the next character.
                lit(&mut out, " ");
                i += 2;
                continue;
            }
            '*' => {
                // Repeat-to-fill: nothing in a grid cell.
                i += 2;
                continue;
            }
            '[' => {
                let end = cs[i..].iter().position(|x| *x == ']').map_or(cs.len(), |p| i + p);
                let inner: String = cs[i + 1..end.min(cs.len())].iter().collect();
                let low = inner.to_ascii_lowercase();
                if low.starts_with('$') {
                    // `[$€-407]`: a currency sign and a locale.
                    let sym = inner[1..].split('-').next().unwrap_or("");
                    lit(&mut out, sym);
                } else if !low.is_empty() && low.chars().all(|c| matches!(c, 'h' | 'm' | 's')) {
                    out.push(Tok::Date(format!("[{low}]")));
                } else if low.starts_with(['<', '>', '=']) {
                    // A condition: not evaluated.
                    return None;
                }
                // Colours (`[Red]`) and other switches are dropped.
                i = end + 1;
                continue;
            }
            '0' | '#' | '?' => out.push(Tok::Digit(c)),
            '.' => out.push(Tok::Dot),
            ',' => out.push(Tok::Comma),
            '%' => out.push(Tok::Percent),
            '/' => {
                if out.iter().any(|t| matches!(t, Tok::Digit(_))) {
                    out.push(Tok::Slash);
                } else {
                    lit(&mut out, "/");
                }
            }
            'E' | 'e' if matches!(cs.get(i + 1), Some('+' | '-')) => {
                out.push(Tok::Exp);
                i += 2;
                continue;
            }
            '@' => return None,
            _ => {
                let low = c.to_ascii_lowercase();
                let rest: String = cs[i..].iter().collect::<String>().to_ascii_lowercase();
                if rest.starts_with("am/pm") {
                    out.push(Tok::Date("am/pm".into()));
                    i += 5;
                    continue;
                }
                if rest.starts_with("a/p") {
                    out.push(Tok::Date("a/p".into()));
                    i += 3;
                    continue;
                }
                if matches!(low, 'y' | 'm' | 'd' | 'h' | 's') {
                    let run = cs[i..].iter().take_while(|x| x.to_ascii_lowercase() == low).count();
                    out.push(Tok::Date(std::iter::repeat_n(low, run).collect()));
                    i += run;
                    continue;
                }
                if low == 'g' && rest.starts_with("general") {
                    out.push(Tok::Lit("\u{0}general".into()));
                    i += 7;
                    continue;
                }
                lit(&mut out, &c.to_string());
            }
        }
        i += 1;
    }
    Some(out)
}

/// The format code describes a date or time.
pub fn is_date_code(code: &str) -> bool {
    let first = sections(code).into_iter().next().unwrap_or("");
    tokens(first).is_some_and(|t| t.iter().any(|t| matches!(t, Tok::Date(_))))
}

/// `n` in format `code` (`None`: show it in General).
pub fn format(n: f64, code: &str, is_1904: bool) -> Option<String> {
    let code = code.trim();
    if code.is_empty() || code.eq_ignore_ascii_case("general") || !n.is_finite() {
        return None;
    }
    let secs = sections(code);
    let (section, signed) = match secs.len() {
        1 => (secs[0], true),
        2 if n < 0.0 => (secs[1], false),
        2 => (secs[0], true),
        _ if n < 0.0 => (secs[1], false),
        _ if n == 0.0 => (secs[2], true),
        _ => (secs[0], true),
    };
    let toks = tokens(section)?;
    if toks.iter().any(|t| matches!(t, Tok::Date(_))) {
        return date(n, &toks, is_1904);
    }
    if toks.iter().any(|t| matches!(t, Tok::Slash)) {
        return None;
    }
    if toks.iter().any(|t| matches!(t, Tok::Lit(l) if l.starts_with('\u{0}'))) {
        // `"Total: "General`: General with literals around it.
        let mut out = String::new();
        for t in &toks {
            match t {
                Tok::Lit(l) if l.starts_with('\u{0}') => out.push_str(&general(if signed { n } else { n.abs() })),
                Tok::Lit(l) => out.push_str(l),
                _ => {}
            }
        }
        return Some(out);
    }
    if !toks.iter().any(|t| matches!(t, Tok::Digit(_))) {
        // Literal-only section (`"-"` for zero).
        return Some(toks.iter().filter_map(|t| if let Tok::Lit(l) = t { Some(l.as_str()) } else { None }).collect());
    }
    Some(number(if signed { n } else { n.abs() }, &toks, signed && secs.len() == 1))
}

fn number(n: f64, toks: &[Tok], sign: bool) -> String {
    let first_digit = toks.iter().position(|t| matches!(t, Tok::Digit(_))).unwrap_or(0);
    let last_digit = toks.iter().rposition(|t| matches!(t, Tok::Digit(_))).unwrap_or(0);
    let dot = toks.iter().position(|t| matches!(t, Tok::Dot));
    let exp = toks.iter().position(|t| matches!(t, Tok::Exp));
    let percent = toks.iter().filter(|t| matches!(t, Tok::Percent)).count();
    let int_end = dot.or(exp).unwrap_or(toks.len());
    let int_digits: Vec<char> =
        toks[..int_end].iter().filter_map(|t| if let Tok::Digit(c) = t { Some(*c) } else { None }).collect();
    let dec_end = exp.unwrap_or(toks.len());
    let dec_digits: Vec<char> = match dot {
        Some(d) => {
            toks[d..dec_end].iter().filter_map(|t| if let Tok::Digit(c) = t { Some(*c) } else { None }).collect()
        }
        None => Vec::new(),
    };
    // Commas between integer placeholders group thousands; commas right after the last
    // integer placeholder divide by 1000 each.
    let mut grouping = false;
    let mut scale = 0;
    for (i, t) in toks[..int_end].iter().enumerate() {
        if matches!(t, Tok::Comma) {
            let digit_after = toks[i + 1..int_end].iter().any(|t| matches!(t, Tok::Digit(_)));
            if digit_after && i > first_digit {
                grouping = true;
            } else if !digit_after && i > first_digit {
                scale += 1;
            }
        }
    }
    let mut v = n * 100f64.powi(percent as i32) / 1000f64.powi(scale);
    let negative = v < 0.0;
    v = v.abs();
    let min_dec = dec_digits.iter().filter(|c| **c == '0').count();
    let max_dec = dec_digits.len();
    let body = if exp.is_some() {
        scientific(v, max_dec)
    } else {
        let s = format!("{v:.max_dec$}");
        let (int, mut dec) = match s.split_once('.') {
            Some((i, d)) => (i.to_string(), d.to_string()),
            None => (s, String::new()),
        };
        while dec.len() > min_dec && dec.ends_with('0') {
            dec.pop();
        }
        let min_int = int_digits.iter().filter(|c| **c == '0').count();
        let mut int = if int == "0" && min_int == 0 { String::new() } else { int };
        while int.len() < min_int {
            int.insert(0, '0');
        }
        if grouping {
            int = group(&int);
        }
        if dec.is_empty() { int } else { format!("{int}.{dec}") }
    };
    let mut prefix = String::new();
    let mut suffix = String::new();
    for (i, t) in toks.iter().enumerate() {
        let s = match t {
            Tok::Lit(l) => l.as_str(),
            Tok::Percent => "%",
            _ => continue,
        };
        if i < first_digit {
            prefix.push_str(s);
        } else if i > last_digit {
            suffix.push_str(s);
        }
    }
    let minus = if negative && sign && body.chars().any(|c| c.is_ascii_digit() && c != '0') { "-" } else { "" };
    format!("{minus}{prefix}{body}{suffix}")
}

fn group(int: &str) -> String {
    let b = int.as_bytes();
    let mut out = String::with_capacity(int.len() + int.len() / 3);
    for (i, c) in b.iter().enumerate() {
        if i > 0 && (b.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(*c as char);
    }
    out
}

fn date(n: f64, toks: &[Tok], is_1904: bool) -> Option<String> {
    let p = Parts::from_serial(n, is_1904)?;
    let twelve = toks.iter().any(|t| matches!(t, Tok::Date(d) if d == "am/pm" || d == "a/p"));
    // `m` / `mm` mean minutes right after an hour or right before seconds.
    let codes: Vec<(usize, &str)> = toks
        .iter()
        .enumerate()
        .filter_map(|(i, t)| if let Tok::Date(d) = t { Some((i, d.as_str())) } else { None })
        .collect();
    let mut out = String::new();
    for (i, t) in toks.iter().enumerate() {
        match t {
            Tok::Lit(l) => out.push_str(l),
            Tok::Dot => {
                // Fractions of a second after `ss`: `.0`, `.00`.
                let digits = toks[i + 1..].iter().take_while(|t| matches!(t, Tok::Digit('0'))).count();
                if digits > 0 {
                    let f = format!("{:.*}", digits, p.frac);
                    out.push_str(f.trim_start_matches('0'));
                } else {
                    out.push('.');
                }
            }
            Tok::Digit(_) => {}
            Tok::Comma => out.push(','),
            Tok::Percent => out.push('%'),
            Tok::Slash => out.push('/'),
            Tok::Exp => {}
            Tok::Date(d) => {
                let k = codes.iter().position(|(j, _)| *j == i).unwrap_or(0);
                let prev = k.checked_sub(1).map(|k| codes[k].1);
                let next = codes.get(k + 1).map(|c| c.1);
                let minutes = d.starts_with('m')
                    && d.len() <= 2
                    && (prev.is_some_and(|p| p.starts_with('h') || p.starts_with("[h"))
                        || next.is_some_and(|n| n.starts_with('s')));
                let hour12 = |h: u32| if h.is_multiple_of(12) { 12 } else { h % 12 };
                let s = match d.as_str() {
                    "yy" | "y" => format!("{:02}", p.year.rem_euclid(100)),
                    y if y.starts_with('y') => format!("{:04}", p.year),
                    "m" if minutes => p.min.to_string(),
                    "mm" if minutes => format!("{:02}", p.min),
                    "m" => p.month.to_string(),
                    "mm" => format!("{:02}", p.month),
                    "mmm" => MONTHS[(p.month as usize).clamp(1, 12) - 1][..3].to_string(),
                    "mmmmm" => MONTHS[(p.month as usize).clamp(1, 12) - 1][..1].to_string(),
                    m if m.starts_with('m') => MONTHS[(p.month as usize).clamp(1, 12) - 1].to_string(),
                    "d" => p.day.to_string(),
                    "dd" => format!("{:02}", p.day),
                    "ddd" => DAYS[p.weekday as usize % 7][..3].to_string(),
                    dd if dd.starts_with('d') => DAYS[p.weekday as usize % 7].to_string(),
                    "h" => (if twelve { hour12(p.hour) } else { p.hour }).to_string(),
                    h if h.starts_with('h') => format!("{:02}", if twelve { hour12(p.hour) } else { p.hour }),
                    "s" => p.sec.to_string(),
                    s if s.starts_with('s') => format!("{:02}", p.sec),
                    "am/pm" => (if p.hour < 12 { "AM" } else { "PM" }).to_string(),
                    "a/p" => (if p.hour < 12 { "A" } else { "P" }).to_string(),
                    e if e.starts_with("[h") => {
                        format!("{:0w$}", (p.total_secs / 3600.0).floor() as i64, w = e.len() - 2)
                    }
                    e if e.starts_with("[m") => {
                        format!("{:0w$}", (p.total_secs / 60.0).floor() as i64, w = e.len() - 2)
                    }
                    e if e.starts_with("[s") => format!("{:0w$}", p.total_secs.floor() as i64, w = e.len() - 2),
                    other => other.to_string(),
                };
                out.push_str(&s);
            }
        }
    }
    Some(out)
}

/// Excel's built-in number formats by id (the ones a workbook may use without listing
/// them; locale-dependent ids fall back to General).
pub fn builtin(id: u32) -> Option<&'static str> {
    Some(match id {
        0 => "General",
        1 => "0",
        2 => "0.00",
        3 => "#,##0",
        4 => "#,##0.00",
        9 => "0%",
        10 => "0.00%",
        11 => "0.00E+00",
        14 => "yyyy-mm-dd",
        15 => "d-mmm-yy",
        16 => "d-mmm",
        17 => "mmm-yy",
        18 => "h:mm AM/PM",
        19 => "h:mm:ss AM/PM",
        20 => "h:mm",
        21 => "h:mm:ss",
        22 => "yyyy-mm-dd h:mm",
        37 => "#,##0 ;(#,##0)",
        38 => "#,##0 ;[Red](#,##0)",
        39 => "#,##0.00;(#,##0.00)",
        40 => "#,##0.00;[Red](#,##0.00)",
        45 => "mm:ss",
        46 => "[h]:mm:ss",
        47 => "mm:ss.0",
        48 => "##0.0E+0",
        49 => "@",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn general_numbers() {
        assert_eq!(general(0.0), "0");
        assert_eq!(general(42.0), "42");
        assert_eq!(general(-3.5), "-3.5");
        assert_eq!(general(0.1 + 0.2), "0.3");
        assert_eq!(general(1.0 / 3.0), "0.333333333");
        assert_eq!(general(123456789012345.0), "1.23457E+14");
        assert_eq!(general(0.00000000001234), "1.23400E-11");
        assert_eq!(general(f64::NAN), "#NUM!");
    }

    #[test]
    fn percent_thousands_decimals() {
        let f = |n: f64, c: &str| format(n, c, false).unwrap();
        assert_eq!(f(0.25, "0%"), "25%");
        assert_eq!(f(0.1234, "0.00%"), "12.34%");
        assert_eq!(f(1234567.891, "#,##0.00"), "1,234,567.89");
        assert_eq!(f(1234567.0, "#,##0"), "1,234,567");
        assert_eq!(f(1.23456, "0.000"), "1.235");
        assert_eq!(f(7.0, "000"), "007");
        assert_eq!(f(-1234.5, "#,##0.00"), "-1,234.50");
        assert_eq!(f(-1234.5, "#,##0.00;(#,##0.00)"), "(1,234.50)");
        assert_eq!(f(0.0, "#,##0;-#,##0;\"-\""), "-");
        assert_eq!(f(12.5, "\"€\" #,##0.00"), "€ 12.50");
        assert_eq!(f(12.5, "[$€-407] #,##0.00"), "€ 12.50");
        assert_eq!(f(12.5, "#,##0.00 \"TL\""), "12.50 TL");
        assert_eq!(f(1500000.0, "#,##0,,\"M\""), "2M");
        assert_eq!(f(12345.678, "0.00E+00"), "1.23E+04");
        assert_eq!(f(5.0, "[Red]0.0"), "5.0");
        assert_eq!(format(5.0, "General", false), None);
        assert_eq!(format(0.5, "# ?/?", false), None, "fractions fall back");
        assert_eq!(format(5.0, "@", false), None);
    }

    #[test]
    fn dates_and_times() {
        let f = |n: f64, c: &str| format(n, c, false).unwrap();
        // 45366 = 2024-03-15 (a Friday).
        assert_eq!(f(45366.0, "yyyy-mm-dd"), "2024-03-15");
        assert_eq!(f(45366.0, "d mmm yyyy"), "15 Mar 2024");
        assert_eq!(f(45366.0, "dddd, mmmm d"), "Friday, March 15");
        assert_eq!(f(45366.75, "yyyy-mm-dd hh:mm"), "2024-03-15 18:00");
        assert_eq!(f(45366.75, "h:mm AM/PM"), "6:00 PM");
        assert_eq!(f(0.5, "hh:mm:ss"), "12:00:00");
        assert_eq!(f(1.5, "[h]:mm"), "36:00");
        assert_eq!(f(45366.0, "m/d/yy"), "3/15/24");
        // The 1900 leap-year bug and the first days.
        assert_eq!(f(60.0, "yyyy-mm-dd"), "1900-02-29");
        assert_eq!(f(61.0, "yyyy-mm-dd"), "1900-03-01");
        assert_eq!(f(1.0, "yyyy-mm-dd"), "1900-01-01");
        // The 1904 date system: serial 0 is 1904-01-01.
        assert_eq!(format(43904.0, "yyyy-mm-dd", true).unwrap(), "2024-03-15");
        assert_eq!(default_datetime(45366.0, false).unwrap(), "2024-03-15");
        assert_eq!(default_datetime(45366.5, false).unwrap(), "2024-03-15 12:00");
        assert_eq!(default_datetime(0.25, false).unwrap(), "06:00:00");
        assert_eq!(format(-5.0, "yyyy-mm-dd", false), None, "out of range");
        assert!(is_date_code("dd/mm/yyyy") && is_date_code("[h]:mm") && !is_date_code("0.00%"));
        assert!(!is_date_code("\"days\" 0"));
    }

    #[test]
    fn hostile_codes_dont_panic() {
        for c in ["\"", "[", "\\", "_", "*", "0.0E", "[$", ";;;;", "#,", ",,,", "0\"x", "[h", "E+", "0E+"] {
            let _ = format(1.5, c, false);
            let _ = format(-1.5, c, false);
        }
        assert_eq!(builtin(10), Some("0.00%"));
    }
}
