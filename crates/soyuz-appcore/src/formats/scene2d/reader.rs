//! The DXF group-code reader: `(code, value)` pairs from ASCII DXF (two lines per pair)
//! or binary DXF (the `AutoCAD Binary DXF` sentinel, then typed values; 1-byte codes in
//! R12 files, 2-byte codes from R13 on). Values borrow the input; nothing is allocated per
//! pair. Hostile input ends in an error or a short read, never a panic.

/// The binary DXF sentinel (22 bytes).
pub const BINARY_SENTINEL: &[u8] = b"AutoCAD Binary DXF\r\n\x1a\0";

/// A group value.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Val<'a> {
    /// Text (ASCII files: every value, parsed on demand).
    S(&'a [u8]),
    F(f64),
    I(i64),
    /// Binary chunk (ignored).
    B,
}

impl<'a> Val<'a> {
    pub fn f(&self) -> Option<f64> {
        let v = match *self {
            Val::F(f) => f,
            Val::I(i) => i as f64,
            Val::S(s) => std::str::from_utf8(s).ok()?.trim().parse().ok()?,
            Val::B => return None,
        };
        v.is_finite().then_some(v)
    }

    /// A finite number or 0.
    pub fn f0(&self) -> f64 {
        self.f().unwrap_or(0.0)
    }

    pub fn i(&self) -> Option<i64> {
        match *self {
            Val::I(i) => Some(i),
            Val::F(f) if f.is_finite() && f.abs() < 9.0e18 => Some(f as i64),
            Val::S(s) => {
                let t = std::str::from_utf8(s).ok()?.trim();
                t.parse::<i64>().ok().or_else(|| t.parse::<f64>().ok().filter(|f| f.abs() < 9.0e18).map(|f| f as i64))
            }
            _ => None,
        }
    }

    pub fn i0(&self) -> i64 {
        self.i().unwrap_or(0)
    }

    /// The raw text (empty for numbers).
    pub fn bytes(&self) -> &'a [u8] {
        match *self {
            Val::S(s) => s,
            _ => b"",
        }
    }

    /// Text trimmed of surrounding blanks, upper-cased ASCII (names, keywords).
    pub fn key(&self) -> String {
        String::from_utf8_lossy(self.bytes()).trim().to_ascii_uppercase()
    }
}

/// One group.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pair<'a> {
    pub code: i32,
    pub val: Val<'a>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Ascii,
    /// Binary; `wide`: 2-byte group codes.
    Binary {
        wide: bool,
    },
}

/// Streams the pairs of a DXF file.
pub struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
    mode: Mode,
    peeked: Option<Pair<'a>>,
}

impl<'a> Reader<'a> {
    pub fn new(data: &'a [u8]) -> Result<Reader<'a>, String> {
        if let Some(rest) = data.strip_prefix(BINARY_SENTINEL) {
            let wide = if rest.len() >= 9 && rest[0] == 0 && rest[1] == 0 && rest[2..].starts_with(b"SECTION") {
                true
            } else if rest.len() >= 8 && rest[0] == 0 && rest[1..].starts_with(b"SECTION") {
                false
            } else {
                return Err("binary DXF without a first section".into());
            };
            return Ok(Reader { data, pos: BINARY_SENTINEL.len(), mode: Mode::Binary { wide }, peeked: None });
        }
        let pos = if data.starts_with(b"\xEF\xBB\xBF") { 3 } else { 0 };
        Ok(Reader { data, pos, mode: Mode::Ascii, peeked: None })
    }

    pub fn is_binary(&self) -> bool {
        matches!(self.mode, Mode::Binary { .. })
    }

    /// Bytes consumed so far.
    pub fn offset(&self) -> usize {
        self.pos
    }

    pub fn peek(&mut self) -> Result<Option<Pair<'a>>, String> {
        if self.peeked.is_none() {
            self.peeked = self.read()?;
        }
        Ok(self.peeked)
    }

