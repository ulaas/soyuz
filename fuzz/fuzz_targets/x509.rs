#![no_main]
//! Format viewers (`soyuz_appcore::formats::info`): X.509 certificates, requests, revocation
//! lists and keys (DER or PEM) and OpenSSH public key lines; the first byte picks which.
use libfuzzer_sys::fuzz_target;
use soyuz_appcore::formats::{self, Caps, Format, Input, LoadCtl};

fuzz_target!(|data: &[u8]| {
    let Some((&pick, data)) = data.split_first() else { return };
    let format = match pick % 4 {
        0 => Format::CertDer,
        1 => Format::Pem,
        2 => Format::Csr,
        _ => Format::SshPublicKey,
    };
    let _ = formats::info::load(format, Input::Bytes(data), &Caps::default(), &LoadCtl::default());
});
