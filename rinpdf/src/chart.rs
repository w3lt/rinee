//! A data chart, laid out once and drawn twice, as vectors in a PDF page
//! and as SVG for the editor, from the same paths and text.
//!
//! Values are `f64`s, any finite one, from the largest to the smallest
//! subnormal: the axis is worked out on values scaled to a few units, and
//! nothing it draws is ever a product of two values, so no length
//! overflows or is not a number.

use crate::doc::{Chart, Curve, Length, Mark, Plot, Points};
use crate::font::{Font, Fonts};

/// How high a chart is for its width, unless it is given both.
const ASPECT: f32 = 0.6;
/// Chart text is this much of the body text's size.
const TEXT: f32 = 0.8;
/// How many steps the y axis aims for.
const STEPS: f64 = 5.0;

/// The colors series and slices take in turn, before generated ones. They
/// read on a white page and on the editor's dark theme alike: each is far
/// enough from its neighbors with any color vision, and has 3:1 contrast on
/// both.
const PALETTE: [[u8; 3]; 8] = [
    [0x2a, 0x7f, 0xe0],
    [0xe8, 0x69, 0x2a],
    [0x00, 0xa8, 0x88],
    [0xc4, 0x86, 0x00],
    [0xe2, 0x63, 0x9b],
    [0x1e, 0x9a, 0x33],
    [0x7b, 0x62, 0xe8],
    [0xe5, 0x48, 0x4d],
];

/// The `n`th color of the sequence, from 0: the palette's, then colors
/// a golden angle apart in hue, in turn at three lightnesses; all opaque.
pub(crate) fn color(n: usize) -> [u8; 4] {
    if let Some(&[r, g, b]) = PALETTE.get(n) {
        return [r, g, b, 255];
    }
    let i = n - PALETTE.len();
    // Exact in f64 for any count a chart can have.
    let hue = (15.0 + i as f64 * 137.507_764).rem_euclid(360.0);
    let light = [0.45, 0.58, 0.36][i % 3];
    let [r, g, b] = hsl(hue, 0.65, light);
    [r, g, b, 255]
}

fn hsl(hue: f64, s: f64, l: f64) -> [u8; 3] {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let h = hue / 60.0;
    let x = c * (1.0 - (h.rem_euclid(2.0) - 1.0).abs());
    let (r, g, b) = match h as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c / 2.0;
    [r, g, b].map(|v| ((v + m) * 255.0).round().clamp(0.0, 255.0) as u8)
}

/// What a part of the chart is drawn in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Ink {
    /// The text's color: black on the page, the editor's text color in it.
    Text,
    /// Faint lines behind the marks.
    Grid,
    /// Red, green, blue and opacity.
    Color([u8; 4]),
}

/// A piece of a path, in points, down from the drawing's top left.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Seg {
    Move(f32, f32),
    Line(f32, f32),
    /// A cubic Bézier curve: two control points, then where it ends.
    Curve([f32; 6]),
    Close,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Item {
    Fill(Vec<Seg>, Ink),
    /// A path's line, so many points wide, with round joins and ends.
    Stroke(Vec<Seg>, f32, Ink),
    /// Text in the text's color, starting at `x` on its baseline at `y`,
    /// in the body font; turned to read upwards if `up`.
    Text {
        x: f32,
        y: f32,
        size: f32,
        text: String,
        up: bool,
    },
}

/// A chart laid out: its size, in points, and what it draws, in order.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Drawing {
    pub width: f32,
    pub height: f32,
    pub items: Vec<Item>,
}

/// The size, in points, `chart` takes in a page `page` points large with
/// text `body` points high: its own, or the column's width and 3/5 of it,
/// no wider than the column, no higher than a page's text.
fn size(chart: &Chart, page: (f32, f32), body: f32) -> (f32, f32) {
    let column = f64::from(page.0 - 2.0 * crate::layout::MARGIN_X).max(0.0);
    let length = |l: Option<Length>| {
        let l = match l? {
            Length::Points(p) => f64::from(p),
            Length::Percent(p) => f64::from(p) / 100.0 * column,
        };
        (l.is_finite() && l > 0.0).then_some(l)
    };
    let ratio = f64::from(ASPECT);
    let (w, h) = match (length(chart.width), length(chart.height)) {
        (Some(w), Some(h)) => (w, h),
        (Some(w), None) => (w, w * ratio),
        (None, Some(h)) => (h / ratio, h),
        (None, None) => (column, column * ratio),
    };
    let room = f64::from(crate::layout::room(page, body)).max(0.0);
    let scale = (column / w).min(room / h).min(1.0);
    ((w * scale) as f32, (h * scale) as f32)
}

/// `chart` laid out for a page `page` points large, its text in the body
/// font of `fonts`, `body` points high: at its [`size`], and taller where
/// its legend needs more than half of that, the plot keeping the half;
/// then smaller, text and all, if that is taller than a page holds.
pub(crate) fn draw(fonts: &Fonts, chart: &Chart, page: (f32, f32), body: f32) -> Drawing {
    let (w, h) = size(chart, page, body);
    let measure = Drawer { fonts, t: body * TEXT, width: w, height: h, items: Vec::new() };
    let tall = h.max(h / 2.0 + measure.legend_height(legend_entries(&chart.plot)));
    let scale = (crate::layout::room(page, body).max(0.0) / tall).min(1.0);
    lay_out(fonts, &chart.plot, w * scale, tall * scale, body * scale)
}

/// The colors of series that have colors of their `own` or not: the nth
/// without one takes the nth color.
fn series_colors(own: impl Iterator<Item = Option<[u8; 4]>>) -> Vec<[u8; 4]> {
    let mut next = 0;
    own.map(|c| {
        c.unwrap_or_else(|| {
            next += 1;
            color(next - 1)
        })
    })
    .collect()
}

/// What the legend of `plot` lists: every series of two or more, or a
/// pie's every category.
fn legend_entries(plot: &Plot) -> Vec<(Key, &str)> {
    match plot {
        Plot::Cartesian { series, .. } if series.len() >= 2 => {
            let colors = series_colors(series.iter().map(|s| s.color));
            let swatch = |mark| if mark == Mark::Bar { Swatch::Square } else { Swatch::Stroke };
            series.iter().zip(colors).map(|(s, c)| ((swatch(s.mark), c), s.label.as_str())).collect()
        }
        Plot::Pie { categories, .. } => {
            categories.iter().enumerate().map(|(i, name)| ((Swatch::Square, color(i)), name.as_str())).collect()
        }
        Plot::Functions { curves, .. } if curves.len() >= 2 => {
            curves.iter().enumerate().map(|(i, c)| ((Swatch::Stroke, color(i)), c.label.as_str())).collect()
        }
        Plot::Scatter { series, .. } if series.len() >= 2 => {
            let colors = series_colors(series.iter().map(|s| s.color));
            series.iter().zip(colors).map(|(s, c)| ((Swatch::Dot, c), s.label.as_str())).collect()
        }
        Plot::Cartesian { .. } | Plot::Functions { .. } | Plot::Scatter { .. } => Vec::new(),
    }
}

/// `plot` laid out in `width` by `height` points, its text in the body
/// font of `fonts`, `body` points high.
fn lay_out(fonts: &Fonts, plot: &Plot, width: f32, height: f32, body: f32) -> Drawing {
    let mut d = Drawer { fonts, t: body * TEXT, width, height, items: Vec::new() };
    let legend = legend_entries(plot);
    match plot {
        Plot::Cartesian { categories, series, xlabel, ylabel } => {
            d.cartesian(categories, series, xlabel.as_deref(), ylabel.as_deref(), legend);
        }
        Plot::Pie { values, .. } => d.pie(values, legend),
        Plot::Functions { x, y, .. } if !wide_enough(*x) || !wide_enough(*y) => {}
        Plot::Functions { x, y, fit_y, curves, xlabel, ylabel } => {
            let y = if *fit_y { Axis::rounded(y.0, y.1) } else { Axis::exact(y.0, y.1) };
            d.functions(Axis::exact(x.0, x.1), y, curves, xlabel.as_deref(), ylabel.as_deref(), legend);
        }
        Plot::Scatter { series, xlabel, ylabel } => {
            // The points drawn: those finite in both coordinates.
            let points =
                || series.iter().flat_map(|s| s.points.iter().copied()).filter(|p| p.0.is_finite() && p.1.is_finite());
            let (x, y) = (Axis::fitted(points().map(|p| p.0)), Axis::fitted(points().map(|p| p.1)));
            d.numeric(x, y, xlabel.as_deref(), ylabel.as_deref(), legend, |d, frame| d.dots(x, y, series, frame));
        }
    }
    Drawing { width, height, items: d.items }
}

/// How wide `text` is in the body font of `fonts`, `size` points high, set
/// as a PDF sets it: in runs, each in the font that has its characters.
pub(crate) fn text_width(fonts: &Fonts, text: &str, size: f32) -> f32 {
    fonts.segments(Font::Regular, text).into_iter().map(|(t, f)| fonts.width(f, t, size)).sum()
}

/// The radius of a dot, in points: a scatter's point, or a line's or a
/// curve's point drawn alone.
const DOT: f32 = 2.0;

/// The space between a legend's entries in a row, in text heights.
const LEGEND_APART: f32 = 1.2;

struct Drawer<'f> {
    fonts: &'f Fonts,
    /// The size of the chart's text.
    t: f32,
    width: f32,
    height: f32,
    items: Vec<Item>,
}

/// Where a plot over numeric axes is drawn: its top left corner and its
/// size, in points.
#[derive(Clone, Copy)]
struct Frame {
    left: f32,
    top: f32,
    width: f32,
    height: f32,
}

