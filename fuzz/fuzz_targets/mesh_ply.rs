#![no_main]
//! Format viewers (`soyuz_appcore::formats::mesh`): PLY meshes (ASCII and binary).
use libfuzzer_sys::fuzz_target;
use soyuz_appcore::formats::{self, Caps, Format, Input, LoadCtl};

fuzz_target!(|data: &[u8]| {
    let _ = formats::mesh::load(Format::Ply, Input::Bytes(data), &Caps::default(), &LoadCtl::default());
});
