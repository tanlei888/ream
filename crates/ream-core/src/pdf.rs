use std::collections::BTreeMap;
use std::io::Write;
use std::path::Path;

use crate::font::FontSet;
use crate::layout::{
    Layout, PageGraphic, ShapeGeometry, DEC_BOLD, DEC_ITALIC, DEC_STRIKE, DEC_UNDERLINE,
};
use crate::model::{BorderKind, BorderStroke, ShadingPattern};

/// Recover the vertical ink envelope of one independently laid-out equation.
/// Word uses this envelope for baseline text in a linear equation, but not
/// for its fraction operands or raised scripts. The layout's terminal extent
/// marker identifies the equation without crossing into neighboring text.
fn linear_math_background(
    glyphs: &[crate::layout::Glyph],
    at: usize,
) -> (usize, Option<(f32, f32)>) {
    use crate::layout::{MATH_EXTENT, MATH_GLYPH, MATH_RULE};
    let belongs = |g: &crate::layout::Glyph| g.dec & (MATH_GLYPH | MATH_RULE) != 0;
    let mut start = at;
    while start > 0 && belongs(&glyphs[start - 1]) {
        start -= 1;
    }
    let mut end = at + 1;
    while end < glyphs.len() && belongs(&glyphs[end]) {
        end += 1;
    }
    let Some(extent) = glyphs.get(end).filter(|g| g.dec & MATH_EXTENT != 0) else {
        return (end, None);
    };
    let group = &glyphs[start..end];
    // Rules and overlapping horizontal rows (fractions, matrices, etc.) have
    // their own ink boxes. Only share the marked envelope in linear groups,
    // optionally followed/interspersed by smaller, horizontally disjoint scripts.
    let baseline_size = group
        .iter()
        .filter(|g| g.rise == 0.0)
        .map(|g| g.size)
        .fold(f32::INFINITY, f32::min);
    let linear = baseline_size.is_finite()
        && group.iter().all(|g| g.dec & MATH_RULE == 0)
        && (group.iter().all(|g| g.rise == 0.0)
            || (group
                .iter()
                .all(|g| g.rise == 0.0 || g.size < baseline_size)
                && group
                    .windows(2)
                    .all(|pair| pair[0].x + pair[0].adv <= pair[1].x + 0.01)));
    (end + 1, linear.then_some((extent.rise, -extent.pos_rise)))
}

/// Native interpretation of Word's special border motifs. Word's own PDF
/// exporter uses fixed-size raster masks (and sometimes blank vertical masks).
/// Use the measured period and outer envelope, not the source raster tiles.
/// The clipped local CTM handles both axes and opposite border directions.
fn special_table_edge(
    cs: &mut String,
    coords: [f32; 4],
    stroke: BorderStroke,
    outward_positive: bool,
    period: f32,
) -> bool {
    let [x1, y1, x2, y2] = coords;
    let len = (x2 - x1).hypot(y2 - y1);
    if stroke.is_unsupported_for_length(len) || len <= 0.001 {
        return false;
    }
    let (ux, uy) = ((x2 - x1) / len, (y2 - y1) / len);
    // Positive local y is outward; choose a physical normal rather than
    // rotating both opposing sides in the same direction.
    let normal = if outward_positive { 1.0 } else { -1.0 };
    let (nx, ny) = if (y2 - y1).abs() < 0.001 {
        (0.0, normal)
    } else {
        (normal, 0.0)
    };
    let h = stroke.effective_width();
    cs.push_str(&format!(
        "q {:.5} {:.5} {:.5} {:.5} {:.2} {:.2} cm\n0 {:.3} {:.3} {:.3} re W n\n",
        ux,
        uy,
        nx,
        ny,
        x1,
        y1,
        -h * 0.5,
        len,
        h
    ));
    let cycles = (len / period).ceil() as usize;
    match stroke.kind {
        BorderKind::Wave | BorderKind::DoubleWave => {
            let lw = 0.375;
            // Two same-phase contours share the measured double-wave envelope.
            let (centers, count) = if stroke.kind == BorderKind::DoubleWave {
                ([1.125, -1.125], 2)
            } else {
                ([0.0, 0.0], 1)
            };
            let a = 1.3125;
            cs.push_str(&format!("{:.3} w 1 J 1 j\n", lw));
            for center in centers.into_iter().take(count) {
                cs.push_str(&format!("0 {:.3} m\n", center));
                for i in 0..cycles {
                    let x = i as f32 * period;
                    // Two cubic half-waves. Control ordinates 4A/3 give the
                    // measured peak A at the midpoint of each half-wave.
                    let a4 = a * 4.0 / 3.0;
                    cs.push_str(&format!(
                        "{:.3} {:.3} {:.3} {:.3} {:.3} {:.3} c\n{:.3} {:.3} {:.3} {:.3} {:.3} {:.3} c\n",
                        x+period/6.,center+a4,x+period/3.,center+a4,x+period/2.,center,
                        x+period*2./3.,center-a4,x+period*5./6.,center-a4,x+period,center
                    ));
                }
                cs.push_str("S\n");
            }
        }
        BorderKind::DashDotStroked => {
            // A repeating stroked dash/dot consists of a separated diagonal
            // and closely spaced diagonal hatching. Match the 5.76pt motif
            // period and approximately 1.8pt active outer band from Word.
            cs.push_str("0.360 w 0 J 0 j\n");
            for i in 0..=cycles {
                let x = i as f32 * period;
                for offset in [0.0, 1.44, 2.16, 2.88, 3.60, 4.32] {
                    let a = x + offset;
                    cs.push_str(&format!("{:.3} 1.32 m {:.3} -0.12 l\n", a, a - 1.44));
                }
            }
            cs.push_str("S\n");
        }
        _ => unreachable!(),
    }
    cs.push_str("Q\n");
    true
}

// Native vector paint. Every nondefault stroke isolates its colour and dash
// state so a coloured/dashed edge cannot affect later black rules or text.
fn table_edge(cs: &mut String, coords: [f32; 4], stroke: BorderStroke, outward_positive: bool) {
    use BorderKind::*;
    let [x1, y1, x2, y2] = coords;
    if stroke.width <= 0.0 {
        return;
    }
    let c = stroke.color;
    cs.push_str(&format!(
        "q {:.3} {:.3} {:.3} RG\n",
        ((c >> 16) & 255) as f32 / 255.0,
        ((c >> 8) & 255) as f32 / 255.0,
        (c & 255) as f32 / 255.0
    ));
    if let Some(period) = stroke.special_period() {
        if special_table_edge(cs, coords, stroke, outward_positive, period) {
            cs.push_str("Q\n");
            return;
        }
    }
    let w = stroke.width;
    let (dash, n) = match stroke.kind {
        Dashed => ([3., 1., 0., 0., 0., 0.], 2),
        Dotted => ([1., 1., 0., 0., 0., 0.], 2),
        DotDash => ([3., 1., 1., 1., 0., 0.], 4),
        DotDotDash => ([3., 1., 1., 1., 1., 1.], 6),
        DashSmallGap => ([4., 1., 0., 0., 0., 0.], 2),
        _ => ([0.; 6], 0),
    };
    if n > 0 {
        cs.push('[');
        for d in &dash[..n] {
            cs.push_str(&format!("{:.2} ", d * w));
        }
        cs.push_str("] 0 d\n");
    }
    let (bands, count) = stroke.bands();
    let total: f32 = bands[..count].iter().sum();
    let mut cursor = total * 0.5;
    let sign = if outward_positive { 1.0 } else { -1.0 };
    for (i, band) in bands[..count].iter().copied().enumerate() {
        if i % 2 == 0 && band > 0.0 {
            let offset = (cursor - band * 0.5) * sign;
            let (dx, dy) = if (y1 - y2).abs() < 0.001 {
                (0.0, offset)
            } else {
                (offset, 0.0)
            };
            cs.push_str(&format!(
                "{:.2} w {:.2} {:.2} m {:.2} {:.2} l S\n",
                band,
                x1 + dx,
                y1 + dy,
                x2 + dx,
                y2 + dy
            ));
        }
        cursor -= band;
    }
    cs.push_str("Q\n");
}