impl Frame {
    /// Where point `p`, in plot sizes, is drawn.
    fn at(&self, (fx, fy): Point) -> (f32, f32) {
        (self.left + self.width * fx as f32, self.top + self.height * (1.0 - fy as f32))
    }
}

/// What a legend entry shows of its series: a bar's or a slice's square,
/// a line's stroke, or a point's dot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Swatch {
    Square,
    Stroke,
    Dot,
}

/// A legend entry's mark, in its color.
type Key = (Swatch, [u8; 4]);

/// A legend entry as set: its key, its label cut to fit, and its width.
type Entry = (Key, String, f32);

impl Drawer<'_> {
    fn pad(&self) -> f32 {
        0.5 * self.t
    }

    fn line_height(&self) -> f32 {
        1.25 * self.t
    }

    fn cartesian(
        &mut self,
        categories: &[String],
        series: &[crate::doc::Series],
        xlabel: Option<&str>,
        ylabel: Option<&str>,
        legend: Vec<(Key, &str)>,
    ) {
        let (t, pad, lh) = (self.t, self.pad(), self.line_height());
        let colors = series_colors(series.iter().map(|s| s.color));
        let legend_height = self.legend(legend);
        let axis = Axis::new(series.iter().flat_map(|s| s.values.iter().flatten().copied()));
        let ticks: Vec<(f64, String)> = axis.ticks().collect();
        let tick_width = ticks.iter().map(|(_, s)| self.width_of(s)).fold(0.0, f32::max);
        let left = pad + if ylabel.is_some() { lh } else { 0.0 } + tick_width + 0.4 * t;
        let right = self.width - pad;
        let top = pad + 0.5 * t;
        // Under the plot, a gap, the categories' names and the x axis' title.
        let gap = 0.3 * t;
        let bottom = self.height - pad - legend_height - if xlabel.is_some() { lh } else { 0.0 } - lh - gap;
        let (plot_w, plot_h) = ((right - left).max(0.0), (bottom - top).max(0.0));
        let y = |fraction: f64| top + plot_h * (1.0 - fraction as f32);
        for (at, label) in &ticks {
            let ty = y(*at);
            self.items.push(Item::Stroke(vec![Seg::Move(left, ty), Seg::Line(left + plot_w, ty)], 0.5, Ink::Grid));
            let x = left - 0.4 * t - self.width_of(label);
            self.text(x, ty + 0.35 * t, label, false);
        }
        let n = categories.len();
        let slot = if n == 0 { 0.0 } else { plot_w / n as f32 };
        let zero = y(axis.at(0.0));
        // Bars stand side by side in 4/5 of their slot, a little apart.
        let bars: Vec<usize> = (0..series.len()).filter(|&i| series[i].mark == Mark::Bar).collect();
        let bar = if bars.is_empty() { 0.0 } else { slot * 0.8 / bars.len() as f32 };
        let inset = (bar * 0.1).min(0.5);
        for (j, &i) in bars.iter().enumerate() {
            for (k, v) in series[i].values.iter().enumerate().take(n) {
                let Some(v) = v else { continue };
                let x = left + k as f32 * slot + slot * 0.1 + j as f32 * bar + inset;
                let vy = y(axis.at(*v));
                let (y0, y1) = (vy.min(zero), vy.max(zero));
                self.items.push(Item::Fill(rect(x, y0, bar - 2.0 * inset, y1 - y0), Ink::Color(colors[i])));
            }
        }
        for (i, s) in series.iter().enumerate().filter(|(_, s)| s.mark == Mark::Line) {
            let points: Vec<Option<(f32, f32)>> = s
                .values
                .iter()
                .take(n)
                .enumerate()
                .map(|(k, v)| v.map(|v| (left + (k as f32 + 0.5) * slot, y(axis.at(v)))))
                .collect();
            // A line breaks where a value is missing; a point alone is a dot.
            for run in points.split(Option::is_none).filter(|r| !r.is_empty()) {
                let run: Vec<(f32, f32)> = run.iter().flatten().copied().collect();
                if let [(x, y)] = run[..] {
                    self.items.push(Item::Fill(circle(x, y, DOT), Ink::Color(colors[i])));
                } else {
                    let mut path = vec![Seg::Move(run[0].0, run[0].1)];
                    path.extend(run[1..].iter().map(|&(x, y)| Seg::Line(x, y)));
                    self.items.push(Item::Stroke(path, 1.5, Ink::Color(colors[i])));
                }
            }
        }
        self.items.push(Item::Stroke(vec![Seg::Move(left, zero), Seg::Line(left + plot_w, zero)], 0.75, Ink::Text));
        self.categories(categories, left, slot, bottom + gap + t);
        if let Some(label) = xlabel {
            self.centered(label, left + plot_w / 2.0, bottom + gap + lh + t);
        }
        if let Some(label) = ylabel {
            let label = self.fit(label, plot_h);
            let w = self.width_of(&label);
            self.text(pad + t, top + plot_h / 2.0 + w / 2.0, &label, true);
        }
    }

    /// Curves over the axes `x` and `y`, each cut off at the plot's edges.
    fn functions(
        &mut self,
        x: Axis,
        y: Axis,
        curves: &[Curve],
        xlabel: Option<&str>,
        ylabel: Option<&str>,
        legend: Vec<(Key, &str)>,
    ) {
        self.numeric(x, y, xlabel, ylabel, legend, |d, frame| {
            for (i, curve) in curves.iter().enumerate() {
                let ink = Ink::Color(color(i));
                for run in &curve.runs {
                    let points: Vec<Point> = run.iter().map(|&(vx, vy)| (x.at(vx), y.at(vy))).map(finite).collect();
                    if let [p] = points[..] {
                        if inside_box(p) {
                            let (px, py) = frame.at(p);
                            d.items.push(Item::Fill(circle(px, py, DOT), ink));
                        }
                        continue;
                    }
                    for piece in clip(&points) {
                        let mut path = vec![{
                            let (px, py) = frame.at(piece[0]);
                            Seg::Move(px, py)
                        }];
                        path.extend(piece[1..].iter().map(|&p| frame.at(p)).map(|(px, py)| Seg::Line(px, py)));
                        d.items.push(Item::Stroke(path, 1.5, ink));
                    }
                }
            }
        });
    }

    /// A dot at each finite point of each of `series`, over the axes `x`
    /// and `y`, in its color.
    fn dots(&mut self, x: Axis, y: Axis, series: &[Points], frame: Frame) {
        let colors = series_colors(series.iter().map(|s| s.color));
        for (s, c) in series.iter().zip(colors) {
            for &(vx, vy) in s.points.iter().filter(|(vx, vy)| vx.is_finite() && vy.is_finite()) {
                let (px, py) = frame.at(finite((x.at(vx), y.at(vy))));
                self.items.push(Item::Fill(circle(px, py, DOT), Ink::Color(c)));
            }
        }
    }

    /// A plot over the numeric axes `x` and `y`: gridlines and numbers at
    /// each's ticks, what `marks` draws in the plot's frame, then the axes
    /// along the plot's bottom and left, and their titles.
    fn numeric(
        &mut self,
        x: Axis,
        y: Axis,
        xlabel: Option<&str>,
        ylabel: Option<&str>,
        legend: Vec<(Key, &str)>,
        marks: impl FnOnce(&mut Self, Frame),
    ) {
        let (t, pad, lh) = (self.t, self.pad(), self.line_height());
        let legend_height = self.legend(legend);
        let (x_ticks, y_ticks): (Vec<_>, Vec<_>) = (x.ticks().collect(), y.ticks().collect());
        let tick_width = y_ticks.iter().map(|(_, s)| self.width_of(s)).fold(0.0, f32::max);
        let left = pad + if ylabel.is_some() { lh } else { 0.0 } + tick_width + 0.4 * t;
        let top = pad + 0.5 * t;
        let gap = 0.3 * t;
        // In too little room, the plot is a line or a point: its gridlines
        // and axes in the same box as its marks.
        let right = (self.width - pad).max(left);
        let bottom = (self.height - pad - legend_height - if xlabel.is_some() { lh } else { 0.0 } - lh - gap).max(top);
        let frame = Frame { left, top, width: right - left, height: bottom - top };
        for (at, label) in &y_ticks {
            let (_, ty) = frame.at((0.0, *at));
            self.items.push(Item::Stroke(vec![Seg::Move(left, ty), Seg::Line(right, ty)], 0.5, Ink::Grid));
            self.text(left - 0.4 * t - self.width_of(label), ty + 0.35 * t, label, false);
        }
        // Numbers too close for their width are written every so many ticks.
        let (widest, apart_min) = (x_ticks.iter().map(|(_, s)| self.width_of(s)).fold(0.0, f32::max), 0.6 * t);
        let apart = if x_ticks.len() >= 2 { frame.width * (x_ticks[1].0 - x_ticks[0].0) as f32 } else { frame.width };
        let every =
            if apart > 0.0 { ((widest + apart_min) / apart).ceil().clamp(1.0, 1e9) as usize } else { usize::MAX };
        // Where the next number may start: past the last one written.
        let mut free = f32::NEG_INFINITY;
        for (k, (at, label)) in x_ticks.iter().enumerate() {
            let (tx, _) = frame.at((*at, 0.0));
            self.items.push(Item::Stroke(vec![Seg::Move(tx, top), Seg::Line(tx, bottom)], 0.5, Ink::Grid));
            // Centered on its tick, moved in from the chart's edge, unless
            // that puts it over the one before.
            let w = self.width_of(label);
            let from = (tx - w / 2.0).min(self.width - pad - w).max(pad);
            if k % every == 0 && from >= free {
                self.text(from, bottom + gap + t, label, false);
                free = from + w + apart_min;
            }
        }
        marks(self, frame);
        let axes = vec![Seg::Move(left, top), Seg::Line(left, bottom), Seg::Line(right, bottom)];
        self.items.push(Item::Stroke(axes, 0.75, Ink::Text));
        if let Some(label) = xlabel {
            self.centered(label, left + frame.width / 2.0, bottom + gap + lh + t);
        }
        if let Some(label) = ylabel {
            let label = self.fit(label, frame.height);
            let w = self.width_of(&label);
            self.text(pad + t, top + frame.height / 2.0 + w / 2.0, &label, true);
        }
    }

    /// The categories' names under their slots, `slot` wide from `left`,
    /// on the baseline at `y`. If the widest doesn't fit its slot, only
    /// every so many is written, each in its share of the slots around its
    /// own, within the chart: centered under its slot where that leaves it
    /// in the chart, and cut short if too wide for it.
    fn categories(&mut self, categories: &[String], left: f32, slot: f32, y: f32) {
        if slot <= 0.0 {
            return;
        }
        let gap = 0.6 * self.t;
        let widest = categories.iter().map(|c| self.width_of(c)).fold(0.0, f32::max);
        let every = ((widest + gap) / slot).ceil().max(1.0);
        // As many slots as a float can count; past that, only the first.
        let every = if every < 1e9 { every as usize } else { usize::MAX };
        let pad = self.pad();
        let share = every.min(categories.len()) as f32 * slot - gap;
        for (k, name) in categories.iter().enumerate().step_by(every) {
            let x = left + (k as f32 + 0.5) * slot;
            let (from, to) = ((x - share / 2.0).max(pad), (x + share / 2.0).min(self.width - pad));
            let name = self.fit(name, (to - from).max(0.0));
            let w = self.width_of(&name);
            self.text((x - w / 2.0).min(to - w).max(from), y, &name, false);
        }
    }

    fn pie(&mut self, values: &[f64], legend: Vec<(Key, &str)>) {
        let pad = self.pad();
        let legend_height = self.legend(legend);
        let area = (self.height - 2.0 * pad - legend_height).max(0.0);
        let r = ((self.width - 2.0 * pad).min(area) / 2.0).max(0.0);
        let (cx, cy) = (self.width / 2.0, pad + area / 2.0);
        // Shares of the largest value first, so that no sum overflows.
        let largest = values.iter().copied().fold(0.0, f64::max);
        if largest <= 0.0 || !largest.is_finite() {
            return;
        }
        let total: f64 = values.iter().map(|v| v / largest).sum();
        let mut start = 0.0_f64;
        for (i, v) in values.iter().enumerate() {
            let share = v / largest / total;
            if share.is_nan() || share <= 0.0 {
                continue;
            }
            let end = (start + share).min(1.0);
            let path = if share >= 1.0 { circle(cx, cy, r) } else { slice(cx, cy, r, start, end) };
            self.items.push(Item::Fill(path, Ink::Color(color(i))));
            start = end;
        }
    }

    /// A legend's entries, each with its label cut to fit and its width,
    /// in rows as wide as the chart has room for.
    fn legend_rows(&self, entries: Vec<(Key, &str)>) -> (Vec<Entry>, Vec<Vec<usize>>) {
        let t = self.t;
        let room = self.width - 2.0 * self.pad();
        let key = 0.8 * t;
        let entries: Vec<Entry> = entries
            .into_iter()
            .map(|(k, label)| {
                let label = self.fit(label, room - key - 0.4 * t);
                let w = key + 0.4 * t + self.width_of(&label);
                (k, label, w)
            })
            .collect();
        let mut rows: Vec<Vec<usize>> = Vec::new();
        let mut used = 0.0;
        for (i, (_, _, w)) in entries.iter().enumerate() {
            match rows.last_mut() {
                Some(row) if used + LEGEND_APART * t + w <= room => {
                    row.push(i);
                    used += LEGEND_APART * t + w;
                }
                _ => {
                    rows.push(vec![i]);
                    used = *w;
                }
            }
        }
        (entries, rows)
    }

    /// How high a legend of `entries` is, with the gap above it; 0 for
    /// none.
    fn legend_height(&self, entries: Vec<(Key, &str)>) -> f32 {
        let (_, rows) = self.legend_rows(entries);
        if rows.is_empty() { 0.0 } else { rows.len() as f32 * self.line_height() + 0.5 * self.t }
    }

    /// Lays a legend out along the chart's bottom, its entries in rows,
    /// each row centered, and returns how high it is with the gap above
    /// it; 0 for none.
    fn legend(&mut self, entries: Vec<(Key, &str)>) -> f32 {
        let (t, pad, lh) = (self.t, self.pad(), self.line_height());
        let key = 0.8 * t;
        let apart = LEGEND_APART * t;
        let (entries, rows) = self.legend_rows(entries);
        if rows.is_empty() {
            return 0.0;
        }
        let height = rows.len() as f32 * lh;
        let top = self.height - pad - height;
        for (r, row) in rows.iter().enumerate() {
            let total = row.iter().map(|&i| entries[i].2).sum::<f32>() + apart * (row.len() as f32 - 1.0);
            let mut x = (self.width - total) / 2.0;
            let baseline = top + r as f32 * lh + t;
            for &i in row {
                let ((mark, c), label, w) = &entries[i];
                let middle = baseline - 0.35 * t;
                self.items.push(match mark {
                    Swatch::Square => Item::Fill(rect(x, middle - key / 2.0, key, key), Ink::Color(*c)),
                    Swatch::Stroke => {
                        Item::Stroke(vec![Seg::Move(x, middle), Seg::Line(x + key, middle)], 1.5, Ink::Color(*c))
                    }
                    Swatch::Dot => Item::Fill(circle(x + key / 2.0, middle, DOT), Ink::Color(*c)),
                });
                self.text(x + key + 0.4 * t, baseline, label, false);
                x += w + apart;
            }
        }
        height + 0.5 * t
    }

    fn width_of(&self, text: &str) -> f32 {
        text_width(self.fonts, text, self.t)
    }

    /// `text`, cut short with an ellipsis to be at most `room` wide.
    fn fit(&self, text: &str, room: f32) -> String {
        if self.width_of(text) <= room {
            return text.to_owned();
        }
        let chars: Vec<char> = text.chars().collect();
        let cut = |k: usize| chars[..k].iter().collect::<String>() + "…";
        // The most characters that fit, found by halving.
        let (mut lo, mut hi) = (0, chars.len());
        while lo < hi {
            let mid = (lo + hi).div_ceil(2);
            if self.width_of(&cut(mid)) <= room { lo = mid } else { hi = mid - 1 }
        }
        if lo == 0 && self.width_of("…") > room { String::new() } else { cut(lo) }
    }

    /// `text` on the baseline at `y`, centered on `x` where that leaves it
    /// in the chart, moved in from its edge where not, and cut short only
    /// if wider than the chart.
    fn centered(&mut self, text: &str, x: f32, y: f32) {
        let pad = self.pad();
        let text = self.fit(text, (self.width - 2.0 * pad).max(0.0));
        let w = self.width_of(&text);
        self.text((x - w / 2.0).min(self.width - pad - w).max(pad), y, &text, false);
    }

    fn text(&mut self, x: f32, y: f32, text: &str, up: bool) {
        if !text.is_empty() {
            self.items.push(Item::Text { x, y, size: self.t, text: text.to_owned(), up });
        }
    }
}

