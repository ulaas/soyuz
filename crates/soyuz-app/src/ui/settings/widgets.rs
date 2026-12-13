//! Settings building blocks: searchable groups of rows (each group is a card), and the
//! controls used in rows (switch, text segmented control, dropdown, number slider,
//! text field, color swatch).

use crate::theme::WindowAnim as _;
use egui::{
    Align, Align2, Color32, Frame, Layout, Margin, Response, RichText, Sense, Stroke, StrokeKind, TextEdit, Ui, pos2,
    vec2,
};

use crate::theme::palette;
pub use crate::ui::widgets::dropdown as dd;

/// Upper-case `s` for the current language (Turkish dotted i: "Biçim" → "BİÇİM").
pub fn upper(s: &str) -> String {
    if crate::i18n::current() == soyuz_core::Locale::TrTr {
        s.chars().map(|c| if c == 'i' { 'İ' } else { c }).collect::<String>().to_uppercase()
    } else {
        s.to_uppercase()
    }
}

pub use crate::models::settings::matches;

/// Rows of one group. In probe mode (`ui == None`) rows only record whether they match.
pub struct Rows<'a> {
    ui: Option<&'a mut Ui>,
    title: &'a str,
    card: Option<egui::containers::frame::Prepared>,
    query: &'a str,
    /// Extra text matched for every row (section + group title).
    context: &'a str,
    pub matched: bool,
    first: bool,
    /// The next row is an advanced one ([`Rows::adv`]).
    adv_next: bool,
    /// Every row of this group is advanced ([`group_adv`]).
    adv_all: bool,
    /// Advanced rows are shown (Settings is in its Advanced mode).
    show_adv: bool,
    /// Advanced rows left out because Settings is in its Simple mode.
    hidden: usize,
}

impl<'a> Rows<'a> {
    fn new(ui: Option<&'a mut Ui>, query: &'a str, context: &'a str, adv_all: bool, show_adv: bool) -> Self {
        Rows {
            ui,
            title: "",
            card: None,
            query,
            context,
            matched: false,
            first: true,
            adv_next: false,
            adv_all,
            show_adv,
            hidden: 0,
        }
    }
}

