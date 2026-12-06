//! Info family readers: certificates (fixtures in [`super::fixtures`]), SSH keys, bencode
//! and torrents built in code, iCalendar / vCard text.

use std::time::{Duration, SystemTime};

use base64::Engine as _;
use sha1::Sha1;
use sha2::{Digest, Sha256};

use super::fixtures as fx;
use super::ical::{self, Zones};
use super::torrent::{Reader, Value};
use super::x509::{Validity, validity};
use super::*;
use crate::formats::{Caps, Format, Input, LoadCtl, LoadError};

fn load_as(f: Format, data: &[u8]) -> Result<InfoDoc, LoadError> {
    load(f, Input::Bytes(data), &Caps::default(), &LoadCtl::default())
}

fn row<'a>(s: &'a InfoSection, key: &str) -> Option<&'a InfoRow> {
    s.rows.iter().find(|r| r.key == key)
}

fn val<'a>(s: &'a InfoSection, key: &str) -> &'a str {
    row(s, key).map(|r| r.value.as_str()).unwrap_or_else(|| panic!("no row {key} in {:#?}", s.rows))
}

/// The DER body of the first PEM block.
fn der_of(pem: &str) -> Vec<u8> {
    let b64: String = pem.lines().filter(|l| !l.starts_with("-----")).collect();
    base64::engine::general_purpose::STANDARD.decode(b64).unwrap()
}

// ---- Certificates ---------------------------------------------------------------------

#[test]
fn self_signed_certificate_in_pem_and_der() {
    let d = load_as(Format::Pem, fx::SELF_SIGNED.as_bytes()).unwrap();
    assert_eq!(d.sections.len(), 1);
    let s = &d.sections[0];
    assert_eq!(s.kind, SectionKind::Certificate);
    assert_eq!(s.title, "soyuz.test");
    assert_eq!(s.badge.as_ref().unwrap().tone, Tone::Good);
    assert_eq!(val(s, tr!("viewer-info-k-sha256")), fx::SELF_SIGNED_SHA256);
    assert_eq!(val(s, tr!("viewer-info-k-sha1")), fx::SELF_SIGNED_SHA1);
    assert!(row(s, tr!("viewer-info-k-sha256")).unwrap().mono);
    assert_eq!(val(s, tr!("viewer-info-k-serial")), "12:34:AB:CD");
    assert_eq!(val(s, tr!("viewer-info-k-issuer")), tr!("viewer-info-self-signed"));
    assert_eq!(val(s, tr!("viewer-info-k-public-key")), "ECDSA P-256");
    assert_eq!(val(s, tr!("viewer-info-k-signature")), "ECDSA with SHA-256");
    assert_eq!(val(s, tr!("viewer-info-k-version")), "3");
    let san = val(s, tr!("viewer-info-k-san"));
    for want in ["DNS: soyuz.test", "DNS: *.soyuz.test", "IP: 127.0.0.1", "dev@soyuz.test"] {
        assert!(san.contains(want), "{san}");
    }
    let eku = val(s, tr!("viewer-info-k-eku"));
    assert!(eku.contains(tr!("viewer-info-eku-server")) && eku.contains(tr!("viewer-info-eku-client")), "{eku}");
    let ku = val(s, tr!("viewer-info-k-key-usage"));
    assert!(ku.contains(tr!("viewer-info-ku-digital-signature")) && ku.contains(tr!("viewer-info-critical")), "{ku}");
    assert!(val(s, tr!("viewer-info-k-subject")).contains("CN=soyuz.test"));
    assert!(s.warning.is_none());
    assert!(d.source.as_deref().unwrap().contains("BEGIN CERTIFICATE"));
    assert!(d.facts.iter().any(|(_, v)| v == "soyuz.test"));

    // The same certificate in DER, by `.cer` routing.
    let der = der_of(fx::SELF_SIGNED);
    assert_eq!(crate::formats::route("x.cer", &der), Some(Format::CertDer));
    let d2 = load_as(Format::CertDer, &der).unwrap();
    assert_eq!(val(&d2.sections[0], tr!("viewer-info-k-sha256")), fx::SELF_SIGNED_SHA256);
    assert_eq!(d2.source, None, "no source view for binary DER");
}

