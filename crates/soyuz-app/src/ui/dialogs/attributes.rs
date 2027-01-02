//! Bulk "Attributes & timestamps" dialog (Action::SetAttributes): tri-state attribute
//! flags / unix mode for the whole selection, optional new created / modified /
//! accessed times, and an option to include everything inside selected folders. The
//! result is one or more undoable `SetMeta` jobs.

use std::sync::Arc;
use std::time::SystemTime;

use egui::{Align, Layout, RichText, Ui};
use parking_lot::Mutex;
use soyuz_core::{Control, EntryInfo, EntryKind, OpControl};
use soyuz_fs::{TimesSet, WalkItem, WalkOptions};

use super::properties::MetaCmd;
use super::properties_attrs::{AttrEdit, AttrEditUi as _, ModeEdit, ModeEditUi as _, plan_jobs};
use super::properties_widgets::{caption, card, check, datetime_field};
use super::{Dialog, DialogCtx};
use crate::app::SoyuzApp;
use crate::cmd::Cmd;
use crate::theme::{icons::ph, palette};
use crate::ui::toasts::Toast;
use crate::ui::widgets::{Btn, pill_button, pill_button_on};

pub fn open(app: &mut SoyuzApp) {
    match super::properties::targets(&app.core) {
        Ok((_, entries)) => app.gui.dialogs.push(AttributesDialog::new(entries)),
        Err(e) => {
            app.core.ui.toasts.push(Toast::info(e));
        }
    }
}

/// Cancel handle + result slot of the recursive walk.
type Collecting = (Arc<OpControl>, Arc<Mutex<Option<Vec<EntryInfo>>>>);

/// Linux has no call that changes the creation time.
const CAN_SET_CREATED: bool = cfg!(any(windows, target_os = "macos"));

struct TimeSlot {
    label: &'static str,
    /// Apply sets this time.
    on: bool,
    value: Option<SystemTime>,
    /// The time the items have (`None`: unknown, or they differ).
    orig: Option<SystemTime>,
    mixed: bool,
}

impl TimeSlot {
    fn new(label: &'static str, entries: &[EntryInfo], get: impl Fn(&EntryInfo) -> Option<SystemTime>) -> Self {
        let first = entries.first().and_then(&get);
        let mixed = entries.iter().any(|e| get(e) != first);
        let orig = if mixed { None } else { first };
        TimeSlot { label, on: false, value: orig, orig, mixed }
    }

    /// Ticked: now, until another time is typed. Cleared: the time the items have.
    fn set_on(&mut self, on: bool, now: SystemTime) {
        self.on = on;
        self.value = if on { Some(now) } else { self.orig };
    }
}

pub struct AttributesDialog {
    title: String,
    entries: Vec<EntryInfo>,
    attrs: AttrEdit,
    mode: Option<ModeEdit>,
    times: [TimeSlot; 3],
    recursive: bool,
    collecting: Option<Collecting>,
    /// A control had the keyboard in the last frame: Enter was meant for it.
    had_focus: bool,
}

impl AttributesDialog {
    pub fn new(entries: Vec<EntryInfo>) -> Self {
        AttributesDialog {
            title: if entries.len() == 1 {
                tr!("dialogs-attrs-title-one", name = crate::ui::widgets::shown_name(&entries[0].name))
            } else {
                tr!("dialogs-attrs-title-many", count = entries.len())
            },
            attrs: AttrEdit::new(&entries),
            mode: ModeEdit::new(&entries),
            times: [
                TimeSlot::new(tr!("dialogs-props-created"), &entries, |e| e.created),
                TimeSlot::new(tr!("dialogs-props-modified"), &entries, |e| e.modified),
                TimeSlot::new(tr!("dialogs-props-accessed"), &entries, |e| e.accessed),
            ],
            recursive: false,
            collecting: None,
            had_focus: false,
            entries,
        }
    }

    fn times(&self) -> Option<TimesSet> {
        let pick = |i: usize| self.times[i].on.then_some(self.times[i].value).flatten();
        let t = TimesSet { created: pick(0), modified: pick(1), accessed: pick(2) };
        (t != TimesSet::default()).then_some(t)
    }

