//! The Sensors page: temperatures grouped by chip with meters to their maximum and
//! critical points, fans, power, voltages, currents, and the batteries. A click on a card's
//! title collapses it to one line (`[monitor] collapsed_sensors`). Raw and single-point sensors
//! show only with `[monitor] show_all_sensors`; the filter box searches what is listed.

use egui::{Align2, Id, Rect, ScrollArea, Sense, Ui, UiBuilder, pos2, vec2};
use soyuz_sysmon::{SensorKind, SensorRaw};

use super::charts::{Hue, hue, meter};
use super::{FOLD_H, PageCtx, card, card_title, fact, filter_box, grid_cols};
use crate::models::monitor::{MonitorCmd, labels, sensors as model};
use crate::theme::{font, icons::ph};
use crate::ui::widgets::chip;

const GAP: f32 = 12.0;

pub fn show(ui: &mut Ui, rect: Rect, c: &mut PageCtx<'_>) {
    let p = c.p.clone();
    let Some(frame) = c.frame.clone() else {
        super::empty(ui, rect, ph::THERMOMETER, tr!("monitor-no-data"), tr!("monitor-gui-waiting"));
        return;
    };
    let has_details = model::has_details(&frame);
    if frame.sensors.is_empty() && frame.batteries.is_empty() && !has_details {
        super::empty(ui, rect, ph::THERMOMETER, tr!("monitor-gui-no-sensors"), tr!("monitor-gui-no-sensors-sub"));
        return;
    }
    let unit = c.cfg().temperature_unit;
    let fmt = c.fmt();
    let pane = c.pane.0;
    let dash = PageCtx::dash().to_string();
    // Toolbar: the filter.
    let (filter, focus) = {
        let v = c.view();
        (v.sensors_filter.clone(), std::mem::take(&mut v.focus_sensors_filter))
    };
    let field = Rect::from_min_size(
        pos2(rect.left(), rect.top() + 6.0),
        vec2(rect.width().min(font::grow(420.0)), font::grow(28.0)),
    );
    let hint = tr!("monitor-gui-sensor-filter-hint");
    let (changed, resp) =
        filter_box(ui, field, Id::unique(("soyuz.monitor.sensors.filter", pane)), &filter, hint, focus);
    if let Some(t) = changed {
        c.cmd(MonitorCmd::SensorsFilter(t));
    }
    if resp.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        if filter.is_empty() {
            resp.surrender_focus();
        } else {
            c.cmd(MonitorCmd::SensorsFilter(String::new()));
        }
    }
    let rect = rect.with_min_y(field.bottom() + 6.0);
    let filtering = !filter.trim().is_empty();
    // Groups in order of first appearance.
    let mut groups: Vec<(&str, Vec<&SensorRaw>)> = Vec::new();
    for s in model::shown(&frame, &filter) {
        match groups.iter_mut().find(|(g, _)| *g == s.group.as_str()) {
            Some((_, v)) => v.push(s),
            None => groups.push((s.group.as_str(), vec![s])),
        }
    }
    let group_titles: Vec<String> = groups
        .iter()
        .map(|(name, _)| if name.is_empty() { tr!("monitor-page-sensors").to_string() } else { (*name).to_string() })
        .collect();
    let (batteries, battery_titles): (Vec<&soyuz_sysmon::BatteryRaw>, Vec<String>) = frame
        .batteries
        .iter()
        .map(|b| (b, if b.name.is_empty() { tr!("monitor-gui-battery").to_string() } else { b.name.clone() }))
        .filter(|(_, t)| model::battery_shown(t, &filter))
        .unzip();
    let show_all = c.cfg().show_all_sensors;
    // A filter opens the cards: a match must not hide in a collapsed one.
    let folded = |t: &String| !filtering && c.cfg().collapsed_sensors.contains(t);
    let groups_folded: Vec<bool> = group_titles.iter().map(folded).collect();
    let batteries_folded: Vec<bool> = battery_titles.iter().map(folded).collect();
    let mut child = ui.new_child(UiBuilder::new().max_rect(rect));
    ScrollArea::vertical().id_salt(("soyuz.monitor.sensors", pane)).auto_shrink([false, false]).show(
        &mut child,
        |ui| {
            ui.add_space(4.0);
            let w = ui.available_width();
            let all = groups_folded.iter().chain(&batteries_folded).all(|x| *x);
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(tr!("monitor-gui-sensor-groups-n", count = groups.len()))
                        .font(font::semibold(12.5))
                        .color(p.text_primary),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if has_details {
                        let label = if !show_all && frame.hidden_sensors > 0 {
                            tr!("monitor-gui-all-sensors-n", count = frame.hidden_sensors)
                        } else {
                            tr!("monitor-gui-all-sensors").to_string()
                        };
                        if chip(ui, Some(ph::EYE), &label, show_all).clicked() {
                            c.cmd(MonitorCmd::ToggleAllSensors);
                        }
                    }
                    if filtering {
                        return;
                    }
                    let (glyph, label) = if all {
                        (ph::ARROWS_OUT_LINE_VERTICAL, tr!("monitor-gui-expand-all"))
                    } else {
                        (ph::ARROWS_IN_LINE_VERTICAL, tr!("monitor-gui-collapse-all"))
                    };
                    if chip(ui, Some(glyph), label, false).clicked() {
                        let ids = battery_titles.iter().chain(&group_titles).cloned().collect();
                        c.cmd(MonitorCmd::CollapseSensors(ids, !all));
                    }
                });
            });
            ui.add_space(6.0);
            if groups.is_empty() && batteries.is_empty() {
                ui.label(egui::RichText::new(tr!("monitor-gui-sensor-no-match")).color(p.text_tertiary));
                return;
            }
            // ---- batteries ----
            if !batteries.is_empty() {
                let (cols, cw) = grid_cols(w, font::grow(300.0), GAP);
                let h = font::grow(170.0);
                let open: Vec<f32> = battery_titles
                    .iter()
                    .zip(&batteries_folded)
                    .map(|(t, f)| super::fold_open(ui, ("soyuz.monitor.battery.fold", pane, t), *f))
                    .collect();
                let heights: Vec<f32> = open.iter().map(|t| FOLD_H + (h - FOLD_H) * t).collect();
                let (rects, total) = super::stack_columns(&heights, cols, cw, GAP);
                let (r, _) = ui.allocate_exact_size(vec2(w, total), Sense::hover());
                for (k, b) in batteries.iter().enumerate() {
                    let cr = rects[k].translate(r.min.to_vec2());
                    card(ui, &p, cr, Id::unique(("soyuz.monitor.battery", pane, k)), false);
                    let painter = ui.painter_at(cr);
                    let glyph = if b.charging { ph::BATTERY_CHARGING } else { ph::BATTERY_HIGH };
                    let title = &battery_titles[k];
                    let head = Id::unique(("soyuz.monitor.battery.head", pane, k));
                    if super::fold_header(ui, &p, cr, head, title, !batteries_folded[k]) && !filtering {
                        c.cmd(MonitorCmd::CollapseSensors(vec![title.clone()], !batteries_folded[k]));
                    }
                    let state = if b.charging {
                        tr!("monitor-gui-battery-charging")
                    } else if b.on_ac {
                        tr!("monitor-gui-battery-ac")
                    } else {
                        tr!("monitor-gui-battery-discharging")
                    };
                    if open[k] <= 0.0 {
                        let line = format!("{}  ·  {state}", labels::percent(b.percent));
                        let color = hue(&p, Hue::Power);
                        super::fold_row(&painter, &p, cr, glyph, color, title, &[], &line, font::grow(200.0), false);
                        continue;
                    }
                    let title_r = cr.with_max_x(cr.right() - 28.0);
                    let y = card_title(&painter, &p, title_r, glyph, hue(&p, Hue::Power), title);
                    super::big_number(
                        &painter,
                        &p,
                        pos2(cr.left() + 14.0, y),
                        &labels::percent(b.percent),
                        state,
                        cw - 28.0,
                    );
                    let bar = Rect::from_min_size(pos2(cr.left() + 14.0, y + font::grow(50.0)), vec2(cw - 28.0, 6.0));
                    let color = if b.percent < 15.0 && !b.charging { p.danger } else { hue(&p, Hue::Power) };
                    meter(&painter, &p, bar, b.percent / 100.0, color, &[]);
                    let fx = cr.left() + 14.0;
                    let fw = cw - 28.0;
                    let mut fy = bar.bottom() + 10.0;
                    fy = fact(
                        &painter,
                        &p,
                        fx,
                        fy,
                        fw,
                        tr!("monitor-gui-time-left"),
                        &b.seconds_left.map_or(dash.clone(), labels::uptime),
                    );
                    fy = fact(
                        &painter,
                        &p,
                        fx,
                        fy,
                        fw,
                        tr!("monitor-gui-power"),
                        &b.power_w.map_or(dash.clone(), |v| format!("{v:+.1} W")),
                    );
                    fy = fact(
                        &painter,
                        &p,
                        fx,
                        fy,
                        fw,
                        tr!("monitor-gui-health"),
                        &b.health_percent.map_or(dash.clone(), labels::percent),
                    );
                    fact(
                        &painter,
                        &p,
                        fx,
                        fy,
                        fw,
                        tr!("monitor-gui-cycles"),
                        &b.cycles.map_or(dash.clone(), |v| labels::count(u64::from(v))),
                    );
                }
            }
            // ---- sensor groups ----
            let (cols, cw) = grid_cols(w, font::grow(320.0), GAP);
            let row_h = font::grow(26.0);
            let open: Vec<f32> = group_titles
                .iter()
                .zip(&groups_folded)
                .map(|(t, f)| super::fold_open(ui, ("soyuz.monitor.sensor.fold", pane, t), *f))
                .collect();
            let heights: Vec<f32> = groups
                .iter()
                .zip(&open)
                .map(|((_, v), t)| FOLD_H + (font::grow(44.0) + v.len() as f32 * row_h + 8.0 - FOLD_H).max(0.0) * t)
                .collect();
            let (rects, total) = super::stack_columns(&heights, cols, cw, GAP);
            let (r, _) = ui.allocate_exact_size(vec2(w, total), Sense::hover());
            for (gi, (_, sensors)) in groups.iter().enumerate() {
                let cr = rects[gi].translate(r.min.to_vec2());
                if !ui.is_rect_visible(cr) {
                    continue;
                }
                card(ui, &p, cr, Id::unique(("soyuz.monitor.sensor.group", pane, gi)), false);
                let painter = ui.painter_at(cr);
                let kind = sensors.first().map_or(SensorKind::Temperature, |s| s.kind);
                let (glyph, color) = match kind {
                    SensorKind::Temperature => (ph::THERMOMETER, hue(&p, Hue::Temp)),
                    SensorKind::Fan => (ph::FAN, hue(&p, Hue::Cpu)),
                    SensorKind::Power => (ph::LIGHTNING, hue(&p, Hue::Power)),
                    SensorKind::Voltage | SensorKind::Current => (ph::PLUG, hue(&p, Hue::Neutral)),
                };
                let title = &group_titles[gi];
                let head = Id::unique(("soyuz.monitor.sensor.head", pane, gi));
                if super::fold_header(ui, &p, cr, head, title, !groups_folded[gi]) && !filtering {
                    c.cmd(MonitorCmd::CollapseSensors(vec![title.clone()], !groups_folded[gi]));
                }
                if open[gi] <= 0.0 {
                    // The highest reading of the group's first kind (its hottest sensor, its fastest fan).
                    let top = sensors.iter().filter(|s| s.kind == kind).max_by(|a, b| a.value.total_cmp(&b.value));
                    let line = top.map_or(String::new(), |s| {
                        let label = if s.label.is_empty() { s.id.as_str() } else { s.label.as_str() };
                        format!("{label}  {}", labels::sensor_value(s.kind, s.value, unit))
                    });
                    super::fold_row(&painter, &p, cr, glyph, color, title, &[], &line, font::grow(200.0), false);
                    continue;
                }
                let title_r = cr.with_max_x(cr.right() - 28.0);
                let mut y = card_title(&painter, &p, title_r, glyph, color, title) + 2.0;
                let fx = cr.left() + 14.0;
                let fw = cr.width() - 28.0;
                let fan_max = sensors
                    .iter()
                    .filter(|s| s.kind == SensorKind::Fan)
                    .map(|s| s.max.unwrap_or(s.value))
                    .fold(1.0f32, f32::max);
                let clip = ui.clip_rect();
                for s in sensors {
                    // A card can have a hundred rows: draw those on screen.
                    if y > clip.bottom() || y + row_h < clip.top() {
                        y += row_h;
                        continue;
                    }
                    let label = if s.label.is_empty() { s.id.as_str() } else { s.label.as_str() };
                    let lg =
                        crate::ui::widgets::trunc_galley(&painter, label, font::ui(11.5), p.text_secondary, fw * 0.4);
                    painter.galley(pos2(fx, y + 3.0), lg, p.text_secondary);
                    let mut value = labels::sensor_value(s.kind, s.value, unit);
                    if let Some(avg) = s.average {
                        let avg = labels::sensor_value(s.kind, avg, unit);
                        value = format!("{value} · {}", tr!("monitor-sensor-average", value = avg.as_str()));
                    }
                    let vg = painter.layout_no_wrap(value, font::numbers(11.5), p.text_primary);
                    let vw = vg.size().x;
                    painter.galley(pos2(fx + fw - vw, y + 3.0), vg, p.text_primary);
                    let bar_x = fx + fw * 0.42;
                    let bar_w = fw * 0.58 - (vw + 12.0).max(70.0);
                    if bar_w > 30.0 {
                        let bar = Rect::from_min_size(pos2(bar_x, y + 9.0), vec2(bar_w, 5.0));
                        match s.kind {
                            SensorKind::Temperature => {
                                let top = s.critical.or(s.max).map_or(105.0, |m| m.max(s.value + 5.0));
                                let frac = (s.value / top).clamp(0.0, 1.0);
                                let hot =
                                    s.critical.is_some_and(|c| s.value >= c) || s.max.is_some_and(|m| s.value >= m);
                                let col = if hot { p.danger } else { hue(&p, Hue::Temp) };
                                let mut marks = Vec::new();
                                if let Some(m) = s.max {
                                    marks.push((m / top, p.warning));
                                }
                                if let Some(cr_) = s.critical {
                                    marks.push((cr_ / top, p.danger));
                                }
                                meter(&painter, &p, bar, frac, col, &marks);
                                if hot {
                                    painter.text(
                                        pos2(bar.right() + 10.0, bar.center().y),
                                        Align2::LEFT_CENTER,
                                        ph::WARNING,
                                        crate::theme::icons::font(11.0),
                                        p.danger,
                                    );
                                }
                            }
                            SensorKind::Fan => meter(&painter, &p, bar, s.value / fan_max, hue(&p, Hue::Cpu), &[]),
                            SensorKind::Power => {
                                let top = s.max.unwrap_or(s.value.max(1.0) * 1.5);
                                meter(&painter, &p, bar, s.value / top, hue(&p, Hue::Power), &[]);
                            }
                            SensorKind::Voltage | SensorKind::Current => {}
                        }
                    }
                    y += row_h;
                }
                let _ = fmt;
            }
            ui.add_space(16.0);
        },
    );
}
