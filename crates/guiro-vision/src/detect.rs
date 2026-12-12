//! Elements from pixels alone (batch 07 task 1): rectangles of one colour,
//! the text lines OCR found, and the roles they add up to.
//!
//! No model is involved here: a box is a region of one colour (or a gentle
//! gradient) whose bounding rectangle it fills and whose edge it covers. A
//! box with one line of text is a `button` candidate, a box lighter than the
//! window with no text (or text against its left edge) an `edit` candidate,
//! a box with several things in it a `group`. Boxes nest by containment.

use guiro_core::{Bounds, Image, Role};

/// One line of text, as OCR read it, in window coordinates.
#[derive(Debug, Clone, PartialEq)]
pub struct TextLine {
    pub text: String,
    pub rect: Bounds,
    /// 0..1: how sure the detector was that these pixels are text.
    pub confidence: f32,
}

/// A rectangle of one colour.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub rect: Bounds,
    /// Mean colour of the region.
    pub fill: [u8; 3],
}

/// One element of the map.
#[derive(Debug, Clone, PartialEq)]
pub struct Element {
    pub role: Role,
    /// What the pixels look like: `text_line`, `framed_text`, `input_box`, `box`.
    pub kind: &'static str,
    /// The text of a `button` or `text`.
    pub name: Option<String>,
    /// The text inside an `edit`.
    pub value: Option<String>,
    pub rect: Bounds,
    pub confidence: f32,
    pub parent: Option<usize>,
    pub children: Vec<usize>,
}

/// The elements of one window; `roots` are the children of the window.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Layout {
    pub elements: Vec<Element>,
    pub roots: Vec<usize>,
}

/// Neighbouring pixels closer than this (per channel) are one region: a
/// gradient fill stays one region, an anti-aliased glyph edge does not.
const TOLERANCE: i32 = 8;
/// The second pass: an anti-aliased rounded corner steps from one fill to the
/// next in 4–6 per channel (kesl-gui's cards, (13,13,21) → (14,14,24) →
/// (19,19,29) → … → (29,28,40)), which [`TOLERANCE`] chains into one region
/// with the window; a gradient fill steps 1–2 and stays one region here too.
const FINE: i32 = 4;
/// The smallest box worth a role: a check box is about 14x14.
const MIN_W: i32 = 14;
const MIN_H: i32 = 10;
/// A box's region covers at least this much of its bounding rectangle's edge
/// (rounded corners lose a few pixels) …
const EDGE: f32 = 0.85;
/// … and at least this much of its area (the text inside is another region).
const FILL: f32 = 0.5;

/// Rectangles of one colour in `image`, largest first. The window's own
/// background (the region that spans the whole image) is not one.
#[must_use]
pub fn rectangles(image: &Image) -> Vec<Rect> {
    boxes(image).0
}

/// [`rectangles`] and [`background`] from one pass over the pixels.
#[must_use]
pub fn boxes(image: &Image) -> (Vec<Rect>, [u8; 3]) {
    let regions = Regions::of(image, TOLERANCE);
    let background = regions
        .stats
        .iter()
        .max_by_key(|s| s.count)
        .map_or([255, 255, 255], Stats::mean);
    let mut out = regions.rectangles(image);
    // Boxes the coarse pass merged with their surroundings through an
    // anti-aliased edge; a box both passes find is kept once.
    let fine = Regions::of(image, FINE).rectangles(image);
    for rect in fine {
        if !out.iter().any(|have| iou(have.rect, rect.rect) > 0.8) {
            out.push(rect);
        }
    }
    out.sort_by_key(|r| std::cmp::Reverse(i64::from(r.rect.w) * i64::from(r.rect.h)));
    (out, background)
}

impl Regions {
    fn rectangles(&self, image: &Image) -> Vec<Rect> {
        let regions = self;
        let (width, height) = (image.width as i32, image.height as i32);
        let mut out: Vec<Rect> = regions
            .stats
            .iter()
            .enumerate()
            .filter(|(_, s)| s.count > 0)
            .filter_map(|(label, s)| {
                let rect = s.bounds();
                if rect.w < MIN_W || rect.h < MIN_H {
                    return None;
                }
                if rect.w >= width - 2 && rect.h >= height - 2 {
                    return None;
                }
                let area = f64::from(rect.w) * f64::from(rect.h);
                if (s.count as f64) < area * f64::from(FILL) {
                    return None;
                }
                if regions.edge_cover(label, rect) < EDGE {
                    return None;
                }
                Some(Rect {
                    rect,
                    fill: s.mean(),
                })
            })
            .collect();
        out.sort_by_key(|r| std::cmp::Reverse(i64::from(r.rect.w) * i64::from(r.rect.h)));
        out
    }
}

