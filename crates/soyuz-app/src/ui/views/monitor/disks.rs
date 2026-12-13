//! The Disks page: one card per physical disk (read and write on one axis, busy, queue,
//! IOPS, capacity) and the mounted volumes. A click on a card's title collapses it to one
//! line of figures (`[monitor] collapsed_disks`).

use egui::{Align2, Id, Rect, ScrollArea, Sense, Ui, UiBuilder, pos2, vec2};
use soyuz_sysmon::Metric;

use super::charts::{Chart, Hue, Series, Unit, hue, meter};
use super::{FOLD_H, PageCtx, badge, card, card_title, fact};
use crate::models::monitor::{MonitorCmd, labels};
use crate::theme::{font, icons::ph};
use crate::ui::widgets::chip;

const GAP: f32 = 12.0;

pub fn show(ui: &mut Ui, rect: Rect, c: &mut PageCtx<'_>) {
    let p = c.p.clone();
    let Some(frame) = c.frame.clone() else {
        super::empty(ui, rect, ph::HARD_DRIVES, tr!("monitor-no-data"), tr!("monitor-gui-waiting"));
        return;
    };
    let fmt = c.fmt();
    let style = c.style();
    let span = c.span();
    let pane = c.pane.0;
    let dash = PageCtx::dash().to_string();
    let series: Vec<_> = frame
        .disks
        .iter()
        .map(|d| (c.series(&Metric::DiskReadOf(d.id.clone())), c.series(&Metric::DiskWriteOf(d.id.clone()))))
        .collect();
    let collapsed: Vec<bool> = frame.disks.iter().map(|d| c.cfg().collapsed_disks.contains(&d.id)).collect();
    let mut child = ui.new_child(UiBuilder::new().max_rect(rect));
    ScrollArea::vertical().id_salt(("soyuz.monitor.disks", pane)).auto_shrink([false, false]).show(&mut child, |ui| {
        ui.add_space(4.0);
        let w = ui.available_width();
        if frame.disks.is_empty() {
            let (r, _) = ui.allocate_exact_size(vec2(w, 120.0), Sense::hover());
            card(ui, &p, r, Id::unique(("soyuz.monitor.disks.none", pane)), false);
            ui.painter().text(
                r.center(),
                Align2::CENTER_CENTER,
                tr!("monitor-gui-no-disks"),
                font::ui(12.5),
                p.text_tertiary,
            );
            ui.add_space(GAP);
        }
        if !frame.disks.is_empty() {
            let all = collapsed.iter().all(|x| *x);
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(tr!("monitor-gui-disks-n", count = frame.disks.len()))
                        .font(font::semibold(12.5))
                        .color(p.text_primary),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let (glyph, label) = if all {
                        (ph::ARROWS_OUT_LINE_VERTICAL, tr!("monitor-gui-expand-all"))
                    } else {
                        (ph::ARROWS_IN_LINE_VERTICAL, tr!("monitor-gui-collapse-all"))
                    };
                    if chip(ui, Some(glyph), label, false).clicked() {
                        let ids = frame.disks.iter().map(|d| d.id.clone()).collect();
                        c.cmd(MonitorCmd::CollapseDisks(ids, !all));
                    }
                });
            });
            ui.add_space(6.0);
        }
        let two = w >= font::grow(980.0);
        let cw = if two { ((w - GAP) / 2.0).floor() } else { w };
        let ch = font::grow(236.0);
        let open: Vec<f32> = frame
            .disks
            .iter()
            .zip(&collapsed)
            .map(|(d, folded)| super::fold_open(ui, ("soyuz.monitor.disk.fold", pane, &d.id), *folded))
            .collect();
        let heights: Vec<f32> = open.iter().map(|t| FOLD_H + (ch - FOLD_H) * t).collect();
        let (rects, total) = super::stack_columns(&heights, if two { 2 } else { 1 }, cw, GAP);
        let (r, _) = ui.allocate_exact_size(vec2(w, total), Sense::hover());
        for (i, d) in frame.disks.iter().enumerate() {
            let cr = rects[i].translate(r.min.to_vec2());
            if !ui.is_rect_visible(cr) {
                continue;
            }
            card(ui, &p, cr, Id::unique(("soyuz.monitor.disk", pane, i)), false);
            let painter = ui.painter_at(cr);
            let title = if d.model.is_empty() { d.id.clone() } else { d.model.clone() };
            let head = Id::unique(("soyuz.monitor.disk.head", pane, i));
            if super::fold_header(ui, &p, cr, head, &title, !collapsed[i]) {
                c.cmd(MonitorCmd::CollapseDisks(vec![d.id.clone()], !collapsed[i]));
            }
            let kind = d.rotational.map(|rot| if rot { "HDD" } else { "SSD" });
            let size = d.size.map(|s| soyuz_core::format_size(s, soyuz_core::SizeStyle::Decimal));
            // Busy and the two rates: the collapsed card's line, and the narrow card's.
            let line = format!(
                "{}  ·  {} {}  ·  {} {}",
                d.busy_percent
                    .map_or(dash.clone(), |b| tr!("monitor-gui-busy-value", value = labels::percent(b).as_str())),
                tr!("monitor-gui-read"),
                labels::rate(d.read_rate, style),
                tr!("monitor-gui-write"),
                labels::rate(d.write_rate, style)
            );
            let (rd, wr) = &series[i];
            let s = [
                Series::new(tr!("monitor-gui-read"), hue(&p, Hue::DiskRead), rd),
                Series::new(tr!("monitor-gui-write"), hue(&p, Hue::DiskWrite), wr).line(),
            ];
            if open[i] <= 0.0 {
                let mut badges: Vec<(&str, egui::Color32)> = Vec::new();
                if !d.model.is_empty() {
                    badges.push((&d.id, p.text_secondary));
                }
                badges.extend(kind.map(|k| (k, p.text_secondary)));
                badges.extend(size.as_deref().map(|s| (s, p.text_secondary)));
                let glyph_color = hue(&p, Hue::DiskRead);
                if let Some(spark) = super::fold_row(
                    &painter,
                    &p,
                    cr,
                    ph::HARD_DRIVE,
                    glyph_color,
                    &title,
                    &badges,
                    &line,
                    font::grow(250.0),
                    true,
                ) {
                    let mut mini = Chart::mini(span, Unit::Rate, fmt);
                    mini.crosshair = false;
                    mini.show(ui, spark, Id::unique(("soyuz.monitor.disk.spark", pane, i)), &p, &s);
                }
                continue;
            }
            let title_r = cr.with_max_x(cr.right() - 28.0);
            let y = card_title(&painter, &p, title_r, ph::HARD_DRIVE, hue(&p, Hue::DiskRead), &title);
            // Badges: id, kind, capacity.
            let mut bx = cr.left() + 14.0;
            if !d.model.is_empty() {
                bx += badge(&painter, &p, pos2(bx, y - 2.0), &d.id, p.text_secondary) + 6.0;
            }
            if let Some(k) = kind {
                bx += badge(&painter, &p, pos2(bx, y - 2.0), k, p.text_secondary) + 6.0;
            }
            if let Some(s) = &size {
                badge(&painter, &p, pos2(bx, y - 2.0), s, p.text_secondary);
            }
            let facts_w = font::grow(190.0);
            let wide_card = cw >= font::grow(520.0);
            let plot_right = if wide_card { cr.right() - facts_w - 20.0 } else { cr.right() - 12.0 };
            let plot = Rect::from_min_max(pos2(cr.left() + 12.0, y + 22.0), pos2(plot_right, cr.bottom() - 10.0));
            // While the card opens or closes the plot is too low to read.
            if plot.height() >= 48.0 {
                Chart::new(span, Unit::Rate, fmt).show(
                    ui,
                    plot,
                    Id::unique(("soyuz.monitor.disk.chart", pane, i)),
                    &p,
                    &s,
                );
            }
            if wide_card {
                let fx = cr.right() - facts_w - 8.0;
                let mut fy = y + 22.0;
                let fw = facts_w - 6.0;
                if let Some(b) = d.busy_percent {
                    let bar = Rect::from_min_size(pos2(fx, fy + 4.0), vec2(fw, 5.0));
                    meter(&painter, &p, bar, b / 100.0, hue(&p, Hue::DiskRead), &[]);
                    fy += 14.0;
                }
                fy = fact(
                    &painter,
                    &p,
                    fx,
                    fy,
                    fw,
                    tr!("monitor-gui-busy"),
                    &d.busy_percent.map_or(dash.clone(), labels::percent),
                );
                fy = fact(
                    &painter,
                    &p,
                    fx,
                    fy,
                    fw,
                    tr!("monitor-gui-queue"),
                    &d.queue.map_or(dash.clone(), |q| format!("{q:.1}")),
                );
                fy = fact(&painter, &p, fx, fy, fw, tr!("monitor-gui-read"), &labels::rate(d.read_rate, style));
                fy = fact(&painter, &p, fx, fy, fw, tr!("monitor-gui-write"), &labels::rate(d.write_rate, style));
                fy = fact(
                    &painter,
                    &p,
                    fx,
                    fy,
                    fw,
                    tr!("monitor-gui-iops"),
                    &format!("{:.0} / {:.0}", d.read_iops, d.write_iops),
                );
                fy = fact(
                    &painter,
                    &p,
                    fx,
                    fy,
                    fw,
                    tr!("monitor-gui-read-total"),
                    &soyuz_core::format_size(d.read_bytes, style),
                );
                fact(
                    &painter,
                    &p,
                    fx,
                    fy,
                    fw,
                    tr!("monitor-gui-write-total"),
                    &soyuz_core::format_size(d.write_bytes, style),
                );
            } else {
                // Compact: one line of figures under the title.
                painter.text(
                    pos2(cr.right() - 14.0, y + 6.0),
                    Align2::RIGHT_CENTER,
                    line,
                    font::numbers(11.0),
                    p.text_secondary,
                );
            }
        }
        // ---- volumes ----
        let vh = font::grow(40.0) + c.volumes.len().max(1) as f32 * font::grow(34.0) + 8.0;
        let (r, _) = ui.allocate_exact_size(vec2(w, vh.min(font::grow(420.0))), Sense::hover());
        super::overview::volumes_card(ui, r, c, &p);
        ui.add_space(16.0);
    });
}