fn rect(x: f32, y: f32, w: f32, h: f32) -> Vec<Seg> {
    vec![Seg::Move(x, y), Seg::Line(x + w, y), Seg::Line(x + w, y + h), Seg::Line(x, y + h), Seg::Close]
}

fn circle(cx: f32, cy: f32, r: f32) -> Vec<Seg> {
    let mut path = vec![Seg::Move(cx, cy - r)];
    for q in 0..4 {
        arc(&mut path, cx, cy, r, f64::from(q) / 4.0, f64::from(q + 1) / 4.0);
    }
    path.push(Seg::Close);
    path
}

/// A slice from `start` to `end`, as fractions of a turn clockwise from
/// twelve o'clock.
fn slice(cx: f32, cy: f32, r: f32, start: f64, end: f64) -> Vec<Seg> {
    let (x, y) = turn(cx, cy, r, start);
    let mut path = vec![Seg::Move(cx, cy), Seg::Line(x, y)];
    // In arcs of a quarter turn at most, which curves draw closely.
    let parts = ((end - start) * 4.0).ceil().max(1.0);
    for k in 0..parts as u32 {
        let a = start + (end - start) * f64::from(k) / parts;
        let b = start + (end - start) * f64::from(k + 1) / parts;
        arc(&mut path, cx, cy, r, a, b);
    }
    path.push(Seg::Close);
    path
}

/// The point a fraction `f` of a turn clockwise from twelve o'clock.
fn turn(cx: f32, cy: f32, r: f32, f: f64) -> (f32, f32) {
    let a = std::f64::consts::TAU * f - std::f64::consts::FRAC_PI_2;
    (cx + r * a.cos() as f32, cy + r * a.sin() as f32)
}

/// A curve along the circle from `a` to `b`, fractions of a turn at most a
/// quarter apart.
fn arc(path: &mut Vec<Seg>, cx: f32, cy: f32, r: f32, a: f64, b: f64) {
    let k = (4.0 / 3.0 * (std::f64::consts::TAU * (b - a) / 4.0).tan()) as f32 * r;
    let (ta, tb) = [a, b]
        .map(|f| std::f64::consts::TAU * f - std::f64::consts::FRAC_PI_2)
        .map(|t| (t.cos() as f32, t.sin() as f32))
        .into();
    let (p0, p3) = ((cx + r * ta.0, cy + r * ta.1), (cx + r * tb.0, cy + r * tb.1));
    // Along the tangents, clockwise at the start and back at the end.
    path.push(Seg::Curve([p0.0 - k * ta.1, p0.1 + k * ta.0, p3.0 + k * tb.1, p3.1 - k * tb.0, p3.0, p3.1]));
}