/// The colour of the window behind everything: its largest region.
#[must_use]
pub fn background(image: &Image) -> [u8; 3] {
    boxes(image).1
}

/// The map of one window from its rectangles and its text lines.
#[must_use]
pub fn layout(image: &Image, lines: &[TextLine]) -> Layout {
    let (rects, background) = boxes(image);
    arrange(&rects, background, lines)
}

/// Key-sized boxes that hold something drawn but no line of text: the
/// detector passes over a lone «=» or «7». Darker or lighter than the
/// window alike (white keys of Windows 11). Their insides, for
/// [`crate::TextReader::read_regions`].
#[must_use]
pub fn unread_boxes(image: &Image, rects: &[Rect], lines: &[TextLine]) -> Vec<Bounds> {
    rects
        .iter()
        .filter(|r| {
            let b = r.rect;
            (16..=64).contains(&b.h)
                && b.w >= 14
                && b.w <= (b.h * 6).max(120)
                && !lines.iter().any(|line| {
                    let (cx, cy) = center(line.rect);
                    holds(b, cx, cy)
                })
        })
        .map(|r| inset(r.rect, 3))
        .filter(|inner| inner.w > 4 && inner.h > 4)
        .filter_map(|inner| ink(image, inner))
        .collect()
}

fn inset(r: Bounds, by: i32) -> Bounds {
    Bounds {
        x: r.x + by,
        y: r.y + by,
        w: r.w - 2 * by,
        h: r.h - 2 * by,
    }
}

/// Where something is drawn in `r` — some pixels (not most) stand out from
/// the colour of the rest — with a margin, clipped to `r`: the recogniser
/// reads a tight crop better than a key with a glyph lost in its middle.
fn ink(image: &Image, r: Bounds) -> Option<Bounds> {
    let width = image.width as usize;
    let px = |x: i32, y: i32| -> f32 {
        let i = (y as usize * width + x as usize) * 4;
        let p = &image.rgba[i..i + 3];
        luminance([p[0], p[1], p[2]])
    };
    let mut values: Vec<f32> = Vec::with_capacity((r.w * r.h) as usize);
    for y in r.y..r.y + r.h {
        for x in r.x..r.x + r.w {
            values.push(px(x, y));
        }
    }
    values.sort_by(f32::total_cmp);
    let median = values[values.len() / 2];
    let ink = values
        .iter()
        .filter(|v| (**v - median).abs() > 60.0)
        .count();
    let share = ink as f32 / values.len() as f32;
    // A «-» is less than 1 % of a key; it is taken when its shape says so.
    if share >= 0.5 || (share < 0.01 && crate::ocr::symbol(image, r).is_none()) {
        return None;
    }
    let (mut x0, mut y0, mut x1, mut y1) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
    for y in r.y..r.y + r.h {
        for x in r.x..r.x + r.w {
            if (px(x, y) - median).abs() > 60.0 {
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x);
                y1 = y1.max(y);
            }
        }
    }
    let margin = 3;
    let x0 = (x0 - margin).max(r.x);
    let y0 = (y0 - margin).max(r.y);
    let x1 = (x1 + margin).min(r.x + r.w - 1);
    let y1 = (y1 + margin).min(r.y + r.h - 1);
    Some(Bounds {
        x: x0,
        y: y0,
        w: x1 - x0 + 1,
        h: y1 - y0 + 1,
    })
}

/// [`layout`] without the pixels: rectangles, the background colour and the
/// text lines are all it needs (and all the tests give it).
#[must_use]
pub fn arrange(rects: &[Rect], background: [u8; 3], lines: &[TextLine]) -> Layout {
    let lines: Vec<TextLine> = lines
        .iter()
        .map(|line| TextLine {
            text: without_indicator(&line.text).to_owned(),
            ..line.clone()
        })
        .filter(|line| is_label(&line.text))
        .collect();
    let lines: Vec<&TextLine> = lines.iter().collect();
    // Containment forest of the boxes: the parent is the smallest box that
    // holds the whole of this one.
    let mut order: Vec<usize> = (0..rects.len()).collect();
    order.sort_by_key(|&i| i64::from(rects[i].rect.w) * i64::from(rects[i].rect.h));
    let parent_box: Vec<Option<usize>> = (0..rects.len())
        .map(|i| {
            order
                .iter()
                .copied()
                .filter(|&j| j != i && area(rects[j].rect) > area(rects[i].rect))
                .find(|&j| contains(rects[j].rect, rects[i].rect))
        })
        .collect();
    // Each line goes to the smallest box that holds its centre and is not
    // lower than the line: a «line» taller than the box is the box's own
    // edge or what is around it (a «C» 35 high at the rounded end of
    // kesl-gui's 32-high View button), not text inside it.
    let line_box: Vec<Option<usize>> = lines
        .iter()
        .map(|line| {
            let (cx, cy) = center(line.rect);
            order
                .iter()
                .copied()
                .find(|&j| holds(rects[j].rect, cx, cy) && line.rect.h <= rects[j].rect.h + 2)
        })
        .collect();

    let builder = Builder {
        rects,
        background,
        lines: &lines,
        parent_box: &parent_box,
        line_box: &line_box,
    };
    let mut layout = Layout::default();
    let top_boxes: Vec<usize> = (0..rects.len())
        .filter(|&i| parent_box[i].is_none())
        .collect();
    let top_lines: Vec<usize> = (0..lines.len())
        .filter(|&i| line_box[i].is_none())
        .collect();
    let roots = builder.items(&top_boxes, &top_lines, None, &mut layout);
    layout.roots = roots;
    layout
}

