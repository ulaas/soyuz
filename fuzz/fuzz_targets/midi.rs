#![no_main]
//! Format viewers (`soyuz_appcore::formats::scene2d`): MIDI files (SMF 0 / 1 / 2, RIFF RMID)
//! through the reader and the piano-roll builder, also with tight caps so the note and
//! event limits are reached.
use libfuzzer_sys::fuzz_target;
use soyuz_appcore::formats::{self, Caps, Format, Input, LoadCtl};

fuzz_target!(|data: &[u8]| {
    let _ = formats::scene2d::midi::sniff(data);
    let _ = formats::route("x.mid", &data[..data.len().min(8192)]);
    let tight = Caps { max_depth: 4, max_entities: 64, max_cells: 64, ..Caps::default() };
    if let Ok(song) = formats::scene2d::midi::read(data, &tight, &LoadCtl::default()) {
        let _ = song.duration();
        let _ = formats::scene2d::midi::scene(&song);
    }
    for f in [Format::Midi] {
        let _ = formats::scene2d::load(f, Input::Bytes(data), &Caps::default(), &LoadCtl::default());
        let _ = formats::scene2d::load(f, Input::Bytes(data), &tight, &LoadCtl::default());
    }
});