impl Rows<'_> {
    /// Marks the next row or block as advanced: the Simple mode of Settings leaves it out
    /// (a search still finds it). `r.adv().row(…)`.
    pub fn adv(&mut self) -> &mut Self {
        self.adv_next = true;
        self
    }

    /// Whether a row with these search texts is drawn; `Some(true)` = it is an advanced row
    /// found by a search in Simple mode (drawn with a marker).
    fn admit(&mut self, texts: &[&str]) -> Option<bool> {
        let adv = std::mem::take(&mut self.adv_next) || self.adv_all;
        if !matches(self.query, texts) {
            return None;
        }
        if adv && !self.show_adv {
            if self.query.trim().is_empty() {
                self.hidden += 1;
                return None;
            }
            self.matched = true;
            return Some(true);
        }
        self.matched = true;
        Some(false)
    }

    // Delay both the heading and the frame until a row is visible. Filtering then
    // executes the group once, even when the query hides the entire card.
    fn content(&mut self) -> Option<&mut Ui> {
        let parent = self.ui.as_deref_mut()?;
        let card = self.card.get_or_insert_with(|| {
            let p = palette(parent.ctx());
            parent.add_space(16.0);
            if !self.title.is_empty() {
                parent
                    .label(RichText::new(self.title).font(crate::theme::font::semibold(13.0)).color(p.text_secondary));
                parent.add_space(5.0);
            }
            let mut card = Frame::new()
                .fill(p.bg_surface2.gamma_multiply(if p.dark { 0.7 } else { 1.0 }))
                .stroke(Stroke::new(1.0, p.border_subtle))
                .corner_radius(crate::theme::tokens::radius::same(10))
                .inner_margin(Margin::symmetric(14, 2))
                .begin(parent);
            let ui = &mut card.content_ui;
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 0.0;
            card
        });
        let ui = &mut card.content_ui;
        separator(ui, &mut self.first);
        Some(ui)
    }

    /// A labelled row with a control on the right.
    pub fn row(&mut self, label: &str, desc: &str, control: impl FnOnce(&mut Ui)) {
        self.row_kw(label, desc, "", control);
    }

    /// Like [`row`](Self::row) with extra search keywords.
    pub fn row_kw(&mut self, label: &str, desc: &str, keywords: &str, control: impl FnOnce(&mut Ui)) {
        let Some(marked) = self.admit(&[label, desc, keywords, self.context]) else { return };
        let Some(ui) = self.content() else { return };
        let p = palette(ui.ctx());
        // The label column takes what the control leaves (measured last frame), so long
        // labels (translations) wrap less next to narrow controls such as switches.
        let width_id = ui.unique_id().with(("soyuz.settings.row_ctrl_w", label));
        let ctrl_w: Option<f32> = ui.ctx().data(|d| d.get_temp(width_id));
        let w = ui.available_width();
        let stacked = w < crate::theme::font::grow(440.0);
        let layout = if stacked { Layout::top_down(Align::Min) } else { Layout::left_to_right(Align::Min) };
        ui.with_layout(layout, |ui| {
            let lo = (w * 0.35).max(160.0_f32.min(w));
            let left_w = if stacked {
                w
            } else {
                ctrl_w.map_or((w * 0.5).max(160.0), |c| (w - c - 16.0).clamp(lo, (w * 0.62).max(lo)))
            };
            let left = ui.allocate_ui_with_layout(vec2(left_w, 0.0), Layout::top_down(Align::Min), |ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                ui.add_space(9.0);
                if marked {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        ui.label(RichText::new(label).size(crate::theme::font::px(13.0)).color(p.text_primary));
                        advanced_tag(ui);
                    });
                } else {
                    ui.label(RichText::new(label).size(crate::theme::font::px(13.0)).color(p.text_primary));
                }
                if !desc.is_empty() {
                    ui.add(
                        egui::Label::new(
                            RichText::new(desc).size(crate::theme::font::px(11.5)).color(p.text_secondary),
                        )
                        .wrap(),
                    );
                }
                ui.add_space(if stacked { 3.0 } else { 9.0 });
            });
            let h = if stacked { 28.0 } else { left.response.rect.height().max(40.0) };
            let rem = ui.available_width();
            // Controls in this row use the row label as their accessible name.
            ui.ctx().data_mut(|d| d.insert_temp(row_label_id(), label.to_string()));
            let ctrl = ui.allocate_ui_with_layout(vec2(rem, h), Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                control(ui)
            });
            let used = ctrl.response.rect.width();
            if stacked {
                ui.add_space(9.0);
            } else if ctrl_w.is_none_or(|c| (c - used).abs() > 0.5) {
                ui.ctx().data_mut(|d| d.insert_temp(width_id, used));
                ui.ctx().request_repaint();
            }
        });
    }

    /// A full-width block (lists, editors) under an optional label.
    pub fn block(&mut self, label: &str, desc: &str, body: impl FnOnce(&mut Ui)) {
        let Some(marked) = self.admit(&[label, desc, self.context]) else { return };
        let Some(ui) = self.content() else { return };
        let p = palette(ui.ctx());
        ui.add_space(8.0);
        if marked {
            advanced_tag(ui);
        }
        if !label.is_empty() {
            ui.label(RichText::new(label).size(crate::theme::font::px(13.0)).color(p.text_primary));
        }
        if !desc.is_empty() {
            ui.add(
                egui::Label::new(RichText::new(desc).size(crate::theme::font::px(11.5)).color(p.text_secondary)).wrap(),
            );
        }
        if !label.is_empty() || !desc.is_empty() {
            ui.add_space(6.0);
        }
        body(ui);
        ui.add_space(8.0);
    }
}

fn row_label_id() -> egui::Id {
    egui::Id::unique("soyuz.settings.row_label")
}

/// Accessible name for a control: the label of the settings row being drawn.
pub(crate) fn row_label(ui: &Ui) -> String {
    ui.ctx().data(|d| d.get_temp::<String>(row_label_id())).unwrap_or_default()
}

fn separator(ui: &mut Ui, first: &mut bool) {
    if *first {
        *first = false;
        return;
    }
    let p = palette(ui.ctx());
    let spacing = std::mem::replace(&mut ui.spacing_mut().item_spacing.y, 0.0);
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().rect_filled(r, 0.0, p.border_subtle);
    ui.spacing_mut().item_spacing.y = spacing;
}

