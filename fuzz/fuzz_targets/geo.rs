#![no_main]
//! Format viewers (`soyuz_appcore::formats::scene2d`): GPS tracks and maps (GPX, KML / KMZ, GeoJSON), also with tight caps so the
//! depth and count limits are reached, and the content sniffing that routes `.json` / `.xml` files to them.
use libfuzzer_sys::fuzz_target;
use soyuz_appcore::formats::{self, Caps, Format, Input, LoadCtl};

fuzz_target!(|data: &[u8]| {
    let head = &data[..data.len().min(8192)];
    for name in ["x.json", "x.xml", "x", "x.kmz"] {
        let _ = formats::route(name, head);
    }
    let tight = Caps { max_depth: 4, max_entities: 64, max_cells: 64, ..Caps::default() };
    for f in [Format::Gpx, Format::Kml, Format::Kmz, Format::GeoJson] {
        if let Ok(s) = formats::scene2d::load(f, Input::Bytes(data), &Caps::default(), &LoadCtl::default())
            && let Some(g) = &s.geo
        {
            // The projection must round-trip what the parser kept.
            for t in &g.tracks {
                let (lat, lon) = g.unproject(t.start);
                assert!(lat.is_finite() && lon.is_finite());
            }
        }
        let _ = formats::scene2d::load(f, Input::Bytes(data), &tight, &LoadCtl::default());
    }
});