/// A subset glyph may appear with more than one semantic character (for
/// example, OpenType MATH braces and parentheses share assembly pieces).
/// Keep the embedded glyph IDs unchanged, allocate additional PDF CIDs
/// only for actual conflicts, and write a CIDToGIDMap for that font.
struct CidAliases {
    next: u32,
    by_pair: BTreeMap<(u16, char), u16>,
}
impl CidAliases {
    fn new(max_gid: u16) -> Self {
        Self {
            next: u32::from(max_gid) + 1,
            by_pair: BTreeMap::new(),
        }
    }
    fn allocate(&mut self, gid: u16, ch: char) -> Option<u16> {
        if let Some(cid) = self.by_pair.get(&(gid, ch)) {
            return Some(*cid);
        }
        let cid = u16::try_from(self.next).ok()?;
        self.next += 1;
        self.by_pair.insert((gid, ch), cid);
        Some(cid)
    }
    fn resolve(&self, gid: u16, ch: char) -> u16 {
        self.by_pair.get(&(gid, ch)).copied().unwrap_or(gid)
    }
    fn mapping(&self) -> Vec<u8> {
        // The CID is a two-byte code; at most 65536 entries are allowed.
        let mut map = Vec::with_capacity(self.next as usize * 2);
        for cid in 0..self.next {
            map.extend_from_slice(&(cid as u16).to_be_bytes());
        }
        for (&(gid, _), &cid) in &self.by_pair {
            let i = usize::from(cid) * 2;
            map[i..i + 2].copy_from_slice(&gid.to_be_bytes());
        }
        map
    }
}

struct Writer {
    buf: Vec<u8>,
    offsets: BTreeMap<usize, usize>,
}

impl Writer {
    fn new() -> Self {
        let mut buf = Vec::new();
        buf.extend_from_slice(b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n");
        Writer {
            buf,
            offsets: BTreeMap::new(),
        }
    }

    fn begin(&mut self, n: usize) {
        self.offsets.insert(n, self.buf.len());
        self.buf
            .extend_from_slice(format!("{} 0 obj\n", n).as_bytes());
    }

    fn end(&mut self) {
        self.buf.extend_from_slice(b"endobj\n");
    }

    fn raw(&mut self, s: &str) {
        self.buf.extend_from_slice(s.as_bytes());
    }

    fn finish(mut self) -> Vec<u8> {
        let xref_at = self.buf.len();
        let n = self.offsets.keys().copied().max().unwrap_or(0) + 1;
        let mut x = format!("xref\n0 {}\n0000000000 65535 f \n", n);
        for i in 1..n {
            let off = self.offsets.get(&i).copied().unwrap_or(0);
            if off == 0 {
                x.push_str("0000000000 00000 f \n");
            } else {
                x.push_str(&format!("{:010} 00000 n \n", off));
            }
        }
        x.push_str(&format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{}\n%%EOF\n",
            n, xref_at
        ));
        self.buf.extend_from_slice(x.as_bytes());
        self.buf
    }
}

fn utf16_hex(c: char) -> String {
    let mut units = [0u16; 2];
    let u = c.encode_utf16(&mut units);
    let mut s = String::new();
    for v in u.iter() {
        s.push_str(&format!("{:04X}", v));
    }
    s
}

/// Subset data and glyph renumbering for one font, indexed like `FontSet` slots.
pub type Subset = (Vec<u8>, BTreeMap<u16, u16>);

/// Per-document cap on accumulated uncompressed vector form streams.
/// Reject before retaining a payload; the regular skipped-image counter
/// reports every placement with no XObject, including strict-mode failure.
const MAX_VECTOR_STREAM_BYTES: usize = 64 * 1024 * 1024;
fn reserve_vector_stream(total: &mut usize, bytes: usize) -> bool {
    if bytes > MAX_VECTOR_STREAM_BYTES.saturating_sub(*total) {
        return false;
    }
    *total += bytes;
    true
}

enum Payload {
    /// Native vector content in the same unit-square space as image XObjects.
    Vector { stream: Vec<u8>, resources: String },
    /// JPEG embeds as DCTDecode without decoding.
    Jpeg {
        w: u32,
        h: u32,
        gray: bool,
        data: Vec<u8>,
    },
    /// Decoded 8-bit pixels, written as a separate RGB plane and an optional alpha plane.
    Raw {
        w: u32,
        h: u32,
        data: Vec<u8>,
        alpha: Option<Vec<u8>>,
        smask: Option<usize>,
    },
}

/// One clickable rectangle on a page: bounds in page space plus the URI index.
struct Annot {
    x0: f32,
    x1: f32,
    y0: f32,
    y1: f32,
    uri: u16,
}

/// Group consecutive glyphs sharing a link id into one rectangle per visual run.
/// Anchors whose bookmark is missing from the document are dropped, since a dead
/// destination would make the reader jump nowhere.
fn page_annots(
    page: &crate::layout::Page,
    links: &[Box<str>],
    anchors: &[(Box<str>, u32)],
) -> Vec<Annot> {
    let mut out = Vec::new();
    for line in page.all_lines() {
        let mut glyphs = crate::layout::without_tabs(&line.glyphs).peekable();
        while let Some(first) = glyphs.next() {
            let uri = first.link;
            let mut last = first;
            while let Some(next) = glyphs.next_if(|g| g.link == uri) {
                last = next;
            }
            let Some(target) = links.get(uri as usize).filter(|_| uri != u16::MAX) else {
                continue;
            };
            if let Some(name) = target.strip_prefix('#') {
                if !anchors.iter().any(|(n, _)| &**n == name) {
                    continue;
                }
            }
            out.push(Annot {
                x0: page.setup.margin_left + first.x,
                x1: page.setup.margin_left + last.x + last.adv,
                y0: line.baseline - first.size * 0.86,
                y1: line.baseline + first.size * 0.26,
                uri,
            });
        }
    }
    out
}

fn alpha_key(a: f32) -> u32 {
    (a.clamp(0.0, 1.0) * 1000.0).round() as u32
}

/// Escape a URI for a PDF literal string.
fn pdf_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    for c in s.chars() {
        match c {
            '(' | ')' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            _ => out.push(c),
        }
    }
    out
}

/// Build a closed path for a floating shape in PDF page coordinates.
/// Word's roundRect preset uses one sixth of the shorter side as its default radius.
fn graphic_path(
    geometry: ShapeGeometry,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    round_radius: f32,
) -> String {
    const K: f32 = 0.5522848;
    if geometry == ShapeGeometry::RightArrow {
        let neck = x + w - w.min(h) * 0.5;
        let points = [
            (x, y + h * 0.25),
            (neck, y + h * 0.25),
            (neck, y),
            (x + w, y + h * 0.5),
            (neck, y + h),
            (neck, y + h * 0.75),
            (x, y + h * 0.75),
        ];
        let mut path = String::new();
        for (i, (px, py)) in points.iter().enumerate() {
            path.push_str(&format!(
                "{px:.2} {py:.2} {} ",
                if i == 0 { "m" } else { "l" }
            ));
        }
        path.push_str("h\n");
        return path;
    }
    if geometry == ShapeGeometry::Star5 {
        let points: Vec<(f32, f32)> = (0..10)
            .map(|i| {
                let a = (i as f32) * std::f32::consts::PI / 5.;
                let rad = if i % 2 == 0 { 1. } else { 0.381966 };
                (a.sin() * rad, a.cos() * rad)
            })
            .collect();
        let xmin = points.iter().map(|p| p.0).fold(f32::INFINITY, f32::min);
        let xmax = points.iter().map(|p| p.0).fold(f32::NEG_INFINITY, f32::max);
        let ymin = points.iter().map(|p| p.1).fold(f32::INFINITY, f32::min);
        let ymax = points.iter().map(|p| p.1).fold(f32::NEG_INFINITY, f32::max);
        let mut path = String::new();
        for (i, (px, py)) in points.iter().enumerate() {
            let px = x + w * (px - xmin) / (xmax - xmin);
            let py = y + h * (py - ymin) / (ymax - ymin);
            path.push_str(&format!(
                "{px:.2} {py:.2} {} ",
                if i == 0 { "m" } else { "l" }
            ));
        }
        path.push_str("h\n");
        return path;
    }
    if geometry == ShapeGeometry::Triangle {
        return format!(
            "{:.2} {:.2} m {:.2} {:.2} l {:.2} {:.2} l h\n",
            x,
            y,
            x + w,
            y,
            x + w / 2.0,
            y + h
        );
    }
    if geometry == ShapeGeometry::Rect {
        return format!("{:.2} {:.2} {:.2} {:.2} re\n", x, y, w, h);
    }
    let mut p = String::new();
    if geometry == ShapeGeometry::Ellipse {
        let (rx, ry) = (w * 0.5, h * 0.5);
        let (cx, cy) = (x + rx, y + ry);
        p.push_str(&format!("{:.2} {:.2} m\n", cx + rx, cy));
        p.push_str(&format!(
            "{:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c\n",
            cx + rx,
            cy + K * ry,
            cx + K * rx,
            cy + ry,
            cx,
            cy + ry
        ));
        p.push_str(&format!(
            "{:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c\n",
            cx - K * rx,
            cy + ry,
            cx - rx,
            cy + K * ry,
            cx - rx,
            cy
        ));
        p.push_str(&format!(
            "{:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c\n",
            cx - rx,
            cy - K * ry,
            cx - K * rx,
            cy - ry,
            cx,
            cy - ry
        ));
        p.push_str(&format!(
            "{:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c\n",
            cx + K * rx,
            cy - ry,
            cx + rx,
            cy - K * ry,
            cx + rx,
            cy
        ));
    } else {
        let r = (if round_radius > 0.0 {
            round_radius
        } else {
            w.min(h) / 6.0
        })
        .max(0.0)
        .min(w.min(h) * 0.5);
        p.push_str(&format!("{:.2} {:.2} m\n", x + r, y));
        p.push_str(&format!("{:.2} {:.2} l\n", x + w - r, y));
        p.push_str(&format!(
            "{:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c\n",
            x + w - r + K * r,
            y,
            x + w,
            y + r - K * r,
            x + w,
            y + r
        ));
        p.push_str(&format!("{:.2} {:.2} l\n", x + w, y + h - r));
        p.push_str(&format!(
            "{:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c\n",
            x + w,
            y + h - r + K * r,
            x + w - r + K * r,
            y + h,
            x + w - r,
            y + h
        ));
        p.push_str(&format!("{:.2} {:.2} l\n", x + r, y + h));
        p.push_str(&format!(
            "{:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c\n",
            x + r - K * r,
            y + h,
            x,
            y + h - r + K * r,
            x,
            y + h - r
        ));
        p.push_str(&format!("{:.2} {:.2} l\n", x, y + r));
        p.push_str(&format!(
            "{:.2} {:.2} {:.2} {:.2} {:.2} {:.2} c\n",
            x,
            y + r - K * r,
            x + r - K * r,
            y,
            x + r,
            y
        ));
    }
    p.push_str("h\n");
    p
}

