//! Certificates, requests, revocation lists and public keys (DER or PEM, `x509-cert`), and
//! OpenSSH public key lines.
//!
//! PEM text is split into its `-----BEGIN …-----` blocks here (one bad block does not hide
//! the others); private key blocks are never decoded, only noted. Key sizes come from a
//! tiny bounds-checked DER walk of the key bits (RSA modulus, DSA prime).

use std::time::{Duration, SystemTime};

use base64::Engine as _;
use sha1::Sha1;
use sha2::{Digest, Sha256};
use x509_cert::Certificate;
use x509_cert::crl::CertificateList;
use x509_cert::der::asn1::Ia5String;
use x509_cert::der::oid::ObjectIdentifier;
use x509_cert::der::oid::db::DB;
use x509_cert::der::{Decode, Encode};
use x509_cert::ext::Extension;
use x509_cert::ext::pkix::name::{DistributionPointName, GeneralName};
use x509_cert::ext::pkix::{
    AuthorityInfoAccessSyntax, AuthorityKeyIdentifier, BasicConstraints, CertificatePolicies, CrlDistributionPoints,
    ExtendedKeyUsage, KeyUsage, KeyUsages, SubjectAltName,
};
use x509_cert::name::Name;
use x509_cert::request::CertReq;
use x509_cert::spki::SubjectPublicKeyInfoOwned;

use super::{Badge, InfoDoc, InfoRow, InfoSection, SectionKind, Tone, clean, clean_max, hex_colon};
use crate::formats::{Caps, Format, LoadCtl, LoadError};

/// Most entries listed in one row (SANs, revoked serials); the rest are counted.
const LIST_MAX: usize = 200;
/// "Expires soon" threshold.
const SOON_DAYS: u64 = 30;

const OID_EXT_REQ: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.9.14");
const OID_RSA: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.1.1");
const OID_RSA_PSS: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.1.10");
const OID_EC: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.10045.2.1");
const OID_DSA: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.10040.4.1");
const OID_ED25519: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.3.101.112");
const OID_ED448: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.3.101.113");
const OID_X25519: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.3.101.110");
const OID_X448: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.3.101.111");

/// One `-----BEGIN <label>-----` block.
struct PemBlock {
    label: String,
    /// Decoded body; `None` for private keys (never decoded) and bad base64.
    der: Option<Vec<u8>>,
    encrypted: bool,
}

/// The PEM blocks of `text`, at most `cap`.
fn pem_blocks(text: &str, cap: usize) -> Vec<PemBlock> {
    let mut out = Vec::new();
    let mut cur: Option<(String, String, bool)> = None;
    for line in text.lines() {
        let t = line.trim();
        if let Some(label) = t.strip_prefix("-----BEGIN ").and_then(|r| r.strip_suffix("-----")) {
            cur = Some((label.trim().to_string(), String::new(), false));
            continue;
        }
        if t.starts_with("-----END ") {
            if let Some((label, body, enc)) = cur.take() {
                let private = is_private_label(&label);
                let der = if private {
                    None
                } else {
                    base64::engine::general_purpose::STANDARD_PAD_INDIFFERENT.decode(body.as_bytes()).ok()
                };
                let encrypted = enc || label.contains("ENCRYPTED");
                out.push(PemBlock { label, der, encrypted });
                if out.len() >= cap {
                    break;
                }
            }
            continue;
        }
        if let Some((_, body, enc)) = cur.as_mut() {
            // RFC 1421 headers (`Proc-Type: 4,ENCRYPTED`).
            if t.contains(':') {
                if t.to_ascii_uppercase().contains("ENCRYPTED") {
                    *enc = true;
                }
                continue;
            }
            if body.len() < 64 << 20 {
                body.extend(t.chars().filter(|c| !c.is_whitespace()));
            }
        }
    }
    out
}

fn is_private_label(label: &str) -> bool {
    label.contains("PRIVATE KEY")
}

