//! Executables and libraries: PE (Windows `.exe` / `.dll` / `.sys`, EFI), ELF (Linux and
//! other unix programs, shared objects, kernel modules) and Mach-O (macOS, also universal
//! "fat" files), read with `goblin` (no default features: parsers only).
//!
//! Read-only facts, never code: the file is parsed as bytes, nothing in it is loaded or
//! run. Shown: the header (machine, kind, subsystem, entry point, image base, time stamp),
//! the security features the loader enforces (ASLR, high-entropy ASLR, DEP / NX, control
//! flow guard, PIE, RELRO), the sections with their sizes, flags and entropy (packed or
//! encrypted code is near 8 bits per byte), the imports grouped by library, the exports,
//! the version resource, whether an Authenticode signature block is present (it is not
//! verified), the .NET runtime header, the debug information's PDB path, ELF's interpreter,
//! needed libraries, build id and symbol counts, and Mach-O's architectures, load commands,
//! dylibs and minimum OS.
//!
//! Untrusted input: `goblin` checks offsets against the bytes; on top of that every list is
//! capped (`[viewers] max_entities`, and the `MAX_*` consts below), every string from the
//! file goes through [`clean_max`] and a parse error in an optional part (resources,
//! imports) falls back to a permissive parse so the header still shows.

use std::collections::BTreeMap;

use goblin::elf::Elf;
use goblin::mach::{Mach, MachO, SingleArch};
use goblin::pe::PE;

use super::{InfoDoc, InfoNode, InfoSection, SectionKind, Tone, clean_max, fmt_size, hex_plain};
use crate::formats::{Caps, Format, LoadCtl, LoadError};

/// Most sections / segments listed.
pub const MAX_SECTIONS: usize = 256;
/// Most libraries listed.
pub const MAX_LIBRARIES: usize = 2048;
/// Most imported / exported names listed (all trees of one file together), whatever
/// `[viewers] max_entities` says.
pub const MAX_NAMES: usize = 50_000;
/// Most architectures of a universal Mach-O file described.
pub const MAX_ARCHES: usize = 16;
/// Longest name kept (C++ / Rust symbols can be long).
const NAME_MAX: usize = 512;

/// What kind of executable `head` starts with (`None`: none of them).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Pe,
    Elf,
    MachO,
    /// A universal ("fat") Mach-O file.
    MachFat,
}

/// The executable kind from the first bytes. MZ files must point at a `PE\0\0` header when
/// the head reaches it; `CAFEBABE` is only a universal binary with a small architecture
/// count (Java class files share the magic, their "count" is the class version, 45+).
pub fn sniff(head: &[u8]) -> Option<Kind> {
    if head.starts_with(b"\x7FELF") && head.len() >= 16 {
        return Some(Kind::Elf);
    }
    if head.starts_with(b"MZ") {
        if head.len() >= 0x40 {
            let lfanew = u32::from_le_bytes([head[0x3C], head[0x3D], head[0x3E], head[0x3F]]) as usize;
            if lfanew < 0x40 {
                return None;
            }
            if let Some(sig) = head.get(lfanew..lfanew.saturating_add(4)) {
                return (sig == b"PE\0\0").then_some(Kind::Pe);
            }
        }
        return Some(Kind::Pe);
    }
    let m = head.get(..4)?;
    match m {
        [0xFE, 0xED, 0xFA, 0xCE | 0xCF] | [0xCE | 0xCF, 0xFA, 0xED, 0xFE] => Some(Kind::MachO),
        [0xCA, 0xFE, 0xBA, 0xBE] => {
            let n = u32::from_be_bytes(head.get(4..8)?.try_into().ok()?);
            (1..=30).contains(&n).then_some(Kind::MachFat)
        }
        _ => None,
    }
}

/// File name extensions an executable is routed by (plus none at all, and versioned
/// shared objects like `libc.so.6`).
pub fn routed_name(name: &str, ext: &str) -> bool {
    const EXT: &[&str] = &[
        "exe", "dll", "sys", "so", "dylib", "elf", "bin", "efi", "ocx", "cpl", "scr", "drv", "mui", "ko", "o", "axf",
        "out", "node", "pyd", "bundle", "prx",
    ];
    ext.is_empty() || EXT.contains(&ext) || name.to_ascii_lowercase().contains(".so.")
}

/// Parse an executable.
pub fn load(data: &[u8], caps: &Caps, ctl: &LoadCtl<'_>) -> Result<InfoDoc, LoadError> {
    ctl.check()?;
    let kind = sniff(&data[..data.len().min(8192)])
        .ok_or_else(|| LoadError::Malformed(tr!("viewer-info-exe-not-executable").to_string()))?;
    let mut doc = InfoDoc::new(Format::Executable);
    let mut budget = Budget { left: usize::try_from(caps.max_entities).unwrap_or(usize::MAX).clamp(1, MAX_NAMES) };
    match kind {
        Kind::Pe => pe(data, &mut doc, &mut budget, ctl)?,
        Kind::Elf => elf(data, &mut doc, &mut budget, ctl)?,
        Kind::MachO | Kind::MachFat => mach(data, &mut doc, &mut budget, ctl)?,
    }
    if budget.left == 0 {
        doc.warnings.push(tr!("viewer-info-exe-names-capped").to_string());
    }
    Ok(doc)
}

/// Names left to list.
struct Budget {
    left: usize,
}

impl Budget {
    fn take(&mut self) -> bool {
        if self.left == 0 {
            return false;
        }
        self.left -= 1;
        true
    }
}

fn malformed(e: goblin::error::Error) -> LoadError {
    // goblin's message quotes numbers from the file, never its text.
    LoadError::Malformed(clean_max(&e.to_string(), 200))
}

fn yes_no(b: bool) -> &'static str {
    if b { tr!("viewer-info-yes") } else { tr!("viewer-info-no") }
}

fn hex(v: u64) -> String {
    format!("0x{v:X}")
}

/// A security feature row: on is good, off a warning (`warn_off: false` keeps it muted).
fn feature(s: &mut InfoSection, key: &str, on: bool, warn_off: bool) {
    let tone = if on {
        Tone::Good
    } else if warn_off {
        Tone::Warning
    } else {
        Tone::Muted
    };
    s.row(key, yes_no(on)).tone = tone;
}

/// Shannon entropy in bits per byte (0 for no bytes).
pub fn entropy(b: &[u8]) -> f64 {
    if b.is_empty() {
        return 0.0;
    }
    let mut counts = [0u64; 256];
    for &x in b {
        counts[x as usize] += 1;
    }
    let n = b.len() as f64;
    counts.iter().filter(|c| **c > 0).map(|&c| c as f64 / n).map(|p| -p * p.log2()).sum()
}

/// Entropy formatted with its tone (≥ 7.2: packed or encrypted).
fn entropy_text(b: &[u8]) -> (String, bool) {
    let e = entropy(b);
    (format!("{e:.2}"), e >= 7.2)
}

/// `name → [children]` as a folded tree of names (imports grouped by library).
fn grouped(groups: BTreeMap<String, Vec<String>>) -> Vec<InfoNode> {
    groups
        .into_iter()
        .map(|(lib, names)| InfoNode {
            name: lib,
            size: None,
            children: names.into_iter().map(|n| InfoNode { name: n, size: None, children: Vec::new() }).collect(),
        })
        .collect()
}

