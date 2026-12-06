#![no_main]
//! Format viewers (`soyuz_appcore::formats::scene2d`): DXF drawings (ASCII and binary): sections, tables, entities, blocks.
use libfuzzer_sys::fuzz_target;
use soyuz_appcore::formats::{self, Caps, Format, Input, LoadCtl};

fuzz_target!(|data: &[u8]| {
    let _ = formats::scene2d::load(Format::Dxf, Input::Bytes(data), &Caps::default(), &LoadCtl::default());
});