/// The text with the bodies of private key blocks replaced (the source view).
fn redact_private(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut hiding = false;
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with("-----BEGIN ") && is_private_label(t) {
            out.push_str(line);
            out.push('\n');
            out.push_str(tr!("viewer-info-private-hidden"));
            out.push('\n');
            hiding = true;
            continue;
        }
        if hiding && t.starts_with("-----END ") {
            hiding = false;
        }
        if !hiding {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

/// Certificates, requests and keys: DER ([`Format::CertDer`], a DER [`Format::Csr`]) or PEM.
pub fn load(format: Format, data: &[u8], caps: &Caps, ctl: &LoadCtl<'_>) -> Result<InfoDoc, LoadError> {
    let mut doc = InfoDoc::new(format);
    let body = data.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(data);
    let pem = body.iter().take(4096).any(|b| !b.is_ascii_whitespace()) && find(body, b"-----BEGIN ").is_some();
    let now = SystemTime::now();
    if !pem {
        // One DER object: a certificate, a request, a revocation list or a public key.
        let s = der_section(body, None, now).ok_or_else(|| LoadError::Malformed(tr!("viewer-info-bad-der").into()))?;
        doc.sections.push(s);
    } else {
        let text = String::from_utf8_lossy(body);
        let cap = usize::try_from(caps.max_entities).unwrap_or(usize::MAX).clamp(1, 100_000);
        let blocks = pem_blocks(&text, cap);
        let mut bad = 0usize;
        let certs = blocks.iter().filter(|b| b.label.contains("CERTIFICATE") && !b.label.contains("REQUEST")).count();
        let mut n = 0usize;
        for b in &blocks {
            ctl.check()?;
            if is_private_label(&b.label) {
                let mut s = InfoSection::new(SectionKind::PrivateKey, tr!("viewer-info-private-key"));
                s.row(tr!("viewer-info-k-type"), clean(&b.label));
                s.row(
                    tr!("viewer-info-k-protection"),
                    if b.encrypted { tr!("viewer-info-encrypted") } else { tr!("viewer-info-not-encrypted") },
                )
                .tone = if b.encrypted { Tone::Normal } else { Tone::Warning };
                s.warning = Some(tr!("viewer-info-private-warning").into());
                doc.warnings.push(tr!("viewer-info-private-warning").into());
                doc.sections.push(s);
                continue;
            }
            let Some(der) = &b.der else {
                bad += 1;
                continue;
            };
            let position = if b.label.contains("CERTIFICATE") && !b.label.contains("REQUEST") && certs > 1 {
                n += 1;
                Some((n, certs))
            } else {
                None
            };
            match der_section(der, Some(&b.label), now) {
                Some(mut s) => {
                    if let Some((i, total)) = position {
                        s.title =
                            tr!("viewer-info-cert-n", n = i as u64, total = total as u64, name = s.title.as_str());
                    }
                    doc.sections.push(s);
                }
                None => bad += 1,
            }
        }
        if bad > 0 {
            doc.warnings.push(tr!("viewer-info-bad-blocks", count = bad as u64));
        }
        link_chain(&mut doc.sections, &blocks);
        doc.source = Some(super::source_text(redact_private(&text).as_bytes()));
    }
    facts(&mut doc);
    Ok(doc)
}

/// Mark which certificate of a bundle signed which ("Issued by certificate 2").
fn link_chain(sections: &mut [InfoSection], blocks: &[PemBlock]) {
    let certs: Vec<Option<Certificate>> = blocks
        .iter()
        .filter(|b| !is_private_label(&b.label))
        .filter_map(|b| b.der.as_ref())
        .map(|d| Certificate::from_der(d).ok())
        .collect();
    if certs.iter().flatten().count() < 2 {
        return;
    }
    let cert_sections: Vec<usize> =
        sections.iter().enumerate().filter(|(_, s)| s.kind == SectionKind::Certificate).map(|(i, _)| i).collect();
    let parsed: Vec<&Certificate> = certs.iter().flatten().collect();
    if parsed.len() != cert_sections.len() {
        return;
    }
    for (i, c) in parsed.iter().enumerate() {
        let issuer = c.tbs_certificate().issuer();
        if issuer == c.tbs_certificate().subject() {
            continue;
        }
        if let Some(j) = parsed.iter().position(|o| o.tbs_certificate().subject() == issuer) {
            let row = InfoRow::new(tr!("viewer-info-k-chain"), tr!("viewer-info-issued-by-n", n = (j + 1) as u64))
                .tone(Tone::Muted);
            sections[cert_sections[i]].rows.insert(3.min(sections[cert_sections[i]].rows.len()), row);
        }
    }
}

fn find(h: &[u8], n: &[u8]) -> Option<usize> {
    h.windows(n.len()).take(16 << 10).position(|w| w == n)
}

/// One DER object as a section (`label`: its PEM label, which picks the type first).
fn der_section(der: &[u8], label: Option<&str>, now: SystemTime) -> Option<InfoSection> {
    let label = label.unwrap_or("");
    let try_cert = || Certificate::from_der(der).ok().map(|c| cert_section(&c, der, now));
    let try_csr = || CertReq::from_der(der).ok().map(|r| csr_section(&r, der));
    let try_crl = || CertificateList::from_der(der).ok().map(|c| crl_section(&c, now));
    let try_key = || SubjectPublicKeyInfoOwned::from_der(der).ok().map(|k| key_section(&k));
    if label.contains("REQUEST") {
        try_csr()
    } else if label.contains("CRL") {
        try_crl()
    } else if label == "PUBLIC KEY" {
        try_key()
    } else if label.contains("CERTIFICATE") {
        try_cert()
    } else {
        try_cert().or_else(try_csr).or_else(try_crl).or_else(try_key)
    }
}

/// The most telling part of a name: its CN, else O, else the whole name.
fn short_name(n: &Name) -> String {
    if let Ok(Some(cn)) = n.common_name() {
        return clean(&cn.value());
    }
    if let Ok(Some(o)) = n.organization() {
        return clean(&o.value());
    }
    let s = n.to_string();
    if s.is_empty() { tr!("viewer-info-empty-name").to_string() } else { clean(&s) }
}

/// RFC 4514 text, one attribute per line, most significant last (as written).
fn full_name(n: &Name) -> String {
    let s = n.to_string();
    if s.is_empty() {
        return tr!("viewer-info-empty-name").to_string();
    }
    // Split on unescaped commas.
    let mut parts = Vec::new();
    let mut cur = String::new();
    let mut esc = false;
    for c in s.chars() {
        if esc {
            cur.push(c);
            esc = false;
        } else if c == '\\' {
            cur.push(c);
            esc = true;
        } else if c == ',' {
            parts.push(std::mem::take(&mut cur));
        } else {
            cur.push(c);
        }
    }
    parts.push(cur);
    parts.iter().map(|p| clean_max(p, 512)).collect::<Vec<_>>().join("\n")
}

/// Where a certificate stands in time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Validity {
    NotYet { days: u64 },
    Valid { days_left: u64 },
    Soon { days_left: u64 },
    Expired { days_ago: u64 },
}

pub fn validity(not_before: SystemTime, not_after: SystemTime, now: SystemTime) -> Validity {
    let days = |d: Duration| d.as_secs() / 86_400;
    if now < not_before {
        return Validity::NotYet { days: days(not_before.duration_since(now).unwrap_or_default()) };
    }
    match not_after.duration_since(now) {
        Ok(left) if days(left) <= SOON_DAYS => Validity::Soon { days_left: days(left) },
        Ok(left) => Validity::Valid { days_left: days(left) },
        Err(e) => Validity::Expired { days_ago: days(e.duration()) },
    }
}

fn validity_text(v: Validity) -> (String, String, Tone) {
    match v {
        Validity::NotYet { days } => {
            (tr!("viewer-info-badge-not-yet").into(), tr!("viewer-info-status-not-yet", days = days), Tone::Danger)
        }
        Validity::Valid { days_left } => {
            (tr!("viewer-info-badge-valid").into(), tr!("viewer-info-status-valid", days = days_left), Tone::Good)
        }
        Validity::Soon { days_left } => {
            (tr!("viewer-info-badge-soon").into(), tr!("viewer-info-status-soon", days = days_left), Tone::Warning)
        }
        Validity::Expired { days_ago } => {
            (tr!("viewer-info-badge-expired").into(), tr!("viewer-info-status-expired", days = days_ago), Tone::Danger)
        }
    }
}

fn digest_rows(s: &mut InfoSection, der: &[u8]) {
    s.rows.push(InfoRow::new(tr!("viewer-info-k-sha256"), hex_colon(&Sha256::digest(der))).mono());
    s.rows.push(InfoRow::new(tr!("viewer-info-k-sha1"), hex_colon(&Sha1::digest(der))).mono());
}

fn cert_section(c: &Certificate, der: &[u8], now: SystemTime) -> InfoSection {
    let tbs = c.tbs_certificate();
    let mut s = InfoSection::new(SectionKind::Certificate, short_name(tbs.subject()));
    s.row(tr!("viewer-info-k-subject"), full_name(tbs.subject()));
    let self_signed = tbs.issuer() == tbs.subject();
    if self_signed {
        s.row(tr!("viewer-info-k-issuer"), tr!("viewer-info-self-signed")).tone = Tone::Muted;
    } else {
        s.row(tr!("viewer-info-k-issuer"), full_name(tbs.issuer()));
    }
    let nb = tbs.validity().not_before.to_system_time();
    let na = tbs.validity().not_after.to_system_time();
    let v = validity(nb, na, now);
    let (badge, status, tone) = validity_text(v);
    s.badge = Some(Badge { text: badge, tone });
    s.row(tr!("viewer-info-k-status"), status).tone = tone;
    s.row(tr!("viewer-info-k-valid-from"), super::fmt_system(nb)).tone =
        if matches!(v, Validity::NotYet { .. }) { Tone::Danger } else { Tone::Normal };
    s.row(tr!("viewer-info-k-valid-until"), super::fmt_system(na)).tone = match v {
        Validity::Expired { .. } => Tone::Danger,
        Validity::Soon { .. } => Tone::Warning,
        _ => Tone::Normal,
    };
    match v {
        Validity::Expired { .. } => s.warning = Some(tr!("viewer-info-warn-expired").into()),
        Validity::NotYet { .. } => s.warning = Some(tr!("viewer-info-warn-not-yet").into()),
        _ => {}
    }
    s.row(tr!("viewer-info-k-serial"), hex_colon(tbs.serial_number().as_bytes())).mono = true;
    s.row(tr!("viewer-info-k-version"), format!("{}", tbs.version() as u8 + 1));
    let weak = key_rows(&mut s, tbs.subject_public_key_info());
    let sig = &c.signature_algorithm().oid;
    let sig_name = oid_name(sig);
    let weak_sig = {
        let l = sig_name.to_ascii_lowercase();
        l.contains("md5") || l.contains("md2") || l.contains("sha1") || l.contains("sha-1")
    };
    s.row(tr!("viewer-info-k-signature"), sig_name).tone = if weak_sig { Tone::Warning } else { Tone::Normal };
    if let Some(exts) = tbs.extensions() {
        extension_rows(&mut s, exts);
    }
    digest_rows(&mut s, der);
    if s.warning.is_none() && (weak || weak_sig) {
        s.warning = Some(tr!("viewer-info-warn-weak").into());
    }
    s
}

fn csr_section(r: &CertReq, der: &[u8]) -> InfoSection {
    let mut s = InfoSection::new(SectionKind::Request, short_name(&r.info.subject));
    s.badge = Some(Badge { text: tr!("viewer-info-badge-request").into(), tone: Tone::Normal });
    s.row(tr!("viewer-info-k-subject"), full_name(&r.info.subject));
    let weak = key_rows(&mut s, &r.info.public_key);
    s.row(tr!("viewer-info-k-signature"), oid_name(&r.algorithm.oid));
    for a in r.info.attributes.iter() {
        if a.oid == OID_EXT_REQ {
            for v in a.values.iter() {
                if let Ok(exts) = v.decode_as::<Vec<Extension>>() {
                    extension_rows(&mut s, &exts);
                }
            }
        } else {
            s.row(tr!("viewer-info-k-attribute"), oid_name(&a.oid)).tone = Tone::Muted;
        }
    }
    digest_rows(&mut s, der);
    if weak {
        s.warning = Some(tr!("viewer-info-warn-weak").into());
    }
    s
}

fn crl_section(c: &CertificateList, now: SystemTime) -> InfoSection {
    let t = &c.tbs_cert_list;
    let mut s = InfoSection::new(SectionKind::Revocations, short_name(&t.issuer));
    s.badge = Some(Badge { text: tr!("viewer-info-badge-crl").into(), tone: Tone::Normal });
    s.row(tr!("viewer-info-k-issuer"), full_name(&t.issuer));
    s.row(tr!("viewer-info-k-this-update"), super::fmt_system(t.this_update.to_system_time()));
    if let Some(n) = t.next_update {
        let at = n.to_system_time();
        s.row(tr!("viewer-info-k-next-update"), super::fmt_system(at)).tone =
            if at < now { Tone::Danger } else { Tone::Normal };
        if at < now {
            s.warning = Some(tr!("viewer-info-warn-crl-stale").into());
        }
    }
    let revoked = t.revoked_certificates.as_deref().unwrap_or_default();
    s.row(tr!("viewer-info-k-revoked"), revoked.len().to_string());
    if !revoked.is_empty() {
        let mut lines: Vec<String> = revoked
            .iter()
            .take(LIST_MAX)
            .map(|r| {
                format!(
                    "{}  {}",
                    hex_colon(r.serial_number.as_bytes()),
                    super::fmt_system(r.revocation_date.to_system_time())
                )
            })
            .collect();
        if revoked.len() > LIST_MAX {
            lines.push(tr!("viewer-info-more", count = (revoked.len() - LIST_MAX) as u64));
        }
        s.row(tr!("viewer-info-k-revoked-serials"), lines.join("\n")).mono = true;
    }
    s.row(tr!("viewer-info-k-signature"), oid_name(&c.signature_algorithm.oid));
    s
}

fn key_section(k: &SubjectPublicKeyInfoOwned) -> InfoSection {
    let mut s = InfoSection::new(SectionKind::PublicKey, tr!("viewer-info-public-key"));
    let weak = key_rows(&mut s, k);
    if weak {
        s.warning = Some(tr!("viewer-info-warn-weak").into());
    }
    s
}

/// "Public key" and its SHA-256 pin. `true` when the key is weak (RSA / DSA under 2048).
fn key_rows(s: &mut InfoSection, k: &SubjectPublicKeyInfoOwned) -> bool {
    let (text, weak) = describe_key(k);
    s.row(tr!("viewer-info-k-public-key"), text).tone = if weak { Tone::Warning } else { Tone::Normal };
    if let Ok(d) = k.to_der() {
        s.row(tr!("viewer-info-k-key-sha256"), hex_colon(&Sha256::digest(&d))).mono = true;
    }
    weak
}

/// "RSA 2048 bits (exponent 65537)", "ECDSA P-256", "Ed25519".
pub fn describe_key(k: &SubjectPublicKeyInfoOwned) -> (String, bool) {
    let oid = k.algorithm.oid;
    let bits = k.subject_public_key.raw_bytes();
    if oid == OID_RSA || oid == OID_RSA_PSS {
        let name = if oid == OID_RSA { "RSA" } else { "RSA-PSS" };
        if let Some((n, e)) = rsa_parts(bits) {
            let b = int_bits(n);
            let exp = if e.len() <= 8 {
                e.iter().fold(0u64, |a, x| (a << 8) | u64::from(*x)).to_string()
            } else {
                "…".into()
            };
            return (tr!("viewer-info-key-rsa", name = name, bits = b.to_string(), exponent = exp), b < 2048);
        }
        return (name.into(), false);
    }
    if oid == OID_EC {
        let curve = k
            .algorithm
            .parameters
            .as_ref()
            .and_then(|p| p.decode_as::<ObjectIdentifier>().ok())
            .map(|c| curve_name(&c))
            .unwrap_or_else(|| "?".into());
        return (format!("ECDSA {curve}"), false);
    }
    if oid == OID_DSA {
        let b = k
            .algorithm
            .parameters
            .as_ref()
            .and_then(|p| tlv(p.value()).and_then(|(_, c, _)| tlv(c)))
            .map(|(_, p, _)| int_bits(p));
        return match b {
            Some(b) => (tr!("viewer-info-key-bits", name = "DSA", bits = b.to_string()), true),
            None => ("DSA".into(), true),
        };
    }
    for (o, n) in [(OID_ED25519, "Ed25519"), (OID_ED448, "Ed448"), (OID_X25519, "X25519"), (OID_X448, "X448")] {
        if oid == o {
            return (n.into(), false);
        }
    }
    (oid_name(&oid), false)
}

fn curve_name(c: &ObjectIdentifier) -> String {
    match c.to_string().as_str() {
        "1.2.840.10045.3.1.7" => "P-256".into(),
        "1.3.132.0.34" => "P-384".into(),
        "1.3.132.0.35" => "P-521".into(),
        "1.3.132.0.10" => "secp256k1".into(),
        "1.2.840.10045.3.1.1" => "P-192".into(),
        "1.3.132.0.33" => "P-224".into(),
        "1.3.36.3.3.2.8.1.1.7" => "brainpoolP256r1".into(),
        "1.3.36.3.3.2.8.1.1.11" => "brainpoolP384r1".into(),
        "1.3.36.3.3.2.8.1.1.13" => "brainpoolP512r1".into(),
        _ => oid_name(c),
    }
}

/// One DER TLV: `(tag, content, rest)`, every length checked against what is left.
pub(crate) fn tlv(b: &[u8]) -> Option<(u8, &[u8], &[u8])> {
    let (&tag, rest) = b.split_first()?;
    let (&l0, mut rest) = rest.split_first()?;
    let len = if l0 < 0x80 {
        l0 as usize
    } else {
        let n = (l0 & 0x7F) as usize;
        if n == 0 || n > 4 || rest.len() < n {
            return None;
        }
        let v = rest[..n].iter().fold(0usize, |a, x| (a << 8) | *x as usize);
        rest = &rest[n..];
        v
    };
    if len > rest.len() {
        return None;
    }
    Some((tag, &rest[..len], &rest[len..]))
}

/// RSAPublicKey ::= SEQUENCE { modulus INTEGER, publicExponent INTEGER }.
fn rsa_parts(b: &[u8]) -> Option<(&[u8], &[u8])> {
    let (t, seq, _) = tlv(b)?;
    if t != 0x30 {
        return None;
    }
    let (t1, n, rest) = tlv(seq)?;
    let (t2, e, _) = tlv(rest)?;
    (t1 == 0x02 && t2 == 0x02).then_some((n, e))
}

/// Significant bits of a big-endian unsigned integer.
pub(crate) fn int_bits(b: &[u8]) -> usize {
    let at = b.iter().position(|x| *x != 0).unwrap_or(b.len());
    let b = &b[at..];
    match b.first() {
        None => 0,
        Some(f) => (b.len() - 1) * 8 + (8 - f.leading_zeros() as usize),
    }
}

/// A readable name for an OID: the friendly names below, then the const-oid database, then
/// the dotted form.
pub fn oid_name(oid: &ObjectIdentifier) -> String {
    let dotted = oid.to_string();
    let friendly = match dotted.as_str() {
        "1.2.840.113549.1.1.5" => "RSA with SHA-1",
        "1.2.840.113549.1.1.4" => "RSA with MD5",
        "1.2.840.113549.1.1.11" => "RSA with SHA-256",
        "1.2.840.113549.1.1.12" => "RSA with SHA-384",
        "1.2.840.113549.1.1.13" => "RSA with SHA-512",
        "1.2.840.113549.1.1.10" => "RSA-PSS",
        "1.2.840.10045.4.1" => "ECDSA with SHA-1",
        "1.2.840.10045.4.3.2" => "ECDSA with SHA-256",
        "1.2.840.10045.4.3.3" => "ECDSA with SHA-384",
        "1.2.840.10045.4.3.4" => "ECDSA with SHA-512",
        "1.3.101.112" => "Ed25519",
        "1.3.101.113" => "Ed448",
        _ => "",
    };
    if !friendly.is_empty() {
        return friendly.into();
    }
    match DB.by_oid(oid) {
        Some(n) => format!("{n} ({dotted})"),
        None => dotted,
    }
}

fn general_name(g: &GeneralName) -> String {
    let ia5 = |s: &Ia5String| clean_max(s.as_ref(), 512);
    match g {
        GeneralName::DnsName(s) => format!("DNS: {}", ia5(s)),
        GeneralName::Rfc822Name(s) => format!("{}: {}", tr!("viewer-info-email"), ia5(s)),
        GeneralName::UniformResourceIdentifier(s) => format!("URI: {}", ia5(s)),
        GeneralName::IpAddress(o) => {
            let b = o.as_bytes();
            let ip = match b.len() {
                4 => std::net::Ipv4Addr::new(b[0], b[1], b[2], b[3]).to_string(),
                16 => {
                    let mut a = [0u8; 16];
                    a.copy_from_slice(b);
                    std::net::Ipv6Addr::from(a).to_string()
                }
                _ => hex_colon(b),
            };
            format!("IP: {ip}")
        }
        GeneralName::DirectoryName(n) => format!("DN: {}", clean(&n.to_string())),
        GeneralName::RegisteredId(o) => format!("OID: {}", oid_name(o)),
        GeneralName::OtherName(o) => format!("{}: {}", tr!("viewer-info-other-name"), oid_name(&o.type_id)),
        GeneralName::EdiPartyName(_) => "EDI".into(),
    }
}

fn list_lines(items: impl IntoIterator<Item = String>) -> String {
    let mut lines = Vec::new();
    let mut extra = 0usize;
    for (i, it) in items.into_iter().enumerate() {
        if i < LIST_MAX {
            lines.push(it);
        } else {
            extra += 1;
        }
    }
    if extra > 0 {
        lines.push(tr!("viewer-info-more", count = extra as u64));
    }
    lines.join("\n")
}

fn key_usage_name(u: KeyUsages) -> &'static str {
    match u {
        KeyUsages::DigitalSignature => tr!("viewer-info-ku-digital-signature"),
        KeyUsages::NonRepudiation => tr!("viewer-info-ku-non-repudiation"),
        KeyUsages::KeyEncipherment => tr!("viewer-info-ku-key-encipherment"),
        KeyUsages::DataEncipherment => tr!("viewer-info-ku-data-encipherment"),
        KeyUsages::KeyAgreement => tr!("viewer-info-ku-key-agreement"),
        KeyUsages::KeyCertSign => tr!("viewer-info-ku-cert-sign"),
        KeyUsages::CRLSign => tr!("viewer-info-ku-crl-sign"),
        KeyUsages::EncipherOnly => tr!("viewer-info-ku-encipher-only"),
        KeyUsages::DecipherOnly => tr!("viewer-info-ku-decipher-only"),
    }
}