fn leaves(names: Vec<String>) -> Vec<InfoNode> {
    names.into_iter().map(|n| InfoNode { name: n, size: None, children: Vec::new() }).collect()
}

fn names_section(kind: SectionKind, title: String, tree: Vec<InfoNode>) -> InfoSection {
    let mut s = InfoSection::new(kind, title);
    s.items = true;
    s.tree = tree;
    s
}

// ---- PE -------------------------------------------------------------------------------

fn pe_machine(m: u16) -> String {
    let s = match m {
        0x014C => "x86",
        0x8664 => "x86-64",
        0xAA64 => "ARM64",
        0xA641 => "ARM64EC",
        0xA64E => "ARM64X",
        0x01C0 => "ARM",
        0x01C4 => "ARMv7 (Thumb-2)",
        0x0200 => "IA-64",
        0x5032 => "RISC-V 32",
        0x5064 => "RISC-V 64",
        0x6264 => "LoongArch 64",
        0x0EBC => "EFI byte code",
        0 => return tr!("viewer-info-exe-any-machine").to_string(),
        _ => return format!("{} ({})", goblin::pe::header::machine_to_str(m), hex(m as u64)),
    };
    s.to_string()
}

fn pe_subsystem(s: u16) -> String {
    match s {
        1 => tr!("viewer-info-exe-sub-native").to_string(),
        2 => tr!("viewer-info-exe-sub-gui").to_string(),
        3 => tr!("viewer-info-exe-sub-console").to_string(),
        5 => "OS/2".to_string(),
        7 => "POSIX".to_string(),
        9 => "Windows CE".to_string(),
        10 => tr!("viewer-info-exe-sub-efi-app").to_string(),
        11 | 12 => tr!("viewer-info-exe-sub-efi-driver").to_string(),
        13 => "EFI ROM".to_string(),
        14 => "Xbox".to_string(),
        16 => tr!("viewer-info-exe-sub-boot").to_string(),
        n => tr!("viewer-info-exe-sub-other", n = n as u64).to_string(),
    }
}

/// COFF characteristics' names.
fn pe_characteristics(c: u16) -> Vec<&'static str> {
    const NAMES: &[(u16, &str)] = &[
        (0x0001, "RELOCS_STRIPPED"),
        (0x0002, "EXECUTABLE_IMAGE"),
        (0x0004, "LINE_NUMS_STRIPPED"),
        (0x0008, "LOCAL_SYMS_STRIPPED"),
        (0x0010, "AGGRESSIVE_WS_TRIM"),
        (0x0020, "LARGE_ADDRESS_AWARE"),
        (0x0080, "BYTES_REVERSED_LO"),
        (0x0100, "32BIT_MACHINE"),
        (0x0200, "DEBUG_STRIPPED"),
        (0x0400, "REMOVABLE_RUN_FROM_SWAP"),
        (0x0800, "NET_RUN_FROM_SWAP"),
        (0x1000, "SYSTEM"),
        (0x2000, "DLL"),
        (0x4000, "UP_SYSTEM_ONLY"),
        (0x8000, "BYTES_REVERSED_HI"),
    ];
    NAMES.iter().filter(|(b, _)| c & b != 0).map(|(_, n)| *n).collect()
}

/// `r-x code` from a PE section's characteristics.
fn pe_section_flags(c: u32) -> String {
    let mut s = String::new();
    s.push(if c & 0x4000_0000 != 0 { 'r' } else { '-' });
    s.push(if c & 0x8000_0000 != 0 { 'w' } else { '-' });
    s.push(if c & 0x2000_0000 != 0 { 'x' } else { '-' });
    let mut kinds = Vec::new();
    if c & 0x20 != 0 {
        kinds.push("code");
    }
    if c & 0x40 != 0 {
        kinds.push("data");
    }
    if c & 0x80 != 0 {
        kinds.push("bss");
    }
    if c & 0x0200_0000 != 0 {
        kinds.push("discardable");
    }
    if c & 0x1000_0000 != 0 {
        kinds.push("shared");
    }
    if !kinds.is_empty() {
        s.push(' ');
        s.push_str(&kinds.join(" "));
    }
    s
}

fn guid_text(g: &[u8; 16]) -> String {
    let d1 = u32::from_le_bytes([g[0], g[1], g[2], g[3]]);
    let d2 = u16::from_le_bytes([g[4], g[5]]);
    let d3 = u16::from_le_bytes([g[6], g[7]]);
    format!("{d1:08X}-{d2:04X}-{d3:04X}-{}-{}", hex_plain(&g[8..10]).to_uppercase(), hex_plain(&g[10..]).to_uppercase())
}

fn parse_pe(data: &[u8]) -> Result<(PE<'_>, bool), LoadError> {
    match PE::parse(data) {
        Ok(p) => Ok((p, false)),
        Err(first) => {
            let opts = goblin::pe::options::ParseOptions::default()
                .with_parse_mode(goblin::options::ParseMode::Permissive)
                .with_parse_resources(false)
                .with_parse_tls_data(false);
            match PE::parse_with_opts(data, &opts) {
                Ok(p) => Ok((p, true)),
                Err(_) => {
                    let opts = opts.with_parse_imports(false);
                    PE::parse_with_opts(data, &opts).map(|p| (p, true)).map_err(|_| malformed(first))
                }
            }
        }
    }
}

