//! Framing: a `u32` little-endian length, then that many bytes of JSON. At most
//! [`MAX_FRAME`] bytes. Anything else (oversized, truncated, not JSON, an unknown message)
//! is an error, and the reader closes the connection: framing fails closed.

use std::io::{self, Read, Write};

use serde::Serialize;
use serde::de::DeserializeOwned;

/// Largest frame body (8 MiB).
pub const MAX_FRAME: usize = 8 * 1024 * 1024;

/// Write one frame (a single `write_all`, so frames from writers holding the same lock
/// never interleave).
pub fn write_frame<W: Write + ?Sized, T: Serialize>(w: &mut W, msg: &T) -> io::Result<()> {
    let body = serde_json::to_vec(msg).map_err(io::Error::other)?;
    if body.len() > MAX_FRAME {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "frame too large"));
    }
    let mut buf = Vec::with_capacity(4 + body.len());
    buf.extend_from_slice(&(body.len() as u32).to_le_bytes());
    buf.extend_from_slice(&body);
    w.write_all(&buf)?;
    w.flush()
}

/// Read one frame. `Ok(None)`: clean end of file before a frame started. Every other
/// problem is an error.
pub fn read_frame<R: Read + ?Sized, T: DeserializeOwned>(r: &mut R) -> io::Result<Option<T>> {
    let mut len = [0u8; 4];
    let mut got = 0;
    while got < 4 {
        match r.read(&mut len[got..]) {
            Ok(0) if got == 0 => return Ok(None),
            Ok(0) => return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "truncated frame header")),
            Ok(n) => got += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    let n = u32::from_le_bytes(len) as usize;
    if n > MAX_FRAME {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "frame too large"));
    }
    let mut body = vec![0u8; n];
    r.read_exact(&mut body).map_err(|e| {
        if e.kind() == io::ErrorKind::UnexpectedEof {
            io::Error::new(io::ErrorKind::UnexpectedEof, "truncated frame")
        } else {
            e
        }
    })?;
    serde_json::from_slice(&body).map(Some).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::{FromHelper, ToHelper};
    use crate::{ElevatedOp, OpOk, WirePath};

    #[test]
    fn round_trip() {
        let mut buf = Vec::new();
        let op = ElevatedOp::CreateDir { path: WirePath::Utf8("/tmp/x".into()), all: true };
        write_frame(&mut buf, &ToHelper::Run { id: 7, op }).unwrap();
        write_frame(&mut buf, &FromHelper::Done { id: 7, result: Ok(OpOk::Unit) }).unwrap();
        let mut r = &buf[..];
        match read_frame::<_, ToHelper>(&mut r).unwrap() {
            Some(ToHelper::Run { id: 7, op: ElevatedOp::CreateDir { all: true, .. } }) => {}
            other => panic!("{other:?}"),
        }
        assert!(matches!(
            read_frame::<_, FromHelper>(&mut r).unwrap(),
            Some(FromHelper::Done { id: 7, result: Ok(OpOk::Unit) })
        ));
        assert!(read_frame::<_, FromHelper>(&mut r).unwrap().is_none(), "clean end of file");
    }

    #[test]
    fn oversized_frames_are_refused() {
        let mut buf = ((MAX_FRAME + 1) as u32).to_le_bytes().to_vec();
        buf.extend_from_slice(b"{}");
        assert_eq!(read_frame::<_, ToHelper>(&mut &buf[..]).unwrap_err().kind(), io::ErrorKind::InvalidData);
        let big = "x".repeat(MAX_FRAME + 1);
        assert!(write_frame(&mut Vec::new(), &big).is_err());
    }

    #[test]
    fn truncated_frames_are_errors() {
        let mut buf = Vec::new();
        write_frame(&mut buf, &ToHelper::Bye).unwrap();
        for cut in 1..buf.len() {
            let e = read_frame::<_, ToHelper>(&mut &buf[..cut]).unwrap_err();
            assert_eq!(e.kind(), io::ErrorKind::UnexpectedEof, "cut at {cut}");
        }
    }

    #[test]
    fn unknown_or_malformed_messages_are_errors() {
        for body in [
            &br#""Shell""#[..],
            br#"{"Run":{"id":1,"op":{"Exec":{"cmd":"x"}}}}"#,
            br#"{"Cancel":{"id":1,"extra":2}}"#,
            br#"{"Cancel":{"id":-1}}"#,
            b"not json",
            b"",
        ] {
            let mut buf = (body.len() as u32).to_le_bytes().to_vec();
            buf.extend_from_slice(body);
            assert_eq!(
                read_frame::<_, ToHelper>(&mut &buf[..]).unwrap_err().kind(),
                io::ErrorKind::InvalidData,
                "{}",
                String::from_utf8_lossy(body)
            );
        }
    }
}
