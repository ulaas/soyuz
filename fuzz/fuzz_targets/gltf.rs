#![no_main]
//! Format viewers (`soyuz_appcore::formats::mesh`): glTF binary containers (GLB; the JSON form goes through the same reader).
use libfuzzer_sys::fuzz_target;
use soyuz_appcore::formats::{self, Caps, Format, Input, LoadCtl};

fuzz_target!(|data: &[u8]| {
    let Some((&pick, data)) = data.split_first() else { return };
    let format = if pick & 1 == 0 { Format::Glb } else { Format::Gltf };
    let _ = formats::mesh::load(format, Input::Bytes(data), &Caps::default(), &LoadCtl::default());
});