    /// The times this system can set.
    fn settable(&mut self) -> &mut [TimeSlot] {
        &mut self.times[usize::from(!CAN_SET_CREATED)..]
    }

    fn revert(&mut self) {
        self.attrs.revert();
        if let Some(m) = &mut self.mode {
            m.revert();
        }
        for t in &mut self.times {
            t.on = false;
            t.value = t.orig;
        }
    }

    /// Something to apply, and nothing typed that is not a mode.
    fn can_apply(&self) -> bool {
        self.has_changes() && !self.mode.as_ref().is_some_and(ModeEdit::octal_bad)
    }

    fn show_times(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            caption(ui, tr!("dialogs-props-timestamps"));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if pill_button(ui, Some(ph::CLOCK), tr!("dialogs-attrs-all-now"), Btn::Ghost).clicked() {
                    let now = SystemTime::now();
                    for t in self.settable() {
                        t.set_on(true, now);
                    }
                }
            });
        });
        let id = ui.scope_id().with("bulk_times");
        let label_w = crate::theme::font::grow(150.0);
        for (i, t) in self.settable().iter_mut().enumerate() {
            ui.horizontal(|ui| {
                let left = ui.cursor().left();
                let mut on = t.on;
                if check(ui, &mut on, t.label).clicked() {
                    t.set_on(on, SystemTime::now());
                }
                // The fields start at one x, whatever the labels' widths.
                ui.add_space((left + label_w - ui.cursor().left()).max(0.0));
                let hint = if t.mixed { tr!("dialogs-props-multiple") } else { tr!("dialogs-props-unknown") };
                if datetime_field(ui, id.with(i), &mut t.value, hint, true) {
                    t.on = true;
                }
            });
        }
    }

    fn has_changes(&self) -> bool {
        self.times().is_some() || self.attrs.changes().is_some() || self.mode.as_ref().is_some_and(ModeEdit::changed)
    }

    fn jobs_for(&self, entries: &[EntryInfo]) -> Vec<super::properties_attrs::MetaJob> {
        plan_jobs(entries, self.times(), self.attrs.changes(), self.mode.as_ref())
    }

    fn start_collect(&mut self, ctx: &egui::Context) {
        let ctl = OpControl::new();
        let slot = Arc::new(Mutex::new(None));
        let roots = self.entries.clone();
        let (c2, s2, ctx) = (ctl.clone(), slot.clone(), ctx.clone());
        let _ = std::thread::Builder::new().name("soyuz-attr-walk".into()).spawn(move || {
            let mut all: Vec<EntryInfo> = Vec::new();
            for root in roots {
                if root.kind != EntryKind::Dir {
                    all.push(root);
                    continue;
                }
                let _ = soyuz_fs::walk(&root.path, &WalkOptions::default(), &c2, &mut |item| {
                    if let WalkItem::Entry { entry, .. } = item {
                        all.push(entry);
                    }
                    if c2.is_cancelled() { Control::Stop } else { Control::Continue }
                });
            }
            if !c2.is_cancelled() {
                *s2.lock() = Some(all);
                ctx.request_repaint();
            }
        });
        self.collecting = Some((ctl, slot));
    }
}

impl Drop for AttributesDialog {
    fn drop(&mut self) {
        if let Some((c, _)) = &self.collecting {
            c.cancel();
        }
    }
}

impl Dialog for AttributesDialog {
    fn title(&self) -> &str {
        &self.title
    }