fn eku_name(o: &ObjectIdentifier) -> String {
    let s = match o.to_string().as_str() {
        "1.3.6.1.5.5.7.3.1" => tr!("viewer-info-eku-server"),
        "1.3.6.1.5.5.7.3.2" => tr!("viewer-info-eku-client"),
        "1.3.6.1.5.5.7.3.3" => tr!("viewer-info-eku-code"),
        "1.3.6.1.5.5.7.3.4" => tr!("viewer-info-eku-email"),
        "1.3.6.1.5.5.7.3.8" => tr!("viewer-info-eku-time"),
        "1.3.6.1.5.5.7.3.9" => tr!("viewer-info-eku-ocsp"),
        "2.5.29.37.0" => tr!("viewer-info-eku-any"),
        _ => return oid_name(o),
    };
    s.to_string()
}

/// One row per known extension, the rest listed by name under "Other extensions".
fn extension_rows(s: &mut InfoSection, exts: &[Extension]) {
    let mut other = Vec::new();
    for e in exts {
        let v = e.extn_value.as_bytes();
        let crit = |t: String| if e.critical { format!("{t}\n{}", tr!("viewer-info-critical")) } else { t };
        let bad = || tr!("viewer-info-unreadable").to_string();
        match e.extn_id.to_string().as_str() {
            "2.5.29.17" => {
                let t = SubjectAltName::from_der(v)
                    .map(|n| list_lines(n.0.iter().map(general_name)))
                    .unwrap_or_else(|_| bad());
                s.row(tr!("viewer-info-k-san"), crit(t));
            }
            "2.5.29.19" => {
                let t = BasicConstraints::from_der(v)
                    .map(|b| match (b.ca, b.path_len_constraint) {
                        (true, Some(n)) => tr!("viewer-info-ca-path", n = u64::from(n)),
                        (true, None) => tr!("viewer-info-ca").to_string(),
                        (false, _) => tr!("viewer-info-end-entity").to_string(),
                    })
                    .unwrap_or_else(|_| bad());
                s.row(tr!("viewer-info-k-basic-constraints"), crit(t));
            }
            "2.5.29.15" => {
                let t = KeyUsage::from_der(v)
                    .map(|k| k.0.into_iter().map(key_usage_name).collect::<Vec<_>>().join(", "))
                    .unwrap_or_else(|_| bad());
                s.row(tr!("viewer-info-k-key-usage"), crit(t));
            }
            "2.5.29.37" => {
                let t = ExtendedKeyUsage::from_der(v)
                    .map(|k| list_lines(k.0.iter().map(eku_name)))
                    .unwrap_or_else(|_| bad());
                s.row(tr!("viewer-info-k-eku"), crit(t));
            }
            "2.5.29.14" => {
                let t = x509_cert::der::asn1::OctetString::from_der(v)
                    .map(|o| hex_colon(o.as_bytes()))
                    .unwrap_or_else(|_| bad());
                s.row(tr!("viewer-info-k-ski"), t).mono = true;
            }
            "2.5.29.35" => {
                let t = AuthorityKeyIdentifier::from_der(v)
                    .ok()
                    .and_then(|a| a.key_identifier.map(|k| hex_colon(k.as_bytes())))
                    .unwrap_or_else(bad);
                s.row(tr!("viewer-info-k-aki"), t).mono = true;
            }
            "2.5.29.31" => {
                let t = CrlDistributionPoints::from_der(v)
                    .map(|d| {
                        list_lines(d.0.iter().filter_map(|p| match &p.distribution_point {
                            Some(DistributionPointName::FullName(n)) => {
                                Some(n.iter().map(general_name).collect::<Vec<_>>().join("\n"))
                            }
                            _ => None,
                        }))
                    })
                    .unwrap_or_else(|_| bad());
                s.row(tr!("viewer-info-k-crl-dp"), crit(t));
            }
            "1.3.6.1.5.5.7.1.1" => {
                let t = AuthorityInfoAccessSyntax::from_der(v)
                    .map(|a| {
                        list_lines(a.0.iter().map(|d| {
                            let m = match d.access_method.to_string().as_str() {
                                "1.3.6.1.5.5.7.48.1" => "OCSP".to_string(),
                                "1.3.6.1.5.5.7.48.2" => tr!("viewer-info-ca-issuers").to_string(),
                                _ => oid_name(&d.access_method),
                            };
                            format!("{m} — {}", general_name(&d.access_location))
                        }))
                    })
                    .unwrap_or_else(|_| bad());
                s.row(tr!("viewer-info-k-aia"), crit(t));
            }
            "2.5.29.32" => {
                let t = CertificatePolicies::from_der(v)
                    .map(|p| list_lines(p.0.iter().map(|i| oid_name(&i.policy_identifier))))
                    .unwrap_or_else(|_| bad());
                s.row(tr!("viewer-info-k-policies"), crit(t));
            }
            _ => other.push(if e.critical {
                format!("{} — {}", oid_name(&e.extn_id), tr!("viewer-info-critical"))
            } else {
                oid_name(&e.extn_id)
            }),
        }
    }
    if !other.is_empty() {
        s.row(tr!("viewer-info-k-other-ext"), list_lines(other)).tone = Tone::Muted;
    }
}