/// Word tiles a two-color 8 by 8 mask at 600 dpi. Bits run from the
/// top-left, MSB first. A zero selects the foreground. Keep the page
/// origin fixed across separate runs, tab advances and wrapped lines.
fn write_hatch(w: &mut Writer, obj: usize, paint: ShadingPattern, height: f32) {
    use crate::model::Hatch::*;
    let mask: [u8; 8] = match paint.hatch {
        HorzStripe => [0, 0, 0, 0, 255, 255, 255, 255],
        VertStripe => [0x0f; 8],
        ReverseDiagStripe => std::array::from_fn(|i| 0x0fu8.rotate_right(i as u32)),
        DiagStripe => std::array::from_fn(|i| 0xf0u8.rotate_left(i as u32)),
        HorzCross => [0x0f, 0x0f, 0x0f, 0x0f, 0xf0, 0xf0, 0xf0, 0xf0],
        DiagCross => [0, 0x81, 0xc3, 0x81, 0, 0x18, 0x3c, 0x18],
        ThinHorzStripe => [0, 0, 255, 255, 255, 255, 255, 255],
        ThinVertStripe => [0x3f; 8],
        ThinReverseDiagStripe => std::array::from_fn(|i| 0x3fu8.rotate_right(i as u32)),
        ThinDiagStripe => std::array::from_fn(|i| 0xfcu8.rotate_left(i as u32)),
        ThinHorzCross => [0, 0, 0x3f, 0x3f, 0x3f, 0x3f, 0x3f, 0x3f],
        ThinDiagCross => [0x27, 0x8f, 0x8f, 0x27, 0x72, 0xf8, 0xf8, 0x72],
    };
    let tile = "q 0.96 0 0 0.96 0 0 cm /Tile Do Q";
    w.begin(obj);
    w.raw(&format!(
        "<< /Type /Pattern /PatternType 1 /PaintType 1 /TilingType 2 /BBox [0 0 0.96 0.96] /XStep 0.96 /YStep 0.96 /Matrix [1 0 0 1 0 {height:.2}] /Resources << /XObject << /Tile {} 0 R >> >> /Length {} >>\nstream\n{tile}\nendstream\n",
        obj + 1, tile.len()
    ));
    w.end();
    w.begin(obj + 1);
    let [r, g, b] = paint.foreground;
    let [x, y, z] = paint.background;
    w.raw(&format!(
        "<< /Type /XObject /Subtype /Image /Width 8 /Height 8 /ColorSpace [/Indexed /DeviceRGB 1 <{r:02X}{g:02X}{b:02X}{x:02X}{y:02X}{z:02X}>] /BitsPerComponent 1 /Interpolate false /Length 8 >>\nstream\n"
    ));
    w.buf.extend_from_slice(&mask);
    w.raw("\nendstream\n");
    w.end();
}

pub fn write_pdf(
    layout: &Layout,
    set: &FontSet,
    subsets: &[Subset],
    media: &[crate::image::Media],
    out: &Path,
) -> std::io::Result<usize> {
    write_pdf_report(layout, set, subsets, media, out).map(|(bytes, _)| bytes)
}