/// Present only while drawing a section in global search.
pub(super) fn search_section_id() -> egui::Id {
    egui::Id::unique("soyuz.settings.search_section")
}

fn advanced_id() -> egui::Id {
    egui::Id::unique("soyuz.settings.show_advanced")
}

fn hidden_id() -> egui::Id {
    egui::Id::unique("soyuz.settings.hidden_rows")
}

/// Tell the rows drawn from here on whether Settings shows advanced rows (set once per
/// frame by the settings window; rows drawn elsewhere show everything).
pub fn set_show_advanced(ctx: &egui::Context, on: bool) {
    ctx.data_mut(|d| d.insert_temp(advanced_id(), on));
}

/// Whether advanced rows are shown.
pub fn show_advanced(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp(advanced_id())).unwrap_or(true)
}

/// The number of advanced rows left out since the last call (the page footer says so).
pub fn take_hidden(ctx: &egui::Context) -> usize {
    ctx.data_mut(|d| d.remove_temp::<usize>(hidden_id())).unwrap_or(0)
}

fn add_hidden(ctx: &egui::Context, n: usize) {
    if n > 0 {
        ctx.data_mut(|d| *d.get_temp_mut_or_default::<usize>(hidden_id()) += n);
    }
}

/// The small "Advanced" marker next to an advanced row that a search found in Simple mode.
fn advanced_tag(ui: &mut Ui) {
    let p = palette(ui.ctx());
    let text = tr!("settings-mode-advanced");
    let galley = ui.painter().layout_no_wrap(text.to_string(), crate::theme::font::ui(10.0), p.text_tertiary);
    let (rect, _) = ui.allocate_exact_size(galley.size() + vec2(10.0, 4.0), Sense::hover());
    ui.painter().rect_stroke(
        rect,
        crate::theme::tokens::radius::same(5),
        Stroke::new(1.0, p.border_strong),
        StrokeKind::Inside,
    );
    ui.painter().galley(rect.center() - galley.size() / 2.0, galley, p.text_tertiary);
}

/// A titled card of rows; hidden entirely when nothing in it is shown (a search without a
/// match, or only advanced rows in Simple mode). Returns whether anything was drawn.
pub fn group(ui: &mut Ui, query: &str, context: &str, title: &str, body: impl FnOnce(&mut Rows<'_>)) -> bool {
    group_impl(ui, query, context, title, false, body)
}

/// A [`group`] whose rows are all advanced: the Simple mode of Settings leaves the whole
/// card out (a search still finds its rows).
pub fn group_adv(ui: &mut Ui, query: &str, context: &str, title: &str, body: impl FnOnce(&mut Rows<'_>)) -> bool {
    group_impl(ui, query, context, title, true, body)
}

fn group_impl(
    ui: &mut Ui,
    query: &str,
    context: &str,
    title: &str,
    adv_all: bool,
    body: impl FnOnce(&mut Rows<'_>),
) -> bool {
    let section =
        if query.is_empty() { None } else { ui.ctx().data(|d| d.get_temp::<super::Section>(search_section_id())) };
    let heading;
    let title = if let Some(sec) = section
        && !title.is_empty()
        && sec.title() != title
    {
        heading = format!("{}  ›  {title}", sec.title());
        &heading
    } else {
        title
    };
    let adv_all = adv_all || section.is_some_and(super::section_advanced);
    let ctx_text = if query.is_empty() { String::new() } else { format!("{context} {title}") };
    let show_adv = show_advanced(ui.ctx());
    let mut rows = Rows::new(Some(ui), query, &ctx_text, adv_all, show_adv);
    rows.title = title;
    body(&mut rows);
    let Rows { card, hidden, matched, .. } = rows;
    add_hidden(ui.ctx(), hidden);
    if let Some(card) = card {
        card.end(ui);
    }
    matched
}

/// iOS-style animated switch. Returns the response (`changed()` when toggled).
pub fn switch(ui: &mut Ui, on: &mut bool) -> Response {
    let p = palette(ui.ctx());
    let size = vec2(36.0, 20.0);
    let (rect, mut resp) = ui.allocate_exact_size(size, Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let (label, state) = (row_label(ui), *on);
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, state, &label));
    let t = ui.ctx().anim_bool(resp.id, *on, crate::theme::anim(ui.ctx(), 0.12));
    let bg = lerp_color(p.border_strong, p.accent, t);
    let r = crate::theme::tokens::radius::same(10);
    ui.painter().rect_filled(rect, r, bg);
    if resp.hovered() {
        ui.painter().rect_stroke(rect, r, Stroke::new(1.0, p.accent.gamma_multiply(0.5)), StrokeKind::Outside);
    }
    let x = egui::lerp(rect.left() + 10.0..=rect.right() - 10.0, t);
    ui.painter().circle_filled(pos2(x, rect.center().y + 0.5), 8.0, Color32::from_black_alpha(40));
    ui.painter().circle_filled(pos2(x, rect.center().y), 8.0, Color32::WHITE);
    if resp.has_focus() {
        crate::ui::widgets::focus_ring(ui, rect);
    }
    resp
}

pub fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgba_premultiplied(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()), l(a.a(), b.a()))
}