    #[allow(clippy::should_implement_trait)]
    pub fn next(&mut self) -> Result<Option<Pair<'a>>, String> {
        if let Some(p) = self.peeked.take() {
            return Ok(Some(p));
        }
        self.read()
    }

    fn read(&mut self) -> Result<Option<Pair<'a>>, String> {
        match self.mode {
            Mode::Ascii => self.read_ascii(),
            Mode::Binary { wide } => self.read_binary(wide),
        }
    }

    fn line(&mut self) -> Option<&'a [u8]> {
        if self.pos >= self.data.len() {
            return None;
        }
        let rest = &self.data[self.pos..];
        let (l, adv) = match memchr::memchr(b'\n', rest) {
            Some(i) => (&rest[..i], i + 1),
            None => (rest, rest.len()),
        };
        self.pos += adv;
        Some(l.strip_suffix(b"\r").unwrap_or(l))
    }

    fn read_ascii(&mut self) -> Result<Option<Pair<'a>>, String> {
        // Blank lines between pairs (trailing newlines at the end) are skipped.
        let code_line = loop {
            match self.line() {
                None => return Ok(None),
                Some(l) if l.iter().all(u8::is_ascii_whitespace) => {
                    if self.pos >= self.data.len() {
                        return Ok(None);
                    }
                    continue;
                }
                Some(l) => break l,
            }
        };
        let code = std::str::from_utf8(code_line)
            .ok()
            .and_then(|s| s.trim().parse::<i32>().ok())
            .ok_or_else(|| format!("bad group code at byte {}", self.pos))?;
        let val = self.line().unwrap_or(b"");
        Ok(Some(Pair { code, val: Val::S(val) }))
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        if self.data.len() - self.pos < n {
            return Err("binary DXF cut short".into());
        }
        let s = &self.data[self.pos..self.pos + n];
        self.pos += n;
        Ok(s)
    }

    fn read_binary(&mut self, wide: bool) -> Result<Option<Pair<'a>>, String> {
        if self.pos >= self.data.len() {
            return Ok(None);
        }
        let code = if wide {
            let b = self.take(2)?;
            i16::from_le_bytes([b[0], b[1]]) as i32
        } else {
            let b = self.take(1)?[0];
            if b == 255 {
                let b = self.take(2)?;
                i16::from_le_bytes([b[0], b[1]]) as i32
            } else {
                b as i32
            }
        };
        let val = match kind(code) {
            Kind::Str => {
                let rest = &self.data[self.pos..];
                let end = memchr::memchr(0, rest).ok_or("binary DXF string without an end")?;
                self.pos += end + 1;
                Val::S(&rest[..end])
            }
            Kind::F64 => Val::F(f64::from_le_bytes(self.take(8)?.try_into().unwrap_or([0; 8]))),
            Kind::I16 => Val::I(i16::from_le_bytes(self.take(2)?.try_into().unwrap_or([0; 2])) as i64),
            Kind::I32 => Val::I(i32::from_le_bytes(self.take(4)?.try_into().unwrap_or([0; 4])) as i64),
            Kind::I64 => Val::I(i64::from_le_bytes(self.take(8)?.try_into().unwrap_or([0; 8]))),
            Kind::Bool => Val::I(self.take(1)?[0] as i64),
            Kind::Bin => {
                let n = self.take(1)?[0] as usize;
                self.take(n)?;
                Val::B
            }
        };
        Ok(Some(Pair { code, val }))
    }
}

enum Kind {
    Str,
    F64,
    I16,
    I32,
    I64,
    Bool,
    Bin,
}

/// The value type of group `code` in binary DXF.
fn kind(code: i32) -> Kind {
    match code {
        0..=9 | 100..=109 | 300..=309 | 320..=369 | 390..=399 | 410..=419 | 430..=439 | 470..=481 | 999 => Kind::Str,
        1000..=1003 | 1005..=1009 => Kind::Str,
        10..=59 | 110..=149 | 210..=239 | 460..=469 | 1010..=1059 => Kind::F64,
        60..=79 | 170..=179 | 270..=289 | 370..=389 | 400..=409 | 1060..=1070 => Kind::I16,
        90..=99 | 420..=429 | 440..=459 | 1071 => Kind::I32,
        160..=169 => Kind::I64,
        290..=299 => Kind::Bool,
        310..=319 | 1004 => Kind::Bin,
        _ => Kind::Str,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ascii_pairs_and_blank_tail() {
        let mut r = Reader::new(b"  0\r\nSECTION\r\n  2\nHEADER\n 40\n1.5\n\n\n").unwrap();
        assert_eq!(r.next().unwrap().unwrap().val.key(), "SECTION");
        assert_eq!(r.peek().unwrap().unwrap().code, 2);
        assert_eq!(r.next().unwrap().unwrap().val.key(), "HEADER");
        assert_eq!(r.next().unwrap().unwrap().val.f(), Some(1.5));
        assert_eq!(r.next().unwrap(), None);
    }

    #[test]
    fn bad_code_is_an_error() {
        let mut r = Reader::new(b"zero\nSECTION\n").unwrap();
        assert!(r.next().is_err());
    }

    #[test]
    fn binary_cut_short_is_an_error() {
        let mut d = BINARY_SENTINEL.to_vec();
        d.extend_from_slice(b"\0\0SECTION\0\x0a\0\x01\x02");
        let mut r = Reader::new(&d).unwrap();
        assert!(r.is_binary());
        assert_eq!(r.next().unwrap().unwrap().val.key(), "SECTION");
        assert!(r.next().is_err());
    }
}
