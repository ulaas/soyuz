#![no_main]
//! Format viewers (`soyuz_appcore::formats::mesh`): FBX scenes (binary records with
//! zlib-packed arrays, and the text form).
use libfuzzer_sys::fuzz_target;
use soyuz_appcore::formats::{self, Caps, Format, Input, LoadCtl};

fuzz_target!(|data: &[u8]| {
    let _ = formats::mesh::load(Format::Fbx, Input::Bytes(data), &Caps::default(), &LoadCtl::default());
});
