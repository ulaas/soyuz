#![no_main]
//! Format viewers (`soyuz_appcore::formats::info`): Torrent files (bencode).
use libfuzzer_sys::fuzz_target;
use soyuz_appcore::formats::{self, Caps, Format, Input, LoadCtl};

fuzz_target!(|data: &[u8]| {
    let _ = formats::info::load(Format::Torrent, Input::Bytes(data), &Caps::default(), &LoadCtl::default());
});