/// Report failed image placements alongside bytes written; callers can distinguish partial output.
pub(crate) fn write_pdf_report(
    layout: &Layout,
    set: &FontSet,
    subsets: &[Subset],
    media: &[crate::image::Media],
    out: &Path,
) -> std::io::Result<(usize, usize)> {
    let n_pages = layout.pages.len();
    let n_slots = subsets.len();
    let annots: Vec<Vec<Annot>> = layout
        .pages
        .iter()
        .map(|p| page_annots(p, &layout.links.uris, &layout.anchors))
        .collect();
    let n_annots: usize = annots.iter().map(|a| a.len()).sum();
    let first_page = 3usize;
    let first_content = first_page + n_pages;
    let first_annot = first_content + n_pages;
    // Each font takes 5 objects: Type0, CIDFont, FontDescriptor, FontFile2, ToUnicode.
    let first_font = first_annot + n_annots;
    let obj_type0 = |k: usize| first_font + k * 5;

    let mut widths: Vec<BTreeMap<u16, i32>> = vec![BTreeMap::new(); n_slots];
    let mut to_unicode: Vec<BTreeMap<u16, char>> = vec![BTreeMap::new(); n_slots];
    let mut aliases: Vec<CidAliases> = subsets
        .iter()
        .map(|s| CidAliases::new(s.1.values().copied().max().unwrap_or(0)))
        .collect();
    let mut math_gids: Vec<std::collections::BTreeSet<u16>> = (0..n_slots)
        .map(|_| std::collections::BTreeSet::new())
        .collect();
    let mut requested = vec![false; set.len()];
    let mut invalid_slot = false;
    let mut cid_overflow = false;
    let mut record = |g: &crate::layout::Glyph| {
        if g.ch == '\t' || g.dec & (crate::layout::MATH_RULE | crate::layout::MATH_EXTENT) != 0 {
            return;
        }
        let k = g.slot as usize;
        if k >= requested.len() || k >= subsets.len() {
            invalid_slot = true;
            return;
        }
        requested[k] = true;
        let map = &subsets[k].1;
        let new = match map.get(&g.gid) {
            Some(v) => *v,
            None => return,
        };
        let is_math = g.dec & crate::layout::MATH_GLYPH != 0;
        let math_conflict = is_math || math_gids[k].contains(&new);
        if is_math {
            math_gids[k].insert(new);
        }
        // Scope new aliases to occurrences involving a math glyph. Normal
        // fonts without math semantic conflicts retain identical PDF bytes.
        let cid = if math_conflict && to_unicode[k].get(&new).is_some_and(|c| *c != g.ch) {
            match aliases[k].allocate(new, g.ch) {
                Some(cid) => cid,
                None => {
                    cid_overflow = true;
                    return;
                }
            }
        } else {
            new
        };
        if !widths[k].contains_key(&cid) {
            let upem = match set.face(k) {
                Some(f) => f.units_per_em() as f32,
                None => 1000.0,
            };
            let w = match set.face(k) {
                Some(f) => {
                    f.glyph_hor_advance(ttf_parser::GlyphId(g.gid)).unwrap_or(0) as f32 * 1000.0
                        / upem
                }
                None => 0.0,
            };
            widths[k].insert(cid, w.round() as i32);
        }
        to_unicode[k].entry(cid).or_insert(g.ch);
    };
    for page in &layout.pages {
        for line in page.all_lines() {
            for g in &line.glyphs {
                record(g);
            }
        }
        for mark in &page.marks {
            for g in &mark.glyphs {
                record(g);
            }
        }
    }
    drop(record);
    if cid_overflow {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "math semantic CID capacity exceeded",
        ));
    }
    if invalid_slot {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "invalid font slot",
        ));
    }
    // The public PDF writer also checks requested glyph faces, even when a
    // supplied subset omits their glyph mapping. Do not bypass the renderer's
    // embedding restrictions by constructing a raw Subset manually.
    for (k, used) in requested.into_iter().enumerate() {
        if !used {
            continue;
        }
        let face = set.face(k).ok_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::InvalidData, "missing used font face")
        })?;
        if let Some(raw) = crate::subset::embedding_metadata(&face)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::PermissionDenied, e))?
        {
            let embedded = ttf_parser::Face::parse(&subsets[k].0, 0)
                .ok()
                .and_then(|f| f.raw_face().table(ttf_parser::Tag::from_bytes(b"OS/2")));
            if embedded != Some(raw) {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "subset lost source font embedding metadata",
                ));
            }
        }
    }

    let mut w = Writer::new();

    w.begin(1);
    w.raw("<< /Type /Catalog /Pages 2 0 R >>\n");
    w.end();

    w.begin(2);
    let kids: Vec<String> = (0..n_pages)
        .map(|i| format!("{} 0 R", first_page + i))
        .collect();
    w.raw(&format!(
        "<< /Type /Pages /Kids [{}] /Count {} >>\n",
        kids.join(" "),
        n_pages
    ));
    w.end();

    let font_res: String = (0..n_slots)
        .filter(|&k| !widths[k].is_empty())
        .map(|k| format!("/F{} {} 0 R ", k + 1, obj_type0(k)))
        .collect();

    // Image objects follow all font objects; only page-referenced media gets an object number.
    let mut used: std::collections::BTreeSet<usize> = std::collections::BTreeSet::new();
    for p in &layout.pages {
        for im in p.all_images() {
            used.insert(im.id);
        }
    }
    let mut img_obj: BTreeMap<usize, usize> = BTreeMap::new();
    let mut payload: BTreeMap<usize, Payload> = BTreeMap::new();
    let mut next_obj = first_font + n_slots * 5;
    let alias_obj: Vec<Option<usize>> = aliases
        .iter()
        .map(|a| {
            if a.by_pair.is_empty() {
                None
            } else {
                let id = next_obj;
                next_obj += 1;
                Some(id)
            }
        })
        .collect();
    let mut vector_bytes = 0usize;
    for id in used {
        let Some(m) = media.get(id) else { continue };
        match m.kind {
            crate::image::Kind::Chart | crate::image::Kind::Shape => continue,
            crate::image::Kind::Svg | crate::image::Kind::Emf | crate::image::Kind::Wmf => {
                let form = match m.kind {
                    crate::image::Kind::Svg => {
                        crate::image::svg_form(&m.bytes).map(|f| (f.stream, f.resources))
                    }
                    crate::image::Kind::Emf => {
                        crate::image::emf_form(&m.bytes).map(|s| (s, String::new()))
                    }
                    crate::image::Kind::Wmf => {
                        crate::image::wmf_form(&m.bytes).map(|s| (s, String::new()))
                    }
                    _ => unreachable!(),
                };
                let Some((stream, resources)) = form else {
                    continue;
                };
                let Some(size) = stream.len().checked_add(resources.len()) else {
                    continue;
                };
                if !reserve_vector_stream(&mut vector_bytes, size) {
                    continue;
                }
                img_obj.insert(id, next_obj);
                next_obj += 1;
                payload.insert(id, Payload::Vector { stream, resources });
            }
            crate::image::Kind::Jpeg => {
                let Some((w, h, c)) = crate::image::jpeg_info(&m.bytes) else {
                    continue;
                };
                if c != 1 && c != 3 {
                    continue;
                }
                img_obj.insert(id, next_obj);
                next_obj += 1;
                payload.insert(
                    id,
                    Payload::Jpeg {
                        w,
                        h,
                        gray: c == 1,
                        data: m.bytes.clone(),
                    },
                );
            }
            crate::image::Kind::Png | crate::image::Kind::Gif => {
                let decoded = match m.kind {
                    crate::image::Kind::Png => crate::image::png_decode(&m.bytes),
                    crate::image::Kind::Gif => crate::image::gif_decode(&m.bytes),
                    _ => unreachable!(),
                };
                let Some(d) = decoded else {
                    continue;
                };
                let (rgb, alpha) = if d.channels == 4 {
                    let n = d.pixels.len() / 4;
                    let mut rgb = Vec::with_capacity(n * 3);
                    let mut a = Vec::with_capacity(n);
                    for px in d.pixels.as_chunks::<4>().0 {
                        rgb.extend_from_slice(&px[..3]);
                        a.push(px[3]);
                    }
                    (rgb, Some(a))
                } else {
                    (d.pixels, None)
                };
                img_obj.insert(id, next_obj);
                next_obj += 1;
                let smask = if alpha.is_some() {
                    let s = next_obj;
                    next_obj += 1;
                    Some(s)
                } else {
                    None
                };
                payload.insert(
                    id,
                    Payload::Raw {
                        w: d.w,
                        h: d.h,
                        data: rgb,
                        alpha,
                        smask,
                    },
                );
            }
        }
    }

    // Page alpha states for watermarks and floating header/footer shapes follow the image objects.
    let mut gs_obj: BTreeMap<u32, usize> = BTreeMap::new();
    for page in &layout.pages {
        let mut alphas: Vec<f32> = page.marks.iter().map(|m| m.alpha).collect();
        for g in page.all_graphics() {
            match g {
                PageGraphic::Rect { fill, stroke, .. } => {
                    if let Some((_, a)) = fill {
                        alphas.push(*a);
                    }
                    if let Some((_, a, _)) = stroke {
                        alphas.push(*a);
                    }
                }
                PageGraphic::Line { alpha, .. } | PageGraphic::Path { alpha, .. } => {
                    alphas.push(*alpha)
                }
                PageGraphic::TableEdge { .. } | PageGraphic::PatternRect { .. } => {}
            }
        }
        for a in alphas {
            if a < 0.999 {
                let key = alpha_key(a);
                if let std::collections::btree_map::Entry::Vacant(e) = gs_obj.entry(key) {
                    e.insert(next_obj);
                    next_obj += 1;
                }
            }
        }
    }

    let mut hatches = BTreeMap::new();
    for (i, page) in layout.pages.iter().enumerate() {
        let height = page.setup.height.to_bits();
        let mut patterns = String::new();
        let mut used_patterns = std::collections::BTreeSet::new();
        for paint in page
            .all_lines()
            .filter(|line| line.box_offsets.is_some())
            .flat_map(|line| line.glyphs.iter().filter_map(|g| g.pattern))
            .chain(page.rects.iter().filter_map(|r| r.pattern))
            .chain(page.all_graphics().filter_map(|g| match g {
                PageGraphic::PatternRect { pattern, .. } => Some(*pattern),
                _ => None,
            }))
        {
            if used_patterns.insert(paint) {
                let obj = hatches.entry((paint, height)).or_insert_with(|| {
                    let obj = next_obj;
                    next_obj += 2;
                    obj
                });
                patterns.push_str(&format!("/P{obj} {obj} 0 R "));
            }
        }
        if !patterns.is_empty() {
            patterns = format!("/Pattern << {patterns}>> ");
        }
        let mut xres = String::new();
        let mut seen = std::collections::BTreeSet::new();
        for im in page.all_images() {
            if let Some(&obj) = img_obj.get(&im.id) {
                if seen.insert(im.id) {
                    xres.push_str(&format!("/Im{} {} 0 R ", im.id, obj));
                }
            }
        }
        let xobj = if xres.is_empty() {
            String::new()
        } else {
            format!("/XObject << {}>> ", xres)
        };
        let mut gs_res = String::new();
        let mut seen_gs = std::collections::BTreeSet::new();
        let mut want_gs: Vec<f32> = page.marks.iter().map(|m| m.alpha).collect();
        for g in page.all_graphics() {
            match g {
                PageGraphic::Rect { fill, stroke, .. } => {
                    if let Some((_, a)) = fill {
                        want_gs.push(*a);
                    }
                    if let Some((_, a, _)) = stroke {
                        want_gs.push(*a);
                    }
                }
                PageGraphic::Line { alpha, .. } | PageGraphic::Path { alpha, .. } => {
                    want_gs.push(*alpha)
                }
                PageGraphic::TableEdge { .. } | PageGraphic::PatternRect { .. } => {}
            }
        }
        for alpha in want_gs {
            if alpha < 0.999 {
                let key = alpha_key(alpha);
                if seen_gs.insert(key) {
                    if let Some(&obj) = gs_obj.get(&key) {
                        gs_res.push_str(&format!("/GS{} {} 0 R ", key, obj));
                    }
                }
            }
        }
        let gst = if gs_res.is_empty() {
            String::new()
        } else {
            format!("/ExtGState << {}>> ", gs_res)
        };
        let base = first_annot + annots[..i].iter().map(|a| a.len()).sum::<usize>();
        let refs: Vec<String> = (0..annots[i].len())
            .map(|k| format!("{} 0 R", base + k))
            .collect();
        let ann = if refs.is_empty() {
            String::new()
        } else {
            format!("/Annots [{}] ", refs.join(" "))
        };
        w.begin(first_page + i);
        w.raw(&format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {:.2} {:.2}] /Resources << /Font << {}>> {}{}{patterns}>> /Contents {} 0 R {}>>\n",
            page.setup.width,
            page.setup.height,
            font_res,
            xobj,
            gst,
            first_content + i,
            ann
        ));
        w.end();
        let mut cs = String::new();
        let push_fill_stroke = |cs: &mut String, col: u32| {
            if col == 0 {
                cs.push_str("0 g 0 G\n");
            } else {
                let (rr, gg, bb) = ((col >> 16) & 0xff, (col >> 8) & 0xff, col & 0xff);
                cs.push_str(&format!(
                    "{:.3} {:.3} {:.3} rg {:.3} {:.3} {:.3} RG\n",
                    rr as f32 / 255.0,
                    gg as f32 / 255.0,
                    bb as f32 / 255.0,
                    rr as f32 / 255.0,
                    gg as f32 / 255.0,
                    bb as f32 / 255.0
                ));
            }
        };
        let paint_image = |cs: &mut String, im: &crate::layout::PlacedImage| {
            if !img_obj.contains_key(&im.id) {
                return;
            }
            let px = page.setup.margin_left + im.x;
            let py = im.y;
            let (w, h) = (im.w, im.h);
            let [cl, ct, cr, cb] = im.crop;
            let cropped = cl > 1e-4 || ct > 1e-4 || cr > 1e-4 || cb > 1e-4;
            let rotated = im.rotation.abs() > 1e-4;
            if !cropped && !rotated {
                cs.push_str(&format!(
                    "q {:.2} 0 0 {:.2} {:.2} {:.2} cm /Im{} Do Q\n",
                    w, h, px, py, im.id
                ));
                return;
            }
            cs.push_str("q\n");
            if rotated {
                let (sr, cr) = im.rotation.to_radians().sin_cos();
                let (a, b, c, d) = (cr, -sr, sr, cr);
                let cx = px + w * 0.5;
                let cy = py + h * 0.5;
                let e = cx - a * cx - c * cy;
                let f = cy - b * cx - d * cy;
                cs.push_str(&format!(
                    "{:.5} {:.5} {:.5} {:.5} {:.2} {:.2} cm\n",
                    a, b, c, d, e, f
                ));
            }
            if cropped {
                let sw = (1.0 - cl - cr).max(0.01);
                let sh = (1.0 - ct - cb).max(0.01);
                let iw = w / sw;
                let ih = h / sh;
                let ix = px - w * cl / sw;
                let iy = py - h * cb / sh;
                cs.push_str(&format!(
                    "{:.2} {:.2} {:.2} {:.2} re W n\n{:.2} 0 0 {:.2} {:.2} {:.2} cm /Im{} Do\n",
                    px, py, w, h, iw, ih, ix, iy, im.id
                ));
            } else {
                cs.push_str(&format!(
                    "{:.2} 0 0 {:.2} {:.2} {:.2} cm /Im{} Do\n",
                    w, h, px, py, im.id
                ));
            }
            cs.push_str("Q\n");
        };
        let paint_pattern =
            |cs: &mut String, pattern: ShadingPattern, x: f32, y: f32, w: f32, h: f32| {
                let obj = hatches[&(pattern, height)];
                cs.push_str(&format!(
                    "q /Pattern cs /P{obj} scn {x:.2} {y:.2} {w:.2} {h:.2} re f Q\n"
                ));
            };
        let paint_graphic = |cs: &mut String, g: &PageGraphic| match g {
            PageGraphic::PatternRect {
                x,
                y,
                w,
                h,
                pattern,
            } => paint_pattern(cs, *pattern, *x, *y, *w, *h),
            PageGraphic::Rect {
                x,
                y,
                w: rw,
                h: rh,
                geometry,
                round_radius,
                rotation,
                fill,
                stroke,
            } => {
                let tf = if rotation.abs() > 0.0001 {
                    let (sr, cr) = rotation.to_radians().sin_cos();
                    let (a, b, c, d) = (cr, -sr, sr, cr);
                    let cx = x + rw * 0.5;
                    let cy = y + rh * 0.5;
                    let e = cx - a * cx - c * cy;
                    let f = cy - b * cx - d * cy;
                    format!("{:.5} {:.5} {:.5} {:.5} {:.2} {:.2} cm\n", a, b, c, d, e, f)
                } else {
                    String::new()
                };
                if let Some((col, alpha)) = fill {
                    let (rr, gg, bb) = (
                        ((col >> 16) & 0xff) as f32 / 255.0,
                        ((col >> 8) & 0xff) as f32 / 255.0,
                        (col & 0xff) as f32 / 255.0,
                    );
                    cs.push_str("q\n");
                    if *alpha < 0.999 {
                        cs.push_str(&format!("/GS{} gs\n", alpha_key(*alpha)));
                    }
                    cs.push_str(&format!(
                        "{:.3} {:.3} {:.3} rg\n{}{}f\nQ\n",
                        rr,
                        gg,
                        bb,
                        tf,
                        graphic_path(*geometry, *x, *y, *rw, *rh, *round_radius)
                    ));
                }
                if let Some((col, alpha, lw)) = stroke {
                    let (rr, gg, bb) = (
                        ((col >> 16) & 0xff) as f32 / 255.0,
                        ((col >> 8) & 0xff) as f32 / 255.0,
                        (col & 0xff) as f32 / 255.0,
                    );
                    cs.push_str("q\n");
                    if *alpha < 0.999 {
                        cs.push_str(&format!("/GS{} gs\n", alpha_key(*alpha)));
                    }
                    cs.push_str(&format!(
                        "{:.3} {:.3} {:.3} RG\n{:.2} w\n{}{}S\nQ\n",
                        rr,
                        gg,
                        bb,
                        lw,
                        tf,
                        graphic_path(*geometry, *x, *y, *rw, *rh, *round_radius)
                    ));
                }
            }
            PageGraphic::Path {
                commands,
                fill,
                stroke,
                alpha,
            } => {
                use crate::layout::PathCommand;
                cs.push_str("q\n");
                if *alpha < 0.999 {
                    cs.push_str(&format!("/GS{} gs\n", alpha_key(*alpha)));
                }
                if let Some(c) = fill {
                    push_fill_stroke(cs, *c);
                }
                if let Some((c, w)) = stroke {
                    let (r, g, b) = (
                        ((c >> 16) & 255) as f32 / 255.,
                        ((c >> 8) & 255) as f32 / 255.,
                        (c & 255) as f32 / 255.,
                    );
                    cs.push_str(&format!("{r:.3} {g:.3} {b:.3} RG {w:.2} w 1 j 1 J\n"));
                }
                for cmd in commands {
                    match cmd {
                        PathCommand::Move(x, y) => cs.push_str(&format!("{x:.2} {y:.2} m\n")),
                        PathCommand::Line(x, y) => cs.push_str(&format!("{x:.2} {y:.2} l\n")),
                        PathCommand::Cubic(x1, y1, x2, y2, x3, y3) => cs.push_str(&format!(
                            "{x1:.2} {y1:.2} {x2:.2} {y2:.2} {x3:.2} {y3:.2} c\n"
                        )),
                        PathCommand::Close => cs.push_str("h\n"),
                    }
                }
                cs.push_str(match (fill, stroke) {
                    (Some(_), Some(_)) => "B\n",
                    (Some(_), None) => "f\n",
                    (None, Some(_)) => "S\n",
                    _ => "n\n",
                });
                cs.push_str("Q\n");
            }
            PageGraphic::TableEdge {
                x1,
                y1,
                x2,
                y2,
                stroke,
                outward_positive,
            } => {
                table_edge(cs, [*x1, *y1, *x2, *y2], *stroke, *outward_positive);
            }
            PageGraphic::Line {
                x1,
                y1,
                x2,
                y2,
                color,
                alpha,
                width,
            } => {
                let (rr, gg, bb) = (
                    ((color >> 16) & 0xff) as f32 / 255.0,
                    ((color >> 8) & 0xff) as f32 / 255.0,
                    (color & 0xff) as f32 / 255.0,
                );
                cs.push_str("q\n");
                if *alpha < 0.999 {
                    cs.push_str(&format!("/GS{} gs\n", alpha_key(*alpha)));
                }
                cs.push_str(&format!(
                    "{:.3} {:.3} {:.3} RG\n{:.2} w {:.2} {:.2} m {:.2} {:.2} l S\nQ\n",
                    rr, gg, bb, width, x1, y1, x2, y2
                ));
            }
        };
        // Inline images can have transparent pixels. Paint run bands under
        // those images, above the paragraph and cell fills.
        let math_faces = std::cell::OnceCell::new();
        let paint_backgrounds = |cs: &mut String, lines: &[crate::layout::Line]| {
            for line in lines {
                let Some([top, _]) = line.box_offsets else {
                    continue;
                };
                let bottom = top - line.background_height;
                let mut i = 0;
                let mut math_end = 0;
                let mut math_band = None;
                while i < line.glyphs.len() {
                    let g = &line.glyphs[i];
                    let math = g.dec & crate::layout::MATH_GLYPH != 0;
                    if math && i >= math_end {
                        (math_end, math_band) = linear_math_background(&line.glyphs, i);
                    }
                    if g.highlight.is_none() && g.pattern.is_none() {
                        i += 1;
                        continue;
                    };
                    let left = g.x;
                    let mut right = g.x + g.adv;
                    // Nested operands and scripts keep their own ink bounds.
                    // Baseline runs in a proven linear group share its envelope.
                    let (top, bottom) = if math {
                        let faces = math_faces.get_or_init(|| set.faces());
                        let Some(face) = faces.get(g.slot as usize).and_then(Option::as_ref) else {
                            i += 1;
                            continue;
                        };
                        let Some(bounds) = face.glyph_bounding_box(ttf_parser::GlyphId(g.gid))
                        else {
                            i += 1;
                            continue;
                        };
                        let scale = g.size / face.units_per_em() as f32;
                        let own = (
                            g.rise + bounds.y_max as f32 * scale,
                            g.rise + bounds.y_min as f32 * scale,
                        );
                        if g.rise == 0.0 {
                            math_band.unwrap_or(own)
                        } else {
                            own
                        }
                    } else {
                        (top, bottom)
                    };
                    i += 1;
                    while !math && i < line.glyphs.len() {
                        let next = &line.glyphs[i];
                        if next.dec & crate::layout::MATH_GLYPH != 0
                            || next.highlight != g.highlight
                            || next.pattern != g.pattern
                        {
                            break;
                        }
                        right = right.max(next.x + next.adv);
                        i += 1;
                    }
                    if right > left && top > bottom {
                        cs.push_str("q ");
                        if let Some(paint) = g.pattern {
                            let obj = hatches[&(paint, height)];
                            cs.push_str(&format!("/Pattern cs /P{obj} scn "));
                        } else if let Some(color) = g.highlight {
                            let r = ((color >> 16) & 255) as f32 / 255.;
                            let g = ((color >> 8) & 255) as f32 / 255.;
                            let b = (color & 255) as f32 / 255.;
                            if r == g && g == b {
                                cs.push_str(&format!("{:.3} g ", r));
                            } else {
                                cs.push_str(&format!("{:.3} {:.3} {:.3} rg ", r, g, b));
                            }
                        }
                        cs.push_str(&format!(
                            "{:.2} {:.2} {:.2} {:.2} re f Q\n",
                            page.setup.margin_left + left,
                            line.baseline + bottom,
                            right - left,
                            top - bottom
                        ));
                    }
                }
            }
        };
        let paint_lines = |cs: &mut String, lines: &[crate::layout::Line]| {
            let mut decos: Vec<(f32, f32, f32, f32, f32, u32)> = Vec::new();
            let mut cur_color = 0u32;
            cs.push_str("BT\n");
            for line in lines {
                if line.glyphs.is_empty() {
                    continue;
                }
                let mut i = 0;
                // Preserve the existing TJ offsets and decoration spans across
                // tabs. Only lines with a background marker need a scratch buffer.
                let ink;
                let g = if line.glyphs.iter().any(|g| g.ch == '\t') {
                    ink = crate::layout::without_tabs(&line.glyphs)
                        .cloned()
                        .collect::<Vec<_>>();
                    &ink
                } else {
                    &line.glyphs
                };
                while i < g.len() {
                    let size = g[i].size;
                    let dec = g[i].dec;
                    let slot = g[i].slot;
                    let rise = g[i].rise;
                    let col = g[i].color.unwrap_or(0);
                    let start = i;
                    while i < g.len()
                        && g[i].size == size
                        && g[i].dec == dec
                        && g[i].slot == slot
                        && g[i].rise == rise
                        && g[i].color.unwrap_or(0) == col
                    {
                        i += 1;
                    }
                    let seg = &g[start..i];
                    if dec & crate::layout::MATH_EXTENT != 0 {
                        continue;
                    }
                    if dec & crate::layout::MATH_RULE != 0 {
                        for gl in seg {
                            let x = page.setup.margin_left + gl.x;
                            let y = line.baseline + gl.rise;
                            let dy = if gl.gid == crate::layout::MATH_SEGMENT_GID {
                                gl.pos_rise
                            } else {
                                0.
                            };
                            decos.push((x, y, x + gl.adv, y + dy, gl.size, col));
                        }
                        continue;
                    }
                    let map = match subsets.get(slot as usize) {
                        Some(s) => &s.1,
                        None => continue,
                    };
                    let wk = &widths[slot as usize];
                    let mut tj = String::from("[");
                    let mut prev: Option<(f32, f32)> = None;
                    let mut n = 0;
                    for gl in seg {
                        let Some(&gid) = map.get(&gl.gid) else {
                            continue;
                        };
                        let gid = aliases[slot as usize].resolve(gid, gl.ch);
                        if let Some((px, padv)) = prev {
                            // TJ offsets absorb the gap between layout position and cumulative advance; tab jumps ride on this.
                            let adj = -(gl.x - (px + padv)) * 1000.0 / size;
                            if adj.abs() >= 0.5 {
                                tj.push_str(&format!("{:.1} ", adj));
                            }
                        }
                        tj.push_str(&format!("<{:04X}> ", gid));
                        let adv = wk.get(&gid).copied().unwrap_or(0) as f32 / 1000.0 * size;
                        prev = Some((gl.x, adv));
                        n += 1;
                    }
                    if n == 0 {
                        continue;
                    }
                    if col != cur_color {
                        push_fill_stroke(cs, col);
                        cur_color = col;
                    }
                    tj.push_str("] TJ\n");
                    let bold = dec & DEC_BOLD != 0;
                    let shear = if dec & DEC_ITALIC != 0 { 0.21 } else { 0.0 };
                    let x0 = page.setup.margin_left + seg[0].x;
                    let baseline = line.baseline + rise;
                    cs.push_str(&format!("/F{} {:.2} Tf\n", slot + 1, size));
                    cs.push_str(&format!("{} Tr\n", if bold { 2 } else { 0 }));
                    if bold {
                        cs.push_str(&format!("{:.4} w\n", (size / 35.0).max(0.2)));
                    }
                    cs.push_str(&format!(
                        "1 0 {:.3} 1 {:.2} {:.2} Tm\n{}",
                        shear, x0, baseline, tj
                    ));
                    let tail = &seg[seg.len() - 1];
                    let x1 = page.setup.margin_left + tail.x + tail.adv;
                    let lw = (size * 0.06).max(0.4);
                    if dec & DEC_UNDERLINE != 0 {
                        let y = baseline - size * 0.13;
                        decos.push((x0, y, x1, y, lw, col));
                    }
                    if dec & DEC_STRIKE != 0 {
                        let y = baseline + size * 0.26;
                        decos.push((x0, y, x1, y, lw, col));
                    }
                }
            }
            cs.push_str("0 Tr\nET\n");
            if !decos.is_empty() {
                cs.push_str("q 0 G\n");
                let mut dcol = 0u32;
                for (x0, y0, x1, y1, lw, col) in &decos {
                    if *col != dcol {
                        if *col == 0 {
                            cs.push_str("0 G\n");
                        } else {
                            let (rr, gg, bb) =
                                ((*col >> 16) & 0xff, (*col >> 8) & 0xff, *col & 0xff);
                            cs.push_str(&format!(
                                "{:.3} {:.3} {:.3} RG\n",
                                rr as f32 / 255.0,
                                gg as f32 / 255.0,
                                bb as f32 / 255.0
                            ));
                        }
                        dcol = *col;
                    }
                    cs.push_str(&format!(
                        "{:.2} w {:.2} {:.2} m {:.2} {:.2} l S\n",
                        lw, x0, y0, x1, y1
                    ));
                }
                cs.push_str("Q\n");
            }
        };
        let paint_layer = |cs: &mut String, layer: &crate::layout::ShapeLayer| {
            cs.push_str("q\n0 g 0 G\n");
            for g in &layer.graphics {
                paint_graphic(cs, g);
            }
            paint_backgrounds(cs, &layer.lines);
            for im in &layer.images {
                paint_image(cs, im);
            }
            if !layer.lines.is_empty() {
                paint_lines(cs, &layer.lines);
            }
            cs.push_str("Q\n");
        };
        for layer in page.shape_layers.iter().filter(|l| l.behind) {
            paint_layer(&mut cs, layer);
        }
        // Table/cell background fills sit behind placed images and text.
        if page
            .rects
            .iter()
            .any(|r| r.fill.is_some() || r.pattern.is_some())
        {
            cs.push_str("q\n");
            for r in &page.rects {
                if let Some(pattern) = r.pattern {
                    paint_pattern(
                        &mut cs,
                        pattern,
                        page.setup.margin_left + r.x,
                        r.y,
                        r.w,
                        r.h,
                    );
                } else if let Some(c) = r.fill {
                    let (rr, gg, bb) = ((c >> 16) & 0xff, (c >> 8) & 0xff, c & 0xff);
                    if r.paragraph_band && rr == gg && gg == bb {
                        cs.push_str(&format!(
                            "{:.3} g {:.2} {:.2} {:.2} {:.2} re f\n",
                            rr as f32 / 255.0,
                            page.setup.margin_left + r.x,
                            r.y,
                            r.w,
                            r.h
                        ));
                        continue;
                    }
                    cs.push_str(&format!(
                        "{:.3} {:.3} {:.3} rg {:.2} {:.2} {:.2} {:.2} re f\n",
                        rr as f32 / 255.0,
                        gg as f32 / 255.0,
                        bb as f32 / 255.0,
                        page.setup.margin_left + r.x,
                        r.y,
                        r.w,
                        r.h
                    ));
                }
            }
            cs.push_str("Q\n");
        }
        paint_backgrounds(&mut cs, &page.lines);
        for im in &page.images {
            paint_image(&mut cs, im);
        }
        if page.rects.iter().any(|r| r.lw > 0.0) {
            cs.push_str("q 0 G\n");
            for r in &page.rects {
                if r.lw <= 0.0 {
                    continue;
                }
                let x = page.setup.margin_left + r.x;
                if let Some((stroke, outward_positive)) = r.border_paint {
                    table_edge(
                        &mut cs,
                        [x, r.y, x + r.w, r.y + r.h],
                        stroke,
                        outward_positive,
                    );
                } else if r.h == 0.0 || r.w == 0.0 {
                    cs.push_str(&format!(
                        "{:.2} w {:.2} {:.2} m {:.2} {:.2} l S\n",
                        r.lw,
                        x,
                        r.y,
                        x + r.w,
                        r.y + r.h
                    ));
                } else {
                    cs.push_str(&format!(
                        "{:.2} w {:.2} {:.2} {:.2} {:.2} re S\n",
                        r.lw, x, r.y, r.w, r.h
                    ));
                }
            }
            cs.push_str("Q\n");
        }
        for g in &page.graphics {
            paint_graphic(&mut cs, g);
        }
        // Text watermarks sit behind the page text, rotated and horizontally fitted to their shape.
        for mark in &page.marks {
            if mark.glyphs.is_empty() {
                continue;
            }
            let use_gs = mark.alpha < 0.999 && gs_obj.contains_key(&alpha_key(mark.alpha));
            cs.push_str("q\n");
            if use_gs {
                cs.push_str(&format!("/GS{} gs\n", alpha_key(mark.alpha)));
            }
            push_fill_stroke(&mut cs, mark.color);
            let rad = mark.rotation.to_radians();
            let (sin, cos) = rad.sin_cos();
            let a = mark.hscale * cos;
            let b = mark.hscale * sin;
            cs.push_str("BT\n");
            let mut i = 0;
            let g = &mark.glyphs;
            while i < g.len() {
                let slot = g[i].slot;
                let start = i;
                while i < g.len() && g[i].slot == slot {
                    i += 1;
                }
                let Some(map) = subsets.get(slot as usize).map(|s| &s.1) else {
                    continue;
                };
                let wk = &widths[slot as usize];
                let mut tj = String::from("[");
                let g0x = g[start].x;
                let mut prev: Option<(f32, f32)> = None;
                let mut n = 0;
                for gl in &g[start..i] {
                    let Some(&gid) = map.get(&gl.gid) else {
                        continue;
                    };
                    let gid = aliases[slot as usize].resolve(gid, gl.ch);
                    if let Some((px, padv)) = prev {
                        let adj = -(gl.x - (px + padv)) * 1000.0 / mark.size;
                        if adj.abs() >= 0.5 {
                            tj.push_str(&format!("{:.1} ", adj));
                        }
                    }
                    tj.push_str(&format!("<{:04X}> ", gid));
                    let adv = wk.get(&gid).copied().unwrap_or(0) as f32 / 1000.0 * mark.size;
                    prev = Some((gl.x, adv));
                    n += 1;
                }
                if n == 0 {
                    continue;
                }
                tj.push_str("] ");
                let dec = g[start].dec;
                let bold = dec & DEC_BOLD != 0;
                let shear = if dec & DEC_ITALIC != 0 { 0.21 } else { 0.0 };
                let c = mark.hscale * shear * cos - sin;
                let d = mark.hscale * shear * sin + cos;
                cs.push_str(&format!(
                    "/F{} {:.2} Tf\n{} Tr\n",
                    slot + 1,
                    mark.size,
                    if bold { 2 } else { 0 }
                ));
                if bold {
                    cs.push_str(&format!("{:.4} w\n", (mark.size / 35.0).max(0.2)));
                }
                cs.push_str(&format!(
                    "{:.5} {:.5} {:.5} {:.5} {:.2} {:.2} Tm\n{} TJ\n",
                    a,
                    b,
                    c,
                    d,
                    mark.x + a * g0x,
                    mark.y + b * g0x,
                    tj
                ));
            }
            cs.push_str("0 Tr\nET\nQ\n");
        }
        paint_lines(&mut cs, &page.lines);
        for layer in page.shape_layers.iter().filter(|l| !l.behind) {
            paint_layer(&mut cs, layer);
        }
        w.begin(first_content + i);
        let packed = miniz_oxide::deflate::compress_to_vec_zlib(cs.as_bytes(), 6);
        w.raw(&format!(
            "<< /Length {} /Filter /FlateDecode >>\nstream\n",
            packed.len()
        ));
        w.buf.extend_from_slice(&packed);
        w.raw("\nendstream\n");
        w.end();
    }

    let mut annot_idx = first_annot;
    for list in &annots {
        for a in list {
            let target = &layout.links.uris[a.uri as usize];
            let head = format!(
                "<< /Type /Annot /Subtype /Link /Rect [{:.2} {:.2} {:.2} {:.2}] /Border [0 0 0] ",
                a.x0, a.y0, a.x1, a.y1
            );
            // An anchor opens the page that holds its bookmark at the top of the text area.
            let action = match target.strip_prefix('#') {
                Some(name) => {
                    let (_, page) = layout
                        .anchors
                        .iter()
                        .find(|(n, _)| &**n == name)
                        .expect("anchor resolved while collecting annotations");
                    let setup = layout.pages[*page as usize].setup;
                    format!(
                        "/Dest [{} 0 R /XYZ 0 {:.2} null]",
                        first_page + *page as usize,
                        setup.height - setup.margin_top
                    )
                }
                None => format!("/A << /S /URI /URI ({}) >>", pdf_string(target)),
            };
            w.begin(annot_idx);
            w.raw(&format!("{head}{action} >>\n"));
            w.end();
            annot_idx += 1;
        }
    }

    for k in 0..n_slots {
        if widths[k].is_empty() {
            continue;
        }
        let face = set.face(k);
        let (ps_name, is_bold, is_italic, italic_angle) = match &face {
            Some(f) => {
                let raw = f
                    .names()
                    .into_iter()
                    .find(|n| n.name_id == ttf_parser::name_id::POST_SCRIPT_NAME && n.is_unicode())
                    .and_then(|n| n.to_string())
                    .unwrap_or_else(|| format!("ReamFont{}", k));
                let clean: String = raw
                    .chars()
                    .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
                    .collect();
                let clean = if clean.is_empty() {
                    format!("ReamFont{}", k)
                } else {
                    clean
                };
                (clean, f.is_bold(), f.is_italic(), f.italic_angle())
            }
            None => (format!("ReamFont{}", k), false, false, 0.0),
        };
        // Deterministic six-letter subset tag, stable across runs for identical font sets.
        let mut h: u32 = 0x811c_9dc5 ^ (k as u32).wrapping_add(0x0100_0193);
        for b in ps_name.bytes() {
            h = h.wrapping_mul(16_777_619) ^ u32::from(b);
        }
        let tag: String = (0..6)
            .map(|i| {
                let idx = ((h >> (i * 5)) % 26) as u8;
                (b'A' + idx) as char
            })
            .collect();
        let base = format!("/{}+{}", tag, ps_name);
        let flags = 4 | if is_italic { 64 } else { 0 };
        let stem_v = if is_bold { 165 } else { 80 };
        let t0 = obj_type0(k);

        w.begin(t0);
        w.raw(&format!(
            "<< /Type /Font /Subtype /Type0 /BaseFont {} /Encoding /Identity-H /DescendantFonts [{} 0 R] /ToUnicode {} 0 R >>\n",
            base,
            t0 + 1,
            t0 + 4
        ));
        w.end();

        w.begin(t0 + 1);
        w.raw(&format!(
            "<< /Type /Font /Subtype /CIDFontType2 /BaseFont {} /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> /FontDescriptor {} 0 R /DW 1000 /W [ ",
            base,
            t0 + 2
        ));
        for (gid, width) in &widths[k] {
            w.raw(&format!("{} [{}] ", gid, width));
        }
        if let Some(obj) = alias_obj[k] {
            w.raw(&format!("] /CIDToGIDMap {} 0 R >>\n", obj));
        } else {
            w.raw("] >>\n");
        }
        w.end();
        if let Some(obj) = alias_obj[k] {
            let map = aliases[k].mapping();
            let packed = miniz_oxide::deflate::compress_to_vec_zlib(&map, 6);
            w.begin(obj);
            w.raw(&format!(
                "<< /Length {} /Filter /FlateDecode >>\nstream\n",
                packed.len()
            ));
            w.buf.extend_from_slice(&packed);
            w.raw("\nendstream\n");
            w.end();
        }

        let face = match face {
            Some(f) => f,
            None => {
                // Unresolvable slots are never referenced; placeholders keep object numbers contiguous.
                w.begin(t0 + 2);
                w.raw(&format!(
                    "<< /Type /FontDescriptor /FontName {} /Flags {} /FontBBox [0 0 0 0] /ItalicAngle {:.1} /Ascent 0 /Descent 0 /CapHeight 0 /StemV {} >>\n",
                    base, flags, italic_angle, stem_v
                ));
                w.end();
                w.begin(t0 + 3);
                w.raw("<< /Length 0 >>\nstream\n\nendstream\n");
                w.end();
                w.begin(t0 + 4);
                w.raw("<< /Length 0 >>\nstream\n\nendstream\n");
                w.end();
                continue;
            }
        };
        let upem = face.units_per_em() as f32;
        let s = 1000.0 / upem;
        let bbox = face.global_bounding_box();
        w.begin(t0 + 2);
        w.raw(&format!(
            "<< /Type /FontDescriptor /FontName {} /Flags {} /FontBBox [{} {} {} {}] /ItalicAngle {:.1} /Ascent {} /Descent {} /CapHeight {} /StemV {} /FontFile2 {} 0 R >>\n",
            base,
            flags,
            (bbox.x_min as f32 * s).round(),
            (bbox.y_min as f32 * s).round(),
            (bbox.x_max as f32 * s).round(),
            (bbox.y_max as f32 * s).round(),
            italic_angle,
            (face.ascender() as f32 * s).round(),
            (face.descender() as f32 * s).round(),
            (face.capital_height().unwrap_or(face.ascender()) as f32 * s).round(),
            stem_v,
            t0 + 3
        ));
        w.end();

        let data = &subsets[k].0;
        w.begin(t0 + 3);
        let packed_font = miniz_oxide::deflate::compress_to_vec_zlib(data, 6);
        w.raw(&format!(
            "<< /Length {} /Length1 {} /Filter /FlateDecode >>\nstream\n",
            packed_font.len(),
            data.len()
        ));
        w.buf.extend_from_slice(&packed_font);
        w.raw("\nendstream\n");
        w.end();

        let mut cmap = String::new();
        cmap.push_str(
            "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n\
             /CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n\
             /CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n\
             1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n",
        );
        cmap.push_str(&format!("{} beginbfchar\n", to_unicode[k].len()));
        for (gid, ch) in &to_unicode[k] {
            cmap.push_str(&format!("<{:04X}> <{}>\n", gid, utf16_hex(*ch)));
        }
        cmap.push_str(
            "endbfchar\nendcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n",
        );

        w.begin(t0 + 4);
        w.raw(&format!("<< /Length {} >>\nstream\n", cmap.len()));
        w.raw(&cmap);
        w.raw("endstream\n");
        w.end();
    }

    for (id, p) in &payload {
        let obj = match img_obj.get(id) {
            Some(v) => *v,
            None => continue,
        };
        match p {
            Payload::Vector { stream, resources } => {
                let packed = miniz_oxide::deflate::compress_to_vec_zlib(stream, 6);
                w.begin(obj);
                w.raw(&format!(
                    "<< /Type /XObject /Subtype /Form /FormType 1 /BBox [0 0 1 1] /Resources << {resources}>> /Filter /FlateDecode /Length {} >>\nstream\n",
                    packed.len()
                ));
                w.buf.extend_from_slice(&packed);
                w.raw("\nendstream\n");
                w.end();
            }
            Payload::Jpeg {
                w: jw,
                h: jh,
                gray,
                data,
            } => {
                let cs = if *gray { "/DeviceGray" } else { "/DeviceRGB" };
                w.begin(obj);
                w.raw(&format!(
                    "<< /Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace {} /BitsPerComponent 8 /Filter /DCTDecode /Length {} >>\nstream\n",
                    jw,
                    jh,
                    cs,
                    data.len()
                ));
                w.buf.extend_from_slice(data);
                w.raw("\nendstream\n");
                w.end();
            }
            Payload::Raw {
                w: iw,
                h: ih,
                data,
                alpha,
                smask,
            } => {
                let packed = miniz_oxide::deflate::compress_to_vec_zlib(data, 6);
                let sm = match smask {
                    Some(s) => format!(" /SMask {} 0 R", s),
                    None => String::new(),
                };
                w.begin(obj);
                w.raw(&format!(
                    "<< /Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /FlateDecode{} /Length {} >>\nstream\n",
                    iw, ih, sm, packed.len()
                ));
                w.buf.extend_from_slice(&packed);
                w.raw("\nendstream\n");
                w.end();
                if let (Some(s), Some(a)) = (smask, alpha) {
                    let pa = miniz_oxide::deflate::compress_to_vec_zlib(a, 6);
                    w.begin(*s);
                    w.raw(&format!(
                        "<< /Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace /DeviceGray /BitsPerComponent 8 /Filter /FlateDecode /Length {} >>\nstream\n",
                        iw, ih, pa.len()
                    ));
                    w.buf.extend_from_slice(&pa);
                    w.raw("\nendstream\n");
                    w.end();
                }
            }
        }
    }

    for (key, obj) in &gs_obj {
        let a = *key as f32 / 1000.0;
        w.begin(*obj);
        w.raw(&format!(
            "<< /Type /ExtGState /ca {:.4} /CA {:.4} >>\n",
            a, a
        ));
        w.end();
    }

    for ((paint, height), obj) in hatches {
        write_hatch(&mut w, obj, paint, f32::from_bits(height));
    }
    let bytes = w.finish();
    let mut f = std::fs::File::create(out)?;
    f.write_all(&bytes)?;
    let skipped = layout
        .pages
        .iter()
        .flat_map(|p| p.all_images())
        .filter(|im| !img_obj.contains_key(&im.id))
        .count();
    Ok((bytes.len(), skipped))
}

