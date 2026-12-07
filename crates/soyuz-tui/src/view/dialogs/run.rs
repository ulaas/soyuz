//! The view of the Run box (`FrontendCmd::RunDialog`): the hint, the lines run before, the
//! line field, "run as administrator" and the buttons.

use soyuz_appcore::core::AppCore;
use soyuz_appcore::tr;

use super::DialogVm;
use crate::input::dialogs::run::State;

/// Lines of history shown.
const SHOWN: usize = 5;

/// What the dialog shows.
pub fn vm(_core: &AppCore, s: &State) -> DialogVm {
    let mut body = vec![tr!("system-run-hint").to_string()];
    if !s.history.is_empty() {
        body.push(String::new());
        body.push(format!("{}:", tr!("system-run-recent")));
        body.extend(s.history.iter().take(SHOWN).map(|l| format!("  {l}")));
    }
    DialogVm { body, width: 64, ..DialogVm::from_form(&s.title, &s.form) }
}
