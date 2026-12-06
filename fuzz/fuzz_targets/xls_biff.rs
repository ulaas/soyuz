#![no_main]
//! Format viewers (`soyuz_appcore::formats::grid`): Legacy XLS workbooks (OLE compound file + BIFF records), every sheet loaded.
use libfuzzer_sys::fuzz_target;
use soyuz_appcore::formats::{self, Caps, Format, Input, LoadCtl};

fuzz_target!(|data: &[u8]| {
    let caps = Caps::default();
    let ctl = LoadCtl::default();
    let Ok(m) = formats::grid::load(Format::Xls, Input::Bytes(data), &caps, &ctl) else { return };
    for sheet in 0..m.source.sheets().len() {
        if m.source.load_sheet(sheet, &caps, &ctl).is_ok() {
            for row in 0..8 {
                for col in 0..8 {
                    let _ = m.source.cell(sheet, row, col);
                }
            }
        }
    }
});