struct Builder<'a> {
    rects: &'a [Rect],
    background: [u8; 3],
    lines: &'a [&'a TextLine],
    parent_box: &'a [Option<usize>],
    line_box: &'a [Option<usize>],
}

impl Builder<'_> {
    /// Elements for some boxes and lines that share a parent, in reading order.
    fn items(
        &self,
        boxes: &[usize],
        lines: &[usize],
        parent: Option<usize>,
        layout: &mut Layout,
    ) -> Vec<usize> {
        let mut made = Vec::new();
        for &b in boxes {
            made.extend(self.element_of_box(b, parent, layout));
        }
        for &l in lines {
            let line = self.lines[l];
            made.push(push(
                layout,
                Element {
                    role: Role::Text,
                    kind: "text_line",
                    name: Some(line.text.clone()),
                    value: None,
                    rect: line.rect,
                    confidence: line.confidence,
                    parent,
                    children: Vec::new(),
                },
            ));
        }
        made.sort_by(|&a, &b| reading_order(layout.elements[a].rect, layout.elements[b].rect));
        made
    }

    fn element_of_box(&self, b: usize, parent: Option<usize>, layout: &mut Layout) -> Vec<usize> {
        let rect = self.rects[b];
        let inside = self.lines_inside(b);
        if self.is_edit(rect, &inside) {
            let value = inside.first().map(|&l| self.lines[l].text.clone());
            let confidence = inside.first().map_or(0.5, |&l| self.lines[l].confidence);
            return vec![push(
                layout,
                Element {
                    role: Role::Edit,
                    kind: "input_box",
                    name: None,
                    value,
                    rect: rect.rect,
                    confidence,
                    parent,
                    children: Vec::new(),
                },
            )];
        }
        if let [only] = inside[..]
            && fits_button(rect.rect, self.lines[only].rect)
        {
            let line = self.lines[only];
            return vec![push(
                layout,
                Element {
                    role: Role::Button,
                    kind: "framed_text",
                    name: Some(line.text.clone()),
                    value: None,
                    rect: rect.rect,
                    confidence: line.confidence,
                    parent,
                    children: Vec::new(),
                },
            )];
        }
        let child_boxes: Vec<usize> = (0..self.rects.len())
            .filter(|&i| self.parent_box[i] == Some(b))
            .collect();
        let own_lines: Vec<usize> = (0..self.lines.len())
            .filter(|&i| self.line_box[i] == Some(b))
            .collect();
        if inside.is_empty() && !child_boxes.iter().any(|&c| self.has_edit(c)) {
            // Decoration: a frame, an icon, a separator.
            return Vec::new();
        }
        let children = self.items(&child_boxes, &own_lines, None, layout);
        match children[..] {
            [] => return Vec::new(),
            // A box around one thing adds nothing to the map: the thing
            // takes its place.
            [only] => {
                layout.elements[only].parent = parent;
                return vec![only];
            }
            _ => {}
        }
        let group = push(
            layout,
            Element {
                role: Role::Group,
                kind: "box",
                name: None,
                value: None,
                rect: rect.rect,
                confidence: 0.5,
                parent,
                children: children.clone(),
            },
        );
        for child in children {
            layout.elements[child].parent = Some(group);
        }
        vec![group]
    }

    /// Lines whose centre is in `b` or in a box inside it.
    fn lines_inside(&self, b: usize) -> Vec<usize> {
        (0..self.lines.len())
            .filter(|&l| {
                let mut at = self.line_box[l];
                while let Some(i) = at {
                    if i == b {
                        return true;
                    }
                    at = self.parent_box[i];
                }
                false
            })
            .collect()
    }

    fn has_edit(&self, b: usize) -> bool {
        let inside = self.lines_inside(b);
        self.is_edit(self.rects[b], &inside)
            || (0..self.rects.len())
                .filter(|&i| self.parent_box[i] == Some(b))
                .any(|i| self.has_edit(i))
    }

    /// An empty field: lighter than the window, wide, one text line high;
    /// what text it holds starts at its left edge (a button centres it).
    fn is_edit(&self, rect: Rect, inside: &[usize]) -> bool {
        let r = rect.rect;
        let lighter = luminance(rect.fill) > luminance(self.background) + 4.0
            || luminance(rect.fill) >= 250.0;
        if !lighter || r.h < 16 || r.h > 64 || r.w < 40 || r.w < r.h * 5 / 2 {
            return false;
        }
        match inside {
            [] => true,
            [only] => {
                let line = self.lines[*only].rect;
                let left = line.x - r.x;
                let right = r.x + r.w - (line.x + line.w);
                left < r.w / 4 && right > left * 2
            }
            _ => false,
        }
    }
}