#[test]
fn expired_certificate_is_flagged() {
    let d = load_as(Format::Pem, fx::EXPIRED.as_bytes()).unwrap();
    let s = &d.sections[0];
    assert_eq!(s.title, "expired.soyuz.test");
    let b = s.badge.as_ref().unwrap();
    assert_eq!((b.text.as_str(), b.tone), (tr!("viewer-info-badge-expired"), Tone::Danger));
    assert_eq!(row(s, tr!("viewer-info-k-valid-until")).unwrap().tone, Tone::Danger);
    assert_eq!(row(s, tr!("viewer-info-k-status")).unwrap().tone, Tone::Danger);
    assert_eq!(s.warning.as_deref(), Some(tr!("viewer-info-warn-expired")));
    assert_eq!(val(s, tr!("viewer-info-k-sha256")), fx::EXPIRED_SHA256);
}

#[test]
fn validity_windows() {
    let t = |d: u64| SystemTime::UNIX_EPOCH + Duration::from_secs(d * 86_400);
    assert_eq!(validity(t(100), t(200), t(50)), Validity::NotYet { days: 50 });
    assert_eq!(validity(t(100), t(200), t(150)), Validity::Valid { days_left: 50 });
    assert_eq!(validity(t(100), t(200), t(190)), Validity::Soon { days_left: 10 });
    assert_eq!(validity(t(100), t(200), t(230)), Validity::Expired { days_ago: 30 });
}

#[test]
fn chain_lists_every_certificate_and_links_them() {
    let d = load_as(Format::Pem, fx::CHAIN.as_bytes()).unwrap();
    assert_eq!(d.sections.len(), 2);
    let (leaf, root) = (&d.sections[0], &d.sections[1]);
    assert!(
        leaf.title.contains("leaf.soyuz.test") && leaf.title.contains('1') && leaf.title.contains('2'),
        "{}",
        leaf.title
    );
    assert!(root.title.contains("Soyuz Test Root CA"));
    assert_eq!(val(leaf, tr!("viewer-info-k-sha256")), fx::LEAF_SHA256);
    assert_eq!(val(root, tr!("viewer-info-k-sha256")), fx::ROOT_SHA256);
    assert!(val(leaf, tr!("viewer-info-k-public-key")).contains("2048"));
    assert_eq!(val(leaf, tr!("viewer-info-k-chain")), tr!("viewer-info-issued-by-n", n = 2u64));
    assert!(row(root, tr!("viewer-info-k-chain")).is_none(), "a self-signed root links to nothing");
    assert!(val(root, tr!("viewer-info-k-basic-constraints")).starts_with(&tr!("viewer-info-ca-path", n = 0u64)));
    assert!(d.facts.iter().any(|(k, v)| k == tr!("viewer-info-k-certificates") && v == "2"));
}

#[test]
fn csr_and_private_keys() {
    let d = load_as(Format::Csr, fx::CSR.as_bytes()).unwrap();
    let s = &d.sections[0];
    assert_eq!((s.kind, s.title.as_str()), (SectionKind::Request, "leaf.soyuz.test"));
    assert!(val(s, tr!("viewer-info-k-public-key")).contains("2048"));
    assert!(val(s, tr!("viewer-info-k-san")).contains("DNS: leaf.soyuz.test"));
    // DER request under the `.csr` route too.
    let d = load_as(Format::Csr, &der_of(fx::CSR)).unwrap();
    assert_eq!(d.sections[0].kind, SectionKind::Request);

    // A bundle with a private key: listed, never decoded, redacted from the source view.
    let pem_body = "MIGHAgEAMBMGByqGSM49AgEGCCqGSM49AwEHBG0wawIBAQQgSECRETSECRETSECRET";
    let bundle = format!("{}-----BEGIN PRIVATE KEY-----\n{pem_body}\n-----END PRIVATE KEY-----\n", fx::SELF_SIGNED);
    let d = load_as(Format::Pem, bundle.as_bytes()).unwrap();
    assert_eq!(d.sections.len(), 2);
    let k = &d.sections[1];
    assert_eq!(k.kind, SectionKind::PrivateKey);
    assert_eq!(row(k, tr!("viewer-info-k-protection")).unwrap().tone, Tone::Warning);
    assert!(k.warning.is_some() && !d.warnings.is_empty());
    let src = d.source.as_deref().unwrap();
    assert!(!src.contains("SECRET") && src.contains(tr!("viewer-info-private-hidden")), "{src}");
    assert!(!format!("{d:?}").contains("SECRET"));
}