/// A value axis: ticks at `k × step` for each whole `k` from `low` to
/// `high`, where `step` is `m × 10^p`. Values are placed on it scaled by
/// `10^-e`, `e` the exponent of the largest, so a few units each; it runs
/// from `from` to `to`, scaled.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Axis {
    low: i64,
    high: i64,
    m: i64,
    p: i32,
    e: i32,
    /// The step, scaled.
    step: f64,
    from: f64,
    to: f64,
}

impl Axis {
    /// A chart's y axis, for `values`, all finite: it includes 0, and runs
    /// from 0 to 1 if every value is 0.
    fn new(values: impl Iterator<Item = f64>) -> Self {
        let (mut lo, mut hi) = (0.0_f64, 0.0_f64);
        for v in values.filter(|v| v.is_finite()) {
            (lo, hi) = (lo.min(v), hi.max(v));
        }
        if lo == 0.0 && hi == 0.0 {
            hi = 1.0;
        }
        Self::rounded(lo, hi)
    }

    /// An axis for `values`, from the least finite one to the greatest,
    /// rounded out to ticks; from -1 to 1 for none. A range too narrow to
    /// tell its ends apart is widened around its middle.
    fn fitted(values: impl Iterator<Item = f64>) -> Self {
        let (lo, hi) = values
            .filter(|v| v.is_finite())
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| (lo.min(v), hi.max(v)));
        if lo > hi {
            return Self::rounded(-1.0, 1.0);
        }
        if wide_enough((lo, hi)) {
            return Self::rounded(lo, hi);
        }
        let c = lo / 2.0 + hi / 2.0;
        let w = (c.abs() / 8.0).max(1.0);
        Self::rounded((c - w).max(-f64::MAX), (c + w).min(f64::MAX))
    }

    /// The axis from `lo` to `hi`, finite and apart, rounded out to ticks.
    fn rounded(lo: f64, hi: f64) -> Self {
        let mut a = Self::exact(lo, hi);
        // Values a rounding error past a tick don't take another.
        a.low = (a.from / a.step + 1e-9).floor() as i64;
        a.high = ((a.to / a.step - 1e-9).ceil() as i64).max(a.low + 1);
        (a.from, a.to) = (a.low as f64 * a.step, a.high as f64 * a.step);
        a
    }

    /// The axis from exactly `lo` to `hi`, finite and apart, with ticks
    /// inside it.
    fn exact(lo: f64, hi: f64) -> Self {
        let e = (-lo).max(hi).log10().floor() as i32;
        let (from, to) = (shift(lo, -e), shift(hi, -e));
        let raw = (to - from) / STEPS;
        let mut q = raw.log10().floor() as i32;
        let f = raw / 10f64.powi(q);
        let m = match f {
            f if f <= 1.0 => 1,
            f if f <= 2.0 => 2,
            f if f <= 5.0 => 5,
            _ => {
                q += 1;
                1
            }
        };
        let step = m as f64 * 10f64.powi(q);
        let low = (from / step - 1e-9).ceil() as i64;
        let high = (to / step + 1e-9).floor() as i64;
        Self { low, high, m, p: q + e, e, step, from, to }
    }

    /// Where `v` is on the axis, from 0 at its bottom to 1 at its top;
    /// infinite for a value too far off it to scale.
    fn at(&self, v: f64) -> f64 {
        (shift(v, -self.e) - self.from) / (self.to - self.from)
    }

    /// Each tick, where it is on the axis and its number as written: all
    /// plainly, if the largest is below 10⁶ and the step at least 10⁻⁴, and
    /// all as `m × 10ⁿ` if not.
    fn ticks(&self) -> impl Iterator<Item = (f64, String)> + '_ {
        let largest = self.low.abs().max(self.high.abs()) * self.m;
        let plain = self.p >= -4 && (self.p < 6 && largest < 10_i64.pow((6 - self.p) as u32));
        (self.low..=self.high).map(move |k| {
            let n = k * self.m;
            let written = if plain { plain_number(n, self.p) } else { scientific(n, self.p) };
            ((k as f64 * self.step - self.from) / (self.to - self.from), written)
        })
    }
}

/// Whether a numeric axis may run over `range`: finite, from the lower end
/// to the higher, at least 2¹² steps from one `f64` to the next apart.
/// Scaled for its axis, so narrow a range would leave no room between its
/// ticks.
fn wide_enough((lo, hi): (f64, f64)) -> bool {
    // `f64`s in order, neighbors 1 apart, both zeros 0.
    let ordered = |v: f64| {
        let bits = v.to_bits() as i64;
        i128::from(if bits < 0 { i64::MIN - bits } else { bits })
    };
    lo.is_finite() && hi.is_finite() && lo < hi && ordered(hi) - ordered(lo) >= 1 << 12
}

/// A point in plot sizes: from 0 to 1 across the plot, left to right
/// and bottom to top.
type Point = (f64, f64);

/// Point `p`, in plot sizes, finite: one too far off the plot to place is
/// as far off as a float goes.
fn finite((x, y): Point) -> Point {
    (x.clamp(-f64::MAX, f64::MAX), y.clamp(-f64::MAX, f64::MAX))
}

fn inside_box((x, y): Point) -> bool {
    (0.0..=1.0).contains(&x) && (0.0..=1.0).contains(&y)
}

/// The pieces of the line through `points`, in plot sizes, inside the
/// plot: each cut where it leaves and starts again where it comes back.
fn clip(points: &[Point]) -> Vec<Vec<Point>> {
    let mut pieces: Vec<Vec<Point>> = Vec::new();
    let mut open = false;
    for pair in points.windows(2) {
        let Some((a, b, cut_a, cut_b)) = clip_segment(pair[0], pair[1]) else {
            open = false;
            continue;
        };
        match pieces.last_mut() {
            Some(piece) if open && !cut_a => piece.push(b),
            _ => pieces.push(vec![a, b]),
        }
        open = !cut_b;
    }
    pieces
}

/// The part of the segment from `a` to `b`, finite points, inside the
/// plot, and whether each end was cut; none if it doesn't cross it.
/// Liang–Barsky, on halves, so that no difference overflows. An end is cut
/// where it is off the plot, however close to it along the segment, and
/// there the edge gives one coordinate: only the other is worked out, from
/// the nearer end, so that an end however far off doesn't move where the
/// segment crosses. Found off the plot, beyond rounding, the point shows
/// the segment passes it by, which how far along it each edge is, rounded,
/// may not.
fn clip_segment(a: Point, b: Point) -> Option<(Point, Point, bool, bool)> {
    let (ha, hb) = ((a.0 / 2.0, a.1 / 2.0), (b.0 / 2.0, b.1 / 2.0));
    // Where it comes in and goes out, through which edge: none for an end
    // on the plot.
    let (mut enter, mut leave): (Option<Cut>, Option<Cut>) = (None, None);
    // Each edge, and how far each end is past it, outward, in halves.
    let edges = [
        (Edge::X(0.0), -ha.0, -hb.0),
        (Edge::X(1.0), ha.0 - 0.5, hb.0 - 0.5),
        (Edge::Y(0.0), -ha.1, -hb.1),
        (Edge::Y(1.0), ha.1 - 0.5, hb.1 - 0.5),
    ];
    for (edge, pa, pb) in edges {
        let cut = Cut { from_a: pa / (pa - pb), from_b: pb / (pb - pa), edge };
        match (pa > 0.0, pb > 0.0) {
            (true, true) => return None,
            (true, false) if enter.is_none_or(|e| cut.from_a > e.from_a) => enter = Some(cut),
            (false, true) if leave.is_none_or(|l| cut.from_a < l.from_a) => leave = Some(cut),
            _ => {}
        }
    }
    if enter.map_or(0.0, |e| e.from_a) > leave.map_or(1.0, |l| l.from_a) {
        return None;
    }
    let (dx, dy) = (hb.0 - ha.0, hb.1 - ha.1);
    let at = |cut: Option<Cut>, end: Point| {
        let Some(Cut { from_a, from_b, edge }) = cut else { return Some(end) };
        let free =
            |(a, b): (f64, f64), d: f64| if from_a <= from_b { 2.0 * (a + from_a * d) } else { 2.0 * (b - from_b * d) };
        let p = match edge {
            Edge::X(x) => (x, free((ha.1, hb.1), dy)),
            Edge::Y(y) => (free((ha.0, hb.0), dx), y),
        };
        let near = |v: f64| (-ROUNDING..=1.0 + ROUNDING).contains(&v);
        (near(p.0) && near(p.1)).then(|| (p.0.clamp(0.0, 1.0), p.1.clamp(0.0, 1.0)))
    };
    Some((at(enter, a)?, at(leave, b)?, enter.is_some(), leave.is_some()))
}

/// How far off the plot, in plot sizes, a point where a segment crosses
/// its edge may be found for rounding: far less than shows.
const ROUNDING: f64 = 1e-9;

/// Where a segment is cut: how far along it, from 0 at its start and from
/// 0 at its end, and the edge it crosses there.
#[derive(Clone, Copy)]
struct Cut {
    from_a: f64,
    from_b: f64,
    edge: Edge,
}