/// The preview facts of a certificate document.
fn facts(doc: &mut InfoDoc) {
    let certs: Vec<&InfoSection> = doc.sections.iter().filter(|s| s.kind == SectionKind::Certificate).collect();
    if let Some(first) = certs.first() {
        doc.facts.push((tr!("viewer-info-k-subject").into(), first.title.clone()));
        if let Some(r) = first.rows.iter().find(|r| r.key == tr!("viewer-info-k-valid-until")) {
            doc.facts.push((tr!("viewer-info-k-valid-until").into(), r.value.clone()));
        }
        if let Some(b) = &first.badge {
            doc.facts.push((tr!("viewer-info-k-status").into(), b.text.clone()));
        }
    }
    if certs.len() > 1 {
        doc.facts.push((tr!("viewer-info-k-certificates").into(), certs.len().to_string()));
    }
    if doc.sections.iter().any(|s| s.kind == SectionKind::PrivateKey) {
        doc.facts.push((tr!("viewer-info-private-key").into(), tr!("viewer-info-present").into()));
    }
}

// ---- OpenSSH public keys -------------------------------------------------------------

/// Key type prefixes of `authorized_keys` / `.pub` lines.
const SSH_TYPES: &[&str] = &["ssh-", "ecdsa-sha2-", "sk-ssh-", "sk-ecdsa-"];