/// Segmented control with text labels. Returns `true` when the selection changed.
pub fn segmented<T: PartialEq + Copy>(ui: &mut Ui, value: &mut T, options: &[(T, &str)]) -> bool {
    let p = palette(ui.ctx());
    let font = crate::theme::font::ui(12.0);
    let widths: Vec<f32> = options
        .iter()
        .map(|(_, l)| ui.painter().layout_no_wrap(l.to_string(), font.clone(), p.text_primary).size().x + 20.0)
        .collect();
    let total = vec2(widths.iter().sum::<f32>() + 4.0, 28.0);
    let (rect, _) = ui.allocate_exact_size(total, Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(
        rect,
        crate::theme::tokens::radius::same(7),
        p.bg_surface1.gamma_multiply(if p.dark { 0.8 } else { 1.0 }),
    );
    painter.rect_stroke(
        rect,
        crate::theme::tokens::radius::same(7),
        Stroke::new(1.0, p.border_subtle),
        StrokeKind::Inside,
    );
    let sel = options.iter().position(|(v, _)| v == value).unwrap_or(0);
    let id = ui.scope_id().with(("seg", rect.min.x as i32, rect.min.y as i32));
    let target_x: f32 = widths[..sel].iter().sum();
    let x = ui.ctx().anim_value(id, target_x, crate::theme::anim(ui.ctx(), 0.14));
    let w = ui.ctx().anim_value(id.with("w"), widths[sel], crate::theme::anim(ui.ctx(), 0.14));
    let thumb = egui::Rect::from_min_size(pos2(rect.left() + 2.0 + x, rect.top() + 2.0), vec2(w, 24.0));
    ui.painter().rect_filled(thumb, crate::theme::tokens::radius::same(5), p.accent);
    let mut changed = false;
    let mut cx = rect.left() + 2.0;
    for (i, ((v, label), w)) in options.iter().zip(&widths).enumerate() {
        let r = egui::Rect::from_min_size(pos2(cx, rect.top() + 2.0), vec2(*w, 24.0));
        cx += w;
        let resp = ui.interact(r, id.with(i), Sense::click());
        let name = format!("{}: {label}", row_label(ui));
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, i == sel, &name));
        if resp.has_focus() {
            crate::ui::widgets::focus_ring(ui, r);
        }
        let color = if i == sel {
            Color32::WHITE
        } else if resp.hovered() {
            p.text_primary
        } else {
            p.text_secondary
        };
        ui.painter().text(r.center(), Align2::CENTER_CENTER, *label, font.clone(), color);
        if resp.clicked() && i != sel {
            *value = *v;
            changed = true;
        }
    }
    changed
}

/// Themed dropdown over `options`. Returns `true` when changed.
pub fn dropdown<T: PartialEq + Clone>(ui: &mut Ui, id: &str, value: &mut T, options: &[(T, &str)], width: f32) -> bool {
    choice(ui, id, value, &dd::items(options), width)
}

