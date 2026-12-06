#![no_main]
//! Format viewers (`soyuz_appcore::formats::scene2d`): MIDI files, also with tight caps so the
//! depth and count limits are reached.
use libfuzzer_sys::fuzz_target;
use soyuz_appcore::formats::{self, Caps, Format, Input, LoadCtl};

fuzz_target!(|data: &[u8]| {
    let tight = Caps { max_depth: 4, max_entities: 64, max_cells: 64, ..Caps::default() };
    for f in [Format::Midi] {
        let _ = formats::scene2d::load(f, Input::Bytes(data), &Caps::default(), &LoadCtl::default());
        let _ = formats::scene2d::load(f, Input::Bytes(data), &tight, &LoadCtl::default());
    }
});