/// OpenSSH public keys, one per line (`[options] type base64 [comment]`).
pub fn load_ssh(data: &[u8], caps: &Caps, ctl: &LoadCtl<'_>) -> Result<InfoDoc, LoadError> {
    let mut doc = InfoDoc::new(Format::SshPublicKey);
    let text = String::from_utf8_lossy(data.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(data));
    let cap = usize::try_from(caps.max_entities).unwrap_or(usize::MAX).clamp(1, 100_000);
    let mut bad = 0usize;
    for line in text.lines() {
        ctl.check()?;
        let t = line.trim();
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        match ssh_line(t) {
            Some(s) => doc.sections.push(s),
            None => bad += 1,
        }
        if doc.sections.len() >= cap {
            doc.warnings.push(tr!("viewer-info-truncated", count = cap as u64));
            break;
        }
    }
    if bad > 0 {
        doc.warnings.push(tr!("viewer-info-bad-lines", count = bad as u64));
    }
    if let Some(first) = doc.sections.first() {
        for k in [tr!("viewer-info-k-type"), tr!("viewer-info-k-fingerprint")] {
            if let Some(r) = first.rows.iter().find(|r| r.key == k) {
                doc.facts.push((k.into(), r.value.clone()));
            }
        }
        if doc.sections.len() > 1 {
            doc.facts.push((tr!("viewer-info-k-keys").into(), doc.sections.len().to_string()));
        }
    }
    doc.source = Some(super::source_text(data));
    Ok(doc)
}

