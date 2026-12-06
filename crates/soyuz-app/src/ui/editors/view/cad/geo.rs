//! Map additions to the Scene2D painter, drawn only for geographic scenes (GPX, KML / KMZ,
//! GeoJSON; [`Scene2D::geo`]): waypoint pins with their names, start / end markers of each
//! track, a metric scale bar, the elevation profile strip under the map (hovering it marks
//! the spot on the map) and the latitude / longitude readout of the status line. DXF
//! drawings never reach this module.

use egui::epaint::Mesh;
use egui::{Align2, Color32, CornerRadius, Id, Pos2, Rect, Sense, Stroke, Ui, pos2, vec2};

use super::{Cam, colors};
use crate::editors::view::cad::CadView;
use crate::formats::scene2d::Scene2D;
use crate::formats::scene2d::geo::{self, GeoInfo, GeoTrack};
use crate::theme::Palette;
use crate::theme::font;
use crate::theme::tokens::space;

/// Height of the elevation profile strip.
pub(super) const PROFILE_H: f32 = 118.0;
/// Most waypoint names drawn in one frame.
const MAX_LABELS: usize = 300;
/// Most start / end marker pairs drawn.
const MAX_ENDS: usize = 500;
/// Most waypoint pins drawn.
const MAX_PINS: usize = 20_000;

/// The scene has a track with elevations (the profile strip is shown).
pub(super) fn has_profile(model: &Scene2D) -> bool {
    model.geo.as_ref().is_some_and(|g| !g.profiled().is_empty())
}

/// The largest 1 / 2 / 5 × 10ⁿ not above `v`.
fn nice_down(v: f64) -> f64 {
    if !(v.is_finite() && v > 0.0) {
        return 1.0;
    }
    let p = 10f64.powf(v.log10().floor());
    [5.0, 2.0, 1.0].into_iter().map(|m| m * p).find(|&n| n <= v).unwrap_or(p)
}

/// Pins, track ends, the hovered profile point and the scale bar over the map.
pub(super) fn overlay(ui: &Ui, canvas: Rect, model: &Scene2D, g: &GeoInfo, view: &CadView, cam: &Cam, p: &Palette) {
    let painter = ui.painter_at(canvas);
    let (bg, ink) = colors(view, p);
    let shown = |layer: u32| model.layer_shown(layer, &view.toggled_layers);
    // Track ends: the start a dot in the success colour, the end a square "finish" mark in
    // the danger colour (pins are round, so the two never look alike).
    for t in g.tracks.iter().filter(|t| shown(t.layer)).take(MAX_ENDS) {
        let e = cam.to_screen(t.end);
        if canvas.expand(8.0).contains(e) {
            let r = Rect::from_center_size(e, vec2(10.0, 10.0));
            painter.rect(r, CornerRadius::same(2), p.danger, Stroke::new(2.0, bg), egui::StrokeKind::Outside);
            painter.rect_filled(Rect::from_center_size(e, vec2(3.0, 3.0)), CornerRadius::ZERO, bg);
        }
        let s = cam.to_screen(t.start);
        if canvas.expand(8.0).contains(s) {
            painter.circle(s, 5.5, p.success, Stroke::new(2.0, bg));
        }
    }
    // Waypoints: a pin and (while not crowded) the name.
    let pin = Color32::from_rgb(geo::WAYPOINT_COLOR[0], geo::WAYPOINT_COLOR[1], geo::WAYPOINT_COLOR[2]);
    let mut labels = 0;
    let visible: Vec<(Pos2, &str)> = g
        .waypoints
        .iter()
        .filter(|w| shown(w.layer))
        .map(|w| (cam.to_screen(w.at), w.name.as_str()))
        .filter(|(s, _)| canvas.expand(8.0).contains(*s))
        .take(MAX_PINS)
        .collect();
    let crowded = visible.len() > MAX_LABELS;
    for (s, name) in &visible {
        painter.circle(*s, 4.5, pin, Stroke::new(1.5, bg));
        if crowded || name.is_empty() || labels >= MAX_LABELS {
            continue;
        }
        let galley = painter.layout_no_wrap(name.to_string(), font::ui(11.5), ink);
        let at = pos2(s.x + 8.0, s.y - galley.size().y / 2.0);
        let back = Rect::from_min_size(at, galley.size()).expand2(vec2(4.0, 1.0));
        painter.rect_filled(back, CornerRadius::same(3), bg.gamma_multiply(0.8));
        painter.galley(at, galley, ink);
        labels += 1;
    }
    if let Some(at) = view.profile_hover {
        let s = cam.to_screen(at);
        painter.circle_filled(s, 4.0, p.accent);
        painter.circle_stroke(s, 8.0, Stroke::new(2.0, p.accent));
    }
    scale_bar(&painter, canvas, cam, p, ink);
}