#[test]
fn hostile_certificate_input_fails_calmly() {
    for junk in
        [&b""[..], b"\x30\x82\xff\xff", b"\x30\x80", b"-----BEGIN CERTIFICATE-----\n!!!\n-----END CERTIFICATE-----\n"]
    {
        assert!(load_as(Format::CertDer, junk).is_err());
        assert!(load_as(Format::Pem, junk).is_err());
    }
    // One bad block does not hide a good one.
    let mixed = format!("-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----\n{}", fx::SELF_SIGNED);
    let d = load_as(Format::Pem, mixed.as_bytes()).unwrap();
    assert_eq!(d.sections.len(), 1);
    assert_eq!(d.warnings.len(), 1);
    // Truncated DER of every length.
    let der = der_of(fx::SELF_SIGNED);
    for n in 0..der.len() {
        let _ = load_as(Format::CertDer, &der[..n]);
    }
}

// ---- SSH ------------------------------------------------------------------------------

#[test]
fn ssh_public_keys() {
    let file = format!(
        "# keys\n{}\n{}\n{}\ncommand=\"echo hi there\",no-pty {}\nnot a key\n",
        fx::SSH_ED25519,
        fx::SSH_RSA,
        fx::SSH_ECDSA,
        fx::SSH_ED25519
    );
    assert_eq!(crate::formats::route("id.pub", file.as_bytes()), None, "a comment line first");
    assert_eq!(crate::formats::route("id.pub", fx::SSH_ED25519.as_bytes()), Some(Format::SshPublicKey));
    let d = load_as(Format::SshPublicKey, file.as_bytes()).unwrap();
    assert_eq!(d.sections.len(), 4);
    let fp = |i: usize| val(&d.sections[i], tr!("viewer-info-k-fingerprint")).to_string();
    assert_eq!(fp(0), fx::SSH_ED25519_FP);
    assert_eq!(fp(1), fx::SSH_RSA_FP);
    assert_eq!(fp(2), fx::SSH_ECDSA_FP);
    assert_eq!(fp(3), fx::SSH_ED25519_FP);
    assert_eq!(d.sections[0].title, "dev@soyuz.test");
    assert_eq!(val(&d.sections[0], tr!("viewer-info-k-type")), "Ed25519");
    assert_eq!(val(&d.sections[1], tr!("viewer-info-k-bits")), "2048");
    assert_eq!(val(&d.sections[2], tr!("viewer-info-k-type")), "ECDSA P-384");
    assert_eq!(val(&d.sections[2], tr!("viewer-info-k-bits")), "384");
    assert_eq!(val(&d.sections[3], tr!("viewer-info-k-options")), "command=\"echo hi there\",no-pty");
    assert_eq!(d.warnings.len(), 1, "the junk line");
    assert!(load_as(Format::SshPublicKey, b"ssh-ed25519 AAAA====\n").is_err());
}

// ---- Bencode / torrents ---------------------------------------------------------------

fn bstr(s: &[u8]) -> Vec<u8> {
    let mut v = format!("{}:", s.len()).into_bytes();
    v.extend_from_slice(s);
    v
}

fn bdict(entries: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let mut v = b"d".to_vec();
    for (k, x) in entries {
        v.extend(bstr(k.as_bytes()));
        v.extend_from_slice(x);
    }
    v.push(b'e');
    v
}

fn bint(i: i64) -> Vec<u8> {
    format!("i{i}e").into_bytes()
}

fn blist(items: &[Vec<u8>]) -> Vec<u8> {
    let mut v = b"l".to_vec();
    for x in items {
        v.extend_from_slice(x);
    }
    v.push(b'e');
    v
}

fn multi_file_torrent() -> (Vec<u8>, Vec<u8>) {
    let file = |len: i64, path: &[&str]| {
        bdict(&[("length", bint(len)), ("path", blist(&path.iter().map(|p| bstr(p.as_bytes())).collect::<Vec<_>>()))])
    };
    let info = bdict(&[
        (
            "files",
            blist(&[
                file(1000, &["a.txt"]),
                file(3_000_000, &["sub", "b.bin"]),
                file(5, &["sub", "deep", "c"]),
                bdict(&[("attr", bstr(b"p")), ("length", bint(10)), ("path", blist(&[bstr(b".pad"), bstr(b"10")]))]),
            ]),
        ),
        ("name", bstr("Ünïcode set".as_bytes())),
        ("piece length", bint(262_144)),
        ("pieces", bstr(&[7u8; 60])),
        ("private", bint(1)),
    ]);
    let top = bdict(&[
        ("announce", bstr(b"http://tracker.example/announce")),
        ("announce-list", blist(&[blist(&[bstr(b"http://tracker.example/announce"), bstr(b"udp://t2.example:80")])])),
        ("comment", bstr(b"Test \xe2\x80\xae torrent")),
        ("created by", bstr(b"soyuz-test")),
        ("creation date", bint(1_700_000_000)),
        ("info", info.clone()),
        ("url-list", bstr(b"https://seed.example/files/")),
    ]);
    (top, info)
}