/// Split off the leading options of an `authorized_keys` line (quotes may hold spaces).
fn split_options(line: &str) -> (Option<&str>, &str) {
    if SSH_TYPES.iter().any(|p| line.starts_with(p)) {
        return (None, line);
    }
    let mut quoted = false;
    for (i, c) in line.char_indices() {
        match c {
            '"' => quoted = !quoted,
            ' ' | '\t' if !quoted => return (Some(&line[..i]), line[i..].trim_start()),
            _ => {}
        }
    }
    (None, line)
}

/// An SSH wire `string`: u32 length then bytes (length checked against what is left).
fn ssh_string(b: &[u8]) -> Option<(&[u8], &[u8])> {
    if b.len() < 4 {
        return None;
    }
    let n = u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize;
    let rest = &b[4..];
    (n <= rest.len()).then(|| (&rest[..n], &rest[n..]))
}

fn ssh_line(line: &str) -> Option<InfoSection> {
    let (options, rest) = split_options(line);
    let mut parts = rest.splitn(3, char::is_whitespace);
    let ty = parts.next()?;
    let b64 = parts.next()?.trim();
    let comment = parts.next().unwrap_or("").trim();
    if !SSH_TYPES.iter().any(|p| ty.starts_with(p)) || b64.len() > 64 << 10 {
        return None;
    }
    let blob = base64::engine::general_purpose::STANDARD_PAD_INDIFFERENT.decode(b64).ok()?;
    let (inner_ty, body) = ssh_string(&blob)?;
    if inner_ty != ty.as_bytes() {
        return None;
    }
    let (desc, bits, weak) = ssh_key_desc(ty, body);
    let title = if comment.is_empty() { desc.clone() } else { clean_max(comment, 256) };
    let mut s = InfoSection::new(SectionKind::SshKey, title);
    s.row(tr!("viewer-info-k-type"), desc);
    if let Some(b) = bits {
        s.row(tr!("viewer-info-k-bits"), b.to_string()).tone = if weak { Tone::Warning } else { Tone::Normal };
    }
    let fp = base64::engine::general_purpose::STANDARD_NO_PAD.encode(Sha256::digest(&blob));
    s.row(tr!("viewer-info-k-fingerprint"), format!("SHA256:{fp}")).mono = true;
    if !comment.is_empty() {
        s.row(tr!("viewer-info-k-comment"), clean_max(comment, 1024));
    }
    if let Some(o) = options {
        s.row(tr!("viewer-info-k-options"), clean_max(o, 2048)).mono = true;
    }
    s.row(tr!("viewer-info-k-algorithm"), clean(ty)).tone = Tone::Muted;
    if ty.contains("-cert-") {
        s.badge = Some(Badge { text: tr!("viewer-info-badge-ssh-cert").into(), tone: Tone::Normal });
    }
    if weak {
        s.warning = Some(tr!("viewer-info-warn-weak").into());
    }
    Some(s)
}

