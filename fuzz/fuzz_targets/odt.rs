#![no_main]
//! Format viewers (`soyuz_appcore::formats::richdoc`): ODT documents (zip + OpenDocument text XML).
use libfuzzer_sys::fuzz_target;
use soyuz_appcore::formats::{self, Caps, Format, Input, LoadCtl};

fuzz_target!(|data: &[u8]| {
    let _ = formats::richdoc::load(Format::Odt, Input::Bytes(data), &Caps::default(), &LoadCtl::default());
});
