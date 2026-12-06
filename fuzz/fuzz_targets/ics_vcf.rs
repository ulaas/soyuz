#![no_main]
//! Format viewers (`soyuz_appcore::formats::info`): iCalendar and vCard files (the first byte picks which).
use libfuzzer_sys::fuzz_target;
use soyuz_appcore::formats::{self, Caps, Format, Input, LoadCtl};

fuzz_target!(|data: &[u8]| {
    let Some((&pick, data)) = data.split_first() else { return };
    let format = if pick & 1 == 0 { Format::Ics } else { Format::Vcf };
    let _ = formats::info::load(format, Input::Bytes(data), &Caps::default(), &LoadCtl::default());
});