/// (description, bits, weak) of an SSH key body (after the type string).
fn ssh_key_desc(ty: &str, body: &[u8]) -> (String, Option<usize>, bool) {
    // Certificates carry a nonce first, then the key fields.
    let body = if ty.contains("-cert-") { ssh_string(body).map(|(_, r)| r).unwrap_or(body) } else { body };
    let base = ty.split("-cert-").next().unwrap_or(ty);
    match base {
        "ssh-rsa" => {
            let n = ssh_string(body).and_then(|(_, r)| ssh_string(r)).map(|(n, _)| int_bits(n));
            ("RSA".into(), n, n.is_some_and(|b| b < 2048))
        }
        "ssh-dss" => ("DSA".into(), ssh_string(body).map(|(p, _)| int_bits(p)), true),
        "ssh-ed25519" => ("Ed25519".into(), Some(256), false),
        "ssh-ed448" => ("Ed448".into(), Some(456), false),
        "sk-ssh-ed25519@openssh.com" => (tr!("viewer-info-key-sk", name = "Ed25519"), Some(256), false),
        _ if base.starts_with("ecdsa-sha2-") || base.starts_with("sk-ecdsa-sha2-") => {
            let curve = ssh_string(body).map(|(c, _)| String::from_utf8_lossy(c).into_owned()).unwrap_or_default();
            let (name, bits) = match curve.as_str() {
                "nistp256" => ("P-256", 256),
                "nistp384" => ("P-384", 384),
                "nistp521" => ("P-521", 521),
                _ => ("?", 0),
            };
            let d = format!("ECDSA {name}");
            let d = if base.starts_with("sk-") { tr!("viewer-info-key-sk", name = d) } else { d };
            (d, (bits > 0).then_some(bits), false)
        }
        _ => (clean(base), None, false),
    }
}