/// Themed dropdown over rich items (icons, swatches, groups, disabled entries), named
/// after the settings row. Returns `true` when changed.
pub fn choice<T: PartialEq + Clone>(ui: &mut Ui, id: &str, value: &mut T, items: &[dd::Item<T>], width: f32) -> bool {
    let name = row_label(ui);
    dd::Dropdown::new(format!("settings.{id}")).width(width).name(name).show(ui, value, items).changed
}

/// A choice over strings that also accepts a free value ("Custom…" opens an inline
/// field). Returns `true` when changed.
pub fn text_choice(
    ui: &mut Ui,
    id: &str,
    value: &mut String,
    items: &[dd::Item<String>],
    width: f32,
    hint: &str,
) -> bool {
    let name = row_label(ui);
    dd::text_choice(ui, &format!("settings.{id}"), &name, value, items, width, tr!("dropdown-custom"), hint)
}

/// Number with a slider and a value label.
pub fn number<T: egui::emath::Numeric>(
    ui: &mut Ui,
    value: &mut T,
    range: std::ops::RangeInclusive<T>,
    suffix: &str,
) -> Response {
    // The slider and its value box are separate widgets so both get the row's name
    // (egui's built-in value box of `Slider::show_value` cannot be named).
    let name = row_label(ui);
    let lo = *range.start();
    let hi = *range.end();
    let r = ui.add_sized([150.0, 20.0], egui::Slider::new(value, range).show_value(false).trailing_fill(true));
    named(&r, &name);
    let speed = ((hi.to_f64() - lo.to_f64()) / 200.0).max(if T::INTEGRAL { 1.0 } else { 0.01 });
    let mut dv = egui::DragValue::new(value).range(lo..=hi).speed(speed);
    if !suffix.is_empty() {
        dv = dv.suffix(suffix);
    }
    let v = ui.add(dv);
    named(&v, &name);
    r | v
}

/// Accessible name for a control from its settings row (no-op outside rows).
pub(crate) fn named(r: &Response, name: &str) {
    if !name.is_empty() {
        crate::ui::a11y::name(r, name);
    }
}

/// Single-line text field.
pub fn text(ui: &mut Ui, value: &mut String, hint: &str, width: f32) -> Response {
    let name = row_label(ui);
    let r = ui.add(TextEdit::singleline(value).hint_text(hint).desired_width(width).margin(Margin::symmetric(8, 5)));
    named(&r, if name.is_empty() { hint } else { &name });
    r
}

/// Monospace text field.
pub fn code(ui: &mut Ui, value: &mut String, hint: &str, width: f32) -> Response {
    let name = row_label(ui);
    let r = ui.add(
        TextEdit::singleline(value)
            .hint_text(hint)
            .font(egui::TextStyle::Monospace)
            .desired_width(width)
            .margin(Margin::symmetric(8, 5)),
    );
    named(&r, if name.is_empty() { hint } else { &name });
    r
}

/// Small text button; `danger` tints it red. Icon-only buttons are named from their icon.
pub fn small_button(ui: &mut Ui, icon: Option<&str>, label: &str, danger: bool) -> Response {
    let kind = if danger { crate::ui::widgets::Btn::DangerSoft } else { crate::ui::widgets::Btn::Secondary };
    let resp = crate::ui::widgets::pill_button(ui, icon, label, kind);
    if label.is_empty() {
        crate::ui::a11y::button(&resp, icon_name(icon.unwrap_or("")));
    }
    resp
}

/// Accessible name of an icon-only button, from its icon (the icon glyph itself is a
/// private-use character that screen readers cannot announce).
fn icon_name(icon: &str) -> &'static str {
    use crate::theme::icons::ph;
    match icon {
        ph::TRASH | ph::X => tr!("settings-a11y-remove"),
        ph::ARROW_UP => tr!("settings-a11y-move-up"),
        ph::ARROW_DOWN => tr!("settings-a11y-move-down"),
        ph::ARROW_COUNTER_CLOCKWISE => tr!("common-reset"),
        ph::PLUS => tr!("settings-add"),
        ph::KEYBOARD => tr!("settings-a11y-record-key"),
        _ => tr!("settings-a11y-button"),
    }
}

