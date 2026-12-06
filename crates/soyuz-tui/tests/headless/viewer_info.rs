//! Headless test of the Info viewer in the terminal (`view::editor::view::info`): F4 on a
//! certificate opens the viewer tab with its card lines (title, badge, fingerprint).

use crossterm::event::KeyCode;
use soyuz_tui::app::App;
use soyuz_tui::view::editor::{BodyVm, TabKind};

use crate::common::{self, Run, Step, ctrl, key};

/// A self-signed EC P-256 `CN=soyuz.test` certificate (valid 2026 – 2125), the same as the
/// appcore fixture.
const PEM: &str = "-----BEGIN CERTIFICATE-----
MIICITCCAcegAwIBAgIEEjSrzTAKBggqhkjOPQQDAjA3MQswCQYDVQQGEwJUUjET
MBEGA1UECgwKU295dXogVGVzdDETMBEGA1UEAwwKc295dXoudGVzdDAgFw0yNjAx
MDEwMDAwMDBaGA8yMTI1MTIzMTAwMDAwMFowNzELMAkGA1UEBhMCVFIxEzARBgNV
BAoMClNveXV6IFRlc3QxEzARBgNVBAMMCnNveXV6LnRlc3QwWTATBgcqhkjOPQIB
BggqhkjOPQMBBwNCAARbfdRJPcC3EOmOKweDMh/yLzAEz/EpuxWC5+lGdfkYVxeR
JpTWpLwDVejwhtJHNlY/pehD1HDHdXg6I181EVRZo4G+MIG7MB0GA1UdDgQWBBQj
kIdanwz7HZ82FPhcBWxmHDYUADAfBgNVHSMEGDAWgBQjkIdanwz7HZ82FPhcBWxm
HDYUADAPBgNVHRMBAf8EBTADAQH/MDkGA1UdEQQyMDCCCnNveXV6LnRlc3SCDCou
c295dXoudGVzdIcEfwAAAYEOZGV2QHNveXV6LnRlc3QwDgYDVR0PAQH/BAQDAgeA
MB0GA1UdJQQWMBQGCCsGAQUFBwMBBggrBgEFBQcDAjAKBggqhkjOPQQDAgNIADBF
AiADutxDMI4Tz1E9VUj1kqjTNqf6Q8M4Te5KPWZ+DWDy1wIhAJyKXAyyw98d2epu
keXB6byMWmdwBueeM03tdP64p0eN
-----END CERTIFICATE-----
";

fn body(a: &App) -> Vec<String> {
    match a.view().map(|v| &v.editor.body) {
        Some(BodyVm::Message(l)) => l.clone(),
        _ => Vec::new(),
    }
}

#[test]
fn tui_info_viewer_shows_certificate_cards() {
    let run = common::relaunch(module_path!(), "tui_info_viewer_shows_certificate_cards", |data| {
        std::fs::write(data.join("site.pem"), PEM).unwrap();
    });
    let Run::Child(data) = run else { return };
    let mut app = common::new_app(common::test_config(), &data);
    let steps = vec![
        Step::new("the listing", |a| common::labels(a) == ["site.pem"], key(KeyCode::Down)),
        Step::new(
            "the file under the cursor",
            |a| common::cursor(a).as_deref() == Some("site.pem"),
            key(KeyCode::F(4)),
        ),
        Step::new(
            "the certificate card in a viewer tab",
            |a| {
                let l = body(a);
                a.view().is_some_and(|v| v.editor.tabs.first().is_some_and(|t| t.kind == TabKind::View))
                    && l.first().is_some_and(|t| t.starts_with("▌ soyuz.test"))
                    && l.iter().any(|r| r.contains("79:08:65:AB:C2:F4:59:44"))
                    && l.iter().any(|r| r.contains("DNS: *.soyuz.test"))
            },
            ctrl('q'),
        ),
    ];
    common::run_script(&mut app, steps, 120, 40);
    common::ok();
}