fn pe(data: &[u8], doc: &mut InfoDoc, budget: &mut Budget, ctl: &LoadCtl<'_>) -> Result<(), LoadError> {
    let (pe, partial) = parse_pe(data)?;
    ctl.check()?;
    if partial {
        doc.warnings.push(tr!("viewer-info-exe-partial").to_string());
    }
    let coff = &pe.header.coff_header;
    let opt = pe.header.optional_header.as_ref();
    let dirs = opt.map(|o| &o.data_directories);
    let dll = coff.characteristics & 0x2000 != 0;
    let subsystem = opt.map_or(0, |o| o.windows_fields.subsystem);
    let dotnet = dirs.and_then(|d| d.get_clr_runtime_header()).is_some() || pe.clr_data.is_some();
    let signed = dirs.and_then(|d| d.get_certificate_table()).is_some_and(|c| c.size > 0);
    let format = if pe.is_64 { "PE32+" } else { "PE32" };
    let kind = if matches!(subsystem, 10..=13) {
        tr!("viewer-info-exe-kind-efi")
    } else if subsystem == 1 && !dll {
        tr!("viewer-info-exe-kind-driver")
    } else if dll {
        tr!("viewer-info-exe-kind-dll")
    } else {
        tr!("viewer-info-exe-kind-program")
    };
    let machine = pe_machine(coff.machine);
    let title = pe.name.map(|n| clean_max(n, NAME_MAX)).unwrap_or_else(|| kind.to_string());

    let mut s = InfoSection::new(SectionKind::Executable, title);
    s.badge = Some(super::Badge {
        text: if dotnet { format!("{format} · .NET") } else { format.to_string() },
        tone: Tone::Normal,
    });
    s.row(tr!("viewer-info-exe-k-format"), format!("{format} ({})", tr!("viewer-info-exe-portable")));
    s.row(tr!("viewer-info-exe-k-kind"), kind);
    s.row(tr!("viewer-info-exe-k-machine"), machine.clone());
    if opt.is_some() {
        s.row(tr!("viewer-info-exe-k-subsystem"), pe_subsystem(subsystem));
    }
    let repro = pe.debug_data.as_ref().is_some_and(|d| d.repro_info.is_some());
    if repro {
        s.row(
            tr!("viewer-info-exe-k-timestamp"),
            tr!("viewer-info-exe-reproducible", hash = hex(coff.time_date_stamp as u64)),
        )
        .tone = Tone::Muted;
    } else if coff.time_date_stamp != 0
        && let Some(t) = super::fmt_unix(coff.time_date_stamp as i64)
    {
        s.row(tr!("viewer-info-exe-k-timestamp"), t);
    }
    if let Some(o) = opt {
        let w = &o.windows_fields;
        let st = &o.standard_fields;
        s.row(tr!("viewer-info-exe-k-entry"), hex(pe.entry as u64)).mono = true;
        s.row(tr!("viewer-info-exe-k-image-base"), hex(pe.image_base)).mono = true;
        s.row(tr!("viewer-info-exe-k-image-size"), fmt_size(w.size_of_image as u64));
        s.row(tr!("viewer-info-exe-k-linker"), format!("{}.{}", st.major_linker_version, st.minor_linker_version))
            .tone = Tone::Muted;
        s.row(
            tr!("viewer-info-exe-k-os-version"),
            format!("{}.{}", w.major_operating_system_version, w.minor_operating_system_version),
        )
        .tone = Tone::Muted;
    }
    s.row(tr!("viewer-info-exe-k-dotnet"), yes_no(dotnet));
    s.row(
        tr!("viewer-info-exe-k-signature"),
        if signed { tr!("viewer-info-exe-signature-present") } else { tr!("viewer-info-exe-signature-none") },
    )
    .tone = if signed { Tone::Normal } else { Tone::Muted };
    if let Some(d) = &pe.debug_data {
        if let Some(cv) = &d.codeview_pdb70_debug_info {
            let end = cv.filename.iter().position(|b| *b == 0).unwrap_or(cv.filename.len());
            let path = clean_max(&String::from_utf8_lossy(&cv.filename[..end]), 1024);
            if let Some(r) = s.opt(tr!("viewer-info-exe-k-pdb"), path) {
                r.mono = true;
            }
            s.row(tr!("viewer-info-exe-k-pdb-id"), format!("{} · {}", guid_text(&cv.signature), cv.age)).mono = true;
        } else if let Some(cv) = &d.codeview_pdb20_debug_info {
            let end = cv.filename.iter().position(|b| *b == 0).unwrap_or(cv.filename.len());
            let path = clean_max(&String::from_utf8_lossy(&cv.filename[..end]), 1024);
            if let Some(r) = s.opt(tr!("viewer-info-exe-k-pdb"), path) {
                r.mono = true;
            }
        }
    }
    let ch = pe_characteristics(coff.characteristics);
    if !ch.is_empty() {
        s.row(tr!("viewer-info-exe-k-characteristics"), ch.join("\n")).mono = true;
    }

    // Security features.
    let mut sec = InfoSection::new(SectionKind::Security, tr!("viewer-info-exe-security"));
    if let Some(o) = opt {
        let dc = o.windows_fields.dll_characteristics;
        use goblin::pe::dll_characteristic as d;
        let aslr = dc & d::IMAGE_DLLCHARACTERISTICS_DYNAMIC_BASE != 0;
        feature(&mut sec, tr!("viewer-info-exe-aslr"), aslr, true);
        if pe.is_64 {
            feature(
                &mut sec,
                tr!("viewer-info-exe-high-entropy"),
                dc & d::IMAGE_DLLCHARACTERISTICS_HIGH_ENTROPY_VA != 0,
                aslr,
            );
        }
        feature(&mut sec, tr!("viewer-info-exe-dep"), dc & d::IMAGE_DLLCHARACTERISTICS_NX_COMPAT != 0, true);
        feature(&mut sec, tr!("viewer-info-exe-cfg"), dc & d::IMAGE_DLLCHARACTERISTICS_GUARD_CF != 0, false);
        let cet = pe
            .debug_data
            .as_ref()
            .and_then(|d| d.ex_dll_characteristics_info.as_ref())
            .is_some_and(|x| x.characteristics_ex & goblin::pe::debug::IMAGE_DLLCHARACTERISTICS_EX_CET_COMPAT != 0);
        feature(&mut sec, tr!("viewer-info-exe-cet"), cet, false);
        if dc & d::IMAGE_DLLCHARACTERISTICS_NO_SEH != 0 {
            sec.row(tr!("viewer-info-exe-no-seh"), tr!("viewer-info-yes")).tone = Tone::Muted;
        }
        if dc & d::IMAGE_DLLCHARACTERISTICS_FORCE_INTEGRITY != 0 {
            sec.row(tr!("viewer-info-exe-force-integrity"), tr!("viewer-info-yes")).tone = Tone::Good;
        }
        if dc & d::IMAGE_DLLCHARACTERISTICS_APPCONTAINER != 0 {
            sec.row(tr!("viewer-info-exe-appcontainer"), tr!("viewer-info-yes")).tone = Tone::Good;
        }
    }

    // Version resource.
    let mut ver = InfoSection::new(SectionKind::Version, tr!("viewer-info-exe-version-info"));
    let mut version_fact = None;
    let mut description_fact = None;
    if let Some(v) = pe.resource_data.as_ref().and_then(|r| r.version_info.as_ref()) {
        let si = &v.string_info;
        let pairs: [(&str, Option<String>); 9] = [
            (tr!("viewer-info-exe-v-description"), si.file_description()),
            (tr!("viewer-info-exe-v-company"), si.company_name()),
            (tr!("viewer-info-exe-v-product"), si.product_name()),
            (tr!("viewer-info-exe-v-file-version"), si.file_version()),
            (tr!("viewer-info-exe-v-product-version"), si.product_version()),
            (tr!("viewer-info-exe-v-original-name"), si.original_filename()),
            (tr!("viewer-info-exe-v-internal-name"), si.internal_name()),
            (tr!("viewer-info-exe-v-copyright"), si.legal_copyright()),
            (tr!("viewer-info-exe-v-comments"), si.comments()),
        ];
        for (i, (k, val)) in pairs.into_iter().enumerate() {
            let Some(val) = val else { continue };
            let val = clean_max(val.trim_end_matches('\0').trim(), 512);
            if val.is_empty() {
                continue;
            }
            match i {
                0 => description_fact = Some(val.clone()),
                3 => version_fact = Some(val.clone()),
                _ => {}
            }
            ver.row(k, val);
        }
        if let Some(f) = &v.fixed_info
            && f.is_valid()
        {
            let fv = f.file_version().to_string();
            if version_fact.is_none() {
                version_fact = Some(fv.clone());
            }
            ver.row(tr!("viewer-info-exe-v-fixed"), fv).mono = true;
        }
    }

    // Sections.
    let mut secs =
        InfoSection::new(SectionKind::Sections, tr!("viewer-info-exe-sections", count = pe.sections.len() as u64));
    for st in pe.sections.iter().take(MAX_SECTIONS) {
        let name = match &st.real_name {
            Some(n) => n.clone(),
            None => {
                let end = st.name.iter().position(|b| *b == 0).unwrap_or(8);
                String::from_utf8_lossy(&st.name[..end]).into_owned()
            }
        };
        let start = st.pointer_to_raw_data as usize;
        let raw = data.get(start..start.saturating_add(st.size_of_raw_data as usize).min(data.len())).unwrap_or(&[]);
        let (e, high) = entropy_text(raw);
        let value = tr!(
            "viewer-info-exe-section-line",
            size = fmt_size(st.size_of_raw_data as u64),
            vsize = fmt_size(st.virtual_size as u64),
            flags = pe_section_flags(st.characteristics),
            entropy = e
        );
        let r = secs.row(&clean_max(&name, 64), value);
        r.mono = true;
        if high {
            r.tone = Tone::Warning;
        }
    }
    if pe.sections.len() > MAX_SECTIONS {
        doc.warnings.push(tr!("viewer-info-truncated", count = MAX_SECTIONS as u64).to_string());
    }

    // Imports, grouped by library (delay-loaded ones included by goblin).
    ctl.check()?;
    let mut groups: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut n_imports = 0u64;
    for (i, imp) in pe.imports.iter().enumerate() {
        if i % 4096 == 4095 {
            ctl.check()?;
        }
        n_imports += 1;
        let lib = clean_max(imp.dll, NAME_MAX);
        let list = groups.entry(lib).or_default();
        if budget.take() {
            let name = if imp.name.is_empty() || imp.name.starts_with("ORDINAL ") {
                tr!("viewer-info-exe-ordinal", n = imp.ordinal as u64).to_string()
            } else {
                clean_max(&imp.name, NAME_MAX)
            };
            list.push(name);
        }
    }
    for lib in pe.libraries.iter().take(MAX_LIBRARIES) {
        groups.entry(clean_max(lib, NAME_MAX)).or_default();
    }
    let n_libs = groups.len() as u64;
    let imports = names_section(
        SectionKind::Imports,
        tr!("viewer-info-exe-imports-title", count = n_imports, libs = n_libs).to_string(),
        grouped(groups),
    );

    // Exports.
    let mut ex = Vec::new();
    for e in &pe.exports {
        if !budget.take() {
            break;
        }
        let name = e.name.map(|n| clean_max(n, NAME_MAX)).unwrap_or_else(|| hex(e.rva as u64));
        ex.push(match &e.reexport {
            Some(goblin::pe::export::Reexport::DLLName { export, lib }) => {
                format!("{name} → {}!{}", clean_max(lib, NAME_MAX), clean_max(export, NAME_MAX))
            }
            Some(goblin::pe::export::Reexport::DLLOrdinal { ordinal, lib }) => {
                format!("{name} → {}#{ordinal}", clean_max(lib, NAME_MAX))
            }
            None => name,
        });
    }
    let n_exports = pe.exports.len() as u64;

    doc.facts.push((tr!("viewer-info-exe-k-format").into(), format.to_string()));
    doc.facts.push((tr!("viewer-info-exe-k-kind").into(), kind.to_string()));
    doc.facts.push((tr!("viewer-info-exe-k-machine").into(), machine));
    if let Some(d) = description_fact {
        doc.facts.push((tr!("viewer-info-exe-v-description").into(), d));
    }
    if let Some(v) = version_fact {
        doc.facts.push((tr!("viewer-info-exe-v-file-version").into(), v));
    }
    doc.facts.push((tr!("viewer-info-exe-k-signature").into(), yes_no(signed).to_string()));
    if dotnet {
        doc.facts.push((tr!("viewer-info-exe-k-dotnet").into(), yes_no(true).to_string()));
    }
    doc.facts.push((tr!("viewer-info-exe-imports").into(), n_imports.to_string()));

    doc.sections.push(s);
    if !sec.rows.is_empty() {
        doc.sections.push(sec);
    }
    if !ver.rows.is_empty() {
        doc.sections.push(ver);
    }
    if !secs.rows.is_empty() {
        doc.sections.push(secs);
    }
    if !imports.tree.is_empty() {
        doc.sections.push(imports);
    }
    if n_exports > 0 {
        doc.sections.push(names_section(
            SectionKind::Exports,
            tr!("viewer-info-exe-exports-title", count = n_exports).to_string(),
            leaves(ex),
        ));
    }
    Ok(())
}