#[test]
fn torrent_v1_multi_file() {
    let (t, info) = multi_file_torrent();
    assert_eq!(crate::formats::route("x.torrent", &t), Some(Format::Torrent));
    let d = load_as(Format::Torrent, &t).unwrap();
    let s = &d.sections[0];
    assert_eq!(s.title, "Ünïcode set");
    let hash = hex_plain(&Sha1::digest(&info));
    assert_eq!(val(s, tr!("viewer-info-k-hash-v1")), hash);
    assert!(row(s, tr!("viewer-info-k-hash-v2")).is_none());
    assert!(val(s, tr!("viewer-info-k-magnet")).starts_with(&format!("magnet:?xt=urn:btih:{hash}&dn=%C3%9Cn")));
    assert_eq!(val(s, tr!("viewer-info-k-files")), "3");
    assert_eq!(val(s, tr!("viewer-info-k-pieces")), "3");
    assert_eq!(row(s, tr!("viewer-info-k-private")).unwrap().tone, Tone::Warning);
    assert!(val(s, tr!("viewer-info-k-comment")).contains("⟨U+202E⟩"), "bidi override revealed");
    assert_eq!(val(s, tr!("viewer-info-k-created-by")), "soyuz-test");
    // Files tree: one root folder, folders first.
    let files = &d.sections[1];
    assert_eq!(files.kind, SectionKind::Files);
    assert_eq!(files.tree.len(), 1);
    let root = &files.tree[0];
    assert_eq!(root.total(), 3_001_005);
    assert_eq!(root.files(), 3);
    assert_eq!(root.children[0].name, "sub");
    assert_eq!(root.children[1].name, "a.txt");
    assert_eq!(root.children[0].children[0].name, "deep");
    // Trackers: deduplicated, plus the web seed.
    let tr_sec = &d.sections[2];
    let urls: Vec<&str> = tr_sec.rows.iter().map(|r| r.value.as_str()).collect();
    assert_eq!(urls, ["http://tracker.example/announce", "udp://t2.example:80", "https://seed.example/files/"]);
    assert!(tr_sec.rows[0].link && !tr_sec.rows[1].link);
}

#[test]
fn torrent_single_and_v2() {
    let info = bdict(&[
        ("length", bint(42)),
        ("name", bstr(b"one.iso")),
        ("piece length", bint(16384)),
        ("pieces", bstr(&[0; 20])),
    ]);
    let d = load_as(Format::Torrent, &bdict(&[("info", info)])).unwrap();
    assert_eq!(d.sections[1].tree, vec![InfoNode { name: "one.iso".into(), size: Some(42), children: vec![] }]);
    assert_eq!(val(&d.sections[2], tr!("viewer-info-trackers")), tr!("viewer-info-trackerless"));

    // Hybrid: pieces + file tree; both hashes.
    let leaf = |len: i64| bdict(&[("", bdict(&[("length", bint(len)), ("pieces root", bstr(&[1; 32]))]))]);
    let tree = bdict(&[("dir", bdict(&[("x.bin", leaf(100))])), ("y.txt", leaf(7))]);
    let info = bdict(&[
        ("file tree", tree),
        ("meta version", bint(2)),
        ("name", bstr(b"hy")),
        ("piece length", bint(16384)),
        ("pieces", bstr(&[0; 20])),
    ]);
    let d = load_as(Format::Torrent, &bdict(&[("info", info.clone())])).unwrap();
    let s = &d.sections[0];
    assert_eq!(val(s, tr!("viewer-info-k-hash-v2")), hex_plain(&Sha256::digest(&info)));
    assert_eq!(val(s, tr!("viewer-info-k-hash-v1")), hex_plain(&Sha1::digest(&info)));
    assert_eq!(val(s, tr!("viewer-info-k-protocol")), tr!("viewer-info-bt-hybrid"));
    assert_eq!(d.sections[1].tree[0].total(), 107);
}