    fn icon(&self) -> Option<&'static str> {
        Some(ph::SLIDERS_HORIZONTAL)
    }

    fn width(&self) -> f32 {
        crate::theme::font::grow(500.0)
    }

    fn show(&mut self, ui: &mut Ui, ctx: &mut DialogCtx<'_>) -> bool {
        let p = palette(ui.ctx());
        if let Some(slot) = self.collecting.as_ref().map(|(_, s)| s.clone()) {
            if let Some(all) = slot.lock().take() {
                let jobs = self.jobs_for(&all);
                ctx.cmds.push(Cmd::Meta(MetaCmd::SetMeta(jobs)));
                self.collecting = None;
                return false;
            }
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(RichText::new(tr!("dialogs-attrs-collecting")).color(p.text_secondary));
            });
            let cancel = super::close_footer(ui, tr!("common-cancel"));
            return !cancel;
        }
        let any_dir = self.entries.iter().any(|e| e.kind == EntryKind::Dir);
        // In a low window the groups scroll and the buttons stay in view. (A native dialog
        // window takes the size of its content instead.)
        let room = if crate::ui::native::active(ui.ctx()) {
            f32::INFINITY
        } else {
            (ui.ctx().content_rect().height() - crate::theme::font::grow(170.0)).max(100.0)
        };
        egui::ScrollArea::vertical().max_height(room).auto_shrink([false, true]).show(ui, |ui| {
            card(ui, |ui| {
                caption(ui, tr!("dialogs-props-attributes"));
                self.attrs.show(ui);
            });
            if let Some(m) = &mut self.mode {
                card(ui, |ui| m.show(ui));
            }
            card(ui, |ui| self.show_times(ui));
            if any_dir {
                ui.add_space(4.0);
                check(ui, &mut self.recursive, tr!("dialogs-attrs-recursive"));
            }
        });
        ui.add_space(4.0);
        ui.label(
            RichText::new(tr!("dialogs-props-undo-note")).font(crate::theme::font::ui(11.0)).color(p.text_tertiary),
        );
        ui.add_space(12.0);
        let can_apply = self.can_apply();
        let mut ok = can_apply && !self.had_focus && super::enter_default(ui);
        let mut cancel = false;
        ui.horizontal(|ui| {
            let dirty = self.has_changes() || self.mode.as_ref().is_some_and(ModeEdit::octal_bad);
            if dirty
                && pill_button(ui, Some(ph::ARROW_COUNTER_CLOCKWISE), tr!("dialogs-props-revert"), Btn::Ghost).clicked()
            {
                self.revert();
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                ok |= pill_button_on(ui, None, tr!("common-apply"), Btn::Primary, can_apply).clicked();
                cancel = pill_button(ui, None, tr!("common-cancel"), Btn::Secondary).clicked();
            });
        });
        self.had_focus = ui.memory(|m| m.focused().is_some());
        if ok {
            if self.recursive && any_dir {
                self.start_collect(ui.ctx());
                return true;
            }
            let jobs = self.jobs_for(&self.entries);
            ctx.cmds.push(Cmd::Meta(MetaCmd::SetMeta(jobs)));
            return false;
        }
        !cancel
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn entry(name: &str, modified: SystemTime) -> EntryInfo {
        let mut e = EntryInfo::minimal(name.into(), EntryKind::File);
        e.modified = Some(modified);
        e.mode = Some(0o644);
        e
    }

    #[test]
    fn times_start_from_the_items_and_come_back() {
        let t = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
        let now = t + Duration::from_secs(5);
        let mut d = AttributesDialog::new(vec![entry("/a", t)]);
        assert_eq!(d.times[1].value, Some(t));
        assert!(!d.can_apply(), "showing a time does not change it");
        d.times[1].set_on(true, now);
        assert_eq!(d.times().unwrap().modified, Some(now));
        d.times[1].set_on(false, now);
        assert_eq!(d.times[1].value, Some(t));
        assert!(!d.can_apply());
        let d = AttributesDialog::new(vec![entry("/a", t), entry("/b", now)]);
        assert!(d.times[1].mixed && d.times[1].value.is_none());
    }

    #[test]
    fn a_mode_that_is_none_blocks_apply_until_reverted() {
        let now = SystemTime::now();
        let mut d = AttributesDialog::new(vec![entry("/a", now)]);
        d.times[1].set_on(true, now);
        assert!(d.can_apply());
        d.mode.as_mut().unwrap().octal = "9".into();
        assert!(!d.can_apply());
        d.revert();
        assert!(!d.has_changes());
        assert_eq!(d.mode.as_ref().unwrap().octal, "644");
    }
}