#[cfg(test)]
mod vector_budget_tests {
    use super::*;

    #[test]
    fn total_vector_form_stream_budget_is_exact_and_overflow_safe() {
        let mut total = 0;
        assert!(reserve_vector_stream(
            &mut total,
            MAX_VECTOR_STREAM_BYTES - 1
        ));
        assert!(!reserve_vector_stream(&mut total, 2));
        assert_eq!(total, MAX_VECTOR_STREAM_BYTES - 1);
        assert!(reserve_vector_stream(&mut total, 1));
        assert!(!reserve_vector_stream(&mut total, usize::MAX));
        assert!(!reserve_vector_stream(&mut total, 1));
        assert_eq!(total, MAX_VECTOR_STREAM_BYTES);
    }
}

#[cfg(test)]
mod math_cid_alias_tests {
    use super::*;
    #[test]
    fn aliases_are_reused_and_map_back_to_original_subset_glyph() {
        let mut a = CidAliases::new(4);
        assert_eq!(a.resolve(2, '\u{23df}'), 2);
        assert_eq!(a.allocate(2, '\u{23dd}'), Some(5));
        assert_eq!(a.allocate(2, '\u{23dd}'), Some(5));
        assert_eq!(a.allocate(2, '\u{200b}'), Some(6));
        assert_eq!(a.resolve(2, '\u{23df}'), 2);
        assert_eq!(a.resolve(2, '\u{23dd}'), 5);
        let v = a.mapping();
        let (words, remainder) = v.as_chunks::<2>();
        assert!(remainder.is_empty());
        let gids: Vec<_> = words.iter().map(|x| u16::from_be_bytes(*x)).collect();
        assert_eq!(gids, vec![0, 1, 2, 3, 4, 2, 2]);
        assert!(CidAliases::new(u16::MAX).allocate(2, 'x').is_none());
    }
}