/// An edge of the plot: where `x` is, or where `y` is, in plot sizes.
#[derive(Clone, Copy)]
enum Edge {
    X(f64),
    Y(f64),
}

/// `v × 10^n`, in two steps, so that neither power overflows or vanishes
/// for any `n` a finite `f64`'s exponent gives.
fn shift(v: f64, n: i32) -> f64 {
    let a = n / 2;
    v * 10f64.powi(a) * 10f64.powi(n - a)
}

/// `n × 10^p` written plainly, with `-p` decimals if `p` is negative.
fn plain_number(n: i64, p: i32) -> String {
    let sign = if n < 0 { "-" } else { "" };
    let digits = n.unsigned_abs().to_string();
    if p >= 0 {
        let zeros = if n == 0 { String::new() } else { "0".repeat(p as usize) };
        return format!("{sign}{digits}{zeros}");
    }
    let decimals = p.unsigned_abs() as usize;
    let digits = format!("{digits:0>width$}", width = decimals + 1);
    let (whole, fraction) = digits.split_at(digits.len() - decimals);
    format!("{sign}{whole}.{fraction}")
}

/// `n × 10^p` written as `m × 10ⁿ`, `m` from 1 to 10 with no zeros after
/// its last digit, or `0`.
fn scientific(n: i64, p: i32) -> String {
    if n == 0 {
        return "0".to_owned();
    }
    let sign = if n < 0 { "-" } else { "" };
    let digits = n.unsigned_abs().to_string();
    let significant = digits.trim_end_matches('0');
    let exponent = p + digits.len() as i32 - 1;
    let (first, rest) = significant.split_at(1);
    let mantissa = if rest.is_empty() { first.to_owned() } else { format!("{first}.{rest}") };
    format!("{sign}{mantissa} × 10{}", superscript(exponent))
}

