#![no_main]
//! Format viewers (`soyuz_appcore::formats::info`): Torrent files (bencode), also with tight
//! caps so the depth and count limits are reached.
use libfuzzer_sys::fuzz_target;
use soyuz_appcore::formats::{self, Caps, Format, Input, LoadCtl};

fuzz_target!(|data: &[u8]| {
    let _ = formats::info::load(Format::Torrent, Input::Bytes(data), &Caps::default(), &LoadCtl::default());
    let tight = Caps { max_depth: 4, max_entities: 64, ..Caps::default() };
    let _ = formats::info::load(Format::Torrent, Input::Bytes(data), &tight, &LoadCtl::default());
});