#[test]
fn bencode_bombs_and_junk() {
    let ctl = LoadCtl::default();
    let caps = Caps::default();
    // A string claiming far more bytes than exist: refused before slicing.
    let bomb = b"d4:info99999999999999:abc";
    assert!(matches!(load_as(Format::Torrent, bomb), Err(LoadError::Malformed(_))));
    assert!(load_as(Format::Torrent, b"d4:info18446744073709551615:x").is_err());
    // Deep nesting stops at the depth cap.
    let deep = [vec![b'l'; 100_000], vec![b'e'; 100_000]].concat();
    assert_eq!(Reader::new(&deep, &caps, &ctl).parse(), Err(LoadError::Limit { key: "viewers.max_depth" }));
    let ok = [vec![b'l'; 10], vec![b'e'; 10]].concat();
    assert!(Reader::new(&ok, &caps, &ctl).parse().is_ok());
    // Too many values.
    let many = [b"l".to_vec(), b"i1e".repeat(100), b"e".to_vec()].concat();
    let small = Caps { max_entities: 50, ..Caps::default() };
    assert_eq!(Reader::new(&many, &small, &ctl).parse(), Err(LoadError::Limit { key: "viewers.max_entities" }));
    // Integers.
    assert_eq!(Reader::new(b"i-42e", &caps, &ctl).parse(), Ok(Value::Int(-42)));
    assert!(Reader::new(b"i99999999999999999999999e", &caps, &ctl).parse().is_err());
    assert!(Reader::new(b"ie", &caps, &ctl).parse().is_err());
    // Not a torrent / truncated.
    assert!(load_as(Format::Torrent, b"d3:fooi1ee").is_err());
    let (t, _) = multi_file_torrent();
    for n in 0..t.len() {
        let _ = load_as(Format::Torrent, &t[..n]);
    }
}

// ---- iCalendar ------------------------------------------------------------------------

const ICS: &str = "BEGIN:VCALENDAR\r
VERSION:2.0\r
PRODID:-//Soyuz//Test//EN\r
X-WR-CALNAME:Team\r
BEGIN:VTIMEZONE\r
TZID:Europe/Istanbul\r
BEGIN:STANDARD\r
DTSTART:19700101T000000\r
TZOFFSETFROM:+0300\r
TZOFFSETTO:+0300\r
END:STANDARD\r
END:VTIMEZONE\r
BEGIN:VEVENT\r
UID:1\r
SUMMARY:Planning meeting with a very long title that is folded across\r
  two lines\r
DTSTART;TZID=Europe/Istanbul:20261210T100000\r
DTEND;TZID=Europe/Istanbul:20261210T113000\r
RRULE:FREQ=WEEKLY;INTERVAL=2;BYDAY=MO,WE;COUNT=10\r
LOCATION:Room 4\\, second floor\r
DESCRIPTION:Line one\\nLine two\r
ORGANIZER;CN=\"Ada, L\":mailto:ada@example.com\r
BEGIN:VALARM\r
TRIGGER:-PT15M\r
ACTION:DISPLAY\r
END:VALARM\r
END:VEVENT\r
BEGIN:VEVENT\r
SUMMARY:Launch\r
DTSTART:20261201T120000Z\r
DURATION:PT1H\r
STATUS:CANCELLED\r
END:VEVENT\r
BEGIN:VEVENT\r
SUMMARY:Holiday\r
DTSTART;VALUE=DATE:20261224\r
DTEND;VALUE=DATE:20261227\r
END:VEVENT\r
BEGIN:VTODO\r
SUMMARY:Write notes\r
DUE:20261211\r
PRIORITY:1\r
END:VTODO\r
END:VCALENDAR\r
";

fn local_of_utc(y: i32, m: u32, d: u32, h: u32, min: u32) -> chrono::NaiveDateTime {
    use chrono::TimeZone;
    let utc = chrono::NaiveDate::from_ymd_opt(y, m, d).unwrap().and_hms_opt(h, min, 0).unwrap();
    chrono::Utc.from_utc_datetime(&utc).with_timezone(&chrono::Local).naive_local()
}