/// The recogniser reads the indicator in front of a label as a character
/// or two: a radio button's circle as «O» or «(», a check box as «?», «[»,
/// «(]», «C» or «I», an expander's arrow as «>». The label is what follows it.
/// A line icon in front of a label comes out as one or two digits («0
/// Reports», «69 Support», «8 Temporary access» on kesl-gui's buttons). A
/// letter or a digit counts as an indicator only before a capital («O Quick»,
/// not «o clock»; «0 Reports», not «0 files»).
fn without_indicator(text: &str) -> &str {
    let text = text.trim();
    let Some((first, rest)) = text.split_once(' ') else {
        return text;
    };
    let rest = rest.trim_start();
    let Some(next) = rest.chars().next() else {
        return text;
    };
    let marks = first.chars().count() <= 2
        && first
            .chars()
            .all(|c| "Oo([{]}|?>@©®□■•✓✔CcIl".contains(c) || c.is_ascii_digit());
    let letters = first
        .chars()
        .any(|c| c.is_alphabetic() || c.is_ascii_digit());
    if marks && next.is_alphanumeric() && (!letters || next.is_uppercase()) {
        rest
    } else {
        text
    }
}

/// Text worth a node: words and numbers, and the short operator labels of
/// calculator keys and spin buttons («+», «=», «-»); a lone `|` or `.` is a
/// separator or a speck the detector took for text, and a lone `?` is what
/// the recogniser makes of a check box or an icon.
fn is_label(text: &str) -> bool {
    let text = text.trim();
    text.chars().any(char::is_alphanumeric)
        || (!text.is_empty()
            && text.chars().count() <= 3
            && text.chars().all(|c| "+-=*/%<>×÷−".contains(c)))
}

/// A button holds its label with some padding, and is not much bigger. A
/// box no bigger than the text is the text's own background (a selection,
/// a highlighted row), not a button.
fn fits_button(rect: Bounds, line: Bounds) -> bool {
    let padded = rect.h >= line.h + 2 || rect.w >= line.w + 8;
    padded
        && contains(rect, line)
        && rect.h <= (line.h * 4).max(line.h + 40)
        && rect.h <= 120
        && rect.w <= line.w + 240
}

fn push(layout: &mut Layout, element: Element) -> usize {
    layout.elements.push(element);
    layout.elements.len() - 1
}

/// Rows top to bottom (centres within half a line of each other are one
/// row), left to right inside a row.
fn reading_order(a: Bounds, b: Bounds) -> std::cmp::Ordering {
    let (ay, by) = (a.y + a.h / 2, b.y + b.h / 2);
    let tolerance = a.h.min(b.h) / 2;
    if (ay - by).abs() <= tolerance {
        a.x.cmp(&b.x)
    } else {
        ay.cmp(&by)
    }
}

fn luminance([r, g, b]: [u8; 3]) -> f32 {
    0.299 * f32::from(r) + 0.587 * f32::from(g) + 0.114 * f32::from(b)
}

fn area(r: Bounds) -> i64 {
    i64::from(r.w) * i64::from(r.h)
}

fn center(r: Bounds) -> (i32, i32) {
    (r.x + r.w / 2, r.y + r.h / 2)
}

fn holds(r: Bounds, x: i32, y: i32) -> bool {
    x >= r.x && y >= r.y && x < r.x + r.w && y < r.y + r.h
}

/// `outer` holds all of `inner`, give or take a pixel of border.
fn contains(outer: Bounds, inner: Bounds) -> bool {
    inner.x >= outer.x - 1
        && inner.y >= outer.y - 1
        && inner.x + inner.w <= outer.x + outer.w + 1
        && inner.y + inner.h <= outer.y + outer.h + 1
}