// ---- ELF ------------------------------------------------------------------------------

fn elf_machine(m: u16) -> String {
    use goblin::elf::header as h;
    let s = match m {
        h::EM_386 => "x86",
        h::EM_X86_64 => "x86-64",
        h::EM_AARCH64 => "ARM64 (AArch64)",
        h::EM_ARM => "ARM",
        h::EM_RISCV => "RISC-V",
        h::EM_PPC => "PowerPC",
        h::EM_PPC64 => "PowerPC 64",
        h::EM_MIPS => "MIPS",
        h::EM_S390 => "IBM S/390",
        h::EM_SPARCV9 => "SPARC V9",
        h::EM_LOONGARCH => "LoongArch",
        h::EM_BPF => "eBPF",
        _ => return format!("{} ({m})", h::machine_to_str(m).trim_start_matches("EM_")),
    };
    s.to_string()
}

fn elf_osabi(b: u8) -> &'static str {
    match b {
        0 => "System V",
        1 => "HP-UX",
        2 => "NetBSD",
        3 => "Linux (GNU)",
        6 => "Solaris",
        7 => "AIX",
        9 => "FreeBSD",
        12 => "OpenBSD",
        97 => "ARM",
        255 => "Standalone",
        _ => "?",
    }
}

fn elf(data: &[u8], doc: &mut InfoDoc, budget: &mut Budget, ctl: &LoadCtl<'_>) -> Result<(), LoadError> {
    use goblin::elf::{dynamic as dy, header as h, program_header as ph, section_header as sh, sym};
    let elf = Elf::parse(data).map_err(malformed)?;
    ctl.check()?;
    let hd = &elf.header;
    let class = if elf.is_64 { "ELF64" } else { "ELF32" };
    let endian =
        if elf.little_endian { tr!("viewer-info-exe-little-endian") } else { tr!("viewer-info-exe-big-endian") };
    let flags = elf.dynamic.as_ref().map_or(0, |d| d.info.flags);
    let flags_1 = elf.dynamic.as_ref().map_or(0, |d| d.info.flags_1);
    let pie = hd.e_type == h::ET_DYN && (elf.interpreter.is_some() || flags_1 & dy::DF_1_PIE != 0);
    let kind = match hd.e_type {
        h::ET_REL => tr!("viewer-info-exe-kind-object"),
        h::ET_EXEC => tr!("viewer-info-exe-kind-program"),
        h::ET_DYN if pie => tr!("viewer-info-exe-kind-pie"),
        h::ET_DYN => tr!("viewer-info-exe-kind-shared"),
        h::ET_CORE => tr!("viewer-info-exe-kind-core"),
        _ => "?",
    };
    let machine = elf_machine(hd.e_machine);
    let title = elf.soname.map(|n| clean_max(n, NAME_MAX)).unwrap_or_else(|| kind.to_string());

    let mut s = InfoSection::new(SectionKind::Executable, title);
    s.badge = Some(super::Badge { text: class.to_string(), tone: Tone::Normal });
    s.row(tr!("viewer-info-exe-k-format"), format!("{class} · {endian}"));
    s.row(tr!("viewer-info-exe-k-kind"), kind);
    s.row(tr!("viewer-info-exe-k-machine"), machine.clone());
    s.row(tr!("viewer-info-exe-k-os-abi"), elf_osabi(hd.e_ident[h::EI_OSABI])).tone = Tone::Muted;
    if hd.e_entry != 0 {
        s.row(tr!("viewer-info-exe-k-entry"), hex(hd.e_entry)).mono = true;
    }
    if let Some(i) = elf.interpreter {
        s.row(tr!("viewer-info-exe-k-interpreter"), clean_max(i, 1024)).mono = true;
    }
    if let Some(n) = elf.soname {
        s.row(tr!("viewer-info-exe-k-soname"), clean_max(n, NAME_MAX)).mono = true;
    }
    let mut build_id = None;
    if let Some(notes) = elf.iter_note_headers(data) {
        for n in notes.take(64).flatten() {
            if n.n_type == 3 && n.name == "GNU" && !n.desc.is_empty() {
                build_id = Some(hex_plain(&n.desc[..n.desc.len().min(64)]));
                break;
            }
        }
    }
    if let Some(b) = &build_id {
        s.row(tr!("viewer-info-exe-k-build-id"), b.clone()).mono = true;
    }
    let stripped = elf.syms.is_empty();
    s.row(tr!("viewer-info-exe-k-stripped"), yes_no(stripped)).tone = Tone::Muted;
    s.row(
        tr!("viewer-info-exe-k-symbols"),
        tr!("viewer-info-exe-symbol-counts", symtab = elf.syms.len() as u64, dynsym = elf.dynsyms.len() as u64),
    );
    let paths: Vec<String> =
        elf.rpaths.iter().chain(elf.runpaths.iter()).take(64).map(|p| clean_max(p, 1024)).collect();
    if !paths.is_empty() {
        s.row(tr!("viewer-info-exe-k-rpath"), paths.join("\n")).mono = true;
    }
    s.row(tr!("viewer-info-exe-k-program-headers"), elf.program_headers.len().to_string()).tone = Tone::Muted;

    // Security features.
    let mut sec = InfoSection::new(SectionKind::Security, tr!("viewer-info-exe-security"));
    if matches!(hd.e_type, h::ET_EXEC | h::ET_DYN) {
        if hd.e_type == h::ET_EXEC || pie {
            feature(&mut sec, tr!("viewer-info-exe-pie"), pie, true);
        }
        let stack = elf.program_headers.iter().find(|p| p.p_type == ph::PT_GNU_STACK);
        let nx = stack.is_some_and(|p| p.p_flags & ph::PF_X == 0);
        feature(&mut sec, tr!("viewer-info-exe-nx"), nx, true);
        let relro = elf.program_headers.iter().any(|p| p.p_type == ph::PT_GNU_RELRO);
        let now = flags & dy::DF_BIND_NOW != 0 || flags_1 & dy::DF_1_NOW != 0;
        let (text, tone) = match (relro, now) {
            (true, true) => (tr!("viewer-info-exe-relro-full"), Tone::Good),
            (true, false) => (tr!("viewer-info-exe-relro-partial"), Tone::Normal),
            _ => (tr!("viewer-info-no"), Tone::Warning),
        };
        sec.row(tr!("viewer-info-exe-relro"), text).tone = tone;
    }

    // Sections.
    let mut secs = InfoSection::new(
        SectionKind::Sections,
        tr!("viewer-info-exe-sections", count = elf.section_headers.len() as u64),
    );
    for shdr in elf.section_headers.iter().take(MAX_SECTIONS) {
        let name = elf.shdr_strtab.get_at(shdr.sh_name).unwrap_or("");
        if name.is_empty() && shdr.sh_type == sh::SHT_NULL {
            continue;
        }
        let raw = if shdr.sh_type == sh::SHT_NOBITS {
            &[][..]
        } else {
            let start = usize::try_from(shdr.sh_offset).unwrap_or(usize::MAX);
            let len = usize::try_from(shdr.sh_size).unwrap_or(usize::MAX);
            data.get(start..start.saturating_add(len).min(data.len())).unwrap_or(&[])
        };
        let mut fl = String::from("r");
        fl.push(if shdr.sh_flags & sh::SHF_WRITE as u64 != 0 { 'w' } else { '-' });
        fl.push(if shdr.sh_flags & sh::SHF_EXECINSTR as u64 != 0 { 'x' } else { '-' });
        if shdr.sh_flags & sh::SHF_ALLOC as u64 == 0 {
            fl = "---".into();
        }
        fl.push(' ');
        fl.push_str(&sh::sht_to_str(shdr.sh_type).trim_start_matches("SHT_").to_ascii_lowercase());
        let (e, high) = entropy_text(raw);
        let value = tr!(
            "viewer-info-exe-section-line",
            size = fmt_size(shdr.sh_size),
            vsize = fmt_size(if shdr.sh_flags & sh::SHF_ALLOC as u64 != 0 { shdr.sh_size } else { 0 }),
            flags = fl,
            entropy = e
        );
        let r = secs.row(&clean_max(name, 64), value);
        r.mono = true;
        if high && shdr.sh_flags & sh::SHF_EXECINSTR as u64 != 0 {
            r.tone = Tone::Warning;
        }
    }

    // Needed libraries, imported and exported dynamic symbols.
    ctl.check()?;
    let libs: Vec<String> = elf.libraries.iter().take(MAX_LIBRARIES).map(|l| clean_max(l, NAME_MAX)).collect();
    let mut imports = Vec::new();
    let mut exports = Vec::new();
    let (mut n_imp, mut n_exp) = (0u64, 0u64);
    for (i, s) in elf.dynsyms.iter().enumerate() {
        if i % 4096 == 4095 {
            ctl.check()?;
        }
        let t = s.st_type();
        if s.st_name == 0 || !matches!(t, sym::STT_FUNC | sym::STT_OBJECT | sym::STT_NOTYPE | sym::STT_GNU_IFUNC) {
            continue;
        }
        let bind = s.st_bind();
        if !matches!(bind, sym::STB_GLOBAL | sym::STB_WEAK) {
            continue;
        }
        let Some(name) = elf.dynstrtab.get_at(s.st_name) else { continue };
        if s.st_shndx == 0 {
            n_imp += 1;
            if budget.take() {
                imports.push(clean_max(name, NAME_MAX));
            }
        } else {
            n_exp += 1;
            if budget.take() {
                exports.push(clean_max(name, NAME_MAX));
            }
        }
    }
    imports.sort();
    exports.sort();

    doc.facts.push((tr!("viewer-info-exe-k-format").into(), class.to_string()));
    doc.facts.push((tr!("viewer-info-exe-k-kind").into(), kind.to_string()));
    doc.facts.push((tr!("viewer-info-exe-k-machine").into(), machine));
    if let Some(i) = elf.interpreter {
        doc.facts.push((tr!("viewer-info-exe-k-interpreter").into(), clean_max(i, 256)));
    }
    doc.facts.push((tr!("viewer-info-exe-libraries").into(), elf.libraries.len().to_string()));
    doc.facts.push((tr!("viewer-info-exe-k-stripped").into(), yes_no(stripped).to_string()));

    doc.sections.push(s);
    if !sec.rows.is_empty() {
        doc.sections.push(sec);
    }
    if !secs.rows.is_empty() {
        doc.sections.push(secs);
    }
    if !libs.is_empty() {
        doc.sections.push(names_section(
            SectionKind::Libraries,
            tr!("viewer-info-exe-libraries-title", count = elf.libraries.len() as u64).to_string(),
            leaves(libs),
        ));
    }
    if n_imp > 0 {
        doc.sections.push(names_section(
            SectionKind::Imports,
            tr!("viewer-info-exe-symbols-imported", count = n_imp).to_string(),
            leaves(imports),
        ));
    }
    if n_exp > 0 {
        doc.sections.push(names_section(
            SectionKind::Exports,
            tr!("viewer-info-exe-exports-title", count = n_exp).to_string(),
            leaves(exports),
        ));
    }
    Ok(())
}