#[test]
fn ics_events_zones_and_recurrence() {
    let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000); // 2023
    let d = ical::load_ics(ICS.as_bytes(), &Caps::default(), &LoadCtl::default(), now).unwrap();
    assert_eq!(d.sections[0].kind, SectionKind::Calendar);
    assert_eq!(d.sections[0].title, "Team");
    assert_eq!(val(&d.sections[0], tr!("viewer-info-k-events")), "3");
    // Sorted by start: Launch (Dec 1), Planning (Dec 10), Holiday (Dec 24), then the to-do.
    let titles: Vec<&str> = d.sections[1..].iter().map(|s| s.title.as_str()).collect();
    assert_eq!(
        titles,
        ["Launch", "Planning meeting with a very long title that is folded across two lines", "Holiday", "Write notes"]
    );
    let launch = &d.sections[1];
    assert_eq!(launch.badge.as_ref().unwrap().tone, Tone::Danger);
    assert_eq!(val(launch, tr!("viewer-info-k-starts")), fmt_naive(local_of_utc(2026, 12, 1, 12, 0), true));
    assert_eq!(val(launch, tr!("viewer-info-k-time-zone")), tr!("viewer-info-tz-utc"));
    let plan = &d.sections[2];
    // 10:00 in Istanbul (+03:00) is 07:00 UTC.
    assert_eq!(val(plan, tr!("viewer-info-k-starts")), fmt_naive(local_of_utc(2026, 12, 10, 7, 0), true));
    assert_eq!(val(plan, tr!("viewer-info-k-ends")), fmt_naive(local_of_utc(2026, 12, 10, 8, 30), true));
    assert_eq!(val(plan, tr!("viewer-info-k-time-zone")), tr!("viewer-info-tz-converted", zone = "Europe/Istanbul"));
    assert_eq!(val(plan, tr!("viewer-info-k-location")), "Room 4, second floor");
    assert_eq!(val(plan, tr!("viewer-info-k-description")), "Line one\nLine two");
    assert_eq!(val(plan, tr!("viewer-info-k-organizer")), "Ada, L <ada@example.com>");
    let rr = val(plan, tr!("viewer-info-k-repeats"));
    let l = soyuz_core::locale::current();
    assert!(rr.starts_with(&tr!("viewer-info-rr-weekly", n = 2u64)), "{rr}");
    assert!(
        rr.contains(soyuz_core::locale::weekday_names(l)[0]) && rr.contains(soyuz_core::locale::weekday_names(l)[2])
    );
    assert!(rr.ends_with(&tr!("viewer-info-rr-count", n = 10u64)), "{rr}");
    assert_eq!(
        val(plan, tr!("viewer-info-k-reminder")),
        tr!("viewer-info-alarm-before", time = tr!("viewer-info-span-minutes", n = 15u64))
    );
    let holiday = &d.sections[3];
    assert_eq!(val(holiday, tr!("viewer-info-k-all-day")), tr!("viewer-info-yes"));
    let last = chrono::NaiveDate::from_ymd_opt(2026, 12, 26).unwrap().and_hms_opt(0, 0, 0).unwrap();
    assert_eq!(val(holiday, tr!("viewer-info-k-ends")), fmt_naive(last, false), "DTEND is exclusive");
    let todo = &d.sections[4];
    assert_eq!(todo.kind, SectionKind::Todo);
    assert_eq!(val(todo, tr!("viewer-info-k-priority")), tr!("viewer-info-prio-high"));
    assert!(d.source.is_some());
    assert!(d.facts.iter().any(|(k, v)| k == tr!("viewer-info-k-events") && v == "3"));
}

#[test]
fn ics_daylight_saving_rules() {
    let cal = "BEGIN:VCALENDAR\nBEGIN:VTIMEZONE\nTZID:America/New_York\nBEGIN:DAYLIGHT\nDTSTART:20070311T020000\n\
RRULE:FREQ=YEARLY;BYMONTH=3;BYDAY=2SU\nTZOFFSETFROM:-0500\nTZOFFSETTO:-0400\nEND:DAYLIGHT\nBEGIN:STANDARD\n\
DTSTART:20071104T020000\nRRULE:FREQ=YEARLY;BYMONTH=11;BYDAY=1SU\nTZOFFSETFROM:-0400\nTZOFFSETTO:-0500\n\
END:STANDARD\nEND:VTIMEZONE\nBEGIN:VEVENT\nSUMMARY:Summer\nDTSTART;TZID=America/New_York:20260704T090000\n\
END:VEVENT\nBEGIN:VEVENT\nSUMMARY:Winter\nDTSTART;TZID=America/New_York:20260115T090000\nEND:VEVENT\n\
BEGIN:VEVENT\nSUMMARY:Elsewhere\nDTSTART;TZID=Asia/Tokyo:20260115T090000\nEND:VEVENT\nEND:VCALENDAR\n";
    let d = ical::load_ics(cal.as_bytes(), &Caps::default(), &LoadCtl::default(), SystemTime::now()).unwrap();
    let get = |t: &str| d.sections.iter().find(|s| s.title == t).unwrap();
    assert_eq!(val(get("Summer"), tr!("viewer-info-k-starts")), fmt_naive(local_of_utc(2026, 7, 4, 13, 0), true));
    assert_eq!(val(get("Winter"), tr!("viewer-info-k-starts")), fmt_naive(local_of_utc(2026, 1, 15, 14, 0), true));
    let wall = chrono::NaiveDate::from_ymd_opt(2026, 1, 15).unwrap().and_hms_opt(9, 0, 0).unwrap();
    assert_eq!(val(get("Elsewhere"), tr!("viewer-info-k-starts")), fmt_naive(wall, true));
    assert_eq!(
        val(get("Elsewhere"), tr!("viewer-info-k-time-zone")),
        tr!("viewer-info-tz-as-written", zone = "Asia/Tokyo")
    );
    let _ = Zones::default();
}