/// A metric scale bar in the canvas's lower left corner (true at the map's centre latitude).
fn scale_bar(painter: &egui::Painter, canvas: Rect, cam: &Cam, p: &Palette, ink: Color32) {
    if canvas.width() < 160.0 || canvas.height() < 80.0 || !(cam.scale.is_finite() && cam.scale > 0.0) {
        return;
    }
    let metres = nice_down(110.0 / cam.scale);
    let len = (metres * cam.scale) as f32;
    let x0 = canvas.left() + space::LG + 4.0;
    let y = canvas.bottom() - space::LG - 2.0;
    let label = painter.layout_no_wrap(geo::fmt_distance(metres), font::numbers(11.0), ink);
    let back = Rect::from_min_max(
        pos2(x0 - space::MD, y - label.size().y - 8.0),
        pos2(x0 + len.max(label.size().x) + space::MD, y + 5.0),
    );
    painter.rect_filled(back, CornerRadius::same(4), p.bg_surface1.gamma_multiply(0.88));
    let st = Stroke::new(1.5, ink);
    painter.hline(x0..=x0 + len, y, st);
    for x in [x0, x0 + len] {
        painter.vline(x, (y - 5.0)..=y, st);
    }
    painter.vline(x0 + len / 2.0, (y - 3.0)..=y, st);
    painter.galley(pos2(x0, y - label.size().y - 5.0), label, ink);
}

/// The elevation profile of the selected track (`[` / `]` switch tracks).
pub(super) fn profile(ui: &mut Ui, r: Rect, view: &mut CadView, g: &GeoInfo, id: Id, p: &Palette) {
    let tracks = g.profiled();
    let Some(&t) = tracks.get(view.track.min(tracks.len().saturating_sub(1))) else {
        view.profile_hover = None;
        return;
    };
    let painter = ui.painter_at(r);
    painter.rect_filled(r, CornerRadius::ZERO, p.bg_surface1);
    painter.hline(r.x_range(), r.top(), Stroke::new(1.0, p.border_subtle));
    // Header: name, summary, which track of how many.
    let head_y = r.top() + space::MD + 7.0;
    let name = painter.layout_no_wrap(t.name.clone(), font::semibold(12.5), p.text_primary);
    let name_w = name.size().x.min(r.width() * 0.4);
    painter.galley(pos2(r.left() + space::LG, head_y - name.size().y / 2.0), name, p.text_primary);
    painter.text(
        pos2(r.left() + space::LG + name_w + space::MD, head_y),
        Align2::LEFT_CENTER,
        geo::summary(&t.stats),
        font::ui(11.5),
        p.text_secondary,
    );
    if tracks.len() > 1 {
        let pick = tr!(
            "viewer-geo-profile-pick",
            index = view.track.min(tracks.len() - 1) as u64 + 1,
            count = tracks.len() as u64
        );
        painter.text(pos2(r.right() - space::LG, head_y), Align2::RIGHT_CENTER, pick, font::ui(11.5), p.text_tertiary);
    }
    let plot = Rect::from_min_max(pos2(r.left() + 52.0, head_y + 12.0), pos2(r.right() - space::LG, r.bottom() - 20.0));
    if plot.width() < 40.0 || plot.height() < 20.0 {
        return;
    }
    let resp = ui.interact(plot, id.with("geo.profile"), Sense::hover());
    crate::ui::a11y::container(
        ui.ctx(),
        resp.id,
        egui::accesskit::Role::Image,
        &tr!("viewer-geo-profile", name = t.name.as_str()),
    );
    draw_profile(&painter, plot, t, p);
    view.profile_hover = None;
    if let Some(h) = resp.hover_pos() {
        hover(&painter, plot, t, h, view, p);
    }
}

/// Elevation range of the plot: the track's, padded, at least 20 m tall.
fn ele_range(t: &GeoTrack) -> (f64, f64) {
    let (mut lo, mut hi) =
        t.profile.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), q| (a.min(q.ele), b.max(q.ele)));
    if hi - lo < 20.0 {
        let mid = (hi + lo) / 2.0;
        (lo, hi) = (mid - 10.0, mid + 10.0);
    }
    let pad = (hi - lo) * 0.08;
    (lo - pad, hi + pad)
}