// ---- Mach-O ---------------------------------------------------------------------------

fn mach_cpu(cputype: u32, sub: u32) -> String {
    if let Some(n) = goblin::mach::constants::cputype::get_arch_name_from_types(cputype, sub & 0x00FF_FFFF) {
        return n.to_string();
    }
    match cputype {
        7 => "i386".into(),
        0x0100_0007 => "x86_64".into(),
        12 => "arm".into(),
        0x0100_000C => "arm64".into(),
        0x0200_000C => "arm64_32".into(),
        18 => "ppc".into(),
        0x0100_0012 => "ppc64".into(),
        _ => hex(cputype as u64),
    }
}

fn mach_filetype(t: u32) -> String {
    match t {
        1 => tr!("viewer-info-exe-kind-object").to_string(),
        2 => tr!("viewer-info-exe-kind-program").to_string(),
        4 => tr!("viewer-info-exe-kind-core").to_string(),
        6 => tr!("viewer-info-exe-kind-dylib").to_string(),
        7 => tr!("viewer-info-exe-kind-dylinker").to_string(),
        8 => tr!("viewer-info-exe-kind-bundle").to_string(),
        10 => tr!("viewer-info-exe-kind-dsym").to_string(),
        11 => tr!("viewer-info-exe-kind-kext").to_string(),
        _ => goblin::mach::header::filetype_to_str(t).to_string(),
    }
}