#[test]
fn content_lines_and_limits() {
    let p = ical::parse_line("item1.TEL;TYPE=\"cell,voice\";PREF=1:+90 555").unwrap();
    assert_eq!(p.name, "TEL");
    assert_eq!(p.types(), ["cell", "voice"]);
    assert_eq!(p.value, "+90 555");
    let p = ical::parse_line("ATTENDEE;CN=\"Doe; John: Jr\":mailto:j@x").unwrap();
    assert_eq!(p.param("CN"), Some("Doe; John: Jr"));
    assert_eq!(p.value, "mailto:j@x");
    assert!(ical::parse_line("no colon here").is_none());
    assert_eq!(ical::unfold("A:1\r\n 2\r\n\t3\r\nB:x"), ["A:123", "B:x"]);
    assert_eq!(ical::parse_duration("-P1DT2H30M"), Some(-(86_400 + 9000)));
    assert_eq!(ical::parse_duration("P2W"), Some(1_209_600));
    assert_eq!(ical::parse_duration("P1X"), None);
    // Nesting and property caps.
    let deep = "BEGIN:X\n".repeat(200);
    let r = ical::components(&deep, &Caps::default(), &LoadCtl::default());
    assert_eq!(r, Err(LoadError::Limit { key: "viewers.max_depth" }));
    let many = format!("BEGIN:VCALENDAR\n{}END:VCALENDAR\n", "X-A:1\n".repeat(100));
    let small = Caps { max_entities: 20, ..Caps::default() };
    assert_eq!(
        ical::components(&many, &small, &LoadCtl::default()),
        Err(LoadError::Limit { key: "viewers.max_entities" })
    );
    assert!(load_as(Format::Ics, b"BEGIN:VCARD\nEND:VCARD\n").is_err());
    assert!(load_as(Format::Ics, b"").is_err());
}

// ---- vCard ----------------------------------------------------------------------------

fn tiny_png() -> String {
    let img = image::RgbaImage::from_pixel(300, 200, image::Rgba([200, 40, 40, 255]));
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    base64::engine::general_purpose::STANDARD.encode(out.into_inner())
}