/// Intersection over union of two rectangles (batch 07 task 5).
#[must_use]
pub fn iou(a: Bounds, b: Bounds) -> f32 {
    let x0 = a.x.max(b.x);
    let y0 = a.y.max(b.y);
    let x1 = (a.x + a.w).min(b.x + b.w);
    let y1 = (a.y + a.h).min(b.y + b.h);
    if x1 <= x0 || y1 <= y0 {
        return 0.0;
    }
    let inter = (i64::from(x1 - x0) * i64::from(y1 - y0)) as f32;
    let union = (area(a) + area(b)) as f32 - inter;
    if union <= 0.0 { 0.0 } else { inter / union }
}

// ---- regions of one colour ----------------------------------------------------

#[derive(Clone, Copy)]
struct Stats {
    count: u64,
    min_x: i32,
    min_y: i32,
    max_x: i32,
    max_y: i32,
    sum: [u64; 3],
}

impl Stats {
    fn bounds(&self) -> Bounds {
        Bounds {
            x: self.min_x,
            y: self.min_y,
            w: self.max_x - self.min_x + 1,
            h: self.max_y - self.min_y + 1,
        }
    }

    fn mean(&self) -> [u8; 3] {
        let n = self.count.max(1);
        self.sum
            .map(|channel| u8::try_from(channel / n).unwrap_or(u8::MAX))
    }
}

/// Connected regions of near-equal neighbouring pixels (4-neighbourhood,
/// union-find), one label per pixel.
struct Regions {
    width: usize,
    labels: Vec<u32>,
    stats: Vec<Stats>,
}

impl Regions {
    fn of(image: &Image, tolerance: i32) -> Self {
        let width = image.width as usize;
        let height = image.height as usize;
        let px = |i: usize| -> [i32; 3] {
            let p = &image.rgba[i * 4..i * 4 + 3];
            [i32::from(p[0]), i32::from(p[1]), i32::from(p[2])]
        };
        let close = |a: [i32; 3], b: [i32; 3]| {
            (a[0] - b[0]).abs() <= tolerance
                && (a[1] - b[1]).abs() <= tolerance
                && (a[2] - b[2]).abs() <= tolerance
        };
        let mut parent: Vec<u32> = (0..(width * height) as u32).collect();
        for y in 0..height {
            for x in 0..width {
                let i = y * width + x;
                let here = px(i);
                if x > 0 && close(here, px(i - 1)) {
                    union(&mut parent, i, i - 1);
                }
                if y > 0 && close(here, px(i - width)) {
                    union(&mut parent, i, i - width);
                }
            }
        }
        // Dense labels and per-region statistics.
        let mut dense = vec![u32::MAX; width * height];
        let mut labels = vec![0u32; width * height];
        let mut stats: Vec<Stats> = Vec::new();
        for y in 0..height {
            for x in 0..width {
                let i = y * width + x;
                let root = find(&mut parent, i);
                let label = if dense[root] == u32::MAX {
                    dense[root] = stats.len() as u32;
                    stats.push(Stats {
                        count: 0,
                        min_x: i32::MAX,
                        min_y: i32::MAX,
                        max_x: i32::MIN,
                        max_y: i32::MIN,
                        sum: [0; 3],
                    });
                    dense[root]
                } else {
                    dense[root]
                };
                labels[i] = label;
                let s = &mut stats[label as usize];
                let (xi, yi) = (x as i32, y as i32);
                s.count += 1;
                s.min_x = s.min_x.min(xi);
                s.min_y = s.min_y.min(yi);
                s.max_x = s.max_x.max(xi);
                s.max_y = s.max_y.max(yi);
                let p = px(i);
                for (sum, &value) in s.sum.iter_mut().zip(p.iter()) {
                    *sum += value as u64;
                }
            }
        }
        Self {
            width,
            labels,
            stats,
        }
    }

    /// The share of the rectangle's edge that belongs to region `label`,
    /// corners left out: a rounded corner (radius about 10 on kesl-gui's 32-pixel
    /// View button) is not part of the edge, and counting it rejected the
    /// button. A quarter of the shorter side, at most 10 pixels, is skipped
    /// at each end of every side.
    fn edge_cover(&self, label: usize, r: Bounds) -> f32 {
        let label = label as u32;
        let at = |x: i32, y: i32| self.labels[y as usize * self.width + x as usize] == label;
        let (x0, y0, x1, y1) = (r.x, r.y, r.x + r.w - 1, r.y + r.h - 1);
        let corner = (r.w.min(r.h) / 4).min(10);
        let mut total = 0u32;
        let mut hit = 0u32;
        for x in x0 + corner..=x1 - corner {
            for y in [y0, y1] {
                total += 1;
                hit += u32::from(at(x, y));
            }
        }
        for y in y0 + 1 + corner..y1 - corner {
            for x in [x0, x1] {
                total += 1;
                hit += u32::from(at(x, y));
            }
        }
        if total == 0 {
            0.0
        } else {
            hit as f32 / total as f32
        }
    }
}