fn mach_platform(p: u32) -> &'static str {
    match p {
        1 => "macOS",
        2 => "iOS",
        3 => "tvOS",
        4 => "watchOS",
        5 => "bridgeOS",
        6 => "Mac Catalyst",
        7 => "iOS Simulator",
        8 => "tvOS Simulator",
        9 => "watchOS Simulator",
        10 => "DriverKit",
        11 => "visionOS",
        12 => "visionOS Simulator",
        _ => "?",
    }
}

/// `X.Y.Z` from nibble-encoded `xxxx.yy.zz`.
fn mach_version(v: u32) -> String {
    let (x, y, z) = (v >> 16, (v >> 8) & 0xFF, v & 0xFF);
    if z == 0 { format!("{x}.{y}") } else { format!("{x}.{y}.{z}") }
}

fn mach(data: &[u8], doc: &mut InfoDoc, budget: &mut Budget, ctl: &LoadCtl<'_>) -> Result<(), LoadError> {
    match Mach::parse_lossy(data).map_err(malformed)? {
        Mach::Binary(m) => {
            let arch = mach_cpu(m.header.cputype(), m.header.cpusubtype());
            doc.facts.push((tr!("viewer-info-exe-k-format").into(), "Mach-O".to_string()));
            doc.facts.push((tr!("viewer-info-exe-k-machine").into(), arch));
            macho(&m, data, None, doc, budget, ctl)
        }
        Mach::Fat(multi) => {
            let arches = multi.arches().map_err(malformed)?;
            let mut s = InfoSection::new(SectionKind::Executable, tr!("viewer-info-exe-universal"));
            s.badge = Some(super::Badge { text: "Mach-O".into(), tone: Tone::Normal });
            s.row(tr!("viewer-info-exe-k-format"), tr!("viewer-info-exe-universal"));
            let names: Vec<String> = arches.iter().map(|a| mach_cpu(a.cputype, a.cpusubtype)).collect();
            s.row(tr!("viewer-info-exe-k-architectures"), names.join(", "));
            for (a, n) in arches.iter().zip(&names).take(MAX_ARCHES) {
                s.row(
                    n,
                    tr!("viewer-info-exe-arch-line", size = fmt_size(a.size as u64), offset = hex(a.offset as u64)),
                )
                .mono = true;
            }
            doc.facts.push((tr!("viewer-info-exe-k-format").into(), tr!("viewer-info-exe-universal").to_string()));
            doc.facts.push((tr!("viewer-info-exe-k-architectures").into(), names.join(", ")));
            doc.sections.push(s);
            for (i, n) in names.iter().enumerate().take(MAX_ARCHES) {
                ctl.check()?;
                match multi.get(i) {
                    Ok(SingleArch::MachO(m)) => {
                        let slice_start = arches[i].offset as usize;
                        let slice =
                            data.get(slice_start..slice_start.saturating_add(arches[i].size as usize).min(data.len()));
                        macho(&m, slice.unwrap_or(&[]), Some(n), doc, budget, ctl)?;
                    }
                    Ok(SingleArch::Archive(_)) => {}
                    Err(_) => doc.warnings.push(tr!("viewer-info-exe-arch-unreadable", arch = n.as_str()).to_string()),
                }
            }
            if arches.len() > MAX_ARCHES {
                doc.warnings.push(tr!("viewer-info-truncated", count = MAX_ARCHES as u64).to_string());
            }
            Ok(())
        }
    }
}