fn draw_profile(painter: &egui::Painter, plot: Rect, t: &GeoTrack, p: &Palette) {
    let total = t.profile.last().map_or(0.0, |q| q.d).max(1e-9);
    let (lo, hi) = ele_range(t);
    let x = |d: f64| plot.left() + (d / total) as f32 * plot.width();
    let y = |e: f64| plot.bottom() - ((e - lo) / (hi - lo)) as f32 * plot.height();
    // Grid: bottom, middle, top elevations; start, middle, end distances.
    let grid = Stroke::new(1.0, p.border_subtle);
    for k in 0..3 {
        let e = lo + (hi - lo) * (0.08 / 1.16 + k as f64 * 0.5 / 1.16);
        let yy = y(e);
        painter.hline(plot.x_range(), yy, grid);
        painter.text(
            pos2(plot.left() - space::SM, yy),
            Align2::RIGHT_CENTER,
            geo::fmt_ele(e),
            font::numbers(10.5),
            p.text_tertiary,
        );
    }
    for (k, align) in [(0.0, Align2::LEFT_TOP), (0.5, Align2::CENTER_TOP), (1.0, Align2::RIGHT_TOP)] {
        painter.text(
            pos2(plot.left() + plot.width() * k as f32, plot.bottom() + 4.0),
            align,
            geo::fmt_distance(total * k),
            font::numbers(10.5),
            p.text_tertiary,
        );
    }
    // Thin out to about two samples per point of width.
    let cols = (plot.width() as usize * 2).max(2);
    let stride = t.profile.len().div_ceil(cols).max(1);
    let mut pts: Vec<Pos2> = t.profile.iter().step_by(stride).map(|q| pos2(x(q.d), y(q.ele))).collect();
    if let Some(last) = t.profile.last()
        && t.profile.len() > 1
        && !(t.profile.len() - 1).is_multiple_of(stride)
    {
        pts.push(pos2(x(last.d), y(last.ele)));
    }
    let fill = p.accent.gamma_multiply(0.2);
    let mut mesh = Mesh::default();
    for w in pts.windows(2) {
        let base = mesh.vertices.len() as u32;
        mesh.colored_vertex(w[0], fill);
        mesh.colored_vertex(w[1], fill);
        mesh.colored_vertex(pos2(w[1].x, plot.bottom()), fill);
        mesh.colored_vertex(pos2(w[0].x, plot.bottom()), fill);
        mesh.add_triangle(base, base + 1, base + 2);
        mesh.add_triangle(base, base + 2, base + 3);
    }
    painter.add(egui::Shape::mesh(mesh));
    painter.add(egui::Shape::line(pts, Stroke::new(1.75, p.accent)));
}

/// The pointer over the profile: a cursor line, the figures, and the spot for the map.
fn hover(painter: &egui::Painter, plot: Rect, t: &GeoTrack, h: Pos2, view: &mut CadView, p: &Palette) {
    let total = t.profile.last().map_or(0.0, |q| q.d).max(1e-9);
    let d = ((h.x - plot.left()) / plot.width()).clamp(0.0, 1.0) as f64 * total;
    let i = t.profile.partition_point(|q| q.d < d).min(t.profile.len() - 1);
    let q = if i > 0 && (d - t.profile[i - 1].d) < (t.profile[i].d - d) { t.profile[i - 1] } else { t.profile[i] };
    let (lo, hi) = ele_range(t);
    let sx = plot.left() + (q.d / total) as f32 * plot.width();
    let sy = plot.bottom() - ((q.ele - lo) / (hi - lo)) as f32 * plot.height();
    painter.vline(sx, plot.y_range(), Stroke::new(1.0, p.text_tertiary));
    painter.circle(pos2(sx, sy), 4.0, p.accent, Stroke::new(1.5, p.bg_surface1));
    let label = format!("{} · {}", geo::fmt_distance(q.d), geo::fmt_ele(q.ele));
    let g = painter.layout_no_wrap(label, font::numbers(11.0), p.text_primary);
    let right = sx + 8.0 + g.size().x < plot.right();
    let at = if right { pos2(sx + 8.0, plot.top()) } else { pos2(sx - 8.0 - g.size().x, plot.top()) };
    painter.rect_filled(
        Rect::from_min_size(at, g.size()).expand2(vec2(4.0, 2.0)),
        CornerRadius::same(3),
        p.bg_surface2,
    );
    painter.galley(at, g, p.text_primary);
    view.profile_hover = Some(q.at);
}

/// The status line's extent: `2.31 km × 1.05 km`.
pub(super) fn extent_text(model: &Scene2D) -> Option<String> {
    let [lo, hi] = model.bounds?;
    Some(format!("{} × {}", geo::fmt_distance(hi[0] - lo[0]), geo::fmt_distance(hi[1] - lo[1])))
}

/// The status line's pointer readout: `41.01234° N, 28.97654° E`.
pub(super) fn cursor_text(g: &GeoInfo, at: [f64; 2]) -> String {
    let (lat, lon) = g.unproject(at);
    geo::fmt_latlon(lat, lon)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scale_bar_lengths_are_round() {
        assert_eq!(nice_down(130.0), 100.0);
        assert_eq!(nice_down(260.0), 200.0);
        assert_eq!(nice_down(4999.0), 2000.0);
        assert_eq!(nice_down(5000.0), 5000.0);
        assert_eq!(nice_down(0.7), 0.5);
        assert_eq!(nice_down(f64::NAN), 1.0);
    }

    #[test]
    fn profile_range_has_room() {
        let flat = GeoTrack {
            profile: vec![
                geo::ProfilePoint { d: 0.0, ele: 100.0, at: [0.0; 2] },
                geo::ProfilePoint { d: 10.0, ele: 100.0, at: [0.0; 2] },
            ],
            ..Default::default()
        };
        let (lo, hi) = ele_range(&flat);
        assert!(lo < 90.0 && hi > 110.0);
    }
}
