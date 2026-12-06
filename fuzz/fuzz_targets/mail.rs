#![no_main]
//! Format viewers (`soyuz_appcore::formats::richdoc`): mail messages (.eml, Outlook .msg), also with tight caps so the
//! depth and count limits are reached.
use libfuzzer_sys::fuzz_target;
use soyuz_appcore::formats::{self, Caps, Format, Input, LoadCtl};

fuzz_target!(|data: &[u8]| {
    let tight = Caps { max_depth: 4, max_entities: 64, max_cells: 64, ..Caps::default() };
    for f in [Format::Eml, Format::Msg] {
        let _ = formats::richdoc::load(f, Input::Bytes(data), &Caps::default(), &LoadCtl::default());
        let _ = formats::richdoc::load(f, Input::Bytes(data), &tight, &LoadCtl::default());
    }
});