fn macho(
    m: &MachO<'_>,
    data: &[u8],
    arch: Option<&str>,
    doc: &mut InfoDoc,
    budget: &mut Budget,
    ctl: &LoadCtl<'_>,
) -> Result<(), LoadError> {
    use goblin::mach::load_command::CommandVariant as C;
    let cpu = mach_cpu(m.header.cputype(), m.header.cpusubtype());
    let kind = mach_filetype(m.header.filetype);
    let title = match (arch, m.name) {
        (Some(a), _) => format!("{a} · {kind}"),
        (None, Some(n)) => clean_max(n, NAME_MAX),
        (None, None) => kind.clone(),
    };
    let mut s = InfoSection::new(SectionKind::Executable, title);
    s.badge =
        Some(super::Badge { text: if m.is_64 { "Mach-O 64".into() } else { "Mach-O".into() }, tone: Tone::Normal });
    s.row(tr!("viewer-info-exe-k-kind"), kind.clone());
    s.row(tr!("viewer-info-exe-k-machine"), cpu);
    if m.entry != 0 {
        s.row(tr!("viewer-info-exe-k-entry"), hex(m.entry)).mono = true;
    }
    if let Some(n) = m.name {
        s.row(tr!("viewer-info-exe-k-install-name"), clean_max(n, 1024)).mono = true;
    }
    let mut counts: BTreeMap<&'static str, u64> = BTreeMap::new();
    let mut signed = false;
    let mut encrypted = false;
    for lc in m.load_commands.iter() {
        *counts.entry(goblin::mach::load_command::cmd_to_str(lc.command.cmd())).or_default() += 1;
        match &lc.command {
            C::BuildVersion(b) => {
                s.row(
                    tr!("viewer-info-exe-k-min-os"),
                    format!("{} {}", mach_platform(b.platform), mach_version(b.minos)),
                );
                s.row(tr!("viewer-info-exe-k-sdk"), mach_version(b.sdk)).tone = Tone::Muted;
            }
            C::VersionMinMacosx(v) | C::VersionMinIphoneos(v) | C::VersionMinTvos(v) | C::VersionMinWatchos(v) => {
                let os = match &lc.command {
                    C::VersionMinMacosx(_) => "macOS",
                    C::VersionMinIphoneos(_) => "iOS",
                    C::VersionMinTvos(_) => "tvOS",
                    _ => "watchOS",
                };
                s.row(tr!("viewer-info-exe-k-min-os"), format!("{os} {}", mach_version(v.version)));
                s.row(tr!("viewer-info-exe-k-sdk"), mach_version(v.sdk)).tone = Tone::Muted;
            }
            C::Uuid(u) => {
                s.row("UUID", guid_like(&u.uuid)).mono = true;
            }
            C::CodeSignature(_) => signed = true,
            C::EncryptionInfo32(e) => encrypted |= e.cryptid != 0,
            C::EncryptionInfo64(e) => encrypted |= e.cryptid != 0,
            _ => {}
        }
    }
    s.row(
        tr!("viewer-info-exe-k-signature"),
        if signed { tr!("viewer-info-exe-signature-present") } else { tr!("viewer-info-exe-signature-none") },
    )
    .tone = if signed { Tone::Normal } else { Tone::Muted };
    if encrypted {
        s.row(tr!("viewer-info-exe-k-encrypted"), tr!("viewer-info-yes")).tone = Tone::Warning;
    }
    let rpaths: Vec<String> = m.rpaths.iter().take(64).map(|p| clean_max(p, 1024)).collect();
    if !rpaths.is_empty() {
        s.row(tr!("viewer-info-exe-k-rpath"), rpaths.join("\n")).mono = true;
    }
    let mut nsyms = 0u64;
    if let Some(syms) = &m.symbols {
        for (i, _) in syms.iter().enumerate() {
            if i % 4096 == 4095 {
                ctl.check()?;
            }
            nsyms += 1;
        }
    }
    s.row(tr!("viewer-info-exe-k-symbols"), nsyms.to_string());
    s.row(tr!("viewer-info-exe-k-stripped"), yes_no(nsyms == 0)).tone = Tone::Muted;

    let mut sec = InfoSection::new(SectionKind::Security, tr!("viewer-info-exe-security"));
    if m.header.filetype == 2 {
        feature(&mut sec, tr!("viewer-info-exe-pie"), m.header.flags & 0x0020_0000 != 0, true);
        feature(&mut sec, tr!("viewer-info-exe-nx-heap"), m.header.flags & 0x0100_0000 != 0, false);
        if m.header.flags & 0x0002_0000 != 0 {
            sec.row(tr!("viewer-info-exe-exec-stack"), tr!("viewer-info-yes")).tone = Tone::Warning;
        }
    }

    // Segments.
    let mut segs =
        InfoSection::new(SectionKind::Sections, tr!("viewer-info-exe-segments", count = m.segments.len() as u64));
    for seg in m.segments.iter().take(MAX_SECTIONS) {
        let name = seg.name().unwrap_or("?");
        let p = seg.initprot;
        let fl = format!(
            "{}{}{}",
            if p & 1 != 0 { 'r' } else { '-' },
            if p & 2 != 0 { 'w' } else { '-' },
            if p & 4 != 0 { 'x' } else { '-' }
        );
        let start = usize::try_from(seg.fileoff).unwrap_or(usize::MAX);
        let len = usize::try_from(seg.filesize).unwrap_or(usize::MAX);
        let raw = data.get(start..start.saturating_add(len).min(data.len())).unwrap_or(&[]);
        let (e, high) = entropy_text(raw);
        let value = tr!(
            "viewer-info-exe-section-line",
            size = fmt_size(seg.filesize),
            vsize = fmt_size(seg.vmsize),
            flags = fl,
            entropy = e
        );
        let r = segs.row(&clean_max(name, 64), value);
        r.mono = true;
        if high && p & 4 != 0 {
            r.tone = Tone::Warning;
        }
    }

    // Load commands by kind.
    let mut lcs = InfoSection::new(
        SectionKind::LoadCommands,
        tr!("viewer-info-exe-load-commands", count = m.load_commands.len() as u64),
    );
    for (k, n) in counts {
        lcs.row(k, n.to_string()).mono = true;
    }

    // Linked libraries (goblin lists the file itself first for a dylib: "self").
    let libs: Vec<String> = m
        .libs
        .iter()
        .filter(|l| **l != "self")
        .take(MAX_LIBRARIES)
        .filter(|_| budget.take())
        .map(|l| clean_max(l, 1024))
        .collect();
    let n_libs = m.libs.iter().filter(|l| **l != "self").count() as u64;

    if arch.is_none() {
        doc.facts.push((tr!("viewer-info-exe-k-kind").into(), kind));
        doc.facts.push((tr!("viewer-info-exe-libraries").into(), n_libs.to_string()));
    }
    doc.sections.push(s);
    if !sec.rows.is_empty() {
        doc.sections.push(sec);
    }
    if !segs.rows.is_empty() {
        doc.sections.push(segs);
    }
    if !libs.is_empty() {
        doc.sections.push(names_section(
            SectionKind::Libraries,
            tr!("viewer-info-exe-libraries-title", count = n_libs).to_string(),
            leaves(libs),
        ));
    }
    if !lcs.rows.is_empty() {
        doc.sections.push(lcs);
    }
    Ok(())
}