#[test]
fn vcards_three_and_four() {
    let png = tiny_png();
    // Fold the photo like a real 3.0 export (75-octet lines).
    let folded: String =
        png.as_bytes().chunks(74).map(|c| std::str::from_utf8(c).unwrap()).collect::<Vec<_>>().join("\r\n ");
    let v3 = format!(
        "BEGIN:VCARD\r\nVERSION:3.0\r\nN:Lovelace;Ada;;Lady;\r\nFN:Ada Lovelace\r\nORG:Analytical Engines;Research\r\n\
TITLE:Countess\r\nTEL;TYPE=CELL,VOICE:+44 20 7946 0000\r\nTEL;TYPE=WORK:+44 20 7946 0001\r\n\
EMAIL;TYPE=INTERNET,HOME:ada@example.com\r\nADR;TYPE=HOME:;;12 St James's Sq;London;;SW1Y 4JH;United Kingdom\r\n\
BDAY:1815-12-10\r\nNOTE:First programmer\\nline two\r\nPHOTO;ENCODING=b;TYPE=PNG:{folded}\r\nEND:VCARD\r\n"
    );
    let v4 = format!(
        "BEGIN:VCARD\nVERSION:4.0\nFN:Grace Hopper\nTEL;VALUE=uri;TYPE=\"voice,home\";PREF=1:tel:+1-555-0100\n\
BDAY:--1209\nURL:https://example.com/grace\nPHOTO:data:image/png;base64,{png}\nEND:VCARD\n\
BEGIN:VCARD\nVERSION:2.1\nN;CHARSET=UTF-8;ENCODING=QUOTED-PRINTABLE:=C5=9Eahin;Ula=\n=C5=9F\nTEL;CELL:+90 555\n\
PHOTO;VALUE=URL:https://example.com/p.jpg\nEND:VCARD\n"
    );
    let all = format!("{v3}{v4}");
    let d = load_as(Format::Vcf, all.as_bytes()).unwrap();
    assert_eq!(d.sections.len(), 3);
    let ada = &d.sections[0];
    assert_eq!(ada.title, "Ada Lovelace");
    assert_eq!(val(ada, tr!("viewer-info-k-name")), "Lady Ada Lovelace");
    assert_eq!(val(ada, tr!("viewer-info-k-organization")), "Analytical Engines · Research");
    let mobile = format!("{} ({})", tr!("viewer-info-k-phone"), tr!("viewer-info-type-mobile"));
    assert_eq!(val(ada, &mobile), "+44 20 7946 0000");
    let addr = format!("{} ({})", tr!("viewer-info-k-address"), tr!("viewer-info-type-home"));
    assert_eq!(val(ada, &addr), "12 St James's Sq\nSW1Y 4JH London\nUnited Kingdom");
    let bday = chrono::NaiveDate::from_ymd_opt(1815, 12, 10).unwrap().and_hms_opt(0, 0, 0).unwrap();
    assert_eq!(val(ada, tr!("viewer-info-k-birthday")), fmt_naive(bday, false));
    assert_eq!(val(ada, tr!("viewer-info-k-note")), "First programmer\nline two");
    let ph = ada.photo.as_ref().expect("photo decoded");
    assert_eq!((ph.width, ph.height), (128, 85));
    assert_eq!(ph.rgba.len(), (128 * 85 * 4) as usize);

    let grace = &d.sections[1];
    assert!(grace.photo.is_some());
    let phone = format!(
        "{} ({}, {})",
        tr!("viewer-info-k-phone"),
        tr!("viewer-info-type-home"),
        tr!("viewer-info-type-preferred")
    );
    assert_eq!(val(grace, &phone), "+1-555-0100");
    assert!(row(grace, tr!("viewer-info-k-url")).unwrap().link);
    let l = soyuz_core::locale::current();
    assert_eq!(val(grace, tr!("viewer-info-k-birthday")), format!("9 {}", soyuz_core::locale::month_names(l)[11]));

    let v21 = &d.sections[2];
    assert_eq!(v21.title, "Ulaş Şahin");
    assert!(v21.photo.is_none() && row(v21, tr!("viewer-info-k-photo")).unwrap().link, "linked photos are not fetched");
    assert!(d.facts.iter().any(|(k, v)| k == tr!("viewer-info-k-contacts") && v == "3"));
    let src = d.source.as_deref().unwrap();
    assert!(src.len() < all.len() && !src.contains(&png[200..260]), "photo data left out of the source view");
}

#[test]
fn oversized_or_bogus_photos_are_skipped() {
    let big = "A".repeat(ical::PHOTO_MAX_BYTES * 2);
    let card = format!("BEGIN:VCARD\nVERSION:3.0\nFN:X\nPHOTO;ENCODING=b:{big}\nEND:VCARD\n");
    let d = load_as(Format::Vcf, card.as_bytes()).unwrap();
    assert!(d.sections[0].photo.is_none());
    assert_eq!(val(&d.sections[0], tr!("viewer-info-k-photo")), tr!("viewer-info-photo-skipped"));
    assert!(ical::decode_photo(b"not an image").is_none());
}

#[test]
fn helpers() {
    assert_eq!(hex_colon(&[0xAB, 0x01]), "AB:01");
    assert_eq!(clean("a\u{202E}b\u{7}c"), "a⟨U+202E⟩b⟨U+0007⟩c");
    assert_eq!(clean_max("abcdef", 3), "abc…");
    assert_eq!(clean_text("a\n\n\n\nb\n", 100), "a\n\nb");
    assert!(is_web_link("https://x.y/z") && !is_web_link("javascript:alert(1)") && !is_web_link("http://a b"));
    assert_eq!(super::x509::int_bits(&[0x00, 0x01, 0xFF]), 9);
    assert!(super::x509::tlv(&[0x30, 0x84, 0xFF, 0xFF, 0xFF, 0xFF]).is_none());
}