fn superscript(n: i32) -> String {
    let digits = ['⁰', '¹', '²', '³', '⁴', '⁵', '⁶', '⁷', '⁸', '⁹'];
    let sign = if n < 0 { "⁻" } else { "" };
    sign.chars().chain(n.unsigned_abs().to_string().bytes().map(|b| digits[usize::from(b - b'0')])).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::Series;

    const A4: (f32, f32) = (595.28, 841.89);

    fn series(mark: Mark, values: &[Option<f64>]) -> Series {
        Series { mark, label: "s".into(), color: None, values: values.to_vec() }
    }

    fn cartesian(series: Vec<Series>) -> Plot {
        let n = series.iter().map(|s| s.values.len()).max().unwrap_or(0);
        Plot::Cartesian { categories: (0..n).map(|i| format!("c{i}")).collect(), series, xlabel: None, ylabel: None }
    }

    fn drawn(plot: &Plot) -> Drawing {
        lay_out(&Fonts::default(), plot, 400.0, 240.0, 11.0)
    }

    fn texts(d: &Drawing) -> Vec<&str> {
        d.items
            .iter()
            .filter_map(|i| if let Item::Text { text, .. } = i { Some(text.as_str()) } else { None })
            .collect()
    }

    fn fills(d: &Drawing, c: [u8; 4]) -> Vec<&[Seg]> {
        d.items.iter().filter(|i| matches!(i, Item::Fill(_, Ink::Color(k)) if *k == c)).map(Item::path).collect()
    }

    /// Every number in the drawing is finite, and every point in it.
    fn finite(d: &Drawing) -> bool {
        d.items.iter().all(|i| match i {
            Item::Text { x, y, size, .. } => [x, y, size].iter().all(|v| v.is_finite()),
            Item::Fill(p, _) | Item::Stroke(p, ..) => p.iter().all(|s| match s {
                Seg::Move(x, y) | Seg::Line(x, y) => x.is_finite() && y.is_finite(),
                Seg::Curve(c) => c.iter().all(|v| v.is_finite()),
                Seg::Close => true,
            }),
        })
    }

    impl Item {
        fn path(&self) -> &[Seg] {
            match self {
                Item::Fill(p, _) | Item::Stroke(p, ..) => p,
                Item::Text { .. } => &[],
            }
        }
    }

    /// The box a path's points span: left, top, right, bottom.
    fn bounds(path: &[Seg]) -> [f32; 4] {
        let mut b = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
        for s in path {
            let points: Vec<(f32, f32)> = match s {
                Seg::Move(x, y) | Seg::Line(x, y) => vec![(*x, *y)],
                Seg::Curve(c) => vec![(c[4], c[5])],
                Seg::Close => vec![],
            };
            for (x, y) in points {
                b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)];
            }
        }
        b
    }

    /// Whether everything in `d` is inside it: no point, nor any text's
    /// baseline, out of its box.
    fn inside(d: &Drawing) -> bool {
        let within = |x: f32, y: f32| (-0.01..=d.width + 0.01).contains(&x) && (-0.01..=d.height + 0.01).contains(&y);
        d.items.iter().all(|i| match i {
            Item::Text { x, y, .. } => within(*x, *y),
            _ => {
                let [l, t, r, b] = bounds(i.path());
                within(l, t) && within(r, b)
            }
        })
    }

    #[test]
    fn a_long_category_name_given_its_neighbors_room_stays_in_the_chart() {
        let fonts = Fonts::default();
        let plot = Plot::Cartesian {
            categories: vec![
                "A very long name for the first category of all, far wider than its slot".into(),
                "b".into(),
            ],
            series: vec![series(Mark::Bar, &[Some(1.0), Some(2.0)])],
            xlabel: None,
            ylabel: None,
        };
        let d = lay_out(&fonts, &plot, 200.0, 120.0, 11.0);
        for item in &d.items {
            if let Item::Text { x, text, size, .. } = item {
                let w = text_width(&fonts, text, *size);
                assert!(*x >= 0.0 && x + w <= d.width, "{text:?} from {x} to {}", x + w);
            }
        }
        assert!(texts(&d).iter().any(|t| t.starts_with("A very") && t.ends_with('…')), "{:?}", texts(&d));
    }

    #[test]
    fn a_long_axis_title_stays_in_the_chart_beside_wide_value_labels() {
        let fonts = Fonts::default();
        let title = "A very long title for the categories, far wider than the chart is";
        let plot = Plot::Cartesian {
            categories: vec!["a".into(), "b".into()],
            series: vec![series(Mark::Bar, &[Some(1_000_000.0), Some(2_000_000.0)])],
            xlabel: Some(title.into()),
            ylabel: Some("Value".into()),
        };
        let d = lay_out(&fonts, &plot, 200.0, 120.0, 11.0);
        let (x, w) = d
            .items
            .iter()
            .find_map(|i| match i {
                Item::Text { x, text, size, .. } if text.starts_with("A very") => {
                    Some((*x, text_width(&fonts, text, *size)))
                }
                _ => None,
            })
            .expect("the title is written");
        assert!(x >= 0.0 && x + w <= d.width, "from {x} to {} in {}", x + w, d.width);
    }

    #[test]
    fn a_legend_too_tall_for_its_chart_makes_the_chart_taller() {
        let fonts = Fonts::default();
        let long = |i: usize| format!("A category with a rather long name, number {i}");
        // 64 categories, a row each, in a pie 4cm wide: far taller than
        // the chart.
        let pie = Chart {
            plot: Plot::Pie { categories: (0..64).map(long).collect(), values: vec![1.0; 64] },
            width: Some(Length::Points(113.0)),
            height: None,
        };
        let (_, h) = size(&pie, A4, 11.0);
        let d = draw(&fonts, &pie, A4, 11.0);
        assert!(inside(&d), "drawn outside its box");
        assert!(d.height > 2.0 * h && d.height <= crate::layout::room(A4, 11.0) + 0.01, "{} of {h}", d.height);
        // The pie keeps about half of what it was given.
        let slice =
            d.items.iter().find(|i| matches!(i, Item::Fill(p, _) if p.iter().any(|s| matches!(s, Seg::Curve(_)))));
        let [l, t, r, b] = bounds(slice.expect("a slice").path());
        assert!(r - l > 0.0 && b - t > 0.0);
        // 16 series in a chart 3cm high.
        let mut series: Vec<Series> = (0..16).map(|i| series(Mark::Bar, &[Some(i as f64)])).collect();
        series.iter_mut().enumerate().for_each(|(i, s)| s.label = long(i));
        let bars = Chart { plot: cartesian(series), width: None, height: Some(Length::Points(85.0)) };
        let d = draw(&fonts, &bars, A4, 11.0);
        assert!(inside(&d) && d.height > 85.0, "{}", d.height);
        // A legend that fits leaves the chart as it is.
        let fits = Chart {
            plot: Plot::Pie { categories: vec!["a".into(), "b".into()], values: vec![1.0, 2.0] },
            width: None,
            height: None,
        };
        assert!((draw(&fonts, &fits, A4, 11.0).height - size(&fits, A4, 11.0).1).abs() < 0.01);
    }

    #[test]
    fn the_axis_ticks_are_round_and_include_zero() {
        let ticks = |values: &[f64]| Axis::new(values.iter().copied()).ticks().map(|(_, s)| s).collect::<Vec<_>>();
        assert_eq!(ticks(&[3.0, 7.0, 9.5]), ["0", "2", "4", "6", "8", "10"]);
        assert_eq!(ticks(&[120.0, 480.0]), ["0", "100", "200", "300", "400", "500"]);
        assert_eq!(ticks(&[-3.0, 2.0]), ["-3", "-2", "-1", "0", "1", "2"]);
        assert_eq!(ticks(&[0.03, 0.07]), ["0.00", "0.02", "0.04", "0.06", "0.08"]);
        assert_eq!(ticks(&[0.0, 0.0]), ["0.0", "0.2", "0.4", "0.6", "0.8", "1.0"], "all zero: 0 to 1");
        assert_eq!(ticks(&[]), ["0.0", "0.2", "0.4", "0.6", "0.8", "1.0"]);
        // Past 10⁶, or with a step under 10⁻⁴, every tick is m × 10ⁿ.
        assert_eq!(ticks(&[2.5e9]), ["0", "5 × 10⁸", "1 × 10⁹", "1.5 × 10⁹", "2 × 10⁹", "2.5 × 10⁹"]);
        assert_eq!(ticks(&[999_000.0])[5], "1 × 10⁶");
        assert_eq!(ticks(&[4e-5]), ["0", "1 × 10⁻⁵", "2 × 10⁻⁵", "3 × 10⁻⁵", "4 × 10⁻⁵"]);
        assert_eq!(ticks(&[4e-4]), ["0.0000", "0.0001", "0.0002", "0.0003", "0.0004"]);
        // A value a rounding error past a tick takes none more.
        assert_eq!(ticks(&[0.1 + 0.2]).last().unwrap(), "0.3");
    }

    #[test]
    fn the_axis_is_finite_at_the_floats_extremes() {
        for values in [
            vec![f64::MAX],
            vec![-f64::MAX, f64::MAX],
            vec![f64::MIN_POSITIVE],
            vec![5e-324],
            vec![-5e-324, 5e-324],
            vec![f64::MAX, 5e-324],
            vec![1e308, 1e-308],
        ] {
            let axis = Axis::new(values.iter().copied());
            assert!(axis.high > axis.low, "{values:?}: {axis:?}");
            for v in &values {
                let at = axis.at(*v);
                assert!(at.is_finite() && (-1e-9..=1.0 + 1e-9).contains(&at), "{values:?}: {v} at {at}");
            }
            let ticks: Vec<_> = axis.ticks().collect();
            assert!(ticks.len() >= 2 && ticks.len() <= 12, "{values:?}: {ticks:?}");
            assert!(ticks.iter().all(|(at, _)| at.is_finite()), "{values:?}: {ticks:?}");
            let plot = cartesian(vec![series(Mark::Bar, &values.iter().map(|v| Some(*v)).collect::<Vec<_>>())]);
            assert!(finite(&drawn(&plot)), "{values:?}");
        }
        let top = Axis::new([f64::MAX].into_iter()).ticks().last().unwrap().1;
        assert_eq!(top, "2 × 10³⁰⁸", "a tick past the float's range is still written");
        let pie = Plot::Pie { categories: vec!["a".into(), "b".into()], values: vec![f64::MAX, f64::MAX] };
        // A slice and the legend's key each.
        assert!(finite(&drawn(&pie)) && fills(&drawn(&pie), color(0)).len() == 2, "a sum past the largest float");
        let pie = Plot::Pie { categories: vec!["a".into(), "b".into()], values: vec![5e-324, 5e-324] };
        assert!(finite(&drawn(&pie)) && fills(&drawn(&pie), color(1)).len() == 2);
    }

    #[test]
    fn bars_stand_side_by_side_from_zero() {
        let plot = cartesian(vec![series(Mark::Bar, &[Some(2.0), Some(4.0)]), series(Mark::Bar, &[Some(-1.0), None])]);
        let d = drawn(&plot);
        // Not the legend's keys, which are laid out first.
        let (first, second) = (&fills(&d, color(0))[1..], &fills(&d, color(1))[1..]);
        assert_eq!((first.len(), second.len()), (2, 1), "a missing value has no bar");
        let [a, b] = [bounds(first[0]), bounds(first[1])];
        let c = bounds(second[0]);
        // The second series' bar is beside the first's, in the same slot.
        assert!(c[0] >= a[2] && c[0] < b[0], "{a:?} {c:?} {b:?}");
        // Bars reach down to 0, and the negative one up to it.
        assert!((a[3] - c[1]).abs() < 0.01, "{a:?} {c:?}");
        assert!(b[3] - b[1] > 1.9 * (a[3] - a[1]) && b[3] - b[1] < 2.1 * (a[3] - a[1]));
    }

    #[test]
    fn lines_break_where_values_are_missing() {
        let plot = cartesian(vec![
            series(Mark::Line, &[Some(1.0), Some(2.0), None, Some(3.0), None, Some(1.0), Some(2.0)]),
            series(Mark::Line, &[Some(1.0)]),
        ]);
        let d = drawn(&plot);
        let strokes: Vec<&[Seg]> = d
            .items
            .iter()
            .filter(|i| matches!(i, Item::Stroke(_, _, Ink::Color(c)) if *c == color(0)))
            .map(Item::path)
            .collect();
        // The legend's key, laid out first, and two runs.
        assert_eq!(strokes.len(), 3, "{strokes:?}");
        assert_eq!(strokes.iter().map(|p| p.len()).collect::<Vec<_>>(), [2, 2, 2]);
        assert_eq!(fills(&d, color(0)).len(), 1, "the point alone is a dot");
        // Points are a slot apart.
        let Seg::Move(x0, _) = strokes[1][0] else { panic!() };
        let Seg::Line(x1, _) = strokes[1][1] else { panic!() };
        assert!(x0 > 0.0 && ((x1 - x0) - (bounds(strokes[2])[0] - x0) / 5.0).abs() < 0.01);
    }

    #[test]
    fn series_take_the_sequences_colors_unless_they_have_their_own() {
        let mut own = series(Mark::Bar, &[Some(1.0)]);
        own.color = Some([1, 2, 3, 4]);
        let plot = cartesian(vec![series(Mark::Bar, &[Some(1.0)]), own, series(Mark::Line, &[Some(1.0)])]);
        let d = drawn(&plot);
        assert!(!fills(&d, [1, 2, 3, 4]).is_empty());
        assert!(!fills(&d, color(0)).is_empty());
        // The third series is the second without a color: the second color.
        assert!(d.items.iter().any(|i| matches!(i, Item::Fill(_, Ink::Color(c)) if *c == color(1))));
    }

    #[test]
    fn the_color_sequence_goes_on_past_the_palette() {
        let colors: Vec<[u8; 4]> = (0..200).map(color).collect();
        assert_eq!(colors[..8], PALETTE.map(|[r, g, b]| [r, g, b, 255]));
        for (i, a) in colors.iter().enumerate() {
            assert!(colors[..i].iter().all(|b| a != b), "color {i} {a:?} repeats");
        }
        assert_eq!(color(57), color(57), "the same each time");
    }

    #[test]
    fn a_legend_shows_for_two_series_or_more_and_every_slice() {
        let one = drawn(&cartesian(vec![series(Mark::Bar, &[Some(1.0)])]));
        assert!(!texts(&one).contains(&"s"), "{:?}", texts(&one));
        let two = drawn(&cartesian(vec![series(Mark::Bar, &[Some(1.0)]), series(Mark::Line, &[Some(1.0)])]));
        assert_eq!(texts(&two).iter().filter(|t| **t == "s").count(), 2);
        let pie =
            Plot::Pie { categories: vec!["North".into(), "Zero".into(), "South".into()], values: vec![1.0, 0.0, 3.0] };
        let d = drawn(&pie);
        assert!(["North", "Zero", "South"].iter().all(|c| texts(&d).contains(c)), "{:?}", texts(&d));
        // The zero row has its key but no slice; the others have both.
        assert_eq!(fills(&d, color(1)).len(), 1);
        assert_eq!((fills(&d, color(0)).len(), fills(&d, color(2)).len()), (2, 2));
    }

    #[test]
    fn slices_go_clockwise_from_twelve() {
        let pie = Plot::Pie { categories: vec!["a".into(), "b".into()], values: vec![1.0, 3.0] };
        let d = drawn(&pie);
        // The first slice, a quarter, is the top right one.
        let first = fills(&d, color(0)).into_iter().find(|p| p.iter().any(|s| matches!(s, Seg::Curve(_)))).unwrap();
        let [left, top, right, bottom] = bounds(first);
        let Seg::Move(cx, cy) = first[0] else { panic!() };
        assert!((left - cx).abs() < 0.01 && right > cx && top < cy && (bottom - cy).abs() < 0.01);
        let whole = Plot::Pie { categories: vec!["a".into(), "b".into()], values: vec![0.0, 2.0] };
        assert_eq!(fills(&drawn(&whole), color(1)).iter().map(|p| p.len()).max(), Some(6), "a whole circle");
    }

    #[test]
    fn category_names_that_dont_fit_are_thinned_and_cut() {
        let categories: Vec<String> = (0..100).map(|i| format!("Category {i}")).collect();
        let values = vec![Some(1.0); 100];
        let plot = Plot::Cartesian { categories, series: vec![series(Mark::Bar, &values)], xlabel: None, ylabel: None };
        let d = drawn(&plot);
        let names: Vec<&str> = texts(&d).into_iter().filter(|t| t.starts_with("Category")).collect();
        assert!(names.len() > 1 && names.len() < 20 && names[0] == "Category 0", "{names:?}");
        let long = "x".repeat(400);
        let plot = Plot::Cartesian {
            categories: vec![long.clone()],
            series: vec![series(Mark::Bar, &[Some(1.0)])],
            xlabel: Some(long.clone()),
            ylabel: Some(long),
        };
        let d = drawn(&plot);
        for item in &d.items {
            if let Item::Text { text, size, .. } = item {
                assert!(text_width(&Fonts::default(), text, *size) <= 400.0, "{text}");
            }
        }
        assert_eq!(texts(&d).iter().filter(|t| t.ends_with('…')).count(), 3);
    }

    #[test]
    fn a_chart_is_the_columns_width_unless_sized() {
        let chart = |width, height| Chart { plot: cartesian(vec![]), width, height };
        let close = |(w, h): (f32, f32), (ew, eh): (f32, f32)| (w - ew).abs() < 0.01 && (h - eh).abs() < 0.01;
        let column = A4.0 - 2.0 * crate::layout::MARGIN_X;
        assert!(close(size(&chart(None, None), A4, 11.0), (column, column * ASPECT)));
        assert!(close(size(&chart(Some(Length::Points(100.0)), None), A4, 11.0), (100.0, 60.0)));
        assert!(close(size(&chart(None, Some(Length::Points(60.0))), A4, 11.0), (100.0, 60.0)));
        assert!(close(size(&chart(Some(Length::Points(10.0)), Some(Length::Points(20.0))), A4, 11.0), (10.0, 20.0)));
        let half = size(&chart(Some(Length::Percent(50.0)), None), A4, 11.0).0;
        assert!((half - column / 2.0).abs() < 0.01);
        let wide = size(&chart(Some(Length::Points(10_000.0)), Some(Length::Points(10.0))), A4, 11.0);
        assert!((wide.0 - column).abs() < 0.01, "no wider than the column: {wide:?}");
        let tall = size(&chart(None, Some(Length::Points(f32::MAX))), A4, 11.0);
        assert!(tall.0 > 0.0 && tall.1 > 0.0 && tall.1 < A4.1, "no higher than a page: {tall:?}");
    }

    fn functions(x: (f64, f64), y: (f64, f64), fit_y: bool, runs: &[&[Vec<(f64, f64)>]]) -> Plot {
        let curves = runs.iter().enumerate().map(|(i, r)| Curve { label: format!("f{i}(x)"), runs: r.to_vec() });
        Plot::Functions { x, y, fit_y, curves: curves.collect(), xlabel: None, ylabel: None }
    }

    fn strokes(d: &Drawing, c: [u8; 4]) -> Vec<&[Seg]> {
        d.items.iter().filter(|i| matches!(i, Item::Stroke(_, _, Ink::Color(k)) if *k == c)).map(Item::path).collect()
    }

    #[test]
    fn a_function_axis_runs_exactly_its_range_unless_fitted() {
        let ticks = |a: Axis| a.ticks().map(|(at, s)| (s, (at * 1000.0).round() / 1000.0)).collect::<Vec<_>>();
        let named = |a: Axis| ticks(a).into_iter().map(|(s, _)| s).collect::<Vec<_>>();
        assert_eq!(named(Axis::exact(-5.0, 5.0)), ["-4", "-2", "0", "2", "4"]);
        assert_eq!(ticks(Axis::exact(-5.0, 5.0))[0], ("-4".to_owned(), 0.1), "inside, where it is");
        assert_eq!(named(Axis::exact(0.5, 1.7)), ["0.5", "1.0", "1.5"], "its ends, when ticks");
        assert_eq!(named(Axis::exact(101.0, 109.0)), ["102", "104", "106", "108"], "no 0");
        assert_eq!(named(Axis::rounded(101.0, 109.0)), ["100", "102", "104", "106", "108", "110"]);
        assert_eq!(named(Axis::rounded(-2.5, -1.5)), ["-2.6", "-2.4", "-2.2", "-2.0", "-1.8", "-1.6", "-1.4"]);
        let a = Axis::exact(-5.0, 5.0);
        assert_eq!((a.at(-5.0), a.at(0.0), a.at(5.0)), (0.0, 0.5, 1.0));
        // The narrowest a plot takes, at 10⁹: ticks a millionth apart.
        let narrow = Axis::exact(1e9, 1e9 + 0.001);
        assert!(named(narrow).len() >= 2, "{:?}", named(narrow));
        assert!(ticks(narrow).iter().all(|(_, at)| (0.0..=1.0).contains(at)), "{:?}", ticks(narrow));
    }

    #[test]
    fn a_function_axis_is_finite_at_the_floats_extremes() {
        let tiny = f64::from_bits(1 << 12);
        for (lo, hi) in [
            (-f64::MAX, f64::MAX),
            (f64::MAX / 2.0, f64::MAX),
            (0.0, tiny),
            (-tiny, tiny),
            (-f64::MAX, -f64::MAX / 2.0),
            (5e-324, f64::MAX),
            (1.0, 1.0 + 2f64.powi(-40)),
        ] {
            for axis in [Axis::exact(lo, hi), Axis::rounded(lo, hi)] {
                let ticks: Vec<_> = axis.ticks().collect();
                assert!(ticks.len() >= 2 && ticks.len() <= 12, "{lo} {hi}: {ticks:?}");
                assert!(ticks.iter().all(|(at, _)| at.is_finite() && (-1e-9..=1.0 + 1e-9).contains(at)), "{ticks:?}");
                for v in [lo, hi] {
                    let at = axis.at(v);
                    assert!(at.is_finite() && (-1e-6..=1.0 + 1e-6).contains(&at), "{lo} {hi}: {v} at {at}");
                }
                // Values far off it are placed, if not finitely, then as
                // far off as a float goes.
                for v in [f64::MAX, -f64::MAX, 0.0, 5e-324] {
                    let (x, y) = super::finite((axis.at(v), 0.5));
                    assert!(x.is_finite() && y.is_finite(), "{lo} {hi}: {v}");
                }
            }
            let run = vec![(lo, lo), (lo / 2.0 + hi / 2.0, f64::MAX), (hi, -f64::MAX), (hi, hi)];
            let plot = functions((lo, hi), (lo, hi), true, &[&[run], &[vec![(lo, 0.0)]]]);
            let d = drawn(&plot);
            assert!(finite(&d) && inside(&d), "{lo} {hi}");
        }
    }

    #[test]
    fn a_function_plot_with_too_narrow_a_range_is_left_empty() {
        let (least, less) = (f64::from_bits(1 << 12), f64::from_bits((1 << 12) - 1));
        let runs = [vec![(0.0, 0.0), (1.0, 1.0)]];
        for (x, y) in [
            ((0.0, less), (0.0, 1.0)),
            // Apart, but the same once scaled for the axis.
            ((0.0, 1.0), (11.000000000000002, 11.000000000000004)),
            ((1.0, 0.0), (0.0, 1.0)),
            ((0.0, f64::INFINITY), (0.0, 1.0)),
            ((0.0, 1.0), (f64::NAN, 1.0)),
        ] {
            for fit_y in [false, true] {
                assert!(drawn(&functions(x, y, fit_y, &[&runs])).items.is_empty(), "{x:?} {y:?}");
            }
        }
        assert!(!drawn(&functions((0.0, least), (0.0, 1.0), false, &[&runs])).items.is_empty());
    }

    #[test]
    fn curves_are_cut_at_the_plots_edges() {
        // Up from inside, out of the top, back in, and out again.
        let pieces = clip(&[(0.1, 0.5), (0.3, 1.5), (0.5, 0.5), (0.7, 0.6), (0.9, -3.0)]);
        assert_eq!(pieces.len(), 2, "{pieces:?}");
        assert_eq!(pieces[0], [(0.1, 0.5), (0.2, 1.0)]);
        let second = &pieces[1];
        assert!((second[0].0 - 0.4).abs() < 1e-12 && second[0].1 == 1.0, "{second:?}");
        assert_eq!(second[1..3], [(0.5, 0.5), (0.7, 0.6)]);
        assert!(second[3].1 == 0.0, "{second:?}");
        // Wholly outside, and passing by a corner.
        assert!(clip(&[(2.0, 2.0), (3.0, 2.0)]).is_empty());
        assert!(clip(&[(1.5, 0.0), (2.0, -1.0)]).is_empty());
        // However far off its ends are, a line crosses the edges where it
        // should.
        let far = super::finite((0.5, f64::INFINITY));
        assert_eq!(clip(&[(0.5, 0.5), far]), [[(0.5, 0.5), (0.5, 1.0)]]);
        assert_eq!(clip(&[(0.0, -1e9), (1.0, 3e9)]), [[(0.25, 0.0), (0.25 + 1.0 / 4e9, 1.0)]]);
        // Off it by a hair, along the segment, an end is still cut.
        assert_eq!(clip(&[(0.5, -1e20), (0.75, 2.0)]), [[(0.75, 0.0), (0.75, 1.0)]]);
        assert_eq!(clip(&[(0.75, 2.0), (0.5, -1e20)]), [[(0.75, 1.0), (0.75, 0.0)]]);
        // Both ends far off, it passes the plot by, above its corner.
        assert!(clip(&[(-1e16, -1e16), (0.5, 2.0)]).is_empty());
        assert!(clip(&[(0.5, 2.0), (-1e16, -1e16)]).is_empty());
        assert_eq!(clip(&[(-1e16, -1e16), (0.5, 0.75)]), [[(0.0, 0.25), (0.5, 0.75)]]);
        let steep = clip(&[(0.0, -f64::MAX), (1.0, f64::MAX)]);
        assert_eq!(steep, [[(0.5, 0.0), (0.5, 1.0)]]);
        // Far off on both axes, where along it the edges are is past a
        // float's precision, but it stays inside.
        let wide = clip(&[(-f64::MAX, -f64::MAX), (f64::MAX, f64::MAX)]);
        assert!(wide.iter().flatten().all(|&p| inside_box(p)), "{wide:?}");
    }

    #[test]
    fn curves_take_colors_in_turn_and_dots_alone_and_a_legend_for_two() {
        let one = drawn(&functions((-1.0, 1.0), (-1.0, 1.0), false, &[&[vec![(-1.0, -1.0), (1.0, 1.0)]]]));
        assert_eq!(strokes(&one, color(0)).len(), 1);
        assert!(!texts(&one).contains(&"f0(x)"), "no legend for one");
        let two = drawn(&functions(
            (-1.0, 1.0),
            (-1.0, 1.0),
            false,
            &[&[vec![(-1.0, 0.0), (0.0, 0.0)], vec![(0.5, 0.5)], vec![(0.9, 5.0)]], &[vec![(0.0, 0.0), (1.0, 0.0)]]],
        ));
        assert!(texts(&two).contains(&"f0(x)") && texts(&two).contains(&"f1(x)"), "{:?}", texts(&two));
        // The legend's key and its run; then the second's.
        assert_eq!((strokes(&two, color(0)).len(), strokes(&two, color(1)).len()), (2, 2));
        assert_eq!(fills(&two, color(0)).len(), 1, "a dot inside; none outside");
        assert!(inside(&two));
    }

    #[test]
    fn a_function_plot_numbers_its_x_axis_under_the_ticks() {
        let d = drawn(&functions((-5.0, 5.0), (0.0, 1.0), true, &[&[vec![(-5.0, 0.0), (5.0, 1.0)]]]));
        let texts = texts(&d);
        for n in ["-4", "-2", "0", "2", "4", "0.0", "0.2", "1.0"] {
            assert!(texts.contains(&n), "{n} in {texts:?}");
        }
        assert!(inside(&d));
        // Many wide numbers in a narrow plot are thinned.
        let plot = functions((1e5, 2e5), (0.0, 1.0), true, &[&[vec![(1e5, 0.0)]]]);
        let d = lay_out(&Fonts::default(), &plot, 120.0, 100.0, 11.0);
        let numbers: Vec<&str> = super::tests::texts(&d).into_iter().filter(|t| t.ends_with("000")).collect();
        assert!(numbers.len() < 6 && !numbers.is_empty(), "{numbers:?}");
    }

    #[test]
    fn a_function_plot_in_no_room_keeps_its_lines_in_one_box() {
        let mut plot = functions((0.0, 1.0), (0.0, 1.0), false, &[&[vec![(0.0, 0.0), (1.0, 1.0)]]]);
        if let Plot::Functions { xlabel, .. } = &mut plot {
            *xlabel = Some("x".into());
        }
        for (w, h) in [(300.0, 10.0), (10.0, 240.0)] {
            let d = lay_out(&Fonts::default(), &plot, w, h, 11.0);
            // The axes start at the plot's top left; every line, the
            // gridlines' and the curve's, is right of and under it.
            let axes = d.items.iter().find(|i| matches!(i, Item::Stroke(p, _, Ink::Text) if p.len() == 3)).unwrap();
            let [left, top, ..] = bounds(&axes.path()[..1]);
            for i in d.items.iter().filter(|i| matches!(i, Item::Stroke(..))) {
                let [l, t, ..] = bounds(i.path());
                assert!(l >= left - 0.01 && t >= top - 0.01, "{w}×{h}: {:?} from ({left}, {top})", i.path());
            }
        }
    }

    #[test]
    fn a_chart_in_no_room_is_still_finite() {
        let plot = cartesian(vec![series(Mark::Bar, &[Some(1.0)]), series(Mark::Line, &[Some(2.0)])]);
        for (w, h) in [(0.0, 0.0), (1.0, 1.0), (0.01, 500.0)] {
            let d = lay_out(&Fonts::default(), &plot, w, h, 11.0);
            assert!(finite(&d), "{w}×{h}");
        }
        let empty = Plot::Cartesian { categories: vec![], series: vec![], xlabel: None, ylabel: None };
        assert!(finite(&drawn(&empty)));
    }
    fn scatter(series: &[&[(f64, f64)]]) -> Plot {
        let series = series.iter().enumerate();
        let series = series.map(|(i, p)| Points { label: format!("s{i}"), color: None, points: p.to_vec() });
        Plot::Scatter { series: series.collect(), xlabel: None, ylabel: None }
    }

    /// Where each dot of color `c` is, left to right.
    fn dots(d: &Drawing, c: [u8; 4]) -> Vec<(f32, f32)> {
        let mut at: Vec<(f32, f32)> =
            fills(d, c).into_iter().map(bounds).map(|[l, t, r, b]| ((l + r) / 2.0, (t + b) / 2.0)).collect();
        at.sort_by(|a, b| a.0.total_cmp(&b.0));
        at
    }

    #[test]
    fn a_scatter_is_a_dot_at_each_point_on_axes_fitted_to_them() {
        let d = drawn(&scatter(&[&[(104.0, 2.0), (101.0, 1.5), (109.0, 3.0)]]));
        let at = dots(&d, color(0));
        assert_eq!(at.len(), 3);
        // Placed by their values, not their order: x 101, 104, 109 on an
        // axis from 100 to 110.
        let (step, from) = ((at[2].0 - at[0].0) / 8.0, at[0].0);
        assert!((at[1].0 - from - 3.0 * step).abs() < 0.01, "{at:?}");
        assert!(at[0].1 > at[1].1 && at[1].1 > at[2].1, "higher values higher up: {at:?}");
        let texts = texts(&d);
        for n in ["100", "110", "1.5", "3.0"] {
            assert!(texts.contains(&n), "{n} in {texts:?}");
        }
        assert!(!texts.contains(&"0"), "neither axis is made to include 0: {texts:?}");
        assert!(!texts.contains(&"s0"), "no legend for one series");
        assert!(finite(&d) && inside(&d));
    }

    #[test]
    fn scatter_series_take_colors_in_turn_and_a_legend_of_dots() {
        let mut plot = scatter(&[&[(1.0, 1.0), (2.0, 2.0)], &[(1.5, 3.0)], &[(3.0, 0.5)]]);
        if let Plot::Scatter { series, .. } = &mut plot {
            series[1].color = Some([200, 0, 0, 255]);
        }
        let d = drawn(&plot);
        // Each series' dots, and its legend's key.
        assert_eq!(fills(&d, color(0)).len(), 3);
        assert_eq!(fills(&d, [200, 0, 0, 255]).len(), 2);
        assert_eq!(fills(&d, color(1)).len(), 2, "a series with its own color uses none up");
        assert!(["s0", "s1", "s2"].iter().all(|s| texts(&d).contains(s)), "{:?}", texts(&d));
        assert!(strokes(&d, color(0)).is_empty(), "points are never joined");
        assert!(inside(&d));
    }

    #[test]
    fn a_scatter_of_one_value_or_at_the_floats_extremes_is_finite() {
        let tiny = 5e-324;
        for points in [
            vec![(3.0, 3.0)],
            vec![(0.0, 0.0), (0.0, 0.0)],
            vec![(1.0, 1.0), (1.0 + f64::EPSILON, 1.0)],
            vec![(-f64::MAX, f64::MAX), (f64::MAX, -f64::MAX)],
            vec![(f64::MAX, f64::MAX)],
            vec![(tiny, -tiny), (0.0, tiny)],
            vec![(-1e300, 1e-300), (1e300, -1e-300)],
        ] {
            let d = drawn(&scatter(&[&points]));
            assert_eq!(dots(&d, color(0)).len(), points.len(), "{points:?}");
            assert!(finite(&d) && inside(&d), "{points:?}");
            let numbers = texts(&d).len();
            assert!(numbers >= 4, "at least two ticks on each axis: {points:?} {:?}", texts(&d));
        }
    }

    #[test]
    fn a_point_that_isnt_finite_isnt_drawn() {
        let d = drawn(&scatter(&[&[(1.0, 1.0), (f64::NAN, 2.0), (2.0, f64::INFINITY), (3.0, 3.0)]]));
        assert_eq!(dots(&d, color(0)).len(), 2);
        assert!(texts(&d).contains(&"3.0"), "the axes fit the finite points: {:?}", texts(&d));
        assert!(finite(&d) && inside(&d));
        // A point with one coordinate finite moves neither axis.
        let d = drawn(&scatter(&[&[(1.0, 1.0), (3.0, 3.0), (1e300, f64::NAN), (f64::NAN, 1e300)]]));
        let texts = texts(&d);
        assert!(texts.contains(&"1.0") && texts.contains(&"3.0") && texts.len() == 10, "{texts:?}");
    }

    #[test]
    fn a_plots_numbers_under_its_x_axis_never_overlap() {
        let fonts = Fonts::default();
        // The last ones, moved in from the right edge, overlapped the ones
        // before them at some widths.
        for (lo, hi) in [(0.0, 1.0), (-5.0, 5.0), (0.0, 1000.0), (1e9, 1e9 + 0.001)] {
            for width in (40..400).step_by(3) {
                let plot = functions((lo, hi), (0.0, 1.0), false, &[&[vec![(lo, 0.0), (hi, 1.0)]]]);
                let d = lay_out(&fonts, &plot, width as f32, 240.0, 11.0);
                let lowest = d.items.iter().filter_map(|i| if let Item::Text { y, .. } = i { Some(*y) } else { None });
                let lowest = lowest.fold(f32::MIN, f32::max);
                let mut numbers: Vec<(f32, f32)> = d
                    .items
                    .iter()
                    .filter_map(|i| match i {
                        Item::Text { x, y, size, text, .. } if *y == lowest => {
                            Some((*x, *x + text_width(&fonts, text, *size)))
                        }
                        _ => None,
                    })
                    .collect();
                numbers.sort_by(|a, b| a.0.total_cmp(&b.0));
                assert!(!numbers.is_empty(), "{lo}..{hi} at {width}");
                for pair in numbers.windows(2) {
                    assert!(pair[0].1 < pair[1].0, "{lo}..{hi} at {width}: {pair:?}");
                }
            }
        }
    }
}
