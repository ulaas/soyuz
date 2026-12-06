//! Headless tests of the wave-2 executable and MIDI viewers in the terminal: F4 on a small
//! ELF library shows its info card (machine, kind, security rows), F4 on a MIDI file shows
//! the piano roll on the Braille canvas with its layers and facts. By name alone (Enter)
//! neither is routed: programs launch and MIDI files play with the default application.

use crossterm::event::KeyCode;
use soyuz_tui::app::App;
use soyuz_tui::view::editor::BodyVm;

use crate::common::{self, Run, Step, ctrl, key};

fn body(a: &App) -> Vec<String> {
    match a.view().map(|v| &v.editor.body) {
        Some(BodyVm::Message(l)) => l.clone(),
        _ => Vec::new(),
    }
}

/// A 64-bit little-endian x86-64 ELF shared object with a non-executable stack header.
fn tiny_elf() -> Vec<u8> {
    let mut b = vec![0x7F, b'E', b'L', b'F', 2, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    b.extend(3u16.to_le_bytes());
    b.extend(62u16.to_le_bytes());
    b.extend(1u32.to_le_bytes());
    b.extend(0x1040u64.to_le_bytes());
    b.extend(64u64.to_le_bytes());
    b.extend(0u64.to_le_bytes());
    b.extend(0u32.to_le_bytes());
    for v in [64u16, 56, 1, 64, 0, 0] {
        b.extend(v.to_le_bytes());
    }
    b.extend(0x6474_E551u32.to_le_bytes());
    b.extend(6u32.to_le_bytes());
    b.extend([0u8; 48]);
    b
}

/// A format-0 MIDI file: a C major chord then an E, 120 BPM, 480 ticks per quarter.
fn tiny_midi() -> Vec<u8> {
    let mut t: Vec<u8> = vec![0, 0xFF, 0x03, 4, b'D', b'e', b'm', b'o', 0, 0xC0, 0];
    t.extend([0, 0x90, 60, 100, 0, 64, 100, 0, 67, 100]);
    t.extend([0x83, 0x60, 60, 0, 0, 64, 0, 0, 67, 0]);
    t.extend([0, 76, 90, 0x83, 0x60, 76, 0]);
    t.extend([0, 0xFF, 0x2F, 0]);
    let mut b = b"MThd\0\0\0\x06\0\0\0\x01\x01\xE0MTrk".to_vec();
    b.extend((t.len() as u32).to_be_bytes());
    b.extend(t);
    b
}

#[test]
fn tui_exe_viewer_shows_the_header_card() {
    let run = common::relaunch(module_path!(), "tui_exe_viewer_shows_the_header_card", |data| {
        std::fs::write(data.join("libdemo.so"), tiny_elf()).unwrap();
    });
    let Run::Child(data) = run else { return };
    let mut app = common::new_app(common::test_config(), &data);
    let steps = vec![
        Step::new("the listing", |a| common::labels(a) == ["libdemo.so"], key(KeyCode::Down)),
        Step::new(
            "the file under the cursor",
            |a| common::cursor(a).as_deref() == Some("libdemo.so"),
            key(KeyCode::F(4)),
        ),
        Step::new(
            "the executable card",
            |a| {
                let b = body(a);
                b.iter().any(|l| l.contains("ELF64"))
                    && b.iter().any(|l| l.contains("x86-64"))
                    && b.iter().any(|l| l.contains("Shared library"))
                    && b.iter().any(|l| l.contains("Non-executable stack"))
            },
            ctrl('q'),
        ),
    ];
    common::run_script(&mut app, steps, 100, 40);
    common::ok();
}

#[test]
fn tui_midi_viewer_draws_a_piano_roll() {
    let run = common::relaunch(module_path!(), "tui_midi_viewer_draws_a_piano_roll", |data| {
        std::fs::write(data.join("demo.mid"), tiny_midi()).unwrap();
    });
    let Run::Child(data) = run else { return };
    let mut app = common::new_app(common::test_config(), &data);
    let steps = vec![
        Step::new("the listing", |a| common::labels(a) == ["demo.mid"], key(KeyCode::Down)),
        Step::new(
            "the file under the cursor",
            |a| common::cursor(a).as_deref() == Some("demo.mid"),
            key(KeyCode::F(4)),
        ),
        Step::new(
            "the roll, its layers and facts",
            |a| {
                let b = body(a);
                b.iter().any(|l| l.chars().any(|c| ('\u{2801}'..='\u{28FF}').contains(&c)))
                    && b.iter().any(|l| l.contains("Channel 1 · Acoustic Grand Piano (4)"))
                    && b.iter().any(|l| l.contains("Notes: 4"))
                    && b.iter().any(|l| l.contains("Tempo: 120 BPM"))
                    && b.iter().any(|l| l.contains("Title: Demo"))
            },
            ctrl('q'),
        ),
    ];
    common::run_script(&mut app, steps, 100, 40);
    common::ok();
}
