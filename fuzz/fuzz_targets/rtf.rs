#![no_main]
//! Format viewers (`soyuz_appcore::formats::richdoc`): RTF documents (groups, control words, fonts, pictures).
use libfuzzer_sys::fuzz_target;
use soyuz_appcore::formats::{self, Caps, Format, Input, LoadCtl};

fuzz_target!(|data: &[u8]| {
    let _ = formats::richdoc::load(Format::Rtf, Input::Bytes(data), &Caps::default(), &LoadCtl::default());
});
