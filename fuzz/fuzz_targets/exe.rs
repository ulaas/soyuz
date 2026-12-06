#![no_main]
//! Format viewers (`soyuz_appcore::formats::info`): executables (PE, ELF, Mach-O incl.
//! universal files) through the sniffer, the router and the loader, also with tight caps
//! so the name budget is reached.
use libfuzzer_sys::fuzz_target;
use soyuz_appcore::formats::{self, Caps, Format, Input, LoadCtl};

fuzz_target!(|data: &[u8]| {
    let head = &data[..data.len().min(8192)];
    let _ = formats::info::exe::sniff(head);
    let _ = formats::route("x.exe", head);
    let _ = formats::route("libx.so.1", head);
    let tight = Caps { max_depth: 4, max_entities: 64, max_cells: 64, ..Caps::default() };
    for f in [Format::Executable] {
        let _ = formats::info::load(f, Input::Bytes(data), &Caps::default(), &LoadCtl::default());
        let _ = formats::info::load(f, Input::Bytes(data), &tight, &LoadCtl::default());
    }
});
