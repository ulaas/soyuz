#![no_main]
//! Format viewers (`soyuz_appcore::formats::info`): X.509 certificates (DER).
use libfuzzer_sys::fuzz_target;
use soyuz_appcore::formats::{self, Caps, Format, Input, LoadCtl};

fuzz_target!(|data: &[u8]| {
    let _ = formats::info::load(Format::CertDer, Input::Bytes(data), &Caps::default(), &LoadCtl::default());
});