fn find(parent: &mut [u32], mut i: usize) -> usize {
    while parent[i] as usize != i {
        let up = parent[parent[i] as usize];
        parent[i] = up;
        i = up as usize;
    }
    i
}

fn union(parent: &mut [u32], a: usize, b: usize) {
    let (ra, rb) = (find(parent, a), find(parent, b));
    if ra != rb {
        // The smaller index wins, so labels come out in scan order.
        let (keep, gone) = if ra < rb { (ra, rb) } else { (rb, ra) };
        parent[gone] = keep as u32;
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A window painted with flat rectangles, for the tests of this crate.
    pub(crate) struct Canvas {
        pub(crate) width: u32,
        pub(crate) height: u32,
        pub(crate) rgba: Vec<u8>,
    }

    impl Canvas {
        pub(crate) fn new(width: u32, height: u32, color: [u8; 3]) -> Self {
            let mut canvas = Self {
                width,
                height,
                rgba: vec![0; (width * height * 4) as usize],
            };
            canvas.fill(b(0, 0, width as i32, height as i32), color);
            canvas
        }

        pub(crate) fn fill(&mut self, r: Bounds, color: [u8; 3]) {
            for y in r.y..r.y + r.h {
                for x in r.x..r.x + r.w {
                    let i = (y as usize * self.width as usize + x as usize) * 4;
                    self.rgba[i..i + 4].copy_from_slice(&[color[0], color[1], color[2], 255]);
                }
            }
        }

        /// A 1-pixel frame.
        pub(crate) fn frame(&mut self, r: Bounds, color: [u8; 3]) {
            self.fill(b(r.x, r.y, r.w, 1), color);
            self.fill(b(r.x, r.y + r.h - 1, r.w, 1), color);
            self.fill(b(r.x, r.y, 1, r.h), color);
            self.fill(b(r.x + r.w - 1, r.y, 1, r.h), color);
        }

        pub(crate) fn image(&self) -> Image {
            Image::new(self.width, self.height, self.rgba.clone()).unwrap()
        }
    }

    pub(crate) fn b(x: i32, y: i32, w: i32, h: i32) -> Bounds {
        Bounds { x, y, w, h }
    }

    pub(crate) fn line(text: &str, rect: Bounds) -> TextLine {
        TextLine {
            text: text.to_owned(),
            rect,
            confidence: 0.9,
        }
    }

    const WINDOW: [u8; 3] = [246, 245, 244];
    const BORDER: [u8; 3] = [190, 186, 180];
    const BUTTON: [u8; 3] = [232, 230, 227];
    const WHITE: [u8; 3] = [255, 255, 255];
    const INK: [u8; 3] = [40, 40, 40];

    /// A small dialog: a framed button «OK», a flat button «Cancel», an empty
    /// white field, a label and a panel with two lines.
    pub(crate) fn dialog() -> (Image, Vec<TextLine>) {
        let mut c = Canvas::new(400, 300, WINDOW);
        // Framed button with a lighter-than-border fill and a glyph inside.
        c.frame(b(20, 20, 80, 30), BORDER);
        c.fill(b(21, 21, 78, 28), BUTTON);
        c.fill(b(52, 30, 16, 10), INK);
        // Flat button: just a fill.
        c.fill(b(120, 20, 90, 30), BUTTON);
        c.fill(b(140, 30, 50, 10), INK);
        // Empty white field with a frame.
        c.frame(b(20, 70, 200, 28), BORDER);
        c.fill(b(21, 71, 198, 26), WHITE);
        // A panel with two lines of text.
        c.fill(b(20, 120, 300, 120), BUTTON);
        c.fill(b(30, 130, 100, 12), INK);
        c.fill(b(30, 160, 120, 12), INK);
        // A decoration: a frame with nothing inside.
        c.frame(b(340, 20, 40, 40), BORDER);
        let lines = vec![
            line("OK", b(50, 28, 20, 14)),
            line("Cancel", b(138, 28, 54, 14)),
            line("Name:", b(240, 75, 50, 14)),
            line("First line", b(30, 129, 100, 14)),
            line("Second line", b(30, 159, 120, 14)),
        ];
        (c.image(), lines)
    }

    #[test]
    fn rectangles_are_found_and_the_window_is_not_one() {
        let (image, _) = dialog();
        let rects: Vec<Bounds> = rectangles(&image).into_iter().map(|r| r.rect).collect();
        assert!(rects.contains(&b(20, 120, 300, 120)), "{rects:?}");
        assert!(rects.contains(&b(21, 21, 78, 28)), "{rects:?}");
        assert!(rects.contains(&b(120, 20, 90, 30)), "{rects:?}");
        assert!(rects.contains(&b(21, 71, 198, 26)), "{rects:?}");
        assert!(!rects.iter().any(|r| r.w == 400), "{rects:?}");
        assert_eq!(background(&image), WINDOW);
    }

    #[test]
    fn a_gradient_fill_is_one_box() {
        let mut c = Canvas::new(200, 100, WINDOW);
        c.frame(b(10, 10, 120, 40), BORDER);
        for row in 0..38 {
            let shade = 250 - row as u8;
            c.fill(b(11, 11 + row, 118, 1), [shade, shade, shade]);
        }
        let rects: Vec<Bounds> = rectangles(&c.image()).into_iter().map(|r| r.rect).collect();
        assert!(rects.contains(&b(11, 11, 118, 38)), "{rects:?}");
    }

    #[test]
    fn roles_follow_from_boxes_and_lines() {
        let (image, lines) = dialog();
        let layout = layout(&image, &lines);
        let named = |name: &str| {
            layout
                .elements
                .iter()
                .find(|e| e.name.as_deref() == Some(name))
                .unwrap_or_else(|| panic!("no {name}: {layout:#?}"))
        };
        assert_eq!(named("OK").role, Role::Button);
        assert_eq!(named("OK").rect, b(21, 21, 78, 28));
        assert_eq!(named("Cancel").role, Role::Button);
        assert_eq!(named("Name:").role, Role::Text);
        let edit = layout
            .elements
            .iter()
            .find(|e| e.role == Role::Edit)
            .expect("an edit");
        assert_eq!(edit.rect, b(21, 71, 198, 26));
        // The panel with two lines is a group of two texts.
        let first = named("First line");
        assert_eq!(first.role, Role::Text);
        let group = first.parent.expect("in a group");
        assert_eq!(layout.elements[group].role, Role::Group);
        assert_eq!(layout.elements[group].children.len(), 2);
        // Reading order at the top: the row of buttons, then the field and
        // the label, then the panel; the empty frame is gone.
        let top: Vec<String> = layout
            .roots
            .iter()
            .map(|&i| {
                let e = &layout.elements[i];
                e.name.clone().unwrap_or_else(|| e.role.to_string())
            })
            .collect();
        assert_eq!(top, ["OK", "Cancel", "edit", "Name:", "group"]);
    }

    #[test]
    fn a_left_aligned_line_in_a_white_box_is_its_value() {
        let mut c = Canvas::new(300, 100, WINDOW);
        c.frame(b(10, 10, 220, 30), BORDER);
        c.fill(b(11, 11, 218, 28), WHITE);
        let lines = vec![line("hello", b(16, 18, 40, 14))];
        let layout = layout(&c.image(), &lines);
        let edit = &layout.elements[layout.roots[0]];
        assert_eq!(edit.role, Role::Edit);
        assert_eq!(edit.value.as_deref(), Some("hello"));
        // Centred, the same line makes a button.
        let lines = vec![line("hello", b(100, 18, 40, 14))];
        let layout = super::layout(&c.image(), &lines);
        assert_eq!(layout.elements[layout.roots[0]].role, Role::Button);
    }

    #[test]
    fn a_key_with_a_glyph_and_no_line_is_read_again() {
        let (image, lines) = dialog();
        let (rects, _) = boxes(&image);
        // Every box with a glyph has a line here: nothing to read again.
        assert!(unread_boxes(&image, &rects, &lines).is_empty());
        // Without the «OK» line, its key is: the inside of the frame.
        let without: Vec<TextLine> = lines.into_iter().filter(|l| l.text != "OK").collect();
        let again = unread_boxes(&image, &rects, &without);
        assert_eq!(again, [b(49, 27, 22, 16)]);
    }

    #[test]
    fn a_white_key_is_read_again_and_bars_are_signs() {
        // Windows 11: keys lighter than the window; «=» two bars, «-» one
        // too small to count as ink by share, «+» a glyph for the recogniser.
        let mut c = Canvas::new(300, 100, WINDOW);
        for x in [10, 70, 130] {
            c.frame(b(x, 10, 50, 34), BORDER);
            c.fill(b(x + 1, 11, 48, 32), WHITE);
        }
        c.fill(b(28, 22, 14, 2), INK);
        c.fill(b(28, 28, 14, 2), INK);
        c.fill(b(91, 26, 8, 1), INK);
        c.fill(b(153, 20, 4, 14), INK);
        c.fill(b(148, 25, 14, 4), INK);
        let image = c.image();
        let (rects, _) = boxes(&image);
        let mut keys = unread_boxes(&image, &rects, &[]);
        keys.sort_by_key(|k| k.x);
        let signs: Vec<_> = keys
            .iter()
            .map(|k| crate::ocr::symbol(&image, *k))
            .collect();
        assert_eq!(signs, [Some("="), Some("-"), None]);
    }

    /// A rounded rectangle with anti-aliased corners, the way Qt Quick paints
    /// kesl-gui's cards and buttons.
    fn rounded(c: &mut Canvas, r: Bounds, radius: f32, fill: [u8; 3], under: [u8; 3]) {
        for y in r.y..r.y + r.h {
            for x in r.x..r.x + r.w {
                let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                let cx = px.clamp(r.x as f32 + radius, (r.x + r.w) as f32 - radius);
                let cy = py.clamp(r.y as f32 + radius, (r.y + r.h) as f32 - radius);
                let distance = ((px - cx).powi(2) + (py - cy).powi(2)).sqrt();
                let cover = (radius + 0.5 - distance).clamp(0.0, 1.0);
                let mix = |a: u8, b: u8| {
                    (f32::from(a) + (f32::from(b) - f32::from(a)) * cover).round() as u8
                };
                let color = [
                    mix(under[0], fill[0]),
                    mix(under[1], fill[1]),
                    mix(under[2], fill[2]),
                ];
                c.fill(b(x, y, 1, 1), color);
            }
        }
    }

    /// kesl-gui (2026-12-12): the anti-aliased corner of a dark card steps
    /// from the window's colour to the card's in a few units per channel, so
    /// one tolerant pass made card and window one region; and the corners of
    /// a white 32-pixel button with radius 10 cost it the edge check.
    #[test]
    fn rounded_boxes_with_anti_aliased_corners_are_found() {
        const DARK: [u8; 3] = [13, 13, 21];
        const CARD: [u8; 3] = [29, 28, 40];
        const LIGHT: [u8; 3] = [244, 247, 250];
        let mut c = Canvas::new(400, 220, DARK);
        rounded(&mut c, b(16, 16, 220, 90), 8.0, CARD, DARK);
        c.fill(b(40, 40, 40, 10), [120, 120, 130]);
        rounded(&mut c, b(40, 140, 160, 32), 10.0, LIGHT, DARK);
        c.fill(b(100, 150, 30, 10), INK);
        let image = c.image();
        let (rects, _) = boxes(&image);
        for want in [b(16, 16, 220, 90), b(40, 140, 160, 32)] {
            assert!(
                rects.iter().any(|r| iou(r.rect, want) > 0.9),
                "{want:?} not among {:?}",
                rects.iter().map(|r| r.rect).collect::<Vec<_>>()
            );
        }
        // The recogniser also reads the rounded end of the button as a «C»
        // taller than the button: that is not a second line in it.
        let lines = [
            line("C", b(35, 137, 21, 35)),
            line("View", b(100, 150, 30, 10)),
        ];
        let map = layout(&image, &lines);
        assert!(
            map.elements
                .iter()
                .any(|e| e.role == Role::Button && e.name.as_deref() == Some("View")),
            "{:?}",
            map.elements
        );
    }

    #[test]
    fn an_indicator_read_as_a_character_is_not_part_of_the_label() {
        assert_eq!(without_indicator("O Quick"), "Quick");
        assert_eq!(without_indicator("> Advanced"), "Advanced");
        assert_eq!(without_indicator("( Thorough"), "Thorough");
        assert_eq!(without_indicator("0 files"), "0 files");
        assert_eq!(without_indicator("O +"), "O +");
        assert_eq!(without_indicator("Open"), "Open");
        // Windows check boxes (WinForms, 96 dpi).
        assert_eq!(without_indicator("(] Full scan"), "Full scan");
        assert_eq!(without_indicator("C Update now"), "Update now");
        assert_eq!(without_indicator("o clock"), "o clock");
        assert_eq!(without_indicator("I Full scan"), "Full scan");
        assert_eq!(without_indicator("I agree"), "I agree");
        assert_eq!(without_indicator("OK"), "OK");
        // Line icons on kesl-gui's buttons (Qt 5.9, Quick).
        assert_eq!(without_indicator("0 Reports"), "Reports");
        assert_eq!(without_indicator("69 Support"), "Support");
        assert_eq!(without_indicator("8 Temporary access"), "Temporary access");
        assert_eq!(without_indicator("12 files"), "12 files");
        assert_eq!(without_indicator("100 Items"), "100 Items");
    }

    #[test]
    fn iou_of_rectangles() {
        assert!((iou(b(0, 0, 10, 10), b(0, 0, 10, 10)) - 1.0).abs() < 1e-6);
        assert!((iou(b(0, 0, 10, 10), b(5, 0, 10, 10)) - 1.0 / 3.0).abs() < 1e-6);
        assert_eq!(iou(b(0, 0, 10, 10), b(20, 0, 10, 10)), 0.0);
    }
}