/// A Mach-O UUID (big-endian byte order, unlike a Windows GUID).
fn guid_like(u: &[u8; 16]) -> String {
    let h = hex_plain(u).to_uppercase();
    format!("{}-{}-{}-{}-{}", &h[0..8], &h[8..12], &h[12..16], &h[16..20], &h[20..])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::formats::{Input, info};

    fn caps() -> Caps {
        Caps { max_file_bytes: 1 << 40, ..Caps::default() }
    }

    fn rows(d: &InfoDoc) -> Vec<(String, String)> {
        d.sections.iter().flat_map(|s| s.rows.iter().map(|r| (r.key.clone(), r.value.clone()))).collect()
    }

    fn value(d: &InfoDoc, key: &str) -> Option<String> {
        rows(d).into_iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }

    /// A minimal 64-bit little-endian ELF shared object with one `PT_GNU_STACK` header.
    pub(crate) fn tiny_elf() -> Vec<u8> {
        let mut b = vec![0x7F, b'E', b'L', b'F', 2, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        b.extend(3u16.to_le_bytes()); // ET_DYN
        b.extend(62u16.to_le_bytes()); // x86-64
        b.extend(1u32.to_le_bytes());
        b.extend(0x1040u64.to_le_bytes()); // entry
        b.extend(64u64.to_le_bytes()); // phoff
        b.extend(0u64.to_le_bytes()); // shoff
        b.extend(0u32.to_le_bytes());
        b.extend(64u16.to_le_bytes());
        b.extend(56u16.to_le_bytes());
        b.extend(1u16.to_le_bytes());
        b.extend(64u16.to_le_bytes());
        b.extend(0u16.to_le_bytes());
        b.extend(0u16.to_le_bytes());
        b.extend(0x6474_E551u32.to_le_bytes()); // PT_GNU_STACK
        b.extend(6u32.to_le_bytes()); // RW
        b.extend([0u8; 48]);
        b
    }

    /// A minimal 64-bit Mach-O executable: LC_UUID and LC_BUILD_VERSION (macOS 14).
    pub(crate) fn tiny_macho() -> Vec<u8> {
        let mut b = Vec::new();
        b.extend(0xFEED_FACFu32.to_le_bytes());
        b.extend(0x0100_000Cu32.to_le_bytes()); // arm64
        b.extend(0u32.to_le_bytes());
        b.extend(2u32.to_le_bytes()); // MH_EXECUTE
        b.extend(2u32.to_le_bytes());
        b.extend(48u32.to_le_bytes());
        b.extend(0x0020_0085u32.to_le_bytes()); // PIE among others
        b.extend(0u32.to_le_bytes());
        b.extend(0x1Bu32.to_le_bytes());
        b.extend(24u32.to_le_bytes());
        b.extend([0xAB; 16]);
        b.extend(0x32u32.to_le_bytes());
        b.extend(24u32.to_le_bytes());
        b.extend(1u32.to_le_bytes());
        b.extend(0x000E_0000u32.to_le_bytes());
        b.extend(0x000F_0200u32.to_le_bytes());
        b.extend(0u32.to_le_bytes());
        b
    }

    fn fat(inner: &[u8]) -> Vec<u8> {
        let mut b = Vec::new();
        b.extend(0xCAFE_BABEu32.to_be_bytes());
        b.extend(1u32.to_be_bytes());
        b.extend(0x0100_000Cu32.to_be_bytes());
        b.extend(0u32.to_be_bytes());
        b.extend(0x1000u32.to_be_bytes());
        b.extend((inner.len() as u32).to_be_bytes());
        b.extend(12u32.to_be_bytes());
        b.resize(0x1000, 0);
        b.extend(inner);
        b
    }

    #[test]
    fn sniffs_and_routes_by_name() {
        assert_eq!(sniff(&tiny_elf()), Some(Kind::Elf));
        assert_eq!(sniff(&tiny_macho()), Some(Kind::MachO));
        assert_eq!(sniff(&fat(&tiny_macho())), Some(Kind::MachFat));
        assert_eq!(sniff(b"\xCA\xFE\xBA\xBE\0\0\0\x34"), None, "a Java class file");
        assert_eq!(sniff(b"MZ"), Some(Kind::Pe));
        let mut dos = vec![0u8; 0x80];
        dos[0..2].copy_from_slice(b"MZ");
        dos[0x3C] = 0x40;
        assert_eq!(sniff(&dos), None, "MZ without a PE header");
        dos[0x40..0x44].copy_from_slice(b"PE\0\0");
        assert_eq!(sniff(&dos), Some(Kind::Pe));
        assert!(routed_name("libc.so.6", "6") && routed_name("ls", "") && routed_name("a.DLL", "dll"));
        assert!(!routed_name("a.class", "class") && !routed_name("photo.jpg", "jpg"));
    }

    #[test]
    fn reads_a_tiny_elf() {
        let d = load(&tiny_elf(), &caps(), &LoadCtl::default()).unwrap();
        assert_eq!(d.format, Format::Executable);
        assert_eq!(d.sections[0].kind, SectionKind::Executable);
        assert_eq!(value(&d, tr!("viewer-info-exe-k-machine")).as_deref(), Some("x86-64"));
        assert_eq!(value(&d, tr!("viewer-info-exe-k-kind")).as_deref(), Some(tr!("viewer-info-exe-kind-shared")));
        assert_eq!(value(&d, tr!("viewer-info-exe-k-entry")).as_deref(), Some("0x1040"));
        assert_eq!(value(&d, tr!("viewer-info-exe-nx")).as_deref(), Some(tr!("viewer-info-yes")));
        assert_eq!(value(&d, tr!("viewer-info-exe-k-stripped")).as_deref(), Some(tr!("viewer-info-yes")));
    }

    #[test]
    fn reads_thin_and_universal_mach_o() {
        let d = load(&tiny_macho(), &caps(), &LoadCtl::default()).unwrap();
        assert_eq!(value(&d, tr!("viewer-info-exe-k-min-os")).as_deref(), Some("macOS 14.0"));
        assert_eq!(value(&d, tr!("viewer-info-exe-k-sdk")).as_deref(), Some("15.2"));
        assert_eq!(value(&d, "UUID").as_deref(), Some("ABABABAB-ABAB-ABAB-ABAB-ABABABABABAB"));
        assert_eq!(value(&d, tr!("viewer-info-exe-pie")).as_deref(), Some(tr!("viewer-info-yes")));
        assert!(d.sections.iter().any(|s| s.kind == SectionKind::LoadCommands));
        let d = load(&fat(&tiny_macho()), &caps(), &LoadCtl::default()).unwrap();
        assert_eq!(value(&d, tr!("viewer-info-exe-k-architectures")).as_deref(), Some("arm64"));
        assert!(d.sections.len() >= 3, "{:?}", d.sections.iter().map(|s| &s.title).collect::<Vec<_>>());
    }

    /// The test binary itself (read-only): PE on Windows, ELF on Linux, Mach-O on macOS.
    #[test]
    fn reads_the_running_test_binary() {
        let exe = std::env::current_exe().unwrap();
        let d = info::load(Format::Executable, Input::Path(&exe), &caps(), &LoadCtl::default()).unwrap();
        assert!(d.sections.iter().any(|s| s.kind == SectionKind::Sections), "{d:?}");
        assert!(!d.facts.is_empty());
        if cfg!(windows) {
            assert!(value(&d, tr!("viewer-info-exe-k-format")).unwrap().starts_with("PE32"));
            assert_eq!(value(&d, tr!("viewer-info-exe-aslr")).as_deref(), Some(tr!("viewer-info-yes")));
            let imports = d.sections.iter().find(|s| s.kind == SectionKind::Imports).expect("imports");
            assert!(imports.items && imports.tree.iter().any(|n| n.name.eq_ignore_ascii_case("kernel32.dll")));
            assert!(value(&d, tr!("viewer-info-exe-k-pdb")).is_some_and(|p| p.ends_with(".pdb")));
        }
        if cfg!(target_os = "linux") {
            assert!(d.sections.iter().any(|s| s.kind == SectionKind::Libraries));
        }
        // A tight name budget caps the lists and says so.
        let tight = Caps { max_entities: 3, ..caps() };
        let d = info::load(Format::Executable, Input::Path(&exe), &tight, &LoadCtl::default()).unwrap();
        if !cfg!(target_os = "macos") {
            assert!(d.warnings.iter().any(|w| w == tr!("viewer-info-exe-names-capped")), "{:?}", d.warnings);
        }
    }

    #[test]
    fn hostile_inputs_never_panic() {
        let exe = std::fs::read(std::env::current_exe().unwrap()).unwrap();
        let head = &exe[..exe.len().min(4096)];
        let samples = [head.to_vec(), tiny_elf(), tiny_macho(), fat(&tiny_macho())];
        for s in &samples {
            for n in 0..s.len().min(1024) {
                let _ = load(&s[..n], &caps(), &LoadCtl::default());
            }
            for i in 0..s.len().min(512) {
                let mut d = s.clone();
                d[i] ^= 0xFF;
                let _ = load(&d, &caps(), &LoadCtl::default());
            }
        }
        assert!(load(b"plain text", &caps(), &LoadCtl::default()).is_err());
        let gone = || true;
        assert_eq!(load(&tiny_elf(), &caps(), &LoadCtl::new(&gone)), Err(LoadError::Cancelled));
        // Untrusted names are cleaned before they reach a row.
        assert_eq!(clean_max("a\u{202E}b\u{7}", NAME_MAX), "a⟨U+202E⟩b⟨U+0007⟩");
        assert!((entropy(&[0u8; 64]) - 0.0).abs() < 1e-12);
        assert!((entropy(&(0..=255u8).collect::<Vec<_>>()) - 8.0).abs() < 1e-9);
    }
}