/// A color swatch that opens egui's picker, named `name` for screen readers. Returns
/// `true` when the color changed.
pub fn color_swatch(ui: &mut Ui, color: &mut Color32, overridden: bool, name: &str) -> bool {
    let p = palette(ui.ctx());
    let before = *color;
    let resp = egui::widgets::color_picker::color_edit_button_srgba(ui, color, egui::color_picker::Alpha::OnlyBlend);
    crate::ui::a11y::name(&resp, name);
    if overridden {
        let dot = pos2(resp.rect.right() + 3.0, resp.rect.top() - 1.0);
        ui.painter().circle_filled(dot, 3.0, p.accent);
    }
    *color != before
}

/// `#RRGGBB` (or `#RRGGBBAA` when translucent).
pub fn to_hex(c: Color32) -> String {
    let [r, g, b, a] = c.to_srgba_unmultiplied();
    if a == 255 { format!("#{r:02X}{g:02X}{b:02X}") } else { format!("#{r:02X}{g:02X}{b:02X}{a:02X}") }
}

/// Heading used inside blocks.
pub fn subheading(ui: &mut Ui, text: &str) {
    let p = palette(ui.ctx());
    ui.label(RichText::new(text).font(crate::theme::font::semibold(12.5)).color(p.text_secondary));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cards_build_once_and_hidden_groups_take_no_space() {
        egui::__run_test_ui(|ui| {
            set_show_advanced(ui.ctx(), false);
            let top = ui.cursor().top();
            assert!(!group_adv(ui, "", "Terminal", "Shell", |rows| {
                rows.row("Scrollback", "", |_| panic!("hidden control ran"));
            }));
            assert_eq!(ui.cursor().top(), top);
            assert_eq!(take_hidden(ui.ctx()), 1);
            for width in [320.0, 640.0] {
                ui.set_width(width);
                let mut visits = 0;
                let mut drawn = 0;
                assert!(group(ui, "shell", "Terminal", "Shell", |rows| {
                    visits += 1;
                    rows.row("Program", "", |ui| {
                        drawn += 1;
                        ui.label("Default");
                    });
                }));
                assert_eq!((visits, drawn), (1, 1));
            }
        });
    }

    #[test]
    fn query_matching() {
        assert!(matches("", &["anything"]));
        assert!(matches("font size", &["Font size", "Base size of UI text"]));
        assert!(matches("SIZE", &["Font size"]));
        assert!(matches("işlem", &["İşlem"]));
        assert!(matches("İŞLEM", &["işlem"]));
        assert!(!matches("color", &["Font size", "desc"]));
        assert!(matches("term font", &["Font size", "", "Terminal"]));
    }

    #[test]
    fn simple_mode_leaves_advanced_rows_out_but_a_search_finds_them() {
        // Probe rows (no `ui`): only the bookkeeping runs.
        let run = |query: &str, show_adv: bool, adv_all: bool| {
            let mut r = Rows::new(None, query, "Terminal", adv_all, show_adv);
            r.row("Shell", "", |_| {});
            r.adv().row("Scrollback", "Lines kept", |_| {});
            r.row("Font size", "", |_| {});
            (r.matched, r.hidden)
        };
        assert_eq!(run("", true, false), (true, 0), "Advanced mode shows every row");
        assert_eq!(run("", false, false), (true, 1), "Simple mode leaves the marked row out");
        assert_eq!(run("", false, true), (false, 3), "a card of advanced rows only is left out whole");
        assert_eq!(run("scrollback", false, false), (true, 0), "a search finds an advanced row");
        assert_eq!(run("nothing", false, false), (false, 0));
        // The mark applies to one row only.
        let mut r = Rows::new(None, "", "", false, false);
        r.adv().block("A", "", |_| {});
        r.row("B", "", |_| {});
        assert_eq!((r.matched, r.hidden), (true, 1));
    }

    #[test]
    fn hex_round_trip() {
        assert_eq!(to_hex(Color32::from_rgb(0x5B, 0x8C, 0xFF)), "#5B8CFF");
        let c = Color32::from_rgba_unmultiplied(10, 20, 30, 128);
        assert_eq!(to_hex(c), "#0A141E80");
        assert_eq!(crate::theme::tokens::parse_hex(&to_hex(c)).map(|x| x.a()), Some(128));
    }
}
