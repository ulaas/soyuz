#![no_main]
//! Format viewers (`soyuz_appcore::formats::scene2d`): DXF drawings (ASCII and binary): sections, tables, entities, blocks;
//! DWG headers (version facts).
use libfuzzer_sys::fuzz_target;
use soyuz_appcore::formats::{self, Caps, Format, Input, LoadCtl};

fuzz_target!(|data: &[u8]| {
    // Small caps keep block-array expansion and the entity budget in play.
    let caps = Caps { max_entities: 20_000, ..Caps::default() };
    let _ = formats::scene2d::load(Format::Dxf, Input::Bytes(data), &caps, &LoadCtl::default());
    let mut bin = formats::scene2d::reader::BINARY_SENTINEL.to_vec();
    bin.extend_from_slice(data);
    let _ = formats::scene2d::load(Format::Dxf, Input::Bytes(&bin), &caps, &LoadCtl::default());
    let _ = formats::scene2d::load(Format::Dwg, Input::Bytes(data), &caps, &LoadCtl::default());
});
