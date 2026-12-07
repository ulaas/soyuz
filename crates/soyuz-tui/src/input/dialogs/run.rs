//! The Run box (`FrontendCmd::RunDialog`, `soyuz_appcore::models::system_tools`): a line to
//! run (a program with arguments, a folder, a document or an address), "Run as
//! administrator" where the system has it, Run and Cancel. Run queues `SystemCmd::Run`
//! (resolved and started on a worker), like the GUI. The lines run before show above the
//! field; the field starts on the last one.

use soyuz_appcore::cmd::Cmd;
use soyuz_appcore::core::AppCore;
use soyuz_appcore::models::system_tools::{SystemCmd, elevation_available};
use soyuz_appcore::tr;

use super::{DialogInput, DialogMouse, Outcome, TuiDialog};
use crate::app::App;
use crate::widgets::{Button, Field, Form, FormOutcome};

/// What the dialog keeps while it is open.
#[derive(Debug, Default)]
pub struct State {
    pub title: String,
    /// Fields: the line, then "run as administrator" (where there is elevation); buttons:
    /// Run, Cancel.
    pub form: Form,
    /// Lines run before, most recent first.
    pub history: Vec<String>,
}

/// The form of a new dialog.
pub fn form(line: &str, elevated: bool) -> Form {
    let mut fields = vec![Field::text(tr!("system-run-title"), line)];
    if elevation_available() {
        fields.push(Field::check(tr!("system-run-elevated"), elevated));
    }
    Form::new(fields, vec![Button::new(tr!("system-run-open")), Button::new(tr!("common-cancel"))])
}

/// Open the dialog (from `crate::frontend`).
pub fn open(app: &mut App, elevated: bool, history: Vec<String>) {
    let line = history.first().cloned().unwrap_or_default();
    let title = if elevated && elevation_available() { tr!("system-run-title-admin") } else { tr!("system-run-title") };
    app.push_dialog(TuiDialog::Run(State { title: title.into(), form: form(&line, elevated), history }));
}

fn outcome(core: &mut AppCore, s: &mut State, o: FormOutcome) -> Option<Outcome> {
    match o {
        FormOutcome::Pressed(0) => {
            let line = s.form.fields.first().and_then(|f| f.value()).unwrap_or_default().trim().to_string();
            if line.is_empty() {
                return None;
            }
            let elevated = s.form.fields.get(1).and_then(|f| f.on()).unwrap_or(false);
            let pane = core.ws.pane().id;
            core.cmds.push(Cmd::System(SystemCmd::Run { line, elevated, pane }));
            Some(Outcome::Close(None))
        }
        FormOutcome::Pressed(_) | FormOutcome::Cancel => Some(Outcome::Close(None)),
        _ => None,
    }
}

/// A key press or paste.
pub fn on_input(core: &mut AppCore, s: &mut State, i: &DialogInput) -> Outcome {
    for ev in &i.events {
        let o = s.form.apply(ev);
        if let Some(out) = outcome(core, s, o) {
            return out;
        }
    }
    Outcome::Keep
}

/// A mouse event.
pub fn on_mouse(core: &mut AppCore, s: &mut State, e: &DialogMouse) -> Outcome {
    match super::confirm::click(&mut s.form, e) {
        Some(o) => outcome(core, s, o).unwrap_or(Outcome::Keep),
        None => Outcome::Keep,
    }
}

/// Never stale: it runs in whichever pane is focused.
pub fn stale(_core: &AppCore, _s: &State) -> bool {
    false
}
