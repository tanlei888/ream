use std::{collections::HashMap, rc::Rc};

use crate::font::{FontSet, Metrics};
use crate::model::{
    Align, AnchorAlign, AnchorFrom, Block, Border, BorderStroke, Cell, CellContent, Doc, Format,
    HeaderShape, HeaderShapeKind, Leader, LineEnd, LineEndKind, LineRule, PageNumFmt, PageSetup,
    ParagraphEdge, ParagraphShade, Run, SectBreak, Section, TabAlign, TabStop, Table,
    TextWatermark, VAlign, Vert, WrapSide,
};
use crate::model::{CONTINUATION_RULE, FOOTNOTE_RULE};
use crate::numbering::format_num;
mod math;
pub(crate) use math::{MATH_EXTENT, MATH_GLYPH, MATH_RULE, MATH_SCALED, MATH_SEGMENT_GID};

/// Marker for `Glyph::note` on glyphs that carry no footnote reference.
pub const NO_NOTE: u16 = u16::MAX;

/// Separator line width above the footnote area, in pt: Word draws a fixed two inches.
const NOTE_SEP_WIDTH: f32 = 144.0;

/// Superscript and subscript size: 65 % of the run size rounded to half a point, as Word renders
/// it. The half-point rounding meets exact halves such as 15 pt x 0.65 = 9.75 from below.
fn script_size(base: f32) -> f32 {
    ((base * 0.65 * 2.0 - 1e-4).round().max(2.0)) / 2.0
}

/// CJK script size: half of the run size after rounding the run size to whole points, floor 2 pt.
fn cjk_script_size(base: f32) -> f32 {
    (base.round() * 0.5).max(2.0)
}

/// CJK subscript drop: half-point steps from `base / 8` rounded to an integer, floor 0.5 pt.
fn cjk_sub_drop(base: f32) -> f32 {
    ((base / 8.0).round() * 0.5).max(0.5)
}

/// Per-glyph `(size, rise, pos_rise)` for the resolved font slot. CJK superscripts rise by their
/// scaled size; `w:position` adds a half-point baseline shift without changing the script size.
fn run_glyph_metrics(
    base: f32,
    vert: Option<Vert>,
    position: Option<i32>,
    cjk: bool,
) -> (f32, f32, f32) {
    let (size, mut rise) = match vert {
        Some(Vert::Superscript) if cjk => {
            let s = cjk_script_size(base);
            (s, s)
        }
        Some(Vert::Subscript) if cjk => (cjk_script_size(base), -cjk_sub_drop(base)),
        Some(Vert::Superscript) => {
            let s = script_size(base);
            (s, base - s)
        }
        Some(Vert::Subscript) => (script_size(base), -(base * 0.1)),
        _ => (base, 0.0),
    };
    let pos_rise = position.map(|p| p as f32 / 2.0).unwrap_or(0.0);
    rise += pos_rise;
    (size, rise, pos_rise)
}

/// Word single spacing, as a multiplier over the font metrics.
///
/// From Word-exported PDFs: Deng at 10/11/12/18 pt gives 13.56/14.88/16.20/24.36 pt,
/// Microsoft YaHei at 11 pt gives 18.84 pt; both are 1.298 x (ascent - descent + lineGap).
/// 1.5 lines scales that value, while `w:lineRule="exact"` takes `w:line` in points.
pub const WORD_LINE_HEADROOM: f32 = 1.298;

/// (Minimum word-space ratio, max relative line-width overrun) for justified body paragraphs.
const BODY_SQUEEZE: (f32, f32) = (0.75, 0.020);
/// Squeeze band for justified footnote paragraphs, which use tighter line fit near the page bottom.
const FOOTNOTE_SQUEEZE: (f32, f32) = (0.70, 0.018);
/// Squeeze band for justified lines inside table cells.
const CELL_SQUEEZE: (f32, f32) = (0.75, 0.018);

pub const DEC_BOLD: u8 = 1;
pub const DEC_ITALIC: u8 = 2;
pub const DEC_UNDERLINE: u8 = 4;
pub const DEC_STRIKE: u8 = 8;

#[derive(Clone)]
pub struct Glyph {
    /// Main-story dynamic field identity; zero for ordinary glyphs.
    pub body_field_id: u32,
    pub gid: u16,
    /// A tab is a background advance only. It has no font glyph or PDF text.
    pub ch: char,
    /// Index into `Layout::links`, `u16::MAX` when the glyph belongs to no hyperlink.
    pub link: u16,
    /// Font slot, selecting the PDF font resource.
    pub slot: u8,
    /// Offset from the text-area left edge.
    pub x: f32,
    pub adv: f32,
    pub size: f32,
    pub dec: u8,
    /// Baseline shift for superscripts and subscripts, in pt.
    pub rise: f32,
    /// `w:position` baseline offset in pt (positive = up), kept for line-box envelope sizing.
    /// Internal MATH_RULE/MATH_SEGMENT_GID markers instead store the segment's dy.
    pub pos_rise: f32,
    /// Footnote number whose reference mark this glyph is, or `NO_NOTE`.
    pub note: u16,
    /// Text fill color 0xRRGGBB; `None` paints default black.
    pub color: Option<u32>,
    /// Effective text background (highlight or solid run shading), 0xRRGGBB.
    pub highlight: Option<u32>,
    /// Effective hatch when the run does not have a solid highlight.
    pub pattern: Option<crate::model::ShadingPattern>,
}

/// Tab bands follow line translations and justification, but do not change the
/// text's metrics, glyph count or hyperlink boundaries.
pub(crate) fn without_tabs(glyphs: &[Glyph]) -> impl DoubleEndedIterator<Item = &Glyph> {
    glyphs.iter().filter(|g| g.ch != '\t')
}

// These control codes cannot occur in XML. An internal leader glyph occupies
// the complete tab until its column, cell and paragraph offsets are final.
const DOT_LEADER: char = '\u{7}';
const MID_DOT_LEADER: char = '\u{8}';
const DASH_LEADER: char = '\u{e}';
const LINE_LEADER: char = '\u{f}';

fn leader_char(marker: char) -> Option<char> {
    match marker {
        DOT_LEADER => Some('.'),
        MID_DOT_LEADER => Some('\u{b7}'),
        DASH_LEADER => Some('-'),
        LINE_LEADER => Some('_'),
        _ => None,
    }
}

/// Word PDF export snaps the em size, glyph advance and both band edges to
/// 600 dpi, then fits complete leader glyphs on a grid starting at page x=0.
/// Return the change in visible glyph count for the main-story statistics.
fn expand_tab_leaders(line: &mut Line, fonts: &Fonts<'_>, margin: f32) -> isize {
    if !line.glyphs.iter().any(|g| leader_char(g.ch).is_some()) {
        return 0;
    }
    const DOT_PT: f32 = 72.0 / 600.0;
    let old = std::mem::take(&mut line.glyphs);
    let len = old.len();
    line.glyphs.reserve(len);
    for g in old {
        let Some(ch) = leader_char(g.ch) else {
            line.glyphs.push(g);
            continue;
        };
        let em = (g.size / DOT_PT).round();
        let pitch = fonts.advance(g.slot as usize, g.gid, em).round().max(1.0);
        let start = margin + g.x;
        let first = ((start / DOT_PT).round() / pitch).ceil() as i32;
        let end = (((start + g.adv) / DOT_PT).round() / pitch).floor() as i32;
        for index in first..end {
            line.glyphs.push(Glyph {
                ch,
                x: pitch * index as f32 * DOT_PT - margin,
                adv: pitch * DOT_PT,
                ..g.clone()
            });
        }
    }
    line.glyphs.len() as isize - len as isize
}

/// Cover a tab, inline image or equation without emitting a text character.
/// Leave one unpainted boundary when a plain tab follows a background or a
/// soft hyphen (which is removed at line flush and could expose a background).
fn background_advance(glyphs: &mut Vec<Glyph>, format: &Format, x: f32, end: f32) {
    if end <= x {
        return;
    }
    let highlight = format.text_background();
    let pattern = format.text_pattern();
    if let Some(prev) = glyphs.last_mut() {
        if prev.ch == '\t'
            && prev.highlight == highlight
            && prev.pattern == pattern
            && (prev.x + prev.adv - x).abs() < 0.001
        {
            prev.adv = end - prev.x;
            return;
        }
    }
    if highlight.is_none()
        && pattern.is_none()
        && !glyphs
            .last()
            .is_some_and(|g| g.ch == '\u{ad}' || g.highlight.is_some() || g.pattern.is_some())
    {
        return;
    }
    glyphs.push(Glyph {
        body_field_id: 0,
        gid: 0,
        ch: '\t',
        slot: 0,
        x,
        adv: end - x,
        size: 0.0,
        dec: 0,
        link: u16::MAX,
        rise: 0.0,
        pos_rise: 0.0,
        note: NO_NOTE,
        color: None,
        highlight,
        pattern,
    });
}

/// Hyperlink targets of the document, indexed by `Glyph::link`.
#[derive(Default)]
pub struct Links {
    pub uris: Vec<Box<str>>,
}

impl Links {
    fn id(&mut self, uri: &str) -> u16 {
        if let Some(i) = self.uris.iter().position(|u| &**u == uri) {
            return i as u16;
        }
        if self.uris.len() >= u16::MAX as usize {
            return u16::MAX;
        }
        self.uris.push(uri.into());
        (self.uris.len() - 1) as u16
    }
}

fn dec_of(f: &Format) -> u8 {
    let mut d = 0;
    if f.bold == Some(true) {
        d |= DEC_BOLD;
    }
    if f.italic == Some(true) {
        d |= DEC_ITALIC;
    }
    if f.underline == Some(true) {
        d |= DEC_UNDERLINE;
    }
    if f.strike == Some(true) {
        d |= DEC_STRIKE;
    }
    d
}

#[derive(Clone)]
pub struct Line {
    /// Baseline y, origin at the page bottom-left.
    pub baseline: f32,
    pub size: f32,
    pub glyphs: Vec<Glyph>,
    /// Top and bottom of the line box relative to the baseline.
    pub box_offsets: Option<[f32; 2]>,
    /// Character paint excludes the spare leading below a multiple-spaced line.
    /// Paragraph fills, borders and pagination retain the full line box.
    pub background_height: f32,
}

/// Table border, origin at the page bottom-left.
#[derive(Clone)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub lw: f32,
    /// Fill 0xRRGGBB; `lw` of 0 fills without stroking.
    pub fill: Option<u32>,
    /// Opaque patterned fill in place of a flat RGB color.
    pub pattern: Option<crate::model::ShadingPattern>,
    /// Styled stroke and whether its outward normal points along +x/+y.
    pub border_paint: Option<(BorderStroke, bool)>,
    /// Paragraph band rather than a table fill; controls adjacency and neutral ink.
    pub paragraph_band: bool,
}

/// Placed image, origin at the page bottom-left.
#[derive(Clone)]
pub struct PlacedImage {
    pub id: usize,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    /// Clockwise rotation around the image box centre in degrees.
    pub rotation: f32,
    /// Source crop fractions l/t/r/b (`a:srcRect`, 0..1).
    pub crop: [f32; 4],
}

/// Rotated text watermark, drawn behind the page text. `glyphs` sit on a baseline at the origin
/// with `x` centered on the text ink box; `hscale` stretches glyphs and advances horizontally.
#[derive(Clone)]
pub struct PageMark {
    pub glyphs: Vec<Glyph>,
    pub size: f32,
    pub hscale: f32,
    /// Counter-clockwise rotation in PDF page coordinates, in degrees.
    pub rotation: f32,
    /// Baseline origin in PDF page coordinates.
    pub x: f32,
    pub y: f32,
    pub color: u32,
    pub alpha: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShapeGeometry {
    Rect,
    Ellipse,
    RoundRect,
    Triangle,
    RightArrow,
    Star5,
}

#[derive(Clone, Copy)]
pub enum PathCommand {
    Move(f32, f32),
    Line(f32, f32),
    Cubic(f32, f32, f32, f32, f32, f32),
    Close,
}

/// Build a native endpoint in PDF coordinates. The inward axis points from the
/// tip to the opposite end; Word defines the ornament size in line widths.
fn connector_end(
    end: LineEnd,
    tip: (f32, f32),
    inward: (f32, f32),
    stroke: f32,
) -> Option<(Vec<PathCommand>, f32)> {
    let l = end.length * stroke;
    let w = end.width * stroke * 0.5;
    if !l.is_finite() || !w.is_finite() || l <= 0. || w <= 0. {
        return None;
    }
    let pt = |a: f32, b: f32| {
        (
            tip.0 + inward.0 * a - inward.1 * b,
            tip.1 + inward.1 * a + inward.0 * b,
        )
    };
    let mov = |a, b| {
        let (x, y) = pt(a, b);
        PathCommand::Move(x, y)
    };
    let lin = |a, b| {
        let (x, y) = pt(a, b);
        PathCommand::Line(x, y)
    };
    let cubic = |a: (f32, f32), b: (f32, f32), c: (f32, f32)| {
        let (x1, y1) = pt(a.0, a.1);
        let (x2, y2) = pt(b.0, b.1);
        let (x3, y3) = pt(c.0, c.1);
        PathCommand::Cubic(x1, y1, x2, y2, x3, y3)
    };
    let k = 0.5522848;
    Some(match end.kind {
        LineEndKind::None | LineEndKind::Unknown => return None,
        LineEndKind::Triangle => (
            vec![mov(0., 0.), lin(l, w), lin(l, -w), PathCommand::Close],
            (l - stroke * 0.5).max(0.),
        ),
        LineEndKind::Stealth => (
            vec![
                mov(0., 0.),
                lin(l, w),
                lin(l * 0.5, 0.),
                lin(l, -w),
                PathCommand::Close,
            ],
            l * 0.5,
        ),
        LineEndKind::Diamond => (
            vec![
                mov(-l * 0.5, 0.),
                lin(0., w),
                lin(l * 0.5, 0.),
                lin(0., -w),
                PathCommand::Close,
            ],
            0.,
        ),
        LineEndKind::Oval => {
            let l = l * 0.5;
            (
                vec![
                    mov(-l, 0.),
                    cubic((-l, k * w), (-k * l, w), (0., w)),
                    cubic((k * l, w), (l, k * w), (l, 0.)),
                    cubic((l, -k * w), (k * l, -w), (0., -w)),
                    cubic((-k * l, -w), (-l, -k * w), (-l, 0.)),
                    PathCommand::Close,
                ],
                0.,
            )
        }
        LineEndKind::Arrow => {
            // Word's open ornament uses distinct arm widths (2.5, 3.5, 5)
            // and lengths (2, 3, 4.5), with a mitred tip and round arm ends.
            let a = if end.length == 5. { 4.5 } else { end.length } * stroke;
            let b = (if end.width == 5. { 5. } else { end.width + 0.5 }) * stroke * 0.5;
            let radius = stroke * 0.5;
            let norm = a.hypot(b);
            let (x, y) = (radius * b / norm, radius * a / norm);
            let m = radius * norm / b;
            let (center_x, center_y) = (m + a, b);
            // One filled contour. The narrow inner bridge intersects the shaft;
            // the combined nonzero fill applies transparency only once.
            (
                vec![
                    mov(0., 0.),
                    lin(center_x - x, center_y + y),
                    cubic(
                        (center_x - x + k * y, center_y + y + k * x),
                        (center_x + y - k * x, center_y + x + k * y),
                        (center_x + y, center_y + x),
                    ),
                    cubic(
                        (center_x + y + k * x, center_y + x - k * y),
                        (center_x + x + k * y, center_y - y + k * x),
                        (center_x + x, center_y - y),
                    ),
                    lin(m + x, -y),
                    lin(m + x, y),
                    lin(center_x + x, -center_y + y),
                    cubic(
                        (center_x + x + k * y, -center_y + y - k * x),
                        (center_x + y + k * x, -center_y - x + k * y),
                        (center_x + y, -center_y - x),
                    ),
                    cubic(
                        (center_x + y - k * x, -center_y - x - k * y),
                        (center_x - x + k * y, -center_y - y - k * x),
                        (center_x - x, -center_y - y),
                    ),
                    PathCommand::Close,
                ],
                m,
            )
        }
    })
}

/// Floating header/footer shape painted on the page in PDF page coordinates (origin bottom-left).
#[derive(Clone)]
pub enum PageGraphic {
    PatternRect {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        pattern: crate::model::ShadingPattern,
    },
    Path {
        commands: Vec<PathCommand>,
        fill: Option<u32>,
        stroke: Option<(u32, f32)>,
        /// Shared opacity for fill and stroke; defaults to opaque in chart scenes.
        alpha: f32,
    },
    Rect {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        geometry: ShapeGeometry,
        /// Explicit rounded-corner radius; zero selects the geometry default.
        round_radius: f32,
        /// Clockwise rotation in degrees about the shape centre.
        rotation: f32,
        fill: Option<(u32, f32)>,
        /// RGB, alpha, stroke width in pt.
        stroke: Option<(u32, f32, f32)>,
    },
    Line {
        x1: f32,
        y1: f32,
        x2: f32,
        y2: f32,
        color: u32,
        alpha: f32,
        width: f32,
    },
    TableEdge {
        x1: f32,
        y1: f32,
        x2: f32,
        y2: f32,
        stroke: BorderStroke,
        outward_positive: bool,
    },
}

/// A native anchored body object, kept as a single paint unit. The content is
/// not duplicated in the ordinary page arrays, so fonts and raster resources
/// must visit both the base page and these layers.
pub struct ShapeLayer {
    pub behind: bool,
    /// Inline drawings are part of body flow, below the foreground anchor plane.
    pub inline: bool,
    pub z_order: u32,
    pub document_order: usize,
    pub graphics: Vec<PageGraphic>,
    pub lines: Vec<Line>,
    pub images: Vec<PlacedImage>,
}

pub struct Page {
    pub lines: Vec<Line>,
    pub rects: Vec<Rect>,
    pub images: Vec<PlacedImage>,
    pub marks: Vec<PageMark>,
    /// Header/footer floating shapes (rectangles, rules) painted below text.
    pub graphics: Vec<PageGraphic>,
    /// Anchored body drawings sorted by plane, z-order, and source order.
    pub shape_layers: Vec<ShapeLayer>,
    /// Page geometry of the section this page belongs to.
    pub setup: PageSetup,
    /// Section index owning this page's header and footer slots (first section on the page).
    pub sec: usize,
    /// Whether this page is its section's starting page (used for `titlePg`).
    pub first_of_sec: bool,
    /// Odd/even section-break filler page: blank body and no header or footer, as in Word's PDF export.
    pub no_hf: bool,
    /// Printed page number shown by the `PAGE` field on this page.
    pub page_num: i32,
}

impl Page {
    pub fn all_lines(&self) -> impl Iterator<Item = &Line> {
        self.lines
            .iter()
            .chain(self.shape_layers.iter().flat_map(|l| l.lines.iter()))
    }
    pub fn all_images(&self) -> impl Iterator<Item = &PlacedImage> {
        self.images
            .iter()
            .chain(self.shape_layers.iter().flat_map(|l| l.images.iter()))
    }
    pub fn all_graphics(&self) -> impl Iterator<Item = &PageGraphic> {
        self.graphics
            .iter()
            .chain(self.shape_layers.iter().flat_map(|l| l.graphics.iter()))
    }
}

pub struct Layout {
    pub pages: Vec<Page>,
    pub page: PageSetup,
    pub links: Links,
    /// Bookmark name and the index of the page holding its paragraph.
    pub anchors: Vec<(Box<str>, u32)>,
}

#[derive(Default, Clone, Copy)]
pub struct Stats {
    pub pages: usize,
    pub lines: usize,
    pub glyphs: usize,
    pub tables: usize,
    pub skipped_tables: usize,
    pub images: usize,
    pub partial_shapes: usize,
    pub partial_columns: usize,
    pub partial_tabs: usize,
    pub skipped_images: usize,
}

const NO_LINE_START: &[char] = &[
    '，', '。', '、', '；', '：', '？', '！', '）', '】', '》', '」', '』', '”', '’', '%', '‰',
    '…', '·',
];

const NO_LINE_END: &[char] = &['（', '【', '《', '「', '『', '“', '‘'];

#[derive(Clone)]
struct RawLine {
    glyphs: Vec<Glyph>,
    /// Inline image: `x` from the line start, bottom edge on the baseline.
    images: Vec<(f32, f32, f32, usize)>,
    /// Tallest inline image in the line, used for baseline placement.
    img_h: f32,
    size: f32,
    /// Font slot sizing an empty line's line box; glyph-bearing lines take their first glyph's slot.
    slot_hint: usize,
    /// Line height: the largest per-glyph font metric in the line.
    lh: f32,
    align: Align,
    width: f32,
}

/// Han test deciding whether a character takes the East Asian or Latin font.
pub(crate) fn is_cjk(ch: char) -> bool {
    matches!(ch,
        '\u{2E80}'..='\u{9FFF}'
        | '\u{F900}'..='\u{FAFF}'
        | '\u{FE30}'..='\u{FE4F}'
        | '\u{FF00}'..='\u{FFEF}'
    )
}

/// Font set of the current document, built from `FontSet` and the font-name mapping.
struct Fonts<'a> {
    /// A positional tab fell back somewhere in this layout pass.
    ptab_partial: std::cell::Cell<bool>,
    has_tab_leaders: std::cell::Cell<bool>,
    partial_soft_hyphen: std::cell::Cell<bool>,
    body_field_values: HashMap<u32, String>,
    faces: Vec<Option<ttf_parser::Face<'a>>>,
    metrics: Vec<Metrics>,
    base_lh: Vec<f32>,
    /// Horizontal non-cross-stream `kern` subtables per slot, borrowed from the font data.
    kern_subs: Vec<Vec<ttf_parser::kern::Subtable<'a>>>,
    /// True when the face has Han coverage; script scaling follows the drawing face slot.
    cjk_face: Vec<bool>,
    names: &'a HashMap<String, usize>,
    variants: &'a HashMap<(usize, bool, bool), usize>,
    /// Normalized file stems of loaded faces in slot order, for script-preferred fallbacks.
    stems: Vec<String>,
    /// `(substitute slot, JIS coverage slot)` when MS Mincho falls back to Song outlines.
    mincho_sub: Option<(usize, usize)>,
}

fn is_mincho_name(name: &str) -> bool {
    let s: String = name
        .chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect();
    matches!(s.as_str(), "msmincho" | "ｍｓ明朝" | "ms明朝")
}

impl<'a> Fonts<'a> {
    fn new(set: &'a FontSet, names: &'a HashMap<String, usize>) -> Fonts<'a> {
        let faces = set.faces();
        let fallback = Metrics {
            upem: 1000.0,
            ascent: 0.75,
            descender: -0.25,
            line_gap: 0.0,
        };
        let metrics: Vec<Metrics> = faces
            .iter()
            .map(|f| f.as_ref().map(Metrics::of).unwrap_or(fallback))
            .collect();
        let cjk_face: Vec<bool> = faces
            .iter()
            .map(|f| {
                f.as_ref()
                    .map(|x| x.glyph_index('中').is_some())
                    .unwrap_or(true)
            })
            .collect();
        // A face with Han coverage spaces a line at 1.298 em of its body, gap excluded;
        // a Latin face adds its declared gap back: Times 12 pt at single spacing is
        // 13.8 pt, which is 1.149 em of its hhea metrics.
        let base_lh = cjk_face
            .iter()
            .zip(metrics.iter())
            .map(|(cjk, m)| {
                if *cjk {
                    m.em_height() * WORD_LINE_HEADROOM
                } else {
                    m.em_height() + m.line_gap
                }
            })
            .collect();
        let kern_subs: Vec<Vec<ttf_parser::kern::Subtable<'a>>> = faces
            .iter()
            .map(|f| {
                f.as_ref()
                    .and_then(|x| x.tables().kern)
                    .map(|t| {
                        t.subtables
                            .into_iter()
                            .filter(|s| {
                                s.horizontal
                                    && !s.has_cross_stream
                                    && !s.variable
                                    && !s.has_state_machine
                            })
                            .collect()
                    })
                    .unwrap_or_default()
            })
            .collect();
        Fonts {
            ptab_partial: std::cell::Cell::new(false),
            has_tab_leaders: std::cell::Cell::new(false),
            partial_soft_hyphen: std::cell::Cell::new(false),
            body_field_values: HashMap::new(),
            faces,
            metrics,
            base_lh,
            kern_subs,
            cjk_face,
            names,
            variants: set.variants(),
            stems: set.stems(),
            mincho_sub: set.msmincho_substitution(),
        }
    }

    fn has_glyph(&self, slot: usize, ch: char) -> bool {
        match self.faces.get(slot).and_then(|f| f.as_ref()) {
            Some(f) => f.glyph_index(ch).is_some(),
            None => false,
        }
    }

    fn glyph_for(&self, slot: usize, f: &Format, ch: char) -> Option<ttf_parser::GlyphId> {
        let face = self.faces.get(slot)?.as_ref()?;
        if let Some((semantic, code)) = f.legacy_symbol.filter(|(semantic, _)| *semantic == ch) {
            let requested = f
                .font_ascii
                .as_deref()
                .and_then(|n| self.names.get(n))
                .copied();
            if requested == Some(slot) {
                if let Some(gid) = crate::font::symbol_cmap_gid(face, code) {
                    return Some(gid);
                }
            }
            // An unrecognized private code has no portable glyph meaning.
            if semantic == code {
                return None;
            }
        }
        face.glyph_index(ch)
    }

    /// Use the East Asian face for a space in a Chinese paragraph.
    fn pick_ctx(&self, f: &Format, ch: char, ea_space: bool) -> usize {
        let (primary, secondary) = if is_cjk(ch) || (ea_space && ch == ' ') {
            (f.font_ea.as_deref(), f.font_ascii.as_deref())
        } else {
            (f.font_ascii.as_deref(), f.font_ea.as_deref())
        };
        let slot_of = |n: Option<&str>| n.and_then(|x| self.names.get(x).copied()).unwrap_or(0);
        let s = slot_of(primary);
        if f.legacy_symbol
            .is_some_and(|(semantic, code)| semantic == ch && semantic == code)
        {
            // Use only the explicitly requested face for an unmapped legacy code.
            return s;
        }
        // A substituted MS Mincho covers JIS kanji with Song outlines and routes non-JIS Han
        // characters straight to the platform Han fallback, mirroring MS Mincho font linking.
        let primary_mincho_sub = self.mincho_sub.map(|(sub, _)| sub) == Some(s)
            && primary.map(is_mincho_name).unwrap_or(false);
        let covered = match self.mincho_sub {
            Some((_, cov)) if primary_mincho_sub => self.has_glyph(cov, ch),
            _ => self.glyph_for(s, f, ch).is_some(),
        };
        if covered {
            return s;
        }
        // Word draws symbol/dingbat code points from the platform symbol face and Thai from
        // Leelawadee UI before trying the secondary East Asian face, so a Calibri run with DengXian
        // eastAsia still renders U+2610 through Segoe UI Symbol.
        let script_fb = crate::font::script_fallback_stems(ch);
        if !script_fb.is_empty() {
            for &stem in script_fb {
                if let Some(i) = self.stems.iter().position(|s| s == stem) {
                    if self.has_glyph(i, ch) {
                        return i;
                    }
                }
            }
        }
        if !(primary_mincho_sub && is_cjk(ch)) {
            let s2 = slot_of(secondary);
            if self.has_glyph(s2, ch) {
                return s2;
            }
        }
        // Han text under a Latin face, or missing from a CJK font, takes the platform Han face.
        if is_cjk(ch) || (ea_space && ch == ' ') {
            for n in ["Microsoft YaHei", "微软雅黑", "msyh", "宋体", "SimSun"] {
                if let Some(&s) = self.names.get(n) {
                    if self.has_glyph(s, ch) {
                        return s;
                    }
                }
            }
        }
        if self.has_glyph(0, ch) {
            return 0;
        }
        (0..self.faces.len())
            .find(|&i| self.has_glyph(i, ch))
            .unwrap_or(0)
    }

    /// Pick the glyph's slot and decoration flags. Real bold/italic outlines drop the synthetic
    /// stroke or shear bit so they are not emboldened or slanted twice.
    fn resolve_char(&self, f: &Format, ch: char, ea_space: bool) -> (usize, u8) {
        let base = self.pick_ctx(f, ch, ea_space);
        let bold = f.bold == Some(true);
        let italic = f.italic == Some(true);
        let mut slot = base;
        if bold || italic {
            // Missing bold-italic face falls back to the bold outlines with a shear, as in Word.
            let mut variant = self.variants.get(&(base, bold, italic)).copied();
            if variant.is_none() && bold && italic {
                variant = self.variants.get(&(base, true, false)).copied();
            }
            if let Some(v) = variant {
                if f.legacy_symbol.is_none() && self.has_glyph(v, ch) {
                    slot = v;
                }
            }
        }
        let mut d = dec_of(f);
        if let Some(face) = self.faces.get(slot).and_then(|x| x.as_ref()) {
            if face.is_bold() {
                d &= !DEC_BOLD;
            }
            if face.is_italic() {
                d &= !DEC_ITALIC;
            }
        }
        (slot, d)
    }

    fn advance(&self, slot: usize, gid: u16, size: f32) -> f32 {
        let m = &self.metrics[slot];
        match self.faces.get(slot).and_then(|f| f.as_ref()) {
            Some(f) => {
                f.glyph_hor_advance(ttf_parser::GlyphId(gid)).unwrap_or(0) as f32 * size / m.upem
            }
            None => size * 0.5,
        }
    }

    /// Sum of horizontal pair adjustments in points from this face's `kern` subtables, scaled to `size`.
    fn kern_adj(&self, slot: usize, left: u16, right: u16, size: f32) -> f32 {
        let subs = &self.kern_subs[slot];
        if subs.is_empty() || left == 0 || right == 0 {
            return 0.0;
        }
        let mut units = 0i32;
        for sub in subs {
            if let Some(v) =
                sub.glyphs_kerning(ttf_parser::GlyphId(left), ttf_parser::GlyphId(right))
            {
                units += v as i32;
            }
        }
        units as f32 * size / self.metrics[slot].upem
    }
}

/// Tab stop context. Empty `stops` uses the default interval only.
struct TabCfg<'a> {
    stops: &'a [TabStop],
    step: f32,
    /// Left indent: `pos` is measured from the text-area left edge; in-line coordinates start after it.
    left: f32,
    /// Explicit tab fields in normal body paragraphs may enter the page margin,
    /// but never extend the ordinary measure or cross the physical page edge.
    margin_limit: Option<f32>,
    /// The paragraph right indent, when positional tab geometry is supported.
    ptab_right_indent: Option<f32>,
}

impl TabCfg<'_> {
    /// Next tab stop; `cur` is measured from the text-area left edge.
    fn next(&self, cur: f32) -> (TabStop, bool) {
        if let Some(stop) = self.stops.iter().find(|s| s.pos > cur + 0.05) {
            (*stop, true)
        } else {
            (self.default_stop(cur), false)
        }
    }

    fn default_stop(&self, cur: f32) -> TabStop {
        TabStop {
            pos: ((cur / self.step).floor() + 1.0) * self.step,
            align: TabAlign::Left,
            leader: Leader::None,
        }
    }
}

/// Target page number and format for a `PAGEREF` placeholder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PageRef {
    pub page_num: i32,
    pub fmt: PageNumFmt,
}

/// Resolve a `PAGEREF` placeholder to its bookmark's printed page number formatted in the
/// target page's format (or an explicit `\*` format switch). Missing bookmarks leave it empty.
fn field_text<'a>(
    run: &'a crate::model::Run,
    refs: &HashMap<Box<str>, PageRef>,
    body_values: &'a HashMap<u32, String>,
) -> std::borrow::Cow<'a, str> {
    use std::borrow::Cow;
    if let Some(value) = run.body_page_field.and_then(|f| body_values.get(&f.id)) {
        return Cow::Borrowed(value);
    }
    let Some(name) = run.page_ref.as_deref() else {
        return Cow::Borrowed(run.text.as_str());
    };
    if !run.text.contains('\u{2}') {
        return Cow::Borrowed(run.text.as_str());
    }
    let page = refs
        .get(name)
        .map(|r| format_num(r.page_num, run.page_ref_fmt.unwrap_or(r.fmt).format_name()))
        .unwrap_or_default();
    Cow::Owned(run.text.replace('\u{2}', &page))
}

/// The same dynamic string is used for drawing and positional-tab lookahead.
/// A PageNums context contains the actual header/footer page's current values.
fn rendered_field_text<'a>(
    run: &'a crate::model::Run,
    refs: &HashMap<Box<str>, PageRef>,
    body_values: &'a HashMap<u32, String>,
    nums: PageNums,
) -> std::borrow::Cow<'a, str> {
    use std::borrow::Cow;
    let text = field_text(run, refs, body_values);
    if !text.contains(['\u{2}', '\u{3}', '\u{4}']) {
        return text;
    }
    if !nums.active {
        return Cow::Owned(text.replace(['\u{2}', '\u{3}', '\u{4}'], ""));
    }
    let explicit = run.page_ref_fmt;
    let page = format_num(nums.page, explicit.unwrap_or(nums.fmt).format_name());
    let count_fmt = explicit.unwrap_or(PageNumFmt::Decimal).format_name();
    let total = format_num(i32::try_from(nums.total).unwrap_or(i32::MAX), count_fmt);
    let sec_total = format_num(i32::try_from(nums.sec_pages).unwrap_or(i32::MAX), count_fmt);
    Cow::Owned(
        text.replace('\u{2}', &page)
            .replace('\u{3}', &total)
            .replace('\u{4}', &sec_total),
    )
}

/// Word separates adjacent Han and Latin alphanumerics by a quarter em.
/// A tab starts a new field, so the preceding text never contributes a gap.
fn han_gap(prev: char, ch: char, size: f32, auto_space: bool) -> f32 {
    if auto_space
        && ((is_cjk(prev) && ch.is_ascii_alphanumeric())
            || (prev.is_ascii_alphanumeric() && is_cjk(ch)))
    {
        size * 0.25
    } else {
        0.0
    }
}

struct TabMeasure {
    nums: PageNums,
    ea_space: bool,
    auto_space: bool,
    positional: bool,
}

/// Measure a tab field using the same resolved text, script size, spacing and
/// kerning as placement. Decimal tabs also need the initial numeric width.
fn width_ahead(
    runs: &[crate::model::Run],
    from: (usize, usize),
    fonts: &Fonts<'_>,
    default_pt: f32,
    refs: &HashMap<Box<str>, PageRef>,
    measure: TabMeasure,
) -> (f32, f32) {
    let mut w = 0.0f32;
    let mut decimal = None;
    let mut last_g: Option<(usize, u16, f32, f32, char)> = None;
    for (ri, run) in runs.iter().enumerate().skip(from.0) {
        if let Some(b) = math::make(run, fonts, default_pt) {
            w += b.w;
            decimal.get_or_insert(w);
            last_g = None;
            continue;
        }
        if let Some(img) = &run.image {
            decimal.get_or_insert(w);
            w += img.w;
            last_g = None;
            continue;
        }
        let skip = if ri == from.0 { from.1 } else { 0 };
        let base = run
            .format
            .size_hp
            .map(|v| v as f32 / 2.0)
            .unwrap_or(default_pt);
        let text = rendered_field_text(run, refs, &fonts.body_field_values, measure.nums);
        for ch in text.chars().skip(skip) {
            if ch == '\t' || ch == '\n' {
                return (w, decimal.unwrap_or(w));
            }
            if ch == '\u{ad}' {
                last_g = None;
                continue;
            }
            if !ch.is_ascii_digit() {
                decimal.get_or_insert(w);
            }
            let slot = fonts.resolve_char(&run.format, ch, measure.ea_space).0;
            let (size, rise, _) = run_glyph_metrics(
                base,
                run.format.vert,
                run.format.position,
                fonts.cjk_face[slot],
            );
            if let Some(gid) = fonts.glyph_for(slot, &run.format, ch) {
                if let Some((ps, pg, psize, prise, prev)) = last_g {
                    w += han_gap(prev, ch, size, measure.auto_space);
                    if run.format.kern_enabled(size) && ps == slot && psize == size && prise == rise
                    {
                        w += fonts.kern_adj(slot, pg, gid.0, size);
                    }
                }
                w += fonts.advance(slot, gid.0, size);
                last_g = Some((slot, gid.0, size, rise, ch));
            } else if measure.positional {
                fonts.ptab_partial.set(true);
            }
        }
    }
    (w, decimal.unwrap_or(w))
}

/// Break lines by size and available width; glyph x is relative to the line start.
#[allow(clippy::too_many_arguments)]
fn wrap_runs(
    runs: &[crate::model::Run],
    auto_space: bool,
    fonts: &Fonts<'_>,
    default_pt: f32,
    max_w: f32,
    compress_spaces: bool,
    hang_punct: bool,
    squeeze_band: (f32, f32),
    first_indent: f32,
    nums: PageNums,
    tab: &TabCfg<'_>,
    links: &mut Links,
    refs: &HashMap<Box<str>, PageRef>,
) -> Vec<RawLine> {
    wrap_runs_profiled(
        runs,
        auto_space,
        fonts,
        default_pt,
        max_w,
        compress_spaces,
        hang_punct,
        squeeze_band,
        first_indent,
        nums,
        tab,
        links,
        refs,
        &[],
    )
}

#[allow(clippy::too_many_arguments)]
fn wrap_runs_profiled(
    runs: &[crate::model::Run],
    auto_space: bool,
    fonts: &Fonts<'_>,
    default_pt: f32,
    max_w: f32,
    compress_spaces: bool,
    hang_punct: bool,
    squeeze_band: (f32, f32),
    first_indent: f32,
    nums: PageNums,
    tab: &TabCfg<'_>,
    links: &mut Links,
    refs: &HashMap<Box<str>, PageRef>,
    widths: &[f32],
) -> Vec<RawLine> {
    let (squeeze_min_space, squeeze_max_rel) = squeeze_band;
    // A paragraph holding Han text spaces its ASCII spaces with the East Asian face, as Word does.
    let ea_space = runs.iter().any(|r| r.text.chars().any(is_cjk));
    // The same breaker accepts an ordered sequence of line-fragment measures.
    // Ordinary paragraphs pass an empty profile and retain the old fixed measure.
    let measure = |slot: usize| widths.get(slot).copied().unwrap_or(max_w);
    let mut cur_max = measure(0);
    let mut out = Vec::new();
    let mut glyphs: Vec<Glyph> = Vec::new();
    let mut images: Vec<(f32, f32, f32, usize)> = Vec::new();
    let mut img_h = 0.0f32;
    // The first line opens at the paragraph's first-line indent; every later line starts at the left indent.
    let mut x = first_indent;
    let mut size_max = 0.0f32;
    let mut lh_max = 0.0f32;
    let mut pending_newline = false;
    let mut after_tab = false;
    let mut in_tab_field = false;
    // Nearest break opportunity in the line: glyph index and width there. Latin text breaks only at spaces or hyphens.
    let mut brk: Option<(usize, f32)> = None;
    // A discretionary hyphen is visible only when this break is taken.
    let mut soft_hyphen_partial = false;

    // Line height takes the largest size in the line, and the font of the leading
    // glyph; missing either inflates cells at the default size and shifts page capacity as rows accumulate.
    let flush = |glyphs: &mut Vec<Glyph>,
                 images: &mut Vec<(f32, f32, f32, usize)>,
                 img_h: &mut f32,
                 out: &mut Vec<RawLine>,
                 x: f32,
                 size: f32,
                 lh: f32| {
        glyphs.retain(|g| g.ch != '\u{ad}');
        let base = without_tabs(glyphs)
            .next()
            .map(|g| fonts.base_lh.get(g.slot as usize).copied().unwrap_or(1.0))
            .unwrap_or(1.0);
        // Lines without sized text (blank cells, images only) fall back to the default size.
        let size = if size > 0.0 { size } else { default_pt };
        out.push(RawLine {
            width: x,
            glyphs: std::mem::take(glyphs),
            images: std::mem::take(images),
            img_h: std::mem::take(img_h),
            size,
            slot_hint: 0,
            lh: lh.max(size * base),
            align: Align::Left,
        });
    };

    for (ri, run) in runs.iter().enumerate() {
        if let Some(mut b) = math::make(run, fonts, default_pt) {
            if x + b.w > cur_max && (without_tabs(&glyphs).next().is_some() || !images.is_empty()) {
                flush(
                    &mut glyphs,
                    &mut images,
                    &mut img_h,
                    &mut out,
                    x,
                    size_max,
                    lh_max,
                );
                x = 0.;
                cur_max = measure(out.len());
                size_max = 0.;
                lh_max = 0.;
            }
            let scaled = b.fit((cur_max - x).max(1.));
            brk = None;
            let nominal = run
                .format
                .size_hp
                .map(|s| s as f32 / 2.)
                .unwrap_or(default_pt);
            size_max = size_max.max(nominal);
            lh_max = lh_max.max(b.up + b.down + nominal * 0.2);
            let mut outer = run.format.clone();
            if let Some(expr) = run.math.as_deref() {
                expr.apply_leading_style(&mut outer);
            }
            background_advance(&mut glyphs, &outer, x, x + b.w);
            for mut g in b.glyphs {
                g.x += x;
                glyphs.push(g);
            }
            x += b.w;
            glyphs.push(Glyph {
                body_field_id: 0,
                gid: 0,
                ch: '\u{200b}',
                slot: 0,
                x,
                adv: 0.,
                size: nominal,
                dec: MATH_EXTENT | if scaled { MATH_SCALED } else { 0 },
                link: u16::MAX,
                rise: b.up,
                pos_rise: b.down,
                note: NO_NOTE,
                color: None,
                highlight: None,
                pattern: None,
            });
            continue;
        }
        if let Some(img) = &run.image {
            let w = img.w.min(max_w);
            let h = if img.w > 0.0 {
                img.h * (w / img.w)
            } else {
                img.h
            };
            if w <= 0.0 || h <= 0.0 {
                continue;
            }
            if x + w > cur_max && (without_tabs(&glyphs).next().is_some() || !images.is_empty()) {
                flush(
                    &mut glyphs,
                    &mut images,
                    &mut img_h,
                    &mut out,
                    x,
                    size_max,
                    lh_max,
                );
                x = 0.0;
                cur_max = measure(out.len());
                size_max = 0.0;
                lh_max = 0.0;
            }
            // An inline image is an indivisible line item; never carry text
            // across its already placed rectangle during word backtracking.
            brk = None;
            background_advance(&mut glyphs, &run.format, x, x + w);
            images.push((x, w, h, img.id));
            x += w;
            if h > img_h {
                img_h = h;
            }
            if h + size_max * 0.2 > lh_max {
                lh_max = h + size_max * 0.2;
            }
            continue;
        }
        let base = run
            .format
            .size_hp
            .map(|v| v as f32 / 2.0)
            .unwrap_or(default_pt);
        let note = run
            .note
            .map(|n| n.min(NO_NOTE as u32 - 1) as u16)
            .unwrap_or(NO_NOTE);
        let link = run.link.as_deref().map(|u| links.id(u)).unwrap_or(u16::MAX);
        let text = rendered_field_text(run, refs, &fonts.body_field_values, nums);
        let background = run.format.text_background();
        let ink = run.format.text_ink();
        for (ci, ch) in text.chars().enumerate() {
            if matches!(ch, FOOTNOTE_RULE | CONTINUATION_RULE) {
                // Inline rules participate in alignment, wrapping and shading.
                // Keep the run size until the separator's line boxes are final.
                let slot = fonts.pick_ctx(&run.format, ' ', ea_space);
                let remaining = (cur_max - x).max(0.0);
                let adv = if ch == FOOTNOTE_RULE {
                    remaining.min(NOTE_SEP_WIDTH)
                } else {
                    remaining
                };
                glyphs.push(Glyph {
                    body_field_id: 0,
                    gid: 0,
                    ch,
                    slot: slot as u8,
                    x,
                    adv,
                    size: base,
                    dec: 0,
                    link: u16::MAX,
                    rise: run.format.position.unwrap_or(0) as f32 / 2.0,
                    pos_rise: 0.0,
                    note: NO_NOTE,
                    color: ink,
                    highlight: background,
                    pattern: run.format.text_pattern(),
                });
                x += adv;
                size_max = size_max.max(base);
                lh_max = lh_max.max(base * fonts.base_lh[slot]);
                brk = None;
                continue;
            }
            if ch == '\n' {
                pending_newline = true;
                in_tab_field = false;
                let had_image = !images.is_empty();
                flush(
                    &mut glyphs,
                    &mut images,
                    &mut img_h,
                    &mut out,
                    x,
                    size_max,
                    lh_max,
                );
                x = 0.0;
                cur_max = measure(out.len());
                brk = None;
                if had_image {
                    size_max = 0.0;
                    lh_max = 0.0;
                }
                continue;
            }
            if ch == '\t' {
                let measure_field = |positional| {
                    width_ahead(
                        runs,
                        (ri, ci + 1),
                        fonts,
                        default_pt,
                        refs,
                        TabMeasure {
                            nums,
                            ea_space,
                            auto_space,
                            positional,
                        },
                    )
                };
                let positional = run.position_tab.and_then(|pt| {
                    let right_indent = tab.ptab_right_indent?;
                    // These cases need region-aware shaping/measurement before
                    // claiming exact positioning (unresolved field placeholders,
                    // inline objects, or fragmented lines).
                    if !widths.is_empty()
                        || right_indent < 0.0
                        || runs.iter().any(|r| {
                            r.math.is_some()
                                || r.image.is_some()
                                || (!nums.active && r.text.contains(['\u{2}', '\u{3}', '\u{4}']))
                        })
                    {
                        return None;
                    }
                    let fw = measure_field(true).0;
                    // Measured against Word: right alignment honors the paragraph's
                    // right indent even for margin-relative tabs. Margin center
                    // is the text-region center; indent center starts at the
                    // paragraph left and ignores the right indent. Margin-left
                    // cannot step behind the paragraph left edge.
                    let anchor = match pt.align {
                        TabAlign::Left => {
                            if pt.relative_margin {
                                (-tab.left).max(0.0)
                            } else {
                                0.0
                            }
                        }
                        TabAlign::Center => {
                            if pt.relative_margin {
                                (max_w + tab.left + right_indent) / 2.0 - tab.left
                            } else {
                                (max_w + right_indent) / 2.0
                            }
                        }
                        TabAlign::Right => max_w,
                        TabAlign::Decimal => return None,
                    };
                    let target = anchor
                        - match pt.align {
                            TabAlign::Left => 0.0,
                            TabAlign::Center => fw / 2.0,
                            TabAlign::Right => fw,
                            TabAlign::Decimal => return None,
                        };
                    if !target.is_finite() || target < -0.05 || target + fw > max_w + 0.05 {
                        return None;
                    }
                    // A leading left stop cannot undo first-line indentation.
                    // Only wrap a field when preceding content occupies the line.
                    let target = if without_tabs(&glyphs).next().is_none() && images.is_empty() {
                        target.max(x)
                    } else {
                        target
                    };
                    Some((
                        TabStop {
                            pos: anchor + tab.left,
                            align: pt.align,
                            leader: pt.leader,
                        },
                        target.max(0.0),
                    ))
                });
                let (stop, target) = if let Some((stop, target)) = positional {
                    if target + 0.05 < x {
                        flush(
                            &mut glyphs,
                            &mut images,
                            &mut img_h,
                            &mut out,
                            x,
                            size_max,
                            lh_max,
                        );
                        x = 0.0;
                        size_max = 0.0;
                        lh_max = 0.0;
                    }
                    cur_max = measure(out.len());
                    brk = None;
                    (stop, target.max(x))
                } else {
                    if run.position_tab.is_some() {
                        fonts.ptab_partial.set(true);
                    }
                    let cur = x + tab.left;
                    let (mut stop, mut explicit) = tab.next(cur);
                    // The entire aligned field must fit before granting it a larger
                    // measure. This is specific to explicit tabs, not ordinary text.
                    let (field_w, decimal) = if explicit {
                        measure_field(false)
                    } else {
                        (0.0, 0.0)
                    };
                    let mut target = stop.pos
                        - tab.left
                        - match stop.align {
                            TabAlign::Left => 0.0,
                            TabAlign::Center => field_w / 2.0,
                            TabAlign::Right => field_w,
                            TabAlign::Decimal => decimal,
                        };
                    let was_extended = cur_max > max_w;
                    cur_max = measure(out.len());
                    // Past this stop already: fall back to the next default stop, left aligned.
                    if target <= x + 0.05 {
                        stop = tab.default_stop(cur);
                        target = stop.pos - tab.left;
                        explicit = false;
                    }
                    let limit = tab.margin_limit.unwrap_or(max_w).max(max_w);
                    if explicit && stop.pos - tab.left > max_w + 0.001 {
                        if target + field_w <= limit + 0.001 && limit > max_w {
                            cur_max = limit;
                            // Do not pull the previous word or generated leader onto
                            // the next line if an unusual glyph exceeds the estimate.
                            brk = None;
                        } else {
                            // A stop outside its containing region cannot safely
                            // generate a leader across the page edge or adjacent cell.
                            // Use an ordinary tab and let its text wrap naturally.
                            stop = tab.default_stop(cur);
                            target = (stop.pos - tab.left).min(max_w).max(x);
                        }
                    }
                    // A following tab without its own margin permission starts a
                    // new ordinary line if the preceding field reached the margin.
                    if was_extended && cur_max == measure(out.len()) && x > max_w {
                        flush(
                            &mut glyphs,
                            &mut images,
                            &mut img_h,
                            &mut out,
                            x,
                            size_max,
                            lh_max,
                        );
                        x = 0.0;
                        brk = None;
                        size_max = 0.0;
                        lh_max = 0.0;
                        stop = tab.default_stop(tab.left);
                        target = (stop.pos - tab.left).min(max_w).max(0.0);
                    }
                    (stop, target)
                };
                if target > x {
                    // Backtracking to a space before the tab would reflow a field
                    // as ordinary text and discard its stop (or move its leaders).
                    brk = None;
                    // A default stop may be outside a narrow cell.
                    background_advance(&mut glyphs, &run.format, x, target.min(cur_max));
                    let marker = match stop.leader {
                        Leader::None => None,
                        Leader::Dot => Some(DOT_LEADER),
                        Leader::Hyphen => Some(DASH_LEADER),
                        Leader::Underscore => Some(LINE_LEADER),
                        Leader::MidDot => Some(MID_DOT_LEADER),
                    };
                    if let Some(marker) = marker {
                        let lc = leader_char(marker).expect("leader marker");
                        let (lslot, ldec) = fonts.resolve_char(&run.format, lc, false);
                        if let Some(lg) = fonts.glyph_for(lslot, &run.format, lc) {
                            let (size, rise, pos_rise) = run_glyph_metrics(
                                base,
                                run.format.vert,
                                run.format.position,
                                fonts.cjk_face[lslot],
                            );
                            fonts.has_tab_leaders.set(true);
                            glyphs.push(Glyph {
                                body_field_id: 0,
                                gid: lg.0,
                                ch: marker,
                                slot: lslot as u8,
                                x,
                                adv: target - x,
                                size,
                                dec: ldec,
                                link,
                                rise,
                                pos_rise,
                                note: NO_NOTE,
                                color: ink,
                                highlight: None,
                                pattern: None,
                            });
                        } else {
                            fonts.ptab_partial.set(true);
                        }
                    }
                    x = target;
                }
                after_tab = true;
                in_tab_field = true;
                continue;
            }
            if ch == '\u{ad}' {
                // Soft hyphen occupies no advance; a break here swaps it for a drawn '-'.
                let (hslot, hdec) = fonts.resolve_char(&run.format, '-', ea_space);
                let (size, rise, pos_rise) = run_glyph_metrics(
                    base,
                    run.format.vert,
                    run.format.position,
                    fonts.cjk_face[hslot],
                );
                if let Some(hg) = fonts.glyph_for(hslot, &run.format, '-') {
                    glyphs.push(Glyph {
                        body_field_id: 0,
                        gid: hg.0,
                        ch,
                        slot: hslot as u8,
                        x,
                        adv: 0.0,
                        size,
                        dec: hdec,
                        link,
                        rise,
                        pos_rise,
                        note,
                        color: ink,
                        highlight: background,
                        pattern: run.format.text_pattern(),
                    });
                    soft_hyphen_partial =
                        crate::unsupported_run_background(run) && !crate::has_background_area(run);
                    brk = Some((glyphs.len(), x));
                }
                continue;
            }
            let (slot, ch_dec) = fonts.resolve_char(&run.format, ch, ea_space);
            let (size, rise, pos_rise) = run_glyph_metrics(
                base,
                run.format.vert,
                run.format.position,
                fonts.cjk_face[slot],
            );
            let gid = match fonts.glyph_for(slot, &run.format, ch) {
                Some(g) => g.0,
                None => continue,
            };
            // In a tab field Word uses the selected face's space advance:
            // e.g. half an em in SimSun, but only 0.274 em in DengXian.
            let adv = if ea_space && ch == ' ' && !in_tab_field {
                size * 0.5
            } else {
                fonts.advance(slot, gid, size)
            };
            let lh = size * fonts.base_lh[slot];

            let previous = if after_tab {
                None
            } else {
                without_tabs(&glyphs).next_back()
            };
            after_tab = false;
            let mut gap = previous.map_or(0.0, |g| han_gap(g.ch, ch, size, auto_space));
            // Pair kerning rides in the inter-glyph gap so glyph advances and PDF widths stay natural.
            if run.format.kern_enabled(size) && ch != '\u{ad}' {
                if let Some(prev) = previous {
                    if prev.dec & (MATH_GLYPH | MATH_RULE | MATH_EXTENT) == 0
                        && prev.slot as usize == slot
                        && prev.size == size
                        && prev.rise == rise
                        && prev.ch != '\u{ad}'
                        && (x - (prev.x + prev.adv)).abs() < 0.6
                    {
                        gap += fonts.kern_adj(slot, prev.gid, gid, size);
                    }
                }
            }
            let tolerance = if compress_spaces && cur_max == measure(out.len()) {
                0.25
            } else {
                0.0
            };
            // At a word start, squeeze this line's spaces once toward their floor to fit the word.
            // Trigger on the whole upcoming word overflowing (up to a small relative overrun), not
            // only on its first glyph, so a word whose tail barely crosses the measure stays put.
            let at_word_start = previous.is_none_or(|g| g.ch == ' ');
            if compress_spaces
                && cur_max == measure(out.len())
                && ch != ' '
                && at_word_start
                && previous.is_some()
            {
                let mut word_w = 0.0f32;
                let mut wprev: Option<(usize, u16)> = None;
                for c in text.chars().skip(ci) {
                    if matches!(c, ' ' | '\t' | '\n' | '\u{ad}') {
                        break;
                    }
                    let s = fonts.pick_ctx(&run.format, c, ea_space);
                    if let Some(gid2) = fonts.glyph_for(s, &run.format, c) {
                        if run.format.kern_enabled(size) {
                            if let Some((ps, pg)) = wprev {
                                if ps == s {
                                    word_w += fonts.kern_adj(s, pg, gid2.0, size);
                                }
                            }
                        }
                        word_w += fonts.advance(s, gid2.0, size);
                        wprev = Some((s, gid2.0));
                    }
                }
                if x + gap + word_w > cur_max + tolerance {
                    let spaces_natural = glyphs
                        .iter()
                        .filter(|g| g.ch == ' ' && g.dec & MATH_GLYPH == 0)
                        .all(|g| {
                            let nat = if ea_space && !in_tab_field {
                                g.size * 0.5
                            } else {
                                fonts.advance(g.slot as usize, g.gid, g.size)
                            };
                            g.adv >= nat - 0.01
                        });
                    if spaces_natural {
                        let space_base: f32 = glyphs
                            .iter()
                            .filter(|g| g.ch == ' ' && g.dec & MATH_GLYPH == 0)
                            .map(|g| g.adv)
                            .sum();
                        if space_base > 0.0 {
                            let need = (x + gap + word_w - cur_max).max(0.0);
                            let rel = if cur_max > 0.0 { need / cur_max } else { 1.0 };
                            if need <= space_base * (1.0 - squeeze_min_space) + 1e-3
                                && rel <= squeeze_max_rel
                            {
                                let ratio = (1.0 - need / space_base).clamp(squeeze_min_space, 1.0);
                                let mut shift = 0.0f32;
                                let mut moved: Vec<(f32, f32)> = Vec::new();
                                for g in &mut glyphs {
                                    g.x += shift;
                                    if g.ch == ' ' && g.dec & MATH_GLYPH == 0 {
                                        let d = g.adv * (ratio - 1.0);
                                        moved.push((g.x - shift, d));
                                        g.adv += d;
                                        shift += d;
                                    }
                                }
                                x += shift;
                                for image in &mut images {
                                    image.0 += moved
                                        .iter()
                                        .filter(|(ox, _)| *ox < image.0)
                                        .map(|(_, d)| d)
                                        .sum::<f32>();
                                }
                                if let Some((at, w)) = brk.as_mut() {
                                    if *at > 0 && *at <= glyphs.len() {
                                        *w = glyphs.get(*at).map(|g| g.x).unwrap_or_else(|| {
                                            glyphs[*at - 1].x + glyphs[*at - 1].adv
                                        });
                                    }
                                }
                            }
                        }
                    }
                }
            }
            // Left and justified text may hang a comma or full stop after a word that fits at the margin.
            let hanging = hang_punct
                && cur_max == measure(out.len())
                && matches!(ch, ',' | '.')
                && x + gap <= cur_max + 0.25
                && x + gap + adv > cur_max;
            let over = x + gap + adv > cur_max + tolerance
                && (without_tabs(&glyphs).next().is_some() || !images.is_empty())
                && !hanging;
            if over {
                if ch == ' ' {
                    // A space past the right edge ends the line after the current word; keeping
                    // the older brk would pull back a word that already fits.
                    flush(
                        &mut glyphs,
                        &mut images,
                        &mut img_h,
                        &mut out,
                        x,
                        size_max,
                        lh_max,
                    );
                    x = 0.0;
                    cur_max = measure(out.len());
                    brk = None;
                    size_max = 0.0;
                    lh_max = 0.0;
                    continue;
                }
                // Fall back to the nearest break opportunity and move the trailing word down;
                // without one (long unbroken word, punctuation run) break per character.
                if let Some((at, w)) = brk.filter(|&(at, _)| {
                    at <= glyphs.len() && without_tabs(&glyphs[..at]).next().is_some()
                }) {
                    let mut rest = glyphs.split_off(at);
                    let mut left_w = w;
                    if let Some(sh) = glyphs.pop_if(|g| g.ch == '\u{ad}') {
                        if soft_hyphen_partial {
                            fonts.partial_soft_hyphen.set(true);
                        }
                        let hadv = fonts.advance(sh.slot as usize, sh.gid, sh.size);
                        let sh_lh = sh.size * fonts.base_lh[sh.slot as usize];
                        if sh.size > size_max {
                            size_max = sh.size;
                        }
                        if sh_lh > lh_max {
                            lh_max = sh_lh;
                        }
                        left_w = sh.x + hadv;
                        glyphs.push(Glyph {
                            body_field_id: 0,
                            gid: sh.gid,
                            ch: '-',
                            slot: sh.slot,
                            x: sh.x,
                            adv: hadv,
                            size: sh.size,
                            dec: sh.dec,
                            link: sh.link,
                            rise: sh.rise,
                            pos_rise: sh.pos_rise,
                            note: sh.note,
                            color: sh.color,
                            highlight: sh.highlight,
                            pattern: sh.pattern,
                        });
                    }
                    let had_image = !images.is_empty();
                    flush(
                        &mut glyphs,
                        &mut images,
                        &mut img_h,
                        &mut out,
                        left_w,
                        size_max,
                        lh_max,
                    );
                    if had_image {
                        size_max = 0.0;
                        lh_max = 0.0;
                    }
                    x = 0.0;
                    cur_max = measure(out.len());
                    brk = None;
                    if rest.first().is_some_and(|g| g.ch == ' ') {
                        rest.remove(0);
                    }
                    if rest.is_empty() {
                        size_max = 0.0;
                        lh_max = 0.0;
                    }
                    if rest.is_empty() && ch == ' ' {
                        continue;
                    }
                    for mut g in rest {
                        g.x = x;
                        x += g.adv;
                        if had_image {
                            size_max = size_max.max(g.size);
                            lh_max = lh_max.max(g.size * fonts.base_lh[g.slot as usize]);
                        }
                        glyphs.push(g);
                    }
                } else if NO_LINE_START.contains(&ch)
                    && glyphs
                        .last()
                        .is_some_and(|g| g.ch != '\t' && leader_char(g.ch).is_none())
                    && without_tabs(&glyphs).nth(1).is_some()
                {
                    let carry = glyphs.pop().unwrap();
                    let cw = x - carry.adv;
                    flush(
                        &mut glyphs,
                        &mut images,
                        &mut img_h,
                        &mut out,
                        cw,
                        size_max,
                        lh_max,
                    );
                    x = 0.0;
                    cur_max = measure(out.len());
                    brk = None;
                    glyphs.push(Glyph {
                        body_field_id: 0,
                        gid: carry.gid,
                        ch: carry.ch,
                        slot: carry.slot,
                        x,
                        adv: carry.adv,
                        size: carry.size,
                        dec: carry.dec,
                        link: carry.link,
                        rise: carry.rise,
                        pos_rise: carry.pos_rise,
                        note: carry.note,
                        color: carry.color,
                        highlight: carry.highlight,
                        pattern: carry.pattern,
                    });
                    x += carry.adv;
                } else {
                    let had_image = !images.is_empty();
                    flush(
                        &mut glyphs,
                        &mut images,
                        &mut img_h,
                        &mut out,
                        x,
                        size_max,
                        lh_max,
                    );
                    x = 0.0;
                    cur_max = measure(out.len());
                    brk = None;
                    if had_image {
                        size_max = 0.0;
                        lh_max = 0.0;
                    }
                }
            }

            if NO_LINE_END.contains(&ch)
                && x > cur_max - size * 1.5
                && without_tabs(&glyphs).next().is_some()
            {
                flush(
                    &mut glyphs,
                    &mut images,
                    &mut img_h,
                    &mut out,
                    x,
                    size_max,
                    lh_max,
                );
                x = 0.0;
                cur_max = measure(out.len());
                brk = None;
            }

            glyphs.push(Glyph {
                body_field_id: run.body_page_field.map_or(0, |f| f.id),
                gid,
                ch,
                slot: slot as u8,
                x: x + gap,
                adv,
                size,
                dec: ch_dec,
                link,
                rise,
                pos_rise,
                note,
                color: ink,
                highlight: background,
                pattern: run.format.text_pattern(),
            });
            // Break before a space and drop it; Han characters and hyphens break after.
            if hanging {
                brk = Some((glyphs.len(), x + gap + adv));
            } else if ch == ' ' {
                brk = Some((glyphs.len() - 1, x));
            } else if is_cjk(ch) || ch == '-' || ch == '/' {
                brk = Some((glyphs.len(), x + gap + adv));
            }
            x += gap + adv;
            if size > size_max {
                size_max = size;
            }
            if lh > lh_max {
                lh_max = lh;
            }
        }
    }

    // A paragraph containing only a plain tab advances a line too. Giving
    // the tab a background must not move the following paragraph down.
    let tab_only = out.is_empty() && x > first_indent;
    if !glyphs.is_empty() || !images.is_empty() || pending_newline || tab_only {
        flush(
            &mut glyphs,
            &mut images,
            &mut img_h,
            &mut out,
            x,
            size_max,
            lh_max,
        );
    }
    out
}

/// Pen position where Word starts the continuation rule: trailing spaces before
/// `w:continuationSeparator` advance by half an em each rather than the face's own space width.
fn cont_sep_pen_end(line: &RawLine) -> f32 {
    let glyphs = &line.glyphs;
    let mut i = glyphs.len();
    while i > 0 && glyphs[i - 1].ch == ' ' {
        i -= 1;
    }
    if i == glyphs.len() {
        return line.width;
    }
    let base = glyphs[..i]
        .iter()
        .map(|g| g.x + g.adv)
        .fold(0.0f32, f32::max);
    let tail: f32 = glyphs[i..].iter().map(|g| 0.5 * g.size).sum();
    base + tail
}

/// Stretch inter-word spaces on every line but the last to fill the measure.
fn finish_justified(lines: &mut [RawLine], avail: f32) {
    let Some((_, rest)) = lines.split_last_mut() else {
        return;
    };
    for line in rest {
        justify_line(line, avail);
    }
}

/// Expand inter-word spaces to the measure; the paragraph's last line stays natural.
fn justify_line(line: &mut RawLine, avail: f32) {
    let spaces: Vec<f32> = line
        .glyphs
        .iter()
        .filter(|g| g.ch == ' ' && g.dec & MATH_GLYPH == 0)
        .map(|g| g.x)
        .collect();
    if spaces.is_empty() {
        return;
    }
    let extra = avail - line.width;
    if extra <= 0.01 {
        return;
    }
    let add = extra / spaces.len() as f32;
    let mut shift = 0.0;
    for g in &mut line.glyphs {
        g.x += shift;
        if g.ch == ' ' && g.dec & MATH_GLYPH == 0 {
            g.adv += add;
            shift += add;
        }
    }
    for image in &mut line.images {
        let before = spaces.iter().filter(|&&x| x < image.0).count();
        image.0 += before as f32 * add;
    }
    line.width = avail;
}

/// Header/footer slot index: 1 first page (`titlePg` and section's starting page), 2 even printed
/// page numbers, 0 default. Word selects odd/even slots by the printed `PAGE` value.
fn hf_slot(title_pg: bool, even_odd: bool, first_of_sec: bool, page_num: i32) -> usize {
    if title_pg && first_of_sec {
        1
    } else if even_odd && page_num.rem_euclid(2) == 0 {
        2
    } else {
        0
    }
}

/// Values substituted for `PAGE`, `NUMPAGES` and `SECTIONPAGES` field placeholders.
#[derive(Clone, Copy, PartialEq)]
struct PageNums {
    active: bool,
    page: i32,
    total: usize,
    sec_pages: usize,
    fmt: PageNumFmt,
}

impl PageNums {
    const DISABLED: Self = Self {
        active: false,
        page: 0,
        total: 0,
        sec_pages: 0,
        fmt: PageNumFmt::Decimal,
    };
}

/// Starting `pgNumType/@w:start` value shifted up, if needed, to match section odd/even parity.
fn adjusted_pg_start(start: i32, bt: SectBreak) -> i32 {
    match bt {
        SectBreak::OddPage if start.rem_euclid(2) != 1 => start.saturating_add(1),
        SectBreak::EvenPage if start.rem_euclid(2) != 0 => start.saturating_add(1),
        _ => start,
    }
}

/// Apply `w:pgNumType/@w:start` to the open (next) page by updating the printed-number offset.
fn apply_pg_num_restart(ctx: &mut Ctx, s: &Section) {
    if let Some(start) = s.pg_num_start {
        let eff = adjusted_pg_start(start, s.break_type);
        ctx.num_offset = eff - (ctx.pages.len() as i32 + 1);
    }
}

/// Line spacing of a paragraph, as declared by `w:spacing`.
#[derive(Clone, Copy, PartialEq)]
enum Spacing {
    Auto,
    Multiple(f32),
    Fixed(f32),
    /// `w:lineRule="atLeast"`: at least `h` points, growing with tall content or `w:position`.
    AtLeast(f32),
    /// `w:snapToGrid` is off: auto and multiple heights use font metrics without `docGrid` rounding.
    Ungridded(LineRule),
}

/// Vertical metrics of a line, resolved from its fonts and the paragraph spacing.
struct LineBox {
    /// Distance from this line box top to the next.
    lh: f32,
    /// Baseline offset below the box top.
    ascent: f32,
    /// Half leading above the baseline.
    extra: f32,
    /// Room the bottom margin must still hold for this line to start on the page.
    edge: f32,
}

/// One laid-out line of a footnote paragraph, ready to place at the page bottom.
#[derive(Clone)]
struct FnLine {
    /// Natural text edge. Extra leading from multiple spacing can hang past the page limit.
    edge: f32,
    /// Paint-only paragraph shade, retained across footnote carry fragments.
    shade: Option<ParagraphShade>,
    shade_right: f32,
    /// Space-after of a paragraph's final line, including at a note fragment boundary.
    paragraph_after: f32,
    /// AtLeast extra leading above the first marked footnote line is unfilled.
    shade_top_trim: f32,
    raw: RawLine,
    lh: f32,
    ascent: f32,
    extra: f32,
    align: Align,
    left: f32,
    avail: f32,
    /// Space above this line from paragraph spacing, in pt.
    gap: f32,
    /// First paragraph `before` of the footnote, stored on its first line only.
    lead: f32,
    /// Last paragraph `after` of the footnote, stored on its last line only.
    trail: f32,
    /// True on the first laid-out line of a footnote.
    note_start: bool,
    /// Identifies the source paragraph across page breaks.
    para: usize,
    widow: bool,
}

struct RegionResult {
    lines: Vec<Line>,
    images: Vec<PlacedImage>,
    rects: Vec<Rect>,
    end_y: f32,
    para_boxes: Vec<(f32, f32)>,
    stats: Stats,
}

#[derive(Clone)]
struct PageSharedEnd {
    index: usize,
    top: bool,
    local: Rect,
}

#[derive(Clone, Copy)]
struct SectionBefore {
    subtract: f32,
    /// A separate invisible continuous break retains prior body space-after
    /// independently of the following reduced space-before.
    additive_after: bool,
}

/// A full-width floating object exclusion, evaluated in PDF bottom-origin points.
#[derive(Debug, Clone, Copy, PartialEq)]
struct WrapBand {
    id: usize,
    page: usize,
    top: f32,
    bottom: f32,
    /// None: full-width exclusion. Some: horizontal exclusion with side policy.
    square: Option<(f32, f32, WrapSide)>,
}

fn avoid_wrap_bands(bands: &[WrapBand], page: usize, mut y: f32, edge: f32) -> f32 {
    // Each iteration strictly decreases the cursor to one of finitely many band
    // bottoms, including overlapping bands, so no circular drift is possible.
    loop {
        let next = bands
            .iter()
            .filter(|b| {
                b.square.is_none()
                    && b.page == page
                    && y > b.bottom + 0.01
                    && y - edge < b.top - 0.01
            })
            .fold(y, |v, b| v.min(b.bottom));
        if next >= y - 0.001 {
            return y;
        }
        y = next;
    }
}

/// A grid-snapped font box occupies at least one or more whole grid pitches.
/// The requested multiple uses the single grid pitch, not the occupied font box.
fn grid_multiple_pitch(font_lh: f32, grid: Option<f32>, m: f32) -> f32 {
    match grid {
        Some(g) if g > 0.0 => (((font_lh / g - 1e-4).ceil() * g).max(g)).max(g * m),
        _ => font_lh * m,
    }
}

/// Paragraph constraints retained alongside placed lines for balancing the
/// final physical page of a continuous equal-width section.
#[derive(Debug, Clone, Copy, PartialEq)]
struct ColumnLineMeta {
    paragraph: usize,
    line: usize,
    total: usize,
    gap_before: f32,
    keep_next: bool,
    keep_lines: bool,
    widow: bool,
}

#[derive(Debug, Clone, PartialEq)]
struct ColumnLine {
    /// Contiguous painted lines and rectangles for an indivisible flow unit.
    /// Paragraph units have exactly one line and no rectangles; table row
    /// units can contain several cell lines and the row's frame/fills.
    index: usize,
    line_count: usize,
    rect_index: usize,
    rect_count: usize,
    /// Space before a row in ordinary flow (including its top frame reserve
    /// only on the first row of a table), and top-frame reserve when a
    /// row becomes the first unit of a new column.
    row_gap: f32,
    row_start: f32,
    row: bool,
    column: usize,
    top: f32,
    height: f32,
    meta: Option<ColumnLineMeta>,
}
/// Resolved section column rectangles, measured from the section's left margin.
#[derive(Debug, Clone, Default, PartialEq)]
struct ColumnFlow {
    widths: Vec<(f32, f32)>,
    index: usize,
    separator: bool,
    /// Start of this section's columns on the current page.
    start_y: f32,
    region_lines: usize,
    region_rects: usize,
    region_images: usize,
    // Start of this section's items on the current physical page, not the
    // current column. Any untracked table/graphic makes balancing unsafe.
    first_line: usize,
    first_rect: usize,
    first_image: usize,
    next_meta: Option<ColumnLineMeta>,
    placed: Vec<ColumnLine>,
    balance_ok: bool,
}
impl ColumnFlow {
    fn resolve(section: &Section) -> (Self, bool) {
        let c = &section.columns;
        let body = section.page.body_width();
        let n = if c.equal { c.count } else { c.explicit.len() };
        if n == 1 && c.equal {
            return (Self::default(), false);
        }
        if !(1..=45).contains(&n) || !body.is_finite() || body <= 0.0 {
            return (Self::default(), true);
        }
        let mut result = Self::default();
        let mut x = 0.0;
        let mut bad = false;
        if c.equal {
            let w = (body - c.gap * (n - 1) as f32) / n as f32;
            if !w.is_finite() || w < 1.0 || !c.gap.is_finite() || c.gap < 0.0 {
                return (Self::default(), true);
            }
            for _ in 0..n {
                result.widths.push((x, w));
                x += w + c.gap;
            }
        } else {
            for &(w, gap) in &c.explicit {
                if !w.is_finite() || w < 1.0 || !gap.is_finite() || gap < 0.0 || x + w > body + 0.1
                {
                    return (Self::default(), true);
                }
                result.widths.push((x, w));
                x += w + gap;
            }
            let (last_x, last_w) = result.widths[n - 1];
            // Word's explicit sums normally differ by at most a rounding twip.
            bad |= (last_x + last_w - body).abs() > 0.1;
        }
        result.separator = c.separator;
        (result, bad)
    }
    fn active(&self) -> bool {
        self.widths.len() > 1
    }
    fn unequal(&self) -> bool {
        self.widths
            .first()
            .is_some_and(|(_, first)| self.widths.iter().any(|(_, w)| (w - first).abs() > 0.05))
    }
}

struct MeasuredSeparator {
    setup: PageSetup,
    nums: PageNums,
    region: RegionResult,
    partial: bool,
    has_shapes: bool,
}

type MeasureSeparator<'a> =
    dyn Fn(usize, PageSetup, i32, usize) -> Option<Rc<MeasuredSeparator>> + 'a;

struct SeparatorAnchors {
    index: usize,
    page: usize,
    layout: Rc<MeasuredSeparator>,
    top: f32,
}

#[derive(Default)]
struct PrintedSeparators {
    usage: [SeparatorUsage; 2],
    anchors: Vec<SeparatorAnchors>,
}

struct Ctx<'a> {
    pages: Vec<Page>,
    lines: Vec<Line>,
    rects: Vec<Rect>,
    shared_ends: Vec<PageSharedEnd>,
    y: f32,
    top: f32,
    bottom: f32,
    /// Ascender ratio per font slot, used for baseline placement.
    ascent: Vec<f32>,
    /// Descender ratio per font slot, as a positive depth.
    descent: Vec<f32>,
    body_w: f32,
    /// Single line height per font slot, already scaled by 1.298.
    base_lh: Vec<f32>,
    /// Line spacing of the current paragraph, resolved per line against that line's font metrics.
    spacing: Spacing,
    /// Paragraph-mark font size used to size a line that contains only whitespace glyphs.
    para_pt: f32,
    images: Vec<PlacedImage>,
    stats: Stats,
    /// Default tab interval from `settings.xml`.
    default_tab: f32,
    /// Compatibility mode from `settings.xml`; 15+ switches `tblInd` to border-based placement.
    compat_mode: u32,
    /// Header line-box bottom y (from page bottom) per section and slot (0 default, 1 first, 2 even); `INFINITY` when unset.
    hdr_bottom: Vec<[f32; 3]>,
    /// `w:titlePg` of the current section.
    sec_title_pg: bool,
    /// Document `w:evenAndOddHeaders` setting.
    even_odd: bool,
    /// Shift from physical page index to printed page number when section 0 starts on `evenPage`.
    num_offset: i32,
    hf_sec: usize,
    page_is_sec_start: bool,
    /// Active section geometry, used for measurement and current body coordinates.
    setup: PageSetup,
    /// Physical page setup from the section that started this page. A continuous
    /// section can change its body margins without relabelling prior coordinates.
    physical_setup: PageSetup,
    section_setup: PageSetup,
    columns: ColumnFlow,
    allow_columns: bool,
    /// Section-boundary adjustment for the immediately following block.
    section_before: Option<SectionBefore>,
    /// The immediately preceding section boundary opened a fresh physical page.
    section_forced_page: bool,
    /// Current section index.
    sec: usize,
    /// Style id of the previous body paragraph, for the `w:contextualSpacing` check.
    prev_style: Option<String>,
    /// Space-after of the previous paragraph, settled against the next paragraph's space-before.
    pending_after: f32,
    /// Paragraph line-box extents in the current region, in bottom-origin coordinates.
    /// Only populated for header/footer regions and text boxes.
    para_boxes: Vec<(f32, f32)>,
    track_para_boxes: bool,
    links: Links,
    anchors: Vec<(Box<str>, u32)>,
    body_shape_count: usize,
    wrap_bands: Vec<WrapBand>,
    native_inline_ids: std::collections::BTreeSet<usize>,
    body_shape_positions: Vec<(usize, usize, f32, PageSetup)>,
    last_line_top: f32,
    /// Page index of every bookmark, so a `PAGEREF` field can print the page it points at.
    page_refs: HashMap<Box<str>, PageRef>,
    /// Footnote lines per printed number: wrapped lines and their total height.
    fn_cache: HashMap<u32, Vec<FnLine>>,
    /// Footnotes anchored on the current page, in order of reference.
    fn_page: Vec<u32>,
    /// Footnote lines that did not fit on their page and continue on the next one.
    fn_carry: Vec<FnLine>,
    /// Font size of the separator slot's paragraph, in pt.
    fn_size: f32,
    /// Base distance from footnote text block top up to the separator paragraph's box bottom
    /// clearance plus baseline descent (excludes the rule's offset above its baseline).
    fn_sep_base_x: f32,
    /// Non-paginating stories use the current column and section geometry.
    measure_separator: Option<&'a MeasureSeparator<'a>>,
    printed_separators: PrintedSeparators,
    /// Continuation lines relative to the page top, paired with their final pen positions.
    en_cont_lines: Vec<(Line, f32)>,
    en_cont_rects: Vec<Rect>,
    /// Line-box height of the continuation separator block, in pt.
    en_cont_bottom: f32,
    /// Space-after of the last continuation separator paragraph, in pt.
    en_cont_after: f32,
    /// True while laying out an endnote stream's note paragraphs, so new pages carry a continuation rule.
    en_flow: bool,
    /// `pages.len()` when continuation separator was last placed; `usize::MAX` when unset.
    en_cont_pages_len: usize,
    used_endnote_cont: bool,
    /// Set when the body's last block was a forced `Block::PageBreak`; keeps the trailing blank page Word emits.
    keep_trailing_break_page: bool,
    /// True when body lines reserve full footnote height (`area`), false when they reserve `min_area`.
    fn_area_body: bool,
    /// True once the open page's footnote reservation mode has been chosen.
    fn_mode_decided: bool,
    /// True while a trial layout runs on the live context before rolling back.
    fn_trial: bool,
    /// The sequence of closed text regions (one per page for single columns).
    region_seq: usize,
    /// Trial stops its block loop once the first tested text region closes.
    trial_stop_regions: usize,
    /// Footnotes referenced in the first closed region during a trial.
    trial_region_notes: Vec<u32>,
}

impl Ctx<'_> {
    fn line_h(&self, size: f32, slot: usize) -> f32 {
        let font_lh = size * self.base_lh.get(slot).copied().unwrap_or(1.0);
        self.spaced(font_lh)
    }

    /// Line height for a natural text height, honouring the grid and the spacing rule.
    ///
    /// A multiple sits between two runs: the grid pitch scaled by the factor, and the
    /// scaled text height rounded up to whole pitches. Word takes the smaller of the two,
    /// which on a one-pitch line gives 1.5 x pitch and on a two-pitch line keeps two.
    fn spaced(&self, font_lh: f32) -> f32 {
        match self.spacing {
            Spacing::Auto => self.snap(font_lh),
            Spacing::Multiple(m) => grid_multiple_pitch(font_lh, self.setup.grid, m),
            // Exact and at-least heights override the grid, as in Word.
            Spacing::Fixed(h) => h,
            Spacing::AtLeast(h) => font_lh.max(h),
            Spacing::Ungridded(rule) => match rule {
                LineRule::Multiple(m) => font_lh * m,
                _ => font_lh,
            },
        }
    }

    /// `docGrid` rounds every auto line up to the next whole pitch; measured on Word exports,
    /// 10.5 pt YaHei in a 15.6 pt grid advances 31.2 pt (two pitches), 11 pt SimSun in 18 pt one 18.
    fn snap(&self, lh: f32) -> f32 {
        match self.setup.grid {
            Some(p) if p > 0.0 => ((lh / p - 1e-4).ceil() * p).max(p),
            _ => lh,
        }
    }

    /// Body starts at `pgMar.top` or below the active header's line-box bottom, whichever is lower on the page.
    fn recalc_top(&mut self) {
        if self.hdr_bottom.is_empty() {
            return;
        }
        let base = self.setup.height - self.setup.margin_top;
        let slots = self
            .hdr_bottom
            .get(self.sec)
            .copied()
            .unwrap_or([f32::INFINITY; 3]);
        let slot = hf_slot(
            self.sec_title_pg,
            self.even_odd,
            self.pages.is_empty(),
            self.pages.len() as i32 + 1 + self.num_offset,
        );
        self.top = base.min(slots[slot]);
    }

    /// Rebase already placed body items when an open page changes its active
    /// horizontal margin; physical positions do not change. All body x values
    /// are relative to the active section until the page is written.
    fn shift_open_x(&mut self, dx: f32) {
        if dx == 0.0 {
            return;
        }
        for line in &mut self.lines {
            for glyph in &mut line.glyphs {
                glyph.x += dx;
            }
        }
        for rect in &mut self.rects {
            rect.x += dx;
        }
        for image in &mut self.images {
            image.x += dx;
        }
        for end in &mut self.shared_ends {
            end.local.x += dx;
        }
    }

    /// Switch section and replace active geometry; only a fresh page changes
    /// the physical setup and restarts its cursor at the new text-area top.
    fn set_column_geometry(&mut self, index: usize) {
        let old = self.setup.margin_left;
        self.setup = self.section_setup;
        self.columns.index = index;
        if let Some(&(x, w)) = self.columns.widths.get(index) {
            self.setup.margin_left += x;
            self.setup.margin_right = self.setup.width - self.setup.margin_left - w;
        }
        self.shift_open_x(old - self.setup.margin_left);
        self.body_w = self.setup.body_width();
    }

    fn open_columns(&mut self, section: &Section) {
        let (columns, bad) = ColumnFlow::resolve(section);
        if bad || (!self.allow_columns && columns.active()) {
            self.stats.partial_columns += 1;
        }
        self.columns = if self.allow_columns {
            columns
        } else {
            ColumnFlow::default()
        };
        self.columns.start_y = self.y;
        self.columns.region_lines = self.lines.len();
        self.columns.region_rects = self.rects.len();
        self.columns.region_images = self.images.len();
        self.columns.first_line = self.lines.len();
        self.columns.first_rect = self.rects.len();
        self.columns.first_image = self.images.len();
        self.columns.balance_ok = true;
        self.set_column_geometry(0);
    }

    fn region_top(&self) -> f32 {
        if self.columns.active() {
            self.columns.start_y
        } else {
            self.top
        }
    }

    fn flow_empty(&self) -> bool {
        if self.columns.active() {
            self.lines.len() == self.columns.region_lines
        } else {
            self.lines.is_empty()
        }
    }

    fn region_has_items(&self) -> bool {
        if self.columns.active() {
            self.lines.len() > self.columns.region_lines
                || self.rects.len() > self.columns.region_rects
                || self.images.len() > self.columns.region_images
        } else {
            !self.lines.is_empty() || !self.rects.is_empty()
        }
    }

    /// Automatic overflow or an explicit column break advances within the
    /// current physical page before opening the following physical page.
    fn advance_column(&mut self) {
        self.finish_shared_ends();
        self.set_column_geometry(self.columns.index + 1);
        self.y = self.columns.start_y;
        self.columns.region_lines = self.lines.len();
        self.columns.region_rects = self.rects.len();
        self.columns.region_images = self.images.len();
        self.pending_after = 0.0;
        self.prev_style = None;
        self.fn_area_body = true;
        self.fn_mode_decided = false;
    }

    fn close_note_region(&mut self) {
        if self.fn_trial && self.region_seq + 1 == self.trial_stop_regions {
            self.trial_region_notes = self.fn_page.clone();
        }
        self.flush_notes();
        self.region_seq += 1;
    }

    fn end_region(&mut self) {
        if self.columns.index + 1 < self.columns.widths.len() {
            self.close_note_region();
            self.advance_column();
        } else {
            self.end_page();
        }
    }

    fn enter_section(&mut self, s: &Section, idx: usize, fresh: bool) {
        let page = &s.page;
        let page_has_body =
            !self.lines.is_empty() || !self.rects.is_empty() || !self.images.is_empty();
        if fresh || !page_has_body {
            self.hf_sec = idx;
            self.page_is_sec_start = true;
            self.physical_setup = *page;
        } else {
            self.shift_open_x(self.setup.margin_left - page.margin_left);
        }
        self.setup = *page;
        self.section_setup = *page;
        self.body_w = page.body_width();
        if fresh || !page_has_body {
            self.bottom = page.margin_bottom;
        }
        self.sec = idx;
        self.sec_title_pg = s.title_pg;
        if fresh || !page_has_body {
            self.recalc_top();
        }
        if fresh {
            self.y = self.top;
            self.pending_after = 0.0;
            self.fn_area_body = true;
            self.fn_mode_decided = false;
        }
        self.open_columns(s);
    }

    fn end_page(&mut self) {
        self.end_page_inner(false);
    }

    /// Close the current (empty) page as a parity filler page that receives neither header nor footer.
    fn end_blank_page(&mut self) {
        self.end_page_inner(true);
    }

    /// The same-page winner appears from both adjacent rows. If a page
    /// contains only one end (a row/page break), the two borders no longer
    /// compete and the declaring cell paints its local rule.
    fn finish_shared_ends(&mut self) {
        if self.shared_ends.is_empty() {
            return;
        }
        let q = |v: f32| (v * 100.0).round() as i64;
        let key = |r: &Rect| (q(r.x), q(r.y), q(r.w), q(r.lw));
        let mut sides = HashMap::new();
        for e in &self.shared_ends {
            if let Some(r) = self.rects.get(e.index) {
                *sides.entry(key(r)).or_insert(0u8) |= if e.top { 1 } else { 2 };
            }
        }
        for e in self.shared_ends.drain(..) {
            if let Some(r) = self.rects.get_mut(e.index) {
                if sides.get(&key(r)).copied().unwrap_or(0) != 3 {
                    *r = e.local;
                }
            }
        }
        self.rects
            .retain(|r| r.lw > 0.0 || r.fill.is_some() || r.pattern.is_some());
    }

    fn end_page_inner(&mut self, no_hf: bool) {
        self.close_note_region();
        self.finish_page_after_notes(no_hf);
    }

    /// Word's explicit inline page break after a split footnote enters the
    /// continuation column on the current page before opening a fresh page.
    /// Other forced page-break mechanisms retain their separate behaviour.
    fn explicit_page_break(&mut self) {
        if self.columns.active()
            && self.columns.index + 1 < self.columns.widths.len()
            && !self.fn_cache.is_empty()
        {
            self.close_note_region();
            if !self.fn_carry.is_empty() {
                self.advance_column();
                return;
            }
            self.finish_page_after_notes(false);
        } else {
            self.end_page();
        }
    }

    fn finish_page_after_notes(&mut self, no_hf: bool) {
        // A forced physical page break can skip columns in which Word might
        // continue a long footnote. Retain the note but diagnose this mixed case.
        if self.columns.active()
            && self.columns.index + 1 < self.columns.widths.len()
            && !self.fn_carry.is_empty()
        {
            self.stats.partial_columns += 1;
        }
        self.finish_shared_ends();
        self.store_open_page(no_hf);
        self.physical_setup = self.section_setup;
        self.set_column_geometry(0);
        self.bottom = self.setup.margin_bottom;
        self.hf_sec = self.sec;
        self.page_is_sec_start = false;
        self.recalc_top();
        self.y = self.top;
        self.columns.start_y = self.top;
        self.columns.placed.clear();
        self.columns.region_lines = 0;
        self.columns.region_rects = 0;
        self.columns.region_images = 0;
        self.columns.first_line = 0;
        self.columns.first_rect = 0;
        self.columns.first_image = 0;
        self.columns.balance_ok = true;
        self.pending_after = 0.0;
        self.fn_area_body = true;
        self.fn_mode_decided = false;
        if self.en_flow {
            self.place_cont_sep();
        }
    }

    /// Column separators span the section (full page, or the balanced
    /// portion of a page when a continuous section follows).
    fn column_rules(&mut self, bottom: f32) {
        if self.columns.separator && self.columns.active() {
            let offset = self.section_setup.margin_left - self.setup.margin_left;
            let count = if self.fn_cache.is_empty() {
                self.columns.widths.len().saturating_sub(1)
            } else {
                self.columns.index
            };
            for pair in self.columns.widths.windows(2).take(count) {
                let x = (pair[0].0 + pair[0].1 + pair[1].0) / 2.0 + offset;
                self.rects.push(Rect {
                    x,
                    y: bottom,
                    w: 0.0,
                    h: (self.columns.start_y - bottom).max(0.0),
                    lw: 0.75,
                    fill: None,
                    pattern: None,
                    paragraph_band: false,
                    border_paint: None,
                });
            }
        }
    }

    /// Balance the final physical page of a continuous equal-width section.
    /// Paragraph lines and validated whole simple table rows form indivisible
    /// units. All placed lines/rects must belong exactly to one recorded unit.
    fn balance_columns(&mut self) -> bool {
        let lines = &self.columns.placed;
        if !self.columns.balance_ok
            || self.columns.unequal()
            || lines.is_empty()
            || self.images.len() != self.columns.first_image
        {
            return false;
        }
        let mut line_end = self.columns.first_line;
        let mut rect_end = self.columns.first_rect;
        for u in lines {
            if u.index != line_end
                || u.rect_index != rect_end
                || !u.height.is_finite()
                || u.height <= 0.0
                || (u.row
                    && (!u.row_gap.is_finite()
                        || u.row_gap < 0.0
                        || !u.row_start.is_finite()
                        || u.row_start < 0.0))
                || (!u.row
                    && u.meta
                        .is_none_or(|m| !m.gap_before.is_finite() || m.gap_before < 0.0))
            {
                return false;
            }
            line_end += u.line_count;
            rect_end += u.rect_count;
        }
        if line_end != self.lines.len() || rect_end != self.rects.len() {
            return false;
        }

        let n = self.columns.widths.len();
        let first_gap = (self.columns.start_y - lines[0].top).max(0.0);
        // Word's table balancing heuristic is not always a pure minimax:
        // three or more columns, and varied row heights combined with extra
        // paragraph spacing, can choose different legal row cut points.
        // Keep the safe whole-row approximation but report those combinations.
        let mut row_height: Option<f32> = None;
        let varying_rows = lines.iter().filter(|u| u.row).any(|u| match row_height {
            Some(h) => (u.height - h).abs() > 0.05,
            None => {
                row_height = Some(u.height);
                false
            }
        });
        let extra_gap = first_gap > lines[0].row_start + 0.05
            || lines.iter().any(|u| {
                u.meta.is_some_and(|m| m.gap_before > 0.05)
                    || (u.row && u.row_gap > u.row_start + 0.05)
            });
        let approximate_rows = row_height.is_some() && (n != 2 || (varying_rows && extra_gap));
        let gap = |i: usize| lines[i].meta.map_or(lines[i].row_gap, |m| m.gap_before);
        let start_gap = |i: usize| {
            if i == 0 {
                first_gap
            } else {
                lines[i].row_start
            }
        };

        // Prefix sums include logical space-before. At a new column top the
        // inter-paragraph gap is suppressed, but a continued table row still
        // reserves the exterior top stroke, just as table new_page does.
        let mut prefix = Vec::with_capacity(lines.len() + 1);
        prefix.push(0.0);
        for (i, line) in lines.iter().enumerate() {
            prefix.push(prefix.last().copied().unwrap() + line.height + gap(i));
        }
        let height =
            |start: usize, end: usize| prefix[end] - prefix[start] - gap(start) + start_gap(start);
        let can_cut = |start: usize, end: usize| {
            if end == lines.len() {
                return true;
            }
            let Some(left) = lines[end - 1].meta else {
                // A unit is an entire eligible row, never a cell fragment.
                return true;
            };
            let Some(right) = lines[end].meta else {
                return !left.keep_next;
            };
            if left.paragraph != right.paragraph {
                return !left.keep_next;
            }
            if left.keep_lines {
                return false;
            }
            if left.widow && left.total >= 2 {
                let fragment_start = lines[start]
                    .meta
                    .filter(|m| m.paragraph == left.paragraph)
                    .map_or(0, |m| m.line);
                let first_count = left.line.saturating_sub(fragment_start) + 1;
                let remaining = left.total.saturating_sub(left.line + 1);
                return first_count >= 2 && remaining >= 2;
            }
            true
        };
        let place = |cap: f32| -> Option<Vec<(usize, usize)>> {
            let mut start = 0;
            let mut regions = Vec::with_capacity(n);
            while start < lines.len() && regions.len() < n {
                let mut cut = start;
                for end in start + 1..=lines.len() {
                    if height(start, end) > cap + 0.001 {
                        break;
                    }
                    if can_cut(start, end) {
                        cut = end;
                    }
                }
                if cut == start {
                    return None;
                }
                regions.push((start, cut));
                start = cut;
            }
            (start == lines.len()).then_some(regions)
        };
        let mut lo = lines.iter().map(|line| line.height).fold(0.0f32, f32::max);
        let mut hi = height(0, lines.len()).max(lo);
        for _ in 0..24 {
            let mid = (lo + hi) / 2.0;
            if place(mid).is_some() {
                hi = mid;
            } else {
                lo = mid;
            }
        }
        let Some(regions) = place(hi) else {
            return false;
        };
        let deepest = regions
            .iter()
            .map(|&(a, b)| height(a, b))
            .fold(0.0f32, f32::max);
        if self.columns.start_y - deepest < self.bottom - 0.05 {
            return false;
        }
        for (column, (start, end)) in regions.into_iter().enumerate() {
            let mut depth = start_gap(start);
            for (i, line) in lines.iter().enumerate().take(end).skip(start) {
                if i != start {
                    depth += gap(i);
                }
                let dx = self.columns.widths[column].0 - self.columns.widths[line.column].0;
                let dy = self.columns.start_y - depth - line.top;
                for item in &mut self.lines[line.index..line.index + line.line_count] {
                    for g in &mut item.glyphs {
                        g.x += dx;
                    }
                    item.baseline += dy;
                }
                for rect in &mut self.rects[line.rect_index..line.rect_index + line.rect_count] {
                    rect.x += dx;
                    rect.y += dy;
                }
                // Same uniform rules continue to compete after geometry moves;
                // preserve the local alternatives for the still-open column.
                if line.rect_count > 0 {
                    let a = self
                        .shared_ends
                        .partition_point(|e| e.index < line.rect_index);
                    let b = self
                        .shared_ends
                        .partition_point(|e| e.index < line.rect_index + line.rect_count);
                    for shared in &mut self.shared_ends[a..b] {
                        shared.local.x += dx;
                        shared.local.y += dy;
                    }
                }
                depth += line.height;
            }
        }
        if approximate_rows {
            self.stats.partial_columns += 1;
        }
        self.y = self.columns.start_y - deepest;
        self.column_rules(self.y);
        true
    }

    fn store_open_page(&mut self, no_hf: bool) {
        if !no_hf {
            self.column_rules(self.bottom);
        }
        self.shift_open_x(self.setup.margin_left - self.physical_setup.margin_left);
        self.pages.push(Page {
            lines: std::mem::take(&mut self.lines),
            rects: std::mem::take(&mut self.rects),
            images: std::mem::take(&mut self.images),
            marks: Vec::new(),
            graphics: Vec::new(),
            shape_layers: Vec::new(),
            setup: self.physical_setup,
            sec: self.hf_sec,
            first_of_sec: self.page_is_sec_start,
            no_hf,
            page_num: self.pages.len() as i32 + 1 + self.num_offset,
        });
        self.stats.pages += 1;
    }

    /// True when the open page holds nothing but continuation separator lines.
    fn only_cont_sep_on_page(&self) -> bool {
        self.pages.len() == self.en_cont_pages_len && self.lines.len() <= self.en_cont_lines.len()
    }

    /// Place the continuation separator at the top of an endnote continuation page and draw its rule
    /// from the end of the last separator line to the right margin (same baseline offset as leading rule).
    fn place_cont_sep(&mut self) {
        self.en_cont_pages_len = self.pages.len();
        if self.en_cont_lines.is_empty() && self.en_cont_rects.is_empty() {
            return;
        }
        self.used_endnote_cont = true;
        for mut rect in self.en_cont_rects.iter().cloned() {
            rect.y += self.top;
            self.rects.push(rect);
        }
        for (line, _) in &self.en_cont_lines {
            self.stats.glyphs += without_tabs(&line.glyphs).count();
            let mut placed = line.clone();
            placed.baseline += self.top;
            self.lines.push(placed);
            self.stats.lines += 1;
        }
        // Cursor advances past space-after directly: a continuation fragment on this page never
        // passes the paragraph-level `pending_after` deduction.
        self.y = self.top - self.en_cont_bottom - self.en_cont_after;
        self.pending_after = 0.0;
        self.prev_style = None;
        if let Some((line, end_x)) = self.en_cont_lines.last() {
            let base = self.top + line.baseline;
            let x = end_x.clamp(0.0, self.body_w);
            let w = (self.body_w - x).max(0.0);
            self.rects.push(Rect {
                x,
                y: base + 2.4 - 0.36,
                w,
                h: 0.72,
                lw: 0.0,
                fill: Some(0),
                pattern: None,
                paragraph_band: false,
                border_paint: None,
            });
        }
    }

    fn separator(&self, continued: bool) -> Option<Rc<MeasuredSeparator>> {
        let page = self.pages.len() as i32 + 1 + self.num_offset;
        self.measure_separator?(usize::from(continued), self.setup, page, self.sec)
    }

    /// Height of the separator slot above the footnote text.
    fn fn_sep_h(&self) -> f32 {
        self.separator(!self.fn_carry.is_empty())
            .map_or(self.fn_size * 1.15, |s| -s.region.end_y)
    }

    /// Distance from footnote text block top (`note_top`, y-up) up to the separator rule center.
    fn fn_sep_offset_x(&self) -> f32 {
        // Separator rule sits about 1.75 pt above the separator paragraph's baseline-descent box.
        self.fn_sep_base_x + 1.75
    }

    /// Height the footnote area takes on the current page, counting `extra` notes that the line
    /// about to be placed would bring. Zero when the page has no notes.
    fn fn_area(&self, extra: &[u32]) -> f32 {
        let new_notes = self
            .fn_page
            .iter()
            .copied()
            .chain(extra.iter().copied().filter(|n| !self.fn_page.contains(n)))
            .flat_map(|n| self.fn_cache.get(&n).into_iter().flatten());
        let (h, tail) = note_block(self.fn_carry.iter().chain(new_notes));
        if h > 0.0 {
            h + tail + self.fn_sep_h()
        } else {
            0.0
        }
    }

    /// Lowest y body text may reach on the current page: the bottom margin plus the footnote area.
    fn limit(&self) -> f32 {
        self.bottom + self.fn_area(&[])
    }

    /// Separator rule: centered at `fn_sep_offset_x()` above the footnote text top,
    /// flush with the text-area left edge.
    fn place_fn_sep(&mut self, note_top: f32, width: f32, continued: bool) {
        let index = usize::from(continued);
        self.printed_separators.usage[index].used = true;
        if let Some(layout) = self.separator(continued) {
            let s = &layout.region;
            let shift = note_top - s.end_y;
            self.printed_separators.usage[index].partial |= layout.partial;
            self.stats.tables += s.stats.tables;
            self.stats.skipped_tables += s.stats.skipped_tables;
            self.stats.skipped_images += s.stats.skipped_images;
            self.stats.lines += s.lines.len();
            self.stats.glyphs += s.stats.glyphs;
            self.stats.images += s.images.len();
            self.lines.extend(s.lines.iter().cloned().map(|mut l| {
                l.baseline += shift;
                l
            }));
            self.images.extend(s.images.iter().cloned().map(|mut i| {
                i.y += shift;
                i
            }));
            self.rects.extend(s.rects.iter().cloned().map(|mut r| {
                r.y += shift;
                r
            }));
            if layout.has_shapes && !self.fn_trial {
                self.printed_separators.anchors.push(SeparatorAnchors {
                    index,
                    page: self.pages.len(),
                    layout,
                    top: self.setup.height - shift,
                });
            }
            return;
        }
        let s = self.fn_size;
        let t = (s * 0.05).max(0.4);
        let cy = note_top + self.fn_sep_offset_x();
        self.rects.push(Rect {
            x: 0.0,
            y: cy - t / 2.0,
            w: width,
            h: t,
            lw: 0.0,
            fill: Some(0),
            pattern: None,
            paragraph_band: false,
            border_paint: None,
        });
    }

    /// Footnote reservation for baseline/min-area placement and table rows.
    fn body_line_fits(&self, y: f32, edge: f32, area: f32, min_area: f32) -> bool {
        let room = y - edge - self.bottom;
        room >= area.min(min_area) - 0.01
    }

    /// Footnote reservation for body text lines. Under full-area mode the separator rule sits
    /// above the reserved footnote block, and a body line's baseline must stay at least `t_sep`
    /// above that separator. When the line opens new notes, the reservation can fall back to
    /// keeping earlier notes whole and the minimum note prefix.
    fn body_text_fits(&self, y: f32, edge: f32, base_off: f32, fit: NoteFit) -> bool {
        if !self.fn_area_body || self.en_flow {
            return self.body_line_fits(y, edge, fit.area, fit.min_area);
        }
        if fit.area <= 0.01 {
            return y - edge - self.bottom >= -0.01;
        }
        let req_h = if fit.has_new {
            fit.area.min(fit.area_old.max(fit.min_area))
        } else {
            fit.area
        };
        // Only a bare rule uses the calibrated baseline clearance. Custom
        // separators reserve the complete formatted region and its space-after.
        if self.separator(!self.fn_carry.is_empty()).is_some() {
            return y - edge - self.bottom >= req_h - 0.01;
        }
        let lines_req = (req_h - self.fn_sep_h()).max(0.0);
        // Minimum vertical clearance from a body baseline to the separator rule center (pt).
        const SEP_CLEARANCE: f32 = 10.4;
        let room_base = y - base_off - self.bottom;
        room_base >= lines_req + self.fn_sep_offset_x() + SEP_CLEARANCE - 0.01
    }

    /// Minimum footnote area on a page whose notes still need lines: footnotes are laid out in
    /// reference order and cut from the end, keeping at least one line per referenced note on
    /// this page and carrying the remaining lines over. Zero when the page holds no notes.
    fn fn_min_area(&self, extra: &[u32]) -> f32 {
        let mut order: Vec<u32> = self.fn_page.clone();
        for n in extra {
            if !order.contains(n) {
                order.push(*n);
            }
        }
        if order.is_empty() {
            if self.fn_carry.is_empty() {
                return 0.0;
            }
            let (h, tail) = note_block(self.fn_carry.iter());
            return h + tail + self.fn_sep_h();
        }
        let rest = order[..order.len() - 1]
            .iter()
            .flat_map(|n| self.fn_cache.get(n).into_iter().flatten());
        let last_first = self
            .fn_cache
            .get(&order[order.len() - 1])
            .and_then(|cached| cached.first())
            .into_iter();
        let (h, tail) = note_block(self.fn_carry.iter().chain(rest).chain(last_first));
        h + tail + self.fn_sep_h()
    }

    /// Move the page's footnotes into the page: the block is bottom-aligned to the bottom margin.
    /// An overflowing block starts below the body already placed, or at the top on a continuation-only page.
    fn flush_notes(&mut self) {
        if self.fn_page.is_empty() && self.fn_carry.is_empty() {
            return;
        }
        let continued = !self.fn_carry.is_empty();
        let sep_h = self.fn_sep_h();
        let custom = self.separator(continued).is_some();
        if self.fn_carry.first().is_some_and(|line| {
            (line.avail + line.left + line.shade_right - self.body_w).abs() > 0.05
        }) {
            // A line already split in another section retains its old wrap.
            self.stats.partial_columns += 1;
        }
        let mut all: Vec<FnLine> = std::mem::take(&mut self.fn_carry);
        for n in std::mem::take(&mut self.fn_page) {
            if let Some(lines) = self.fn_cache.get(&n) {
                all.extend(lines.iter().cloned());
            }
        }
        if all.is_empty() {
            return;
        }
        stitch_note_gaps(&mut all);
        let mut lines_h: f32 = all.iter().map(|l| l.lh + l.gap).sum::<f32>()
            + all.last().map(|l| l.trail).unwrap_or(0.0);
        let has_body = if self.columns.active() {
            self.region_has_items()
        } else {
            !self.lines.is_empty() || !self.rects.is_empty() || !self.images.is_empty()
        };
        let overflow = sep_h + lines_h > self.y - self.bottom + 0.01;
        let mut take = all.len();
        if overflow {
            let body_end = if has_body { self.y } else { self.region_top() };
            let mut available = body_end - sep_h;
            lines_h = 0.0;
            take = 0;
            for line in &all {
                let need = line.gap + line.lh;
                // The final line fits by its natural edge, just as in the body.
                // Preserve the calibrated rule-only fit for standard separators.
                let edge = if custom { line.gap + line.edge } else { need };
                if take > 0 && available - edge < self.bottom - 0.01 {
                    break;
                }
                available -= need;
                lines_h += need;
                take += 1;
            }
        }
        if overflow && take > 1 && take < all.len() {
            let para = all[take - 1].para;
            let remaining = all[take..].iter().take_while(|l| l.para == para).count();
            if all[take - 1].widow && all[take].para == para && remaining == 1 {
                lines_h -= all[take - 1].lh + all[take - 1].gap;
                take -= 1;
            }
        }
        if overflow {
            let last = &all[take - 1];
            lines_h += if custom {
                // Word retains space-after at a paragraph boundary even if
                // the same footnote continues in the next text region.
                last.paragraph_after
            } else {
                last.trail
            };
        }
        if custom {
            let last = &all[take - 1];
            let room = self.y - self.bottom - sep_h;
            let text_h = lines_h - last.paragraph_after - (last.lh - last.edge).max(0.0);
            if text_h > room + 0.05 {
                // Word still bottom-aligns the note if even the separator and
                // one line exceed the page. Keep its full trailing gap, emit
                // every line once and report unavoidable overlap or clipping.
                self.printed_separators.usage[usize::from(continued)].partial |=
                    has_body || self.bottom + sep_h + lines_h > self.setup.height + 0.05;
            } else if has_body {
                lines_h = lines_h.min(room.max(text_h));
            }
        }
        // Word bottom-aligns the lines that fit, including the partial block of a split note.
        let mut y = self.bottom + lines_h;
        let sep_w = if continued {
            self.body_w
        } else {
            NOTE_SEP_WIDTH
        };
        self.place_fn_sep(
            y,
            if self.columns.active() {
                sep_w.min(self.body_w)
            } else {
                sep_w
            },
            continued,
        );
        let mut i = 0;
        let mut previous_shade: Option<(usize, f32, f32, f32)> = None;
        while i < take {
            let l = &all[i];
            y -= l.gap;
            let mut glyphs = l.raw.glyphs.clone();
            let right = glyphs
                .last()
                .map(|g| g.x + g.adv)
                .into_iter()
                .chain(l.raw.images.last().map(|m| m.0 + m.1))
                .fold(0.0f32, f32::max);
            // Raw width includes unpainted trailing tabs. Both this width and
            // the footnote's available measure already exclude its left indent.
            let width = right.max(l.raw.width);
            let shift = self.align_shift(width, l.avail, l.align) + l.left;
            if shift != 0.0 {
                for g in glyphs.iter_mut() {
                    g.x += shift;
                }
            }
            let baseline = y - l.ascent - l.extra;
            if let Some(color) = l.shade {
                let x = l.left - 1.5;
                let w = self.body_w - l.left - l.shade_right + 3.0;
                let mut shade_top = y - l.shade_top_trim;
                if let Some((idx, prev_x, prev_w, after)) = previous_shade {
                    // On one footnote, adjacent same-width shaded paragraphs
                    // split the resolved max(before,after) gap at the previous
                    // paragraph's after spacing. A different-width or unshaded
                    // paragraph leaves whitespace, as does a note boundary.
                    if !l.note_start && (x - prev_x).abs() < 0.05 && (w - prev_w).abs() < 0.05 {
                        if let Some(prev) = self.rects.get_mut(idx) {
                            let gap = (prev.y - y).max(0.0);
                            let prev_part = gap.min(after.max(0.0));
                            prev.y -= prev_part;
                            prev.h += prev_part;
                            shade_top = y + gap - prev_part;
                        }
                    }
                }
                let idx = self.rects.len();
                self.paragraph_band(color, x, w, shade_top, y - l.lh, None);
                previous_shade = (self.rects.len() > idx).then_some((idx, x, w, l.paragraph_after));
            } else {
                previous_shade = None;
            }
            self.stats.lines += 1;
            self.stats.glyphs += without_tabs(&glyphs).count();
            self.lines.push(Line {
                baseline,
                size: l.raw.size,
                glyphs,
                box_offsets: Some([l.ascent + l.extra, l.ascent + l.extra - l.lh]),
                background_height: l.edge.min(l.lh),
            });
            y -= l.lh;
            i += 1;
        }
        if i < all.len() {
            self.fn_carry = all[i..].to_vec();
        }
    }

    fn align_shift(&self, width: f32, avail: f32, align: Align) -> f32 {
        match align {
            Align::Center => (avail - width) / 2.0,
            Align::Right => avail - width,
            _ => 0.0,
        }
    }

    /// Envelope `(font_lh, up, down)` of a `w:position` line relative to its unshifted normal
    /// baseline, or `None` when no glyph carries `w:position`. Drawn baselines sit at
    /// `baseline + g.rise`, so each positioned glyph's half-leading font box shifts by its
    /// visual rise `g.rise` there while plain font boxes stay centered on `baseline`.
    fn pos_envelope(&self, glyphs: &[Glyph]) -> Option<(f32, f32, f32)> {
        if !glyphs.iter().any(|g| {
            g.dec & MATH_EXTENT != 0
                || (!g.ch.is_whitespace()
                    && g.dec & (MATH_RULE | MATH_GLYPH) == 0
                    && g.pos_rise != 0.0)
        }) {
            return None;
        }
        let mut font_lh = 0.0f32;
        let mut up = 0.0f32;
        let mut down = 0.0f32;
        for g in glyphs {
            if g.dec & MATH_EXTENT != 0 {
                font_lh = font_lh.max(g.size * 1.15);
                up = up.max(g.rise + g.size * 0.11);
                down = down.max(g.pos_rise + g.size * 0.11);
                continue;
            }
            if g.ch.is_whitespace() || g.dec & (MATH_RULE | MATH_GLYPH) != 0 {
                continue;
            }
            let s = g.slot as usize;
            let rlh = g.size * self.base_lh.get(s).copied().unwrap_or(1.0);
            let rasc = g.size * self.ascent.get(s).copied().unwrap_or(0.75);
            let rdesc = g.size * self.descent.get(s).copied().unwrap_or(0.2);
            let hl = (rlh - rasc - rdesc).max(0.0) * 0.5;
            let a0 = rasc + hl;
            let d0 = (rlh - a0).max(0.0);
            font_lh = font_lh.max(rlh);
            up = up.max(a0);
            down = down.max(d0);
            if g.pos_rise != 0.0 {
                up = up.max(a0 + g.rise);
                down = down.max(d0 - g.rise);
            }
        }
        Some((font_lh, up, down))
    }

    /// Line box of one wrapped line: height, ascent, the half-leading above the baseline,
    /// and the height of the text alone.
    fn line_box(&self, line: &RawLine, size: f32, img_h: f32) -> LineBox {
        self.line_box_slot(line, size, img_h, line.slot_hint)
    }

    fn line_box_slot(&self, line: &RawLine, size: f32, img_h: f32, slot_hint: usize) -> LineBox {
        // One line box per line, sized by the tallest font it holds: a Latin-only line is
        // shorter than a CJK line even inside the same paragraph.
        // Fixed (exact) spacing overrides `w:position` on the line box, keeping plain baselines put.
        let mut font_lh = 0.0f32;
        let mut ascent = 0.0f32;
        let mut descent = 0.0f32;
        // Word sizes a line box from non-whitespace runs: a space in a larger font does not
        // stretch the line height or push the baseline off the surrounding text.
        for g in line
            .glyphs
            .iter()
            .filter(|g| !g.ch.is_whitespace() && g.dec & (MATH_RULE | MATH_EXTENT) == 0)
        {
            let s = g.slot as usize;
            font_lh = font_lh.max(g.size * self.base_lh.get(s).copied().unwrap_or(1.0));
            ascent = ascent.max(g.size * self.ascent.get(s).copied().unwrap_or(0.75));
            descent = descent.max(g.size * self.descent.get(s).copied().unwrap_or(0.2));
        }
        let fallback_slot = slot_hint;
        if font_lh <= 0.0 {
            let (fsz, fslot) = if let Some(first) = without_tabs(&line.glyphs).next() {
                (self.para_pt, first.slot as usize)
            } else {
                (size, fallback_slot)
            };
            font_lh = fsz * self.base_lh.get(fslot).copied().unwrap_or(1.0);
            ascent = fsz * self.ascent.get(fslot).copied().unwrap_or(0.75);
            descent = fsz * self.descent.get(fslot).copied().unwrap_or(0.2);
        }
        let on_grid = self.setup.grid.is_some() && !matches!(self.spacing, Spacing::Ungridded(_));
        let pos_env = if img_h > 0.0 || matches!(self.spacing, Spacing::Fixed(_)) {
            None
        } else {
            self.pos_envelope(&line.glyphs)
        };
        if let Some((flh, up, down)) = pos_env {
            font_lh = flh;
            let base_lh_sp = self.spaced(font_lh);
            if on_grid {
                let lh = base_lh_sp.max(self.snap(up + down));
                let extra = (lh - up - down).max(0.0) * 0.5;
                return LineBox {
                    lh,
                    ascent: up,
                    extra,
                    edge: up + extra + down,
                };
            }
            let (lh, extra, edge) = match self.spacing {
                Spacing::AtLeast(_) => {
                    let lh = base_lh_sp.max(up + down);
                    (lh, 0.0, lh)
                }
                _ => {
                    let lh = base_lh_sp + (up + down - font_lh).max(0.0);
                    let extra = (font_lh - up - down).max(0.0) * 0.5;
                    (lh, extra, up + extra + down)
                }
            };
            return LineBox {
                lh,
                ascent: up,
                extra,
                edge,
            };
        }
        // Exact line boxes keep fixed pitch, never snap to docGrid, and place the plain baseline
        // at 80% of the box height regardless of font metrics or w:snapToGrid.
        if img_h <= 0.0 {
            if let Spacing::Fixed(h) = self.spacing {
                return LineBox {
                    lh: h,
                    ascent: h * 0.8,
                    extra: 0.0,
                    edge: h,
                };
            }
        }
        let lh = self.spaced(font_lh);
        // Native inline objects occupy a baseline-aligned visual box while retaining
        // the font descent and natural leading. Do not change legacy image spacing.
        if img_h > 0.0
            && !on_grid
            && matches!(
                self.spacing,
                Spacing::Auto | Spacing::Multiple(_) | Spacing::Ungridded(_)
            )
            && line
                .images
                .iter()
                .any(|i| self.native_inline_ids.contains(&i.3))
        {
            let lead = (font_lh - ascent - descent).max(0.0) * 0.5;
            let up = ascent.max(img_h);
            let spacing_extra = (lh - font_lh).max(0.0);
            let natural = up + descent + 2.0 * lead;
            let extra = lead + spacing_extra * 0.5;
            let lh = (natural + spacing_extra).max(lh);
            return LineBox {
                lh,
                ascent: up,
                extra,
                edge: lh,
            };
        }
        // A raster image sits on the same baseline as the surrounding text.
        // Word adds multiple spacing to the font pitch, not to the image.
        if img_h > 0.0
            && !on_grid
            && matches!(
                self.spacing,
                Spacing::Auto | Spacing::Multiple(_) | Spacing::Ungridded(_)
            )
        {
            let up = img_h.max(ascent + (font_lh - ascent - descent).max(0.) * 0.5);
            let tail = if without_tabs(&line.glyphs).next().is_some() {
                (font_lh - ascent - (font_lh - ascent - descent).max(0.) * 0.5).max(0.)
            } else {
                0.
            };
            let edge = (up + tail).max(font_lh);
            let delta = lh - font_lh;
            return LineBox {
                lh: (edge + delta).max(0.05),
                ascent: (up + delta.min(0.)).max(0.),
                extra: 0.,
                edge,
            };
        }
        // Image lines grow to the image height: neither grid snapping nor fixed spacing may squeeze them to one text line.
        let lh = if img_h > 0.0 {
            lh.max(ascent.max(img_h) + size * 0.2)
        } else {
            lh
        };
        // Font half-leading centers the em box inside the natural line height; extra multiple spacing hangs below it.
        // Image lines take no leading gap.
        let extra = if img_h > 0.0 {
            0.0
        } else if on_grid {
            (lh - ascent - descent).max(0.0) * 0.5
        } else {
            (font_lh - ascent - descent).max(0.0) * 0.5
        };
        // Word breaks a page on the text the line actually occupies, not on its spacing:
        // the leading added by multiple spacing hangs into the bottom margin.
        let edge = if img_h > 0.0 {
            lh
        } else {
            match self.spacing {
                Spacing::Fixed(h) => h,
                Spacing::AtLeast(_) => lh,
                _ => font_lh,
            }
        };
        LineBox {
            lh,
            ascent: ascent.max(img_h),
            extra,
            edge,
        }
    }

    /// Lines of `lines` that still fit on the current page, counted without placing them.
    /// A line always starts a page when none is open, so an empty page holds at least one.
    fn count_fit(&self, lines: &[RawLine]) -> usize {
        self.count_fit_from(self.y, lines, self.pages.len())
    }

    /// Same count starting from cursor `y0`, used to test whether a block fits on an empty page.
    fn count_fit_from(&self, y0: f32, lines: &[RawLine], page: usize) -> usize {
        let mut y = y0;
        let mut n = 0;
        let mut brought: Vec<u32> = Vec::new();
        for l in lines {
            let b = self.line_box(l, l.size, l.img_h);
            y = avoid_wrap_bands(&self.wrap_bands, page, y, b.edge);
            let mut new_here: Vec<u32> = Vec::new();
            for g in &l.glyphs {
                if g.note != NO_NOTE {
                    let num = g.note as u32;
                    if !self.fn_page.contains(&num)
                        && !brought.contains(&num)
                        && !new_here.contains(&num)
                    {
                        new_here.push(num);
                    }
                }
            }
            let area_old = self.fn_area(&brought);
            let has_new = !new_here.is_empty();
            brought.extend(new_here.iter().copied());
            let area = self.fn_area(&brought);
            let min_area = self.fn_min_area(&brought);
            if !self.body_text_fits(
                y,
                b.edge,
                b.ascent + b.extra,
                NoteFit {
                    area,
                    min_area,
                    area_old,
                    has_new,
                },
            ) {
                break;
            }
            y -= b.lh;
            n += 1;
        }
        n
    }

    /// Paint a paragraph-width band. The previous shaded line extends into
    /// interparagraph spacing when the horizontal bounds match.
    fn paragraph_band(
        &mut self,
        color: ParagraphShade,
        x: f32,
        w: f32,
        top: f32,
        bottom: f32,
        previous_bottom: Option<f32>,
    ) {
        if let Some(prev_bottom) = previous_bottom {
            if let Some(prev) = self.rects.last_mut() {
                if prev.paragraph_band
                    && (prev.fill.is_some() || prev.pattern.is_some())
                    && prev.lw == 0.0
                    && (prev.x - x).abs() < 0.05
                    && (prev.w - w).abs() < 0.05
                    && (prev.y - prev_bottom).abs() < 0.05
                    && prev.y > top
                {
                    prev.h += prev.y - top;
                    prev.y = top;
                }
            }
        }
        if w > 0.0 && top > bottom {
            self.rects.push(Rect {
                x,
                y: bottom,
                w,
                h: top - bottom,
                lw: 0.0,
                fill: color.rgb(),
                pattern: color.pattern(),
                border_paint: None,
                paragraph_band: true,
            });
        }
    }

    fn shade_body_line(&mut self, p: &crate::model::Paragraph) {
        let Some(color) = p.shade.filter(ParagraphShade::is_paint) else {
            return;
        };
        let Some(last) = self.lines.last() else {
            return;
        };
        let Some([top, bottom]) = last.box_offsets else {
            return;
        };
        let prev = self
            .lines
            .iter()
            .rev()
            .nth(1)
            .and_then(|l| l.box_offsets.map(|b| l.baseline + b[1]));
        let top = last.baseline + top;
        let bottom = last.baseline + bottom;
        self.paragraph_band(
            color,
            p.left_indent - 1.5,
            self.body_w - p.left_indent - p.right_indent + 3.0,
            top,
            bottom,
            prev,
        );
        if self.columns.active() {
            self.columns.balance_ok = false;
        }
    }

    /// Inline images take the baseline as `y`, aligning their bottom edge with the text.
    #[allow(clippy::too_many_arguments)]
    fn push_line(
        &mut self,
        mut glyphs: Vec<Glyph>,
        images: Vec<(f32, f32, f32, usize)>,
        img_h: f32,
        size: f32,
        align: Align,
        avail: f32,
        left: f32,
        slot_hint: usize,
        tab_width: f32,
    ) {
        let probe = RawLine {
            glyphs: glyphs.clone(),
            images: images
                .iter()
                .filter(|i| self.native_inline_ids.contains(&i.3))
                .copied()
                .collect(),
            img_h,
            size,
            slot_hint,
            lh: 0.0,
            align: Align::Left,
            width: 0.0,
        };
        let b = self.line_box(&probe, size, img_h);
        // Footnotes this line opens, in glyph order; each reserves its text at the page bottom.
        let mut fresh: Vec<u32> = Vec::new();
        for g in &glyphs {
            if g.note != NO_NOTE {
                let num = g.note as u32;
                if !self.fn_page.contains(&num) && !fresh.contains(&num) {
                    fresh.push(num);
                }
            }
        }
        loop {
            let previous_y = self.y;
            self.y = avoid_wrap_bands(&self.wrap_bands, self.pages.len(), self.y, b.edge);
            let area = self.fn_area(&fresh);
            let min_area = self.fn_min_area(&fresh);
            let area_old = self.fn_area(&[]);
            if self.body_text_fits(
                self.y,
                b.edge,
                b.ascent + b.extra,
                NoteFit {
                    area,
                    min_area,
                    area_old,
                    has_new: !fresh.is_empty(),
                },
            ) {
                break;
            }
            if (self.flow_empty() || self.only_cont_sep_on_page())
                && self.fn_page.is_empty()
                && self.fn_carry.is_empty()
                && self.y >= previous_y - 0.01
            {
                break;
            }
            self.end_region();
        }
        for n in fresh {
            self.fn_page.push(n);
        }
        let right = without_tabs(&glyphs)
            .next_back()
            .map(|g| g.x + g.adv)
            .into_iter()
            .chain(images.last().map(|i| i.0 + i.1))
            .fold(0.0f32, f32::max);
        // A trailing tab contributes advance even without a leader or a fill.
        // Otherwise a right-aligned band starts at the right margin.
        let width = (right - left).max(tab_width);
        let shift = self.align_shift(width, avail - left, align) + left;
        if shift != 0.0 {
            for g in glyphs.iter_mut() {
                g.x += shift;
            }
        }
        self.last_line_top = self.y;
        let baseline = self.y - b.ascent - b.extra;
        if self.columns.active() {
            if !images.is_empty() || glyphs.iter().any(|g| g.note != NO_NOTE) {
                self.columns.balance_ok = false;
            }
            self.columns.placed.push(ColumnLine {
                index: self.lines.len(),
                line_count: 1,
                rect_index: self.rects.len(),
                rect_count: 0,
                row_gap: 0.0,
                row_start: 0.0,
                row: false,
                column: self.columns.index,
                top: self.y,
                height: b.lh,
                meta: self.columns.next_meta.take(),
            });
        }
        self.lines.push(Line {
            baseline,
            size,
            glyphs,
            box_offsets: Some([b.ascent + b.extra, b.ascent + b.extra - b.lh]),
            background_height: b.edge.min(b.lh),
        });
        for (ix, w, h, id) in images {
            self.images.push(PlacedImage {
                id,
                x: ix + shift,
                y: baseline,
                w,
                h,
                rotation: 0.0,
                crop: [0.0; 4],
            });
            self.stats.images += 1;
        }
        self.stats.lines += 1;
        self.y -= b.lh;
    }

    fn finish(mut self) -> (Vec<Page>, Stats, PrintedSeparators) {
        loop {
            self.flush_notes();
            if self.columns.active()
                && self.columns.index + 1 < self.columns.widths.len()
                && !self.fn_carry.is_empty()
            {
                self.advance_column();
                continue;
            }
            self.finish_shared_ends();
            let keep_break_page = self.keep_trailing_break_page;
            self.keep_trailing_break_page = false;
            if keep_break_page
                || !self.lines.is_empty()
                || !self.rects.is_empty()
                || !self.images.is_empty()
            {
                self.store_open_page(false);
                self.physical_setup = self.section_setup;
                self.set_column_geometry(0);
            }
            if self.fn_carry.is_empty() {
                break;
            }
            self.hf_sec = self.sec;
            self.page_is_sec_start = false;
            self.bottom = self.setup.margin_bottom;
            self.recalc_top();
            self.y = self.top;
            if self.columns.active() {
                self.columns.start_y = self.top;
                self.columns.region_lines = 0;
                self.columns.region_rects = 0;
                self.columns.region_images = 0;
            }
        }
        if self.pages.is_empty() {
            self.pages.push(Page {
                lines: Vec::new(),
                rects: Vec::new(),
                images: Vec::new(),
                marks: Vec::new(),
                graphics: Vec::new(),
                shape_layers: Vec::new(),
                setup: self.setup,
                sec: self.hf_sec,
                first_of_sec: self.page_is_sec_start,
                no_hf: false,
                page_num: self.pages.len() as i32 + 1 + self.num_offset,
            });
            self.stats.pages = 1;
        }
        (self.pages, self.stats, self.printed_separators)
    }
}

/// Cell text metrics shared by inline-image line sizing and placement.
fn cell_text_metrics(ctx: &Ctx, line: &RawLine) -> (f32, f32) {
    let mut font_lh = 0.0f32;
    let mut ascent = 0.0f32;
    let mut descent = 0.0f32;
    for g in &line.glyphs {
        let s = g.slot as usize;
        font_lh = font_lh.max(g.size * ctx.base_lh.get(s).copied().unwrap_or(1.0));
        ascent = ascent.max(g.size * ctx.ascent.get(s).copied().unwrap_or(0.75));
        descent = descent.max(g.size * ctx.descent.get(s).copied().unwrap_or(0.2));
    }
    if font_lh <= 0.0 {
        font_lh = line.size * ctx.base_lh.first().copied().unwrap_or(1.0);
        ascent = line.size * ctx.ascent.first().copied().unwrap_or(0.75);
        descent = line.size * ctx.descent.first().copied().unwrap_or(0.2);
    }
    (font_lh, ((font_lh + ascent - descent) * 0.5).max(ascent))
}

/// Word applies multiple line spacing to the font pitch, not to the
/// image rectangle. A wrapped image-only intermediate line lacks a paragraph
/// mark, so its height is the image itself (subject to the minimum font box).
fn cell_image_box(ctx: &Ctx, line: &RawLine, rule: LineRule, paragraph_end: bool) -> (f32, f32) {
    let (font_lh, text_baseline) = cell_text_metrics(ctx, line);
    let has_text = without_tabs(&line.glyphs).next().is_some();
    let baseline = line.img_h.max(text_baseline);
    let tail = if has_text {
        (font_lh - text_baseline).max(0.0)
    } else {
        0.0
    };
    let natural = (baseline + tail).max(font_lh);
    match rule {
        LineRule::Exact(pt) => (pt, pt * 0.8),
        LineRule::AtLeast(pt) => (natural.max(pt), baseline + (pt - natural).max(0.0)),
        LineRule::Multiple(m) => {
            let delta = if has_text || paragraph_end {
                font_lh * (m - 1.0)
            } else {
                0.0
            };
            (
                (natural + delta).max(0.05),
                (baseline + delta.min(0.0)).max(0.0),
            )
        }
        LineRule::Auto => (natural, baseline),
    }
}

#[derive(Clone, Copy)]
struct CellParagraphFrame {
    /// Only the last content line of the final paragraph in an adjoining
    /// identical frame carries the border and its height reserve.
    bottom: Option<ParagraphEdge>,
}
#[derive(Clone)]
struct CellLine {
    frame: Option<CellParagraphFrame>,
    shade: Option<ParagraphShade>,
    raw: Rc<RawLine>,
    nested: Option<Rc<NestedRow>>,
    /// Space above this line box inside the cell flow (settled paragraph space-before on a
    /// paragraph's first line, zero on wrapped lines).
    gap_before: f32,
    /// Paragraph `w:lineRule` behind `raw.lh` and the baseline offset.
    rule: LineRule,
    /// Image-bearing line baseline measured with the same geometry as its height.
    image_baseline: Option<f32>,
    /// Paragraph left indent inside the padded cell, in pt.
    left: f32,
    /// Text measure after cell padding and paragraph indents, in pt.
    width: f32,
    para_start: bool,
    widow: bool,
}

// A shared rule uses a single chosen stroke and the winning side's
// orientation (important for asymmetric compound borders).
#[derive(Clone, Copy)]
struct SharedRule {
    stroke: BorderStroke,
    outward_positive: bool,
}
#[derive(Clone, Copy)]
struct RuleRun {
    x: f32,
    w: f32,
    rule: SharedRule,
}
#[derive(Clone)]
struct CellRulePlan {
    x: f32,
    w: f32,
    raw: [BorderStroke; 4],
    top_pad: f32,
    horizontal_metric: [f32; 2],
    horizontal: [Option<Vec<RuleRun>>; 2],
    vertical: [Option<SharedRule>; 2],
}
/// Independent outer frame of a row with declared spacing. Inside borders
/// belong to the individual cells, not to the frame.
#[derive(Clone)]
struct SpacedFrame {
    outer: [BorderStroke; 4],
    start_extra: f32,
    space: f32,
    first: bool,
    /// A full row follows a previous table fragment without a repeat header.
    half_start: bool,
    last: bool,
}

#[derive(Clone)]
struct CellBox {
    x: f32,
    w: f32,
    lines: Vec<CellLine>,
    height: f32,
    valign: VAlign,
    exact_row: bool,
    shade: Option<ParagraphShade>,
    pad_l: f32,
    pad_top: f32,
    pad_bottom: f32,
    edges: [f32; 4],
    strokes: [Option<BorderStroke>; 4],
    raw_horizontal: [f32; 2],
    horizontal: [Option<Vec<RuleRun>>; 2],
    vertical: [Option<SharedRule>; 2],
    explicit_edges: bool,
    /// Space after this cell perimeter, before the following row or frame.
    after_gap: f32,
    spaced_frame: Option<Rc<SpacedFrame>>,
    /// Slot belongs to a multi-row `vMerge` group, so its own height is not summed into row content height.
    vm_group: bool,
    /// A vertical merge continues into the next row; its side strokes are continuous.
    merge_continues: bool,
    /// Extra vertical shift below the usual baseline start for vertical-merge centering.
    vm_offset_y: f32,
}

/// A row band of a nested table. It wraps the very same cell boxes the
/// document-level table renderer uses and retains local coordinates.
#[derive(Clone)]
struct NestedRow {
    boxes: Vec<CellBox>,
    /// Identity of the inner table and optional merge group per cell slot.
    table_key: Rc<()>,
    merge_ids: Vec<Option<usize>>,
    border: Border,
    cols_total: f32,
    dx: f32,
    height: f32,
    top_inset: f32,
    can_split: bool,
}

struct TablePlan {
    all_boxes: Vec<Vec<CellBox>>,
    all_row_h: Vec<f32>,
    vm_groups: Vec<(usize, Vec<usize>)>,
    cols_total: f32,
}

const MAX_TABLE_DEPTH: usize = 24;

/// Preferred (`max`, unwrapped) and minimum (`min`, longest unbreakable token) content widths
/// of one paragraph in pt, measured with the same advances as `wrap_runs` and no cell padding.
fn para_content_min_max(
    p: &crate::model::Paragraph,
    fonts: &Fonts<'_>,
    default_pt: f32,
    refs: &HashMap<Box<str>, PageRef>,
    default_tab: f32,
) -> (f32, f32) {
    let ea_space = p.runs.iter().any(|r| r.text.chars().any(is_cjk));
    // Flatten into (ch, advance, size, is_image); skip characters without a drawable glyph like wrap_runs.
    let mut atoms: Vec<(char, f32, f32, bool)> = Vec::new();
    let mut prev_tok: Option<(usize, u16, f32)> = None;
    for run in &p.runs {
        if let Some(b) = math::make(run, fonts, default_pt) {
            atoms.push(('\u{fffc}', b.w, 0., true));
            prev_tok = None;
            continue;
        }
        if let Some(img) = &run.image {
            if img.w > 0.0 {
                atoms.push(('\u{fffc}', img.w, 0.0, true));
            }
            prev_tok = None;
            continue;
        }
        let base = run
            .format
            .size_hp
            .map(|v| v as f32 / 2.0)
            .unwrap_or(default_pt);
        let raw = field_text(run, refs, &fonts.body_field_values);
        let text = if raw.contains('\u{2}') || raw.contains('\u{3}') {
            std::borrow::Cow::Owned(raw.replace(['\u{2}', '\u{3}'], ""))
        } else {
            raw
        };
        for ch in text.chars() {
            if ch == '\n' || ch == '\t' {
                atoms.push((ch, 0.0, 0.0, false));
                prev_tok = None;
                continue;
            }
            let slot = fonts.resolve_char(&run.format, ch, ea_space).0;
            let size = run_glyph_metrics(
                base,
                run.format.vert,
                run.format.position,
                fonts.cjk_face[slot],
            )
            .0;
            let adv = if ch == '\u{ad}' {
                Some(0.0)
            } else {
                fonts.glyph_for(slot, &run.format, ch).map(|g| {
                    let mut a = if ea_space && ch == ' ' {
                        size * 0.5
                    } else {
                        fonts.advance(slot, g.0, size)
                    };
                    if ch != '\u{ad}' && run.format.kern_enabled(size) {
                        if let Some((ps, pg, psize)) = prev_tok {
                            if ps == slot && (psize - size).abs() < 1e-4 {
                                a += fonts.kern_adj(slot, pg, g.0, size);
                            }
                        }
                    }
                    prev_tok = Some((slot, g.0, size));
                    a
                })
            };
            if let Some(a) = adv {
                atoms.push((ch, a, size, false));
            }
        }
    }

    let mut seg_min = 0.0f32;
    let mut seg_max = 0.0f32;
    let mut tok_w = 0.0f32;
    let mut cur_seg_w = 0.0f32;
    let mut prev_ch: Option<char> = None;
    let step = default_tab.max(1.0);

    for i in 0..atoms.len() {
        let (ch, adv, size, is_img) = atoms[i];
        if is_img {
            cur_seg_w += adv;
            tok_w += adv;
            continue;
        }
        if ch == '\n' {
            seg_min = seg_min.max(tok_w);
            seg_max = seg_max.max(cur_seg_w);
            tok_w = 0.0;
            cur_seg_w = 0.0;
            prev_ch = None;
            continue;
        }
        if ch == '\t' {
            cur_seg_w = ((cur_seg_w / step).floor() + 1.0) * step;
            seg_min = seg_min.max(tok_w);
            tok_w = 0.0;
            prev_ch = None;
            continue;
        }
        let gap = match prev_ch {
            Some(prev)
                if p.auto_space && (is_cjk(prev) != is_cjk(ch)) && (is_cjk(ch) || is_cjk(prev)) =>
            {
                let adj = if is_cjk(ch) {
                    prev.is_ascii_alphanumeric()
                } else {
                    ch.is_ascii_alphanumeric()
                };
                if adj {
                    size * 0.25
                } else {
                    0.0
                }
            }
            _ => 0.0,
        };
        cur_seg_w += gap + adv;
        if ch == ' ' {
            seg_min = seg_min.max(tok_w);
            tok_w = 0.0;
            prev_ch = Some(' ');
            continue;
        }
        tok_w += gap + adv;

        let can_break = match atoms.get(i + 1).map(|a| a.0) {
            None => false,
            Some(' ' | '\t' | '\n') => true,
            _ if ch == '\u{ad}' => true,
            Some(next) if NO_LINE_START.contains(&next) => false,
            _ if NO_LINE_END.contains(&ch) => false,
            _ if ch == '-' || ch == '/' || is_cjk(ch) => true,
            Some(next) if is_cjk(next) => true,
            _ => false,
        };
        if can_break {
            seg_min = seg_min.max(tok_w);
            tok_w = 0.0;
        }
        prev_ch = Some(ch);
    }
    (seg_min.max(tok_w), seg_max.max(cur_seg_w))
}

/// Cell minimum and preferred content widths in twips, including left/right cell padding and indents.
fn cell_content_bounds_tw(
    slot: (&crate::model::Row, usize),
    tbl: &Table,
    fonts: &Fonts<'_>,
    default_pt: f32,
    refs: &HashMap<Box<str>, PageRef>,
    default_tab: f32,
) -> (f64, f64) {
    cell_bounds_at_depth(slot, tbl, fonts, default_pt, refs, default_tab, 0)
}

fn cell_bounds_at_depth(
    slot: (&crate::model::Row, usize),
    tbl: &Table,
    fonts: &Fonts<'_>,
    default_pt: f32,
    refs: &HashMap<Box<str>, PageRef>,
    default_tab: f32,
    depth: usize,
) -> (f64, f64) {
    let (row, cell_idx) = slot;
    let cell = &row.cells[cell_idx];
    let mut mn = 0.0f64;
    let mut mx = 0.0f64;
    for block in cell.content() {
        match block {
            CellContent::Para(p) => {
                let (pmn, pmx) = para_content_min_max(p, fonts, default_pt, refs, default_tab);
                let ind = (p.left_indent + p.right_indent).max(0.0) as f64;
                mn = mn.max(pmn as f64 + ind);
                // Word caps breakable preferred content at the 31680-twip
                // (22 inch) layout envelope in both collapsed and spaced cells.
                // A longer, genuinely unbreakable run still sets the minimum.
                let preferred = pmx.min(1584.0).max(pmn);
                mx = mx.max(preferred as f64 + p.first_indent.max(0.0) as f64 + ind);
            }
            CellContent::Table(nested) => {
                let grid = nested.cols.iter().sum::<f32>().max(0.0) as f64;
                let preferred = nested.width.unwrap_or(grid as f32).max(0.0) as f64;
                let mut nested_min = if nested.fixed_layout { preferred } else { 0.0 };
                let mut nested_max = preferred;
                if depth < MAX_TABLE_DEPTH {
                    for row in &nested.row_items {
                        let (mut rm, mut rx) = (0.0, 0.0);
                        for (ci, _) in row.cells.iter().enumerate() {
                            let (a, b) = cell_bounds_at_depth(
                                (row, ci),
                                nested,
                                fonts,
                                default_pt,
                                refs,
                                default_tab,
                                depth + 1,
                            );
                            rm += a / 20.0;
                            rx += b / 20.0;
                        }
                        nested_min = nested_min.max(rm);
                        nested_max = nested_max.max(rx);
                    }
                }
                let ind = nested.indent.unwrap_or(0.0).max(0.0) as f64;
                mn = mn.max(nested_min + ind);
                mx = mx.max(nested_max.max(nested_min) + ind);
            }
        }
    }
    let margin_l = cell.pad_l.unwrap_or(tbl.cell_pad_l);
    let margin_r = cell.pad_r.unwrap_or(tbl.cell_pad_r);
    let spacing = tbl.row_spacing(row);
    // A collapsed cell measures between the same raw border centers used
    // by row layout. Margins smaller than half the raw rule cannot expose
    // the space occupied by that rule to the text.
    let collapsed_inset = |side: usize, outer: bool, margin: f32| {
        let rule = cell.borders[side].unwrap_or_else(|| {
            table_raw_edge(tbl, row, if outer { side } else { 5 }).effective_width()
        });
        margin.max(rule * 0.5)
    };
    let pad = if spacing.is_some() {
        margin_l + margin_r
    } else {
        collapsed_inset(1, cell_idx == 0, margin_l)
            + collapsed_inset(3, cell_idx + 1 == row.cells.len(), margin_r)
    } as f64;
    // A separated cell's intrinsic content width is measured inside its own
    // border. Add the space consumed from the shared grid, including half
    // the raw cell rule on each side. Unlike a collapsed table, explicit
    // spacing=0 still reserves the independent frame and cell rules.
    let separation = tbl.row_spacing(row).map_or(0.0, |space| {
        let edge = |side: usize| {
            cell.borders[side].unwrap_or_else(|| table_raw_edge(tbl, row, 5).effective_width())
        };
        let l = edge(1) * 0.5;
        let r = edge(3) * 0.5;
        (spaced_side_inset(tbl, row, cell, space, 1, cell_idx == 0, l)
            + spaced_side_inset(tbl, row, cell, space, 3, cell_idx + 1 == row.cells.len(), r)
            + l
            + r) as f64
    });
    // Reserve the four-twip rounding allowance at the intrinsic minimum
    // too; otherwise grid rounding can split a longest word.
    let min_round = 4.0;
    (
        (mn + pad + separation) * 20.0 + min_round,
        (mx + pad + separation) * 20.0 + 4.0,
    )
}

/// Column widths in pt from `tblW`, `tblLayout`, `tcW`, `tblGrid` and cell content, following Word's
/// `fixed` and `autofit` layout rules. Fixed tables use `tcW`/`tblGrid` geometry only; autofit tables
/// balance content bounds, pinned `dxa`/`pct` columns, and `gridSpan` group constraints.
fn resolve_cols(
    tbl: &Table,
    body_w: f32,
    fonts: &Fonts<'_>,
    default_pt: f32,
    refs: &HashMap<Box<str>, PageRef>,
    default_tab: f32,
    compat_mode: u32,
) -> Vec<f32> {
    let mut ncols = tbl.cols.len().max(1);
    for r in &tbl.row_items {
        ncols = ncols.max(r.cells.iter().map(|c| c.span.max(1)).sum());
    }
    let fixed = tbl.fixed_layout;
    let mut col_min = vec![0.0f64; ncols];
    let mut col_min_c = vec![0.0f64; ncols];
    let mut col_max = vec![0.0f64; ncols];
    let mut col_gaps = vec![0.0f64; ncols];
    let mut is_dxa = vec![false; ncols];
    let mut is_pct = vec![false; ncols];
    let mut pct_frac = vec![0.0f64; ncols];
    // (grid start, span, content preferred max twips, explicit dxa tcW twips, is percentage tcW)
    let mut spans: Vec<(usize, usize, f64, Option<f64>, bool)> = Vec::new();

    for r in &tbl.row_items {
        let mut ci = 0usize;
        for (cell_idx, cell) in r.cells.iter().enumerate() {
            let sp = cell.span.max(1);
            let (cmin_c, cmax_c) =
                cell_content_bounds_tw((r, cell_idx), tbl, fonts, default_pt, refs, default_tab);
            // Declared dxa tcW already budgets the cell's own margins and
            // rules. Its preferred grid extent grows by the adjacent gaps:
            // one spacing at an internal edge, twice at a table edge.
            // A spanning cell only has two edges regardless of gridSpan.
            let space = tbl.row_spacing(r).unwrap_or(0.0);
            let left_gap = if cell_idx == 0 { 2.0 * space } else { space };
            let right_gap = if cell_idx + 1 == r.cells.len() {
                2.0 * space
            } else {
                space
            };
            let gap = left_gap + right_gap;
            if ci < ncols {
                if sp == 1 {
                    col_gaps[ci] = col_gaps[ci].max((gap * 20.0) as f64);
                } else {
                    col_gaps[ci] = col_gaps[ci].max((left_gap * 20.0) as f64);
                    let last = (ci + sp).min(ncols) - 1;
                    col_gaps[last] = col_gaps[last].max((right_gap * 20.0) as f64);
                }
            }
            let dxa_tw = cell
                .width
                .filter(|w| *w > 0.0)
                .map(|w| (w + gap) as f64 * 20.0);
            let pct = cell.width_pct.filter(|p| *p > 0.0).map(|p| p as f64);
            let is_pc = pct.is_some();
            if sp == 1 && ci < ncols {
                col_min_c[ci] = col_min_c[ci].max(cmin_c);
                if let Some(tw) = dxa_tw {
                    col_min[ci] = col_min[ci].max(tw);
                    col_max[ci] = col_max[ci].max(tw);
                    is_dxa[ci] = true;
                } else if let Some(frac) = pct {
                    is_pct[ci] = true;
                    pct_frac[ci] = pct_frac[ci].max(frac);
                    col_min[ci] = col_min[ci].max(cmin_c);
                    col_max[ci] = col_max[ci].max(cmax_c);
                } else {
                    col_min[ci] = col_min[ci].max(cmin_c);
                    col_max[ci] = col_max[ci].max(cmax_c);
                }
            }
            if sp > 1 && ci < ncols {
                spans.push((ci, sp, cmax_c, dxa_tw, is_pc));
            }
            ci += sp;
        }
    }

    let auto_w = !(tbl.width.is_some_and(|w| w > 0.0) || tbl.pct.is_some_and(|p| p > 0.0));
    let side_rule = (tbl.edge_width(1) + tbl.edge_width(3)) * 0.5;
    let base_tw = ((body_w - side_rule).max(1.0) as f64) * 20.0;
    // Word's autofit table width cap excludes the outer border; legacy compatibility adds left padding.
    // Before Word 2013, the percentage is measured across the text
    // extents, including the independent outside frame and outer gaps.
    // A modern grid width instead excludes the outside half-rules.
    let legacy_spaced_basis = if compat_mode < 15 {
        tbl.row_items.first().and_then(|row| {
            tbl.row_spacing(row).map(|sp| {
                let first = row.cells.first();
                let last = row.cells.last();
                let l = first
                    .and_then(|c| c.borders[1])
                    .unwrap_or_else(|| table_raw_edge(tbl, row, 1).effective_width());
                let r = last
                    .and_then(|c| c.borders[3])
                    .unwrap_or_else(|| table_raw_edge(tbl, row, 3).effective_width());
                let pl = tbl
                    .legacy_anchor_l
                    .or_else(|| first.and_then(|c| c.pad_l))
                    .unwrap_or(tbl.cell_pad_l);
                let pr = tbl
                    .legacy_anchor_r
                    .or_else(|| last.and_then(|c| c.pad_r))
                    .unwrap_or(tbl.cell_pad_r);
                ((body_w + 4.0 * sp + l + r + pl + pr).max(1.0) * 20.0) as f64
            })
        })
    } else {
        None
    };
    let cap_tw = if compat_mode >= 15 {
        base_tw
    } else {
        legacy_spaced_basis.unwrap_or(base_tw + tbl.cell_pad_l as f64 * 20.0)
    };
    let target: f64 = if let Some(w) = tbl.width.filter(|w| *w > 0.0) {
        w as f64 * 20.0
    } else if let Some(p) = tbl.pct.filter(|p| *p > 0.0) {
        p as f64 * legacy_spaced_basis.unwrap_or(base_tw)
    } else {
        0.0
    };

    let interp = |mins: &[f64], maxs: &[f64], t: f64| -> Vec<f64> {
        let smn: f64 = mins.iter().sum();
        let smx: f64 = maxs.iter().sum();
        if smx <= 1e-6 {
            vec![t / ncols as f64; ncols]
        } else if t >= smx - 1e-6 {
            maxs.iter().map(|m| m * t / smx).collect()
        } else if t >= smn {
            let f = if smx > smn {
                (t - smn) / (smx - smn)
            } else {
                0.0
            };
            mins.iter()
                .zip(maxs)
                .map(|(a, b)| a + (b - a) * f)
                .collect()
        } else {
            mins.iter().map(|m| m * t / smn.max(1e-6)).collect()
        }
    };

    if fixed {
        let fmax: Vec<f64> = (0..ncols)
            .map(|j| {
                let gw = tbl.cols.get(j).copied().unwrap_or(0.0) as f64 * 20.0;
                if is_dxa[j] {
                    col_max[j]
                } else if is_pct[j] && !auto_w {
                    pct_frac[j] * target
                } else if gw > 0.0 {
                    gw
                } else if !auto_w && target > 0.0 {
                    0.0
                } else {
                    col_max[j]
                }
            })
            .collect();
        let t_eff = if auto_w {
            fmax.iter().sum::<f64>()
        } else {
            target
        };
        if t_eff <= 1e-6 {
            let fb: Vec<f64> = (0..ncols)
                .map(|j| tbl.cols.get(j).copied().unwrap_or(0.0) as f64 * 20.0)
                .collect();
            if fb.iter().sum::<f64>() > 0.0 {
                return fb.iter().map(|x| (x / 20.0) as f32).collect();
            }
            let tot = t_eff.max(1.0);
            return vec![(tot / ncols as f64 / 20.0) as f32; ncols];
        }
        let w = interp(&fmax, &fmax, t_eff);
        let mut ri: Vec<i64> = w.iter().map(|x| (x.round() as i64).max(1)).collect();
        if !ri.is_empty() {
            ri[0] = (ri[0] + t_eff.round() as i64 - ri.iter().sum::<i64>()).max(1);
        }
        return ri.into_iter().map(|t| (t as f64 / 20.0) as f32).collect();
    }

    // Percentage cells pin to their fraction of a specified table width; when `tblGrid` already
    // defines non-uniform columns, its proportions govern percentage columns instead.
    let non_unif_grid = if tbl.cols.len() >= 2 {
        let mx = tbl.cols.iter().copied().fold(f32::MIN, f32::max);
        let mn = tbl.cols.iter().copied().fold(f32::MAX, f32::min);
        (mx - mn) * 20.0 > 0.5
    } else {
        false
    };
    if !auto_w {
        for j in 0..ncols {
            if is_pct[j] {
                let gw = tbl.cols.get(j).copied().unwrap_or(0.0) as f64 * 20.0;
                let v = if non_unif_grid && gw > 0.0 {
                    gw
                } else {
                    pct_frac[j] * target
                };
                col_min[j] = v;
                col_max[j] = v;
            }
        }
    }

    // Propagate spanned-cell constraints into preferred maxima before column interpolation:
    // a dxa spanned cell raises only the last covered column by any unmet excess over the others,
    // while an auto spanned cell scales its covered columns proportionally to its content bound.
    for (c0, sp, gmax, dxa_tw, is_pc) in &spans {
        let end = (*c0 + *sp).min(ncols);
        if *c0 >= end {
            continue;
        }
        if let Some(g) = dxa_tw {
            let last = end - 1;
            let others_sum: f64 = col_max[*c0..last].iter().sum();
            col_max[last] = col_max[last].max(*g - others_sum);
        } else if !*is_pc {
            let tg = *gmax;
            let cur: f64 = col_max[*c0..end].iter().sum();
            if cur < tg && cur > 0.0 {
                let fac = tg / cur;
                for v in &mut col_max[*c0..end] {
                    *v *= fac;
                }
            }
        }
    }

    let has_pct = is_pct.iter().any(|&b| b);
    let pct_all = ncols > 0 && is_pct.iter().all(|&b| b);
    let pct_sf: f64 = (0..ncols).filter(|&j| is_pct[j]).map(|j| pct_frac[j]).sum();
    let pct_min_frac = (0..ncols)
        .filter(|&j| is_pct[j])
        .map(|j| pct_frac[j])
        .fold(f64::INFINITY, f64::min);

    let t_eff = if auto_w {
        let raw = if has_pct && !pct_all {
            let npm: f64 = (0..ncols).filter(|&j| !is_pct[j]).map(|j| col_max[j]).sum();
            npm / (1.0 - pct_sf).max(0.05)
        } else {
            col_max.iter().sum()
        };
        raw.min(cap_tw)
    } else {
        target
    };

    let sum_min_c: f64 = col_min_c.iter().sum();
    let wm: &Vec<f64> = if spans.is_empty() {
        &col_min
    } else {
        &col_min_c
    };
    let sum_min: f64 = wm.iter().sum();
    let sum_max: f64 = col_max.iter().sum();

    let (w, tot_target): (Vec<f64>, f64) =
        if auto_w && has_pct && !pct_all && pct_sf <= 1.0 && t_eff >= sum_min_c - 1e-6 {
            // Mixed percentage and non-percentage columns on an auto-width table: percentage columns
            // take their fraction of the table budget and the remaining columns share the remainder.
            let mut ws: Vec<f64> = (0..ncols)
                .map(|j| if is_pct[j] { pct_frac[j] * t_eff } else { 0.0 })
                .collect();
            let npc: Vec<usize> = (0..ncols).filter(|&j| !is_pct[j]).collect();
            let rem = (t_eff - ws.iter().sum::<f64>()).max(0.0);
            let nps: f64 = npc.iter().map(|&j| col_max[j]).sum();
            for &j in &npc {
                ws[j] = if nps > 1e-6 {
                    rem * col_max[j] / nps
                } else if !npc.is_empty() {
                    rem / npc.len() as f64
                } else {
                    0.0
                };
            }
            (ws, t_eff)
        } else if auto_w && pct_all && pct_sf <= 1.0 && pct_min_frac > 1e-6 {
            // Auto-width table whose columns are all percentages summing to at most 100%: each column's
            // share is proportional to its percentage, with table width expanded so the smallest
            // percentage share also accommodates preferred content, capped at the page budget.
            let cm_ref = (0..ncols)
                .filter(|&j| is_pct[j])
                .map(|j| (col_max[j] - 4.0).max(0.0))
                .fold(0.0f64, f64::max);
            let t_pct = (cm_ref / (pct_min_frac * pct_sf)).min(cap_tw / pct_sf);
            let ws: Vec<f64> = (0..ncols)
                .map(|j| (pct_frac[j] * t_pct).max(col_min_c[j]))
                .collect();
            let tot = ws.iter().sum();
            (ws, tot)
        } else if t_eff < sum_min_c {
            (col_min_c.clone(), sum_min_c)
        } else if t_eff < sum_min {
            (interp(&col_min_c, &col_max, t_eff), t_eff)
        } else if t_eff >= sum_max - 1e-6 {
            let auto_cols: Vec<usize> = (0..ncols).filter(|&j| !is_dxa[j] && !is_pct[j]).collect();
            if !auto_cols.is_empty() && spans.is_empty() {
                let pinned_sum: f64 = (0..ncols)
                    .filter(|j| !auto_cols.contains(j))
                    .map(|j| col_max[j])
                    .sum();
                let r = (t_eff - pinned_sum).max(0.0);
                let ams: f64 = auto_cols.iter().map(|&j| col_max[j]).sum();
                // Spacing is a fixed absolute distance, not a proportional
                // width. Distribute surplus only across the content-bearing
                // part of each auto column, then restore its own gap.
                let fixed_gaps: f64 = auto_cols.iter().map(|&j| col_gaps[j].min(col_max[j])).sum();
                let scale_gaps = fixed_gaps > 0.0 && r >= fixed_gaps && ams > fixed_gaps + 1e-6;
                let ws = (0..ncols)
                    .map(|j| {
                        if !auto_cols.contains(&j) {
                            col_max[j]
                        } else if scale_gaps {
                            let gap = col_gaps[j].min(col_max[j]);
                            gap + (r - fixed_gaps) * (col_max[j] - gap) / (ams - fixed_gaps)
                        } else if ams > 1e-6 {
                            r * col_max[j] / ams
                        } else {
                            r / auto_cols.len() as f64
                        }
                    })
                    .collect();
                (ws, t_eff)
            } else if has_pct && is_dxa.iter().any(|&b| b) && spans.is_empty() {
                let ps: f64 = (0..ncols).filter(|&j| is_pct[j]).map(|j| col_max[j]).sum();
                let r = (t_eff - ps).max(0.0);
                let dms: f64 = (0..ncols).filter(|&j| is_dxa[j]).map(|j| col_max[j]).sum();
                let ws = (0..ncols)
                    .map(|j| {
                        if is_pct[j] {
                            col_max[j]
                        } else if dms > 1e-6 {
                            r * col_max[j] / dms
                        } else {
                            0.0
                        }
                    })
                    .collect();
                (ws, t_eff)
            } else {
                (interp(wm, &col_max, t_eff), t_eff)
            }
        } else {
            (interp(wm, &col_max, t_eff), t_eff)
        };

    let mut ri: Vec<i64> = w.iter().map(|x| (x.round() as i64).max(1)).collect();
    if !ri.is_empty() {
        ri[0] = (ri[0] + tot_target.round() as i64 - ri.iter().sum::<i64>()).max(1);
    }
    ri.into_iter().map(|t| (t as f64 / 20.0) as f32).collect()
}

fn row_top_rule(boxes: &[CellBox]) -> f32 {
    boxes
        .iter()
        .filter(|b| !b.vm_group)
        .map(|b| b.edges[0])
        .fold(0.0f32, f32::max)
        .max(0.0)
}

/// Reserve the independent table frame when a spaced row begins a page.
fn row_start_reserve(boxes: &[CellBox]) -> f32 {
    row_top_rule(boxes)
        + boxes
            .first()
            .and_then(|b| b.spaced_frame.as_ref())
            .map_or(0.0, |f| {
                f.start_extra - if f.half_start { f.space } else { 0.0 }
            })
}

fn row_after_gap(boxes: &[CellBox]) -> f32 {
    boxes.first().map_or(0.0, |b| b.after_gap)
}

/// Footnote numbers referenced by lines `cursors[i]..cursors[i]+takes[i]` not yet on this page.
type BandSplit = (usize, CellLine, CellLine);

fn segment_notes(ctx: &Ctx, boxes: &[CellBox], cursors: &[usize], takes: &[usize]) -> Vec<u32> {
    segment_notes_planned(ctx, boxes, cursors, takes, &[])
}

fn segment_notes_planned(
    ctx: &Ctx,
    boxes: &[CellBox],
    cursors: &[usize],
    takes: &[usize],
    splits: &[Option<BandSplit>],
) -> Vec<u32> {
    fn visit(ctx: &Ctx, cl: &CellLine, fresh: &mut Vec<u32>) {
        for g in &cl.raw.glyphs {
            if g.note != NO_NOTE {
                let num = g.note as u32;
                if !ctx.fn_page.contains(&num) && !fresh.contains(&num) {
                    fresh.push(num);
                }
            }
        }
        if let Some(nested) = &cl.nested {
            for b in &nested.boxes {
                for cl in &b.lines {
                    visit(ctx, cl, fresh);
                }
            }
        }
    }
    let mut fresh = Vec::new();
    for (i, b) in boxes.iter().enumerate() {
        let start = cursors[i].min(b.lines.len());
        let end = (start + takes[i]).min(b.lines.len());
        for (j, cl) in b.lines[start..end].iter().enumerate() {
            let planned = splits
                .get(i)
                .and_then(Option::as_ref)
                .filter(|(idx, _, _)| *idx == start + j)
                .map(|(_, first, _)| first)
                .unwrap_or(cl);
            visit(ctx, planned, &mut fresh);
        }
    }
    fresh
}

fn commit_notes(ctx: &mut Ctx, notes: &[u32]) {
    for &n in notes {
        if !ctx.fn_page.contains(&n) {
            ctx.fn_page.push(n);
        }
    }
}

struct SpacedPageEnd {
    sides: [Option<usize>; 2],
    bottom_index: Option<usize>,
    bottom: Rect,
}

impl SpacedPageEnd {
    fn close(self, ctx: &mut Ctx) {
        for i in self.sides.into_iter().flatten() {
            if let Some(r) = ctx.rects.get_mut(i) {
                let top = r.y + r.h;
                r.y = self.bottom.y;
                r.h = (top - r.y).max(0.0);
            }
        }
        if self.bottom.lw <= 0.0 {
            return;
        }
        if let Some(i) = self.bottom_index {
            if let Some(r) = ctx.rects.get_mut(i) {
                *r = self.bottom;
            }
        } else {
            ctx.rects.push(self.bottom);
        }
    }
}

fn new_page(
    ctx: &mut Ctx,
    tbl: &Table,
    head: &[(Vec<CellBox>, f32)],
    cols_total: f32,
    next_boxes: &mut [CellBox],
    spaced_end: &mut Option<SpacedPageEnd>,
    whole_row_start: bool,
) {
    if let Some(end) = spaced_end.take() {
        end.close(ctx);
    }
    ctx.end_region();
    if let Some((first, _)) = head.first() {
        ctx.y -= row_start_reserve(first);
    }
    for (boxes, h) in head {
        let takes: Vec<usize> = boxes.iter().map(|b| b.lines.len()).collect();
        let mut cur = vec![0usize; boxes.len()];
        place_segment(
            ctx, tbl, boxes, &takes, &mut cur, *h, cols_total, true, spaced_end,
        );
        ctx.y -= *h;
    }
    if head.is_empty() {
        for b in next_boxes.iter_mut() {
            if b.horizontal[0].is_some() {
                b.edges[0] = b.raw_horizontal[0];
                b.horizontal[0] = None;
            }
        }
        for b in next_boxes.iter_mut() {
            if let Some(f) = &mut b.spaced_frame {
                let f = Rc::make_mut(f);
                f.half_start = whole_row_start && !f.first;
                f.first = true;
            }
        }
        ctx.y -= row_start_reserve(next_boxes);
    }
}

fn paragraph_gap(prev: Option<&crate::model::Paragraph>, p: &crate::model::Paragraph) -> f32 {
    match prev {
        None => p.before.max(0.0),
        Some(prev)
            if p.contextual
                && p.style_id.as_deref().unwrap_or("")
                    == prev.style_id.as_deref().unwrap_or("") =>
        {
            0.0
        }
        Some(prev) => prev.after.max(0.0).max(p.before.max(0.0)),
    }
}

struct CellParagraphLayout {
    cell_w: f32,
    gap0: f32,
    frame: Option<CellParagraphFrame>,
}
fn append_cell_para(
    ctx: &mut Ctx,
    p: &crate::model::Paragraph,
    fonts: &Fonts<'_>,
    default_pt: f32,
    lines: &mut Vec<CellLine>,
    layout: CellParagraphLayout,
) {
    let CellParagraphLayout {
        cell_w,
        gap0,
        frame,
    } = layout;
    let inner_w = (cell_w - p.left_indent - p.right_indent).max(1.0);
    let tab = TabCfg {
        stops: &p.tabs,
        step: ctx.default_tab,
        left: p.left_indent,
        margin_limit: None,
        ptab_right_indent: Some(p.right_indent),
    };
    let mut raw = wrap_runs(
        &p.runs,
        p.auto_space,
        fonts,
        default_pt,
        inner_w,
        p.align == Align::Justify,
        matches!(p.align, Align::Left | Align::Justify) && p.overflow_punct,
        CELL_SQUEEZE,
        p.first_indent,
        PageNums::DISABLED,
        &tab,
        &mut ctx.links,
        &ctx.page_refs,
    );
    if raw.is_empty()
        && p.runs
            .iter()
            .all(|r| r.text.is_empty() && r.image.is_none())
    {
        let size = p.mark.size_hp.map(|v| v as f32 / 2.0).unwrap_or(default_pt);
        let slot = p
            .mark
            .font_ascii
            .as_deref()
            .and_then(|n| fonts.names.get(n).copied())
            .unwrap_or(0);
        raw.push(RawLine {
            glyphs: Vec::new(),
            images: Vec::new(),
            img_h: 0.0,
            size,
            slot_hint: slot,
            lh: size * fonts.base_lh[slot],
            align: p.align,
            width: 0.0,
        });
    }
    if p.align == Align::Justify {
        finish_justified(&mut raw, inner_w);
    }
    let n_raw = raw.len();
    for (li, mut l) in raw.into_iter().enumerate() {
        let image_baseline = if l.img_h > 0.0 {
            let (lh, baseline) = cell_image_box(ctx, &l, p.line_rule, li + 1 == n_raw);
            l.lh = lh;
            Some(baseline)
        } else {
            l.lh = match p.line_rule {
                LineRule::Auto => l.lh,
                LineRule::Multiple(m) => l.lh * m,
                LineRule::Exact(pt) => pt,
                LineRule::AtLeast(pt) => l.lh.max(pt),
            };
            None
        };
        let pos_env = if matches!(p.line_rule, LineRule::Exact(_)) {
            None
        } else {
            ctx.pos_envelope(&l.glyphs)
        };
        if let Some((flh, up, down)) = pos_env {
            l.lh = match p.line_rule {
                LineRule::AtLeast(_) => l.lh.max(up + down),
                _ => l.lh + (up + down - flh).max(0.0),
            };
        }
        l.align = p.align;
        let frame = frame.map(|f| CellParagraphFrame {
            bottom: if li + 1 == n_raw { f.bottom } else { None },
        });
        // The reserve travels with the final content line through the same
        // row-sizing and page-slice machinery as the text. The content-only
        // box is recovered at paint time, leaving the baseline untouched.
        l.lh += frame.map_or(0.0, |f| edge_room(f.bottom, false));
        lines.push(CellLine {
            frame,
            shade: p.shade,
            raw: Rc::new(l),
            nested: None,
            gap_before: if li == 0 { gap0 } else { 0.0 },
            rule: p.line_rule,
            image_baseline,
            left: p.left_indent,
            width: inner_w,
            para_start: li == 0 || n_raw == 0,
            widow: p.widow,
        });
    }
}

#[allow(clippy::too_many_arguments)]
fn append_nested_table(
    ctx: &mut Ctx,
    tbl: &Table,
    fonts: &Fonts<'_>,
    default_pt: f32,
    cell_w: f32,
    depth: usize,
    gap: f32,
    lines: &mut Vec<CellLine>,
) {
    let Some(plan) = plan_table(ctx, tbl, fonts, default_pt, cell_w, depth) else {
        fn fallback<'a>(t: &'a Table, out: &mut Vec<&'a crate::model::Paragraph>) {
            for row in &t.row_items {
                for cell in &row.cells {
                    for b in cell.content() {
                        match b {
                            CellContent::Para(p) => out.push(p),
                            CellContent::Table(t) => fallback(t, out),
                        }
                    }
                }
            }
        }
        let mut paragraphs = Vec::new();
        fallback(tbl, &mut paragraphs);
        let mut prev = None;
        for p in paragraphs {
            let g = if prev.is_none() {
                gap.max(p.before.max(0.0))
            } else {
                paragraph_gap(prev, p)
            };
            append_cell_para(
                ctx,
                p,
                fonts,
                default_pt,
                lines,
                CellParagraphLayout {
                    cell_w,
                    gap0: g,
                    frame: None,
                },
            );
            prev = Some(p);
        }
        return;
    };
    let requested_dx = table_offset(tbl, cell_w, plan.cols_total, ctx.compat_mode);
    let right_limit = (cell_w - plan.cols_total).max(0.0);
    // A nested separated frame is clipped to the parent's text region by its
    // outside edge, not by the center of the outer rule.
    let min_dx = tbl
        .row_items
        .first()
        .filter(|r| tbl.row_spacing(r).is_some())
        .map_or(0.0, |r| table_raw_edge(tbl, r, 1).effective_width() * 0.5)
        .min(right_limit);
    let dx = requested_dx.clamp(min_dx, right_limit);
    // Word does not repeat nested table headers when the parent row crosses
    // a page. Ordinary leading header rows of top-level tables still repeat.
    // Keep each inner row whole during measurement; split it only when the
    // outer paginator knows the actual space left on the current page.
    let key = Rc::new(());
    let mut merge_ids: Vec<Vec<Option<usize>>> = plan
        .all_boxes
        .iter()
        .map(|row| vec![None; row.len()])
        .collect();
    for (id, (start, slots)) in plan.vm_groups.iter().enumerate() {
        for (offset, &slot) in slots.iter().enumerate() {
            merge_ids[*start + offset][slot] = Some(id);
        }
    }
    for (i, (boxes, h)) in plan.all_boxes.into_iter().zip(plan.all_row_h).enumerate() {
        let top_inset = if i == 0 {
            row_start_reserve(&boxes)
        } else {
            0.0
        };
        let row = &tbl.row_items[i];
        let can_split =
            (!row.no_split && (row.height.is_none() || row.at_least)) || h > ctx.top - ctx.bottom;
        let band = NestedRow {
            boxes,
            table_key: key.clone(),
            merge_ids: std::mem::take(&mut merge_ids[i]),
            border: tbl.border,
            cols_total: plan.cols_total,
            dx,
            height: h,
            top_inset,
            can_split,
        };
        lines.push(CellLine {
            frame: None,
            shade: None,
            raw: Rc::new(RawLine {
                glyphs: Vec::new(),
                images: Vec::new(),
                img_h: 0.0,
                size: default_pt,
                slot_hint: 0,
                lh: h + top_inset,
                align: Align::Left,
                width: 0.0,
            }),
            nested: Some(Rc::new(band)),
            gap_before: if i == 0 { gap } else { 0.0 },
            rule: LineRule::Auto,
            image_baseline: None,
            left: 0.0,
            width: cell_w,
            para_start: true,
            widow: false,
        });
    }
}

/// Copy geometry (not all unsliced lines) for one continuation cell.
fn cell_fragment(b: &CellBox, lines: Vec<CellLine>, height: f32) -> CellBox {
    CellBox {
        x: b.x,
        w: b.w,
        lines,
        height,
        valign: VAlign::Top,
        exact_row: b.exact_row,
        shade: b.shade,
        pad_l: b.pad_l,
        pad_top: b.pad_top,
        pad_bottom: b.pad_bottom,
        edges: b.edges,
        strokes: b.strokes,
        raw_horizontal: b.raw_horizontal,
        horizontal: b.horizontal.clone(),
        vertical: b.vertical,
        explicit_edges: b.explicit_edges,
        after_gap: b.after_gap,
        spaced_frame: b.spaced_frame.clone(),
        vm_group: b.vm_group,
        merge_continues: b.merge_continues,
        vm_offset_y: 0.0,
    }
}

fn band_height(b: &CellBox, content: f32) -> f32 {
    content + b.pad_top + b.pad_bottom + b.edges[2] + b.after_gap
}

/// Split a nested cell band into an actual head and continuation. The same
/// operation recurses for an inner row inside a row. Raw line glyph storage
/// is shared, so probing a break does not duplicate text and raster data.
fn split_nested_band(line: &CellLine, budget: f32) -> Option<(CellLine, CellLine)> {
    let n = line.nested.as_ref()?;
    let max_h = budget - line.gap_before - n.top_inset;
    if !n.can_split
        || max_h <= 0.0
        || n.height <= max_h + 0.01
        || n.boxes.iter().any(|b| b.vm_group)
    {
        return None;
    }
    let mut head_boxes = Vec::with_capacity(n.boxes.len());
    let mut tail_boxes = Vec::with_capacity(n.boxes.len());
    let (mut head_h, mut tail_h) = (0.0f32, 0.0f32);
    let mut remaining = false;
    for b in &n.boxes {
        let room = max_h - band_height(b, 0.0);
        let (mut head, mut tail) = (Vec::new(), Vec::new());
        let (mut used, mut rem) = (0.0f32, 0.0f32);
        let mut cut = false;
        for cl in &b.lines {
            let step = cl.gap_before + cl.raw.lh;
            if cut {
                rem += step;
                tail.push(cl.clone());
            } else if used + step <= room + 0.01 {
                used += step;
                head.push(cl.clone());
            } else {
                cut = true;
                if let Some((first, rest)) = split_nested_band(cl, room - used) {
                    used += first.gap_before + first.raw.lh;
                    rem += rest.gap_before + rest.raw.lh;
                    head.push(first);
                    tail.push(rest);
                } else {
                    rem += step;
                    tail.push(cl.clone());
                }
            }
        }
        // Keep the first band of every nonempty inner cell aligned.
        if head.is_empty() && !b.lines.is_empty() {
            return None;
        }
        // Honor widow/orphan control of an uninterrupted paragraph in a cell.
        if let (Some(last), Some(first)) = (head.last(), tail.first()) {
            if !first.para_start && first.widow && last.nested.is_none() {
                let start = head.iter().rposition(|l| l.para_start).unwrap_or(0);
                let rest = tail.iter().take_while(|l| !l.para_start).count();
                if head.len() - start < 2 || rest < 2 {
                    if start == 0 {
                        return None;
                    }
                    let moved = head.split_off(start);
                    let h: f32 = moved.iter().map(|l| l.gap_before + l.raw.lh).sum();
                    used -= h;
                    rem += h;
                    tail.splice(0..0, moved);
                }
            }
        }
        remaining |= !tail.is_empty();
        head_h = head_h.max(band_height(b, used));
        tail_h = tail_h.max(band_height(b, rem));
        head_boxes.push(cell_fragment(b, head, used));
        tail_boxes.push(cell_fragment(b, tail, rem));
    }
    if !remaining || head_h <= 0.0 || head_h > max_h + 0.01 {
        return None;
    }
    tail_h = tail_h.max(n.height - head_h);
    let make = |boxes, height, top_inset, gap_before| {
        let mut out = line.clone();
        Rc::make_mut(&mut out.raw).lh = height + top_inset;
        out.gap_before = gap_before;
        out.nested = Some(Rc::new(NestedRow {
            boxes,
            table_key: n.table_key.clone(),
            merge_ids: n.merge_ids.clone(),
            border: n.border,
            cols_total: n.cols_total,
            dx: n.dx,
            height,
            top_inset,
            can_split: n.can_split,
        }));
        out
    };
    Some((
        make(head_boxes, head_h, n.top_inset, line.gap_before),
        make(tail_boxes, tail_h, 0.0, 0.0),
    ))
}

/// A path of (cell, line) pairs identifies a nested band inside the
/// current outer row. The same path works through arbitrarily nested tables.
type BandPath = Vec<(usize, usize)>;

struct BandLocation {
    path: BandPath,
    top: Option<f32>,
    table_key: Rc<()>,
    merge_ids: Vec<Option<usize>>,
}

fn cell_valign_gap(b: &CellBox, height: f32, taken_h: f32) -> f32 {
    let slack = (height - (b.pad_top + b.pad_bottom) - taken_h).max(0.0);
    match b.valign {
        VAlign::Top => 0.0,
        VAlign::Center => slack / 2.0,
        VAlign::Bottom => slack,
    }
}

fn locate_nested(
    band: &NestedRow,
    path: &mut BandPath,
    top: Option<f32>,
    out: &mut Vec<BandLocation>,
) {
    if band.merge_ids.iter().any(Option::is_some) {
        out.push(BandLocation {
            path: path.clone(),
            top,
            table_key: band.table_key.clone(),
            merge_ids: band.merge_ids.clone(),
        });
    }
    for (i, b) in band.boxes.iter().enumerate() {
        let height: f32 = b.lines.iter().map(|l| l.gap_before + l.raw.lh).sum();
        let mut y =
            top.map(|t| t - b.pad_top - cell_valign_gap(b, band.height, height) - b.vm_offset_y);
        for (j, line) in b.lines.iter().enumerate() {
            y = y.map(|v| v - line.gap_before);
            if let Some(child) = &line.nested {
                path.push((i, j));
                locate_nested(child, path, y.map(|v| v - child.top_inset), out);
                path.pop();
            }
            y = y.map(|v| v - line.raw.lh);
        }
    }
}

fn band_mut<'a>(boxes: &'a mut [CellBox], path: &[(usize, usize)]) -> Option<&'a mut NestedRow> {
    let (&(i, j), rest) = path.split_first()?;
    let n = Rc::make_mut(boxes.get_mut(i)?.lines.get_mut(j)?.nested.as_mut()?);
    if rest.is_empty() {
        Some(n)
    } else {
        band_mut(&mut n.boxes, rest)
    }
}

fn band_ref<'a>(boxes: &'a [CellBox], path: &[(usize, usize)]) -> Option<&'a NestedRow> {
    let (&(i, j), rest) = path.split_first()?;
    let n = boxes.get(i)?.lines.get(j)?.nested.as_deref()?;
    if rest.is_empty() {
        Some(n)
    } else {
        band_ref(&n.boxes, rest)
    }
}

/// Inner merged cells can extend across their row borders. At a physical page
/// break, carry the overflow into the FIRST continuation of the same logical
/// inner merge on the next page, just as the top-level table paginator does.
/// Never confuse a group in another nested table with the same column index.
fn defer_nested_merges(ctx: &mut Ctx, boxes: &mut [CellBox], cursors: &[usize], takes: &[usize]) {
    let mut selected = Vec::new();
    for (i, b) in boxes.iter().enumerate() {
        let mut y = ctx.y - b.pad_top - b.vm_offset_y;
        for (j, line) in b.lines.iter().enumerate().skip(cursors[i]).take(takes[i]) {
            y -= line.gap_before;
            if let Some(n) = &line.nested {
                locate_nested(n, &mut vec![(i, j)], Some(y - n.top_inset), &mut selected);
            }
            y -= line.raw.lh;
        }
    }
    if selected.is_empty() {
        return;
    }
    let mut future = Vec::new();
    for (i, b) in boxes.iter().enumerate() {
        for (j, line) in b.lines.iter().enumerate().skip(cursors[i] + takes[i]) {
            if let Some(n) = &line.nested {
                locate_nested(n, &mut vec![(i, j)], None, &mut future);
            }
        }
    }
    for loc in &selected {
        let Some(top) = loc.top else { continue };
        for (slot, group) in loc.merge_ids.iter().enumerate() {
            let Some(id) = group else { continue };
            let Some(n) = band_ref(boxes, &loc.path) else {
                continue;
            };
            let Some(b) = n.boxes.get(slot) else { continue };
            if b.lines
                .iter()
                .all(|l| l.raw.glyphs.is_empty() && l.raw.images.is_empty() && l.nested.is_none())
            {
                continue;
            }
            let height: f32 = b.lines.iter().map(|l| l.gap_before + l.raw.lh).sum();
            let shift = cell_valign_gap(b, n.height, height);
            // Keep the text inside the selected portion of its merged band.
            // The band's last displayed row may end above the page text margin.
            let floor = selected
                .iter()
                .filter(|f| {
                    Rc::ptr_eq(&f.table_key, &loc.table_key) && f.merge_ids.contains(&Some(*id))
                })
                .filter_map(|f| Some(f.top? - band_ref(boxes, &f.path)?.height + b.pad_bottom))
                .fold(f32::INFINITY, f32::min)
                .max(ctx.limit());
            let room = (top - b.pad_top - shift - b.vm_offset_y - floor).max(0.0);
            let mut used = 0.0;
            let fit = b
                .lines
                .iter()
                .take_while(|l| {
                    used += l.gap_before + l.raw.lh;
                    used <= room + 0.01
                })
                .count();
            if fit >= b.lines.len() {
                continue;
            }
            let Some((target, target_slot)) = future.iter().find_map(|f| {
                if !Rc::ptr_eq(&f.table_key, &loc.table_key) {
                    return None;
                }
                f.merge_ids
                    .iter()
                    .position(|g| g == &Some(*id))
                    .map(|i| (f, i))
            }) else {
                // No actual continuation exists on this parent row. Keep the
                // source content but diagnose the unsupported split explicitly.
                ctx.stats.skipped_tables += 1;
                continue;
            };
            let Some(source) = band_mut(boxes, &loc.path) else {
                continue;
            };
            let source = &mut source.boxes[slot];
            let rest = source.lines.split_off(fit);
            source.height = source.lines.iter().map(|l| l.gap_before + l.raw.lh).sum();
            source.valign = VAlign::Top;
            source.vm_offset_y += shift;
            let Some(dest) = band_mut(boxes, &target.path) else {
                // A deeply nested continuation may have been moved along with
                // an ancestor. Preserve source content and report the limit.
                if let Some(source) = band_mut(boxes, &loc.path) {
                    let source = &mut source.boxes[slot];
                    source.lines.extend(rest);
                    source.height = source.lines.iter().map(|l| l.gap_before + l.raw.lh).sum();
                }
                ctx.stats.skipped_tables += 1;
                continue;
            };
            let dest = &mut dest.boxes[target_slot];
            if dest
                .lines
                .iter()
                .all(|l| l.raw.glyphs.is_empty() && l.raw.images.is_empty() && l.nested.is_none())
            {
                dest.lines = rest;
            } else {
                dest.lines.splice(0..0, rest);
            }
            dest.height = dest.lines.iter().map(|l| l.gap_before + l.raw.lh).sum();
            dest.valign = VAlign::Top;
            dest.vm_offset_y = 0.0;
        }
    }
}

fn plain_rule(width: f32) -> BorderStroke {
    BorderStroke {
        kind: crate::model::BorderKind::Solid,
        width,
        color: 0,
    }
}

fn shared_rule(a: BorderStroke, b: BorderStroke, a_positive: bool) -> SharedRule {
    if a.wins_over(b) {
        SharedRule {
            stroke: a,
            outward_positive: a_positive,
        }
    } else {
        SharedRule {
            stroke: b,
            outward_positive: !a_positive,
        }
    }
}

/// Build each cell's independent declarations, then collapse only shared
/// boundaries. Horizontal intervals are intersected in physical grid order;
/// a spanning cell can have several differently painted border segments.
/// Word uses the largest top and bottom margins independently across
/// the row for vertical layout, even for direct per-cell overrides.
fn row_vertical_margins(tbl: &Table, row: &crate::model::Row) -> (f32, f32) {
    let top = tbl.cell_pad_top.unwrap_or(tbl.cell_pad_tb);
    let bottom = tbl.cell_pad_bottom.unwrap_or(tbl.cell_pad_tb);
    row.cells.iter().fold((0.0f32, 0.0f32), |(t, b), c| {
        (
            t.max(c.pad_top.or(c.pad_tb).unwrap_or(top)),
            b.max(c.pad_bottom.or(c.pad_tb).unwrap_or(bottom)),
        )
    })
}
fn table_raw_edge(tbl: &Table, row: &crate::model::Row, i: usize) -> BorderStroke {
    row.exception_borders[i]
        .or(tbl.border_strokes[i])
        .unwrap_or_else(|| plain_rule(tbl.edge_width(i)))
}

fn spaced_side_inset(
    tbl: &Table,
    row: &crate::model::Row,
    cell: &Cell,
    space: f32,
    side: usize,
    outer_edge: bool,
    half: f32,
) -> f32 {
    if !outer_edge {
        return space + half;
    }
    if cell.borders[side].is_some() {
        2.0 * space + half
    } else {
        (2.0 * space + table_raw_edge(tbl, row, side).effective_width() - half).max(0.0)
    }
}

fn resolve_cell_rules(
    tbl: &Table,
    cols: &[f32],
    body_w: f32,
    vm_groups: &[(usize, Vec<usize>)],
    compat_mode: u32,
) -> Vec<Vec<CellRulePlan>> {
    let mut rows: Vec<Vec<CellRulePlan>> = tbl
        .row_items
        .iter()
        .enumerate()
        .map(|(ri, row)| {
            let (row_top_pad, _) = row_vertical_margins(tbl, row);
            let spacing = tbl.row_spacing(row);
            let mut col = 0usize;
            let mut x = 0.0f32;
            row.cells
                .iter()
                .enumerate()
                .map(|(ci, c)| {
                    let span = c.span.max(1);
                    let mut w: f32 = (0..span)
                        .map(|i| cols.get(col + i).copied().unwrap_or(0.0))
                        .sum();
                    if w <= 0.0 {
                        w = c.width.unwrap_or(body_w);
                    }
                    col += span;
                    let sides = if spacing.is_some() {
                        [4, 5, 4, 5]
                    } else {
                        [
                            if ri == 0 { 0 } else { 4 },
                            if ci == 0 { 1 } else { 5 },
                            if ri + 1 == tbl.row_items.len() { 2 } else { 4 },
                            if ci + 1 == row.cells.len() { 3 } else { 5 },
                        ]
                    };
                    let inherited = |i: usize| table_raw_edge(tbl, row, sides[i]);
                    let raw: [BorderStroke; 4] = std::array::from_fn(|i| {
                        if i == 0 && compat_mode < 15 {
                            if let Some(s) = c.legacy_top_border {
                                return s.unwrap_or_else(|| inherited(i));
                            }
                        }
                        if let Some(w) = c.borders[i] {
                            c.border_strokes[i].unwrap_or_else(|| plain_rule(w))
                        } else {
                            inherited(i)
                        }
                    });
                    let (cell_x, cell_w) = if let Some(space) = spacing {
                        // Space is half the inter-cell gap. Grid centers retain their
                        // original positions; the independently painted borders move in.
                        let l = spaced_side_inset(
                            tbl,
                            row,
                            c,
                            space,
                            1,
                            ci == 0,
                            raw[1].effective_width() * 0.5,
                        );
                        let r = spaced_side_inset(
                            tbl,
                            row,
                            c,
                            space,
                            3,
                            ci + 1 == row.cells.len(),
                            raw[3].effective_width() * 0.5,
                        );
                        let scale = if l + r > (w - 0.5).max(0.0) {
                            (w - 0.5).max(0.0) / (l + r).max(0.01)
                        } else {
                            1.0
                        };
                        (x + l * scale, (w - (l + r) * scale).max(0.5))
                    } else {
                        (x, w)
                    };
                    let result = CellRulePlan {
                        x: cell_x,
                        w: cell_w,
                        raw,
                        top_pad: row_top_pad,
                        horizontal_metric: [raw[0].effective_width(), raw[2].effective_width()],
                        horizontal: [None, None],
                        vertical: [None, None],
                    };
                    x += w;
                    result
                })
                .collect()
        })
        .collect();
    for (start, indices) in vm_groups {
        for (k, pair) in indices.windows(2).enumerate() {
            rows[start + k][pair[0]].raw[2] = plain_rule(0.0);
            rows[start + k + 1][pair[1]].raw[0] = plain_rule(0.0);
            rows[start + k][pair[0]].horizontal_metric[1] = 0.0;
            rows[start + k + 1][pair[1]].horizontal_metric[0] = 0.0;
        }
    }
    // Keep text padding from the cell's original declared side: Word does
    // not widen a losing cell's zero margin merely because its neighbor wins.
    for (ri, row) in rows.iter_mut().enumerate() {
        if tbl.row_spacing(&tbl.row_items[ri]).is_some() {
            continue;
        }
        for i in 0..row.len().saturating_sub(1) {
            let a = row[i].raw[3];
            let b = row[i + 1].raw[1];
            if (a.width > 0.0 || b.width > 0.0) && (a != b || a.needs_paint()) {
                row[i].vertical[1] = Some(shared_rule(a, b, true));
                row[i + 1].vertical[0] = Some(SharedRule {
                    stroke: plain_rule(0.0),
                    outward_positive: false,
                });
            }
        }
    }
    // For each boundary, sweep the union of the two ordered row partitions
    // in O(number of cells), retaining all unmatched outer intervals.
    for ri in 0..rows.len().saturating_sub(1) {
        if tbl.row_spacing(&tbl.row_items[ri]).is_some()
            || tbl.row_spacing(&tbl.row_items[ri + 1]).is_some()
        {
            continue;
        }
        let (before, after) = rows.split_at_mut(ri + 1);
        let upper = &mut before[ri];
        let lower = &mut after[0];
        if upper.is_empty() || lower.is_empty() {
            continue;
        }
        let common = upper[0].raw[2];
        if !common.needs_paint()
            && upper.iter().all(|c| c.raw[2] == common)
            && lower.iter().all(|c| c.raw[0] == common)
        {
            continue;
        }
        let mut u = vec![Vec::new(); upper.len()];
        let mut l = vec![Vec::new(); lower.len()];
        let mut um = vec![0.0f32; upper.len()];
        let mut lm = vec![0.0f32; lower.len()];
        let (mut i, mut j) = (0usize, 0usize);
        let mut x = 0.0f32;
        let mut shared = false;
        while i < upper.len() || j < lower.len() {
            let ue = upper.get(i).map(|c| c.x + c.w).unwrap_or(f32::INFINITY);
            let le = lower.get(j).map(|c| c.x + c.w).unwrap_or(f32::INFINITY);
            let end = ue.min(le);
            let has_u = i < upper.len();
            let has_l = j < lower.len();
            if end > x + 0.0001 {
                let a = upper
                    .get(i)
                    .map(|c| c.raw[2])
                    .unwrap_or_else(|| plain_rule(0.0));
                let b = lower
                    .get(j)
                    .map(|c| c.raw[0])
                    .unwrap_or_else(|| plain_rule(0.0));
                if has_u && has_l && (a.width > 0.0 || b.width > 0.0) && (a != b || a.needs_paint())
                {
                    shared = true;
                }
                let rule = shared_rule(a, b, false);
                // Word sizes the boundary independently of the visible winner:
                // the lower row's original top rule must fit, and any wider
                // losing upper rule can overlap the lower cell's top margin.
                let below_pad = lower.get(j).map(|c| c.top_pad).unwrap_or(0.0);
                let metric = b.effective_width().max(a.effective_width() - below_pad);
                if has_u {
                    um[i] = um[i].max(metric);
                }
                if has_l {
                    lm[j] = lm[j].max(metric);
                }
                if rule.stroke.width > 0.0 {
                    let run = RuleRun {
                        x,
                        w: end - x,
                        rule,
                    };
                    if has_u {
                        u[i].push(run);
                    }
                    if has_l {
                        l[j].push(run);
                    }
                }
            }
            x = end;
            if ue <= end + 0.0001 {
                i += 1;
            }
            if le <= end + 0.0001 {
                j += 1;
            }
        }
        if shared {
            for ((cell, runs), metric) in upper.iter_mut().zip(u).zip(um) {
                cell.horizontal[1] = Some(runs);
                cell.horizontal_metric[1] = metric;
            }
            for ((cell, runs), metric) in lower.iter_mut().zip(l).zip(lm) {
                cell.horizontal[0] = Some(runs);
                cell.horizontal_metric[0] = metric;
            }
        }
    }
    rows
}

fn plan_table(
    ctx: &mut Ctx,
    tbl: &Table,
    fonts: &Fonts<'_>,
    default_pt: f32,
    body_w: f32,
    depth: usize,
) -> Option<TablePlan> {
    if tbl.row_items.is_empty() || depth >= MAX_TABLE_DEPTH {
        ctx.stats.skipped_tables += 1;
        return None;
    }
    ctx.stats.tables += 1;
    let frames_allowed = depth == 0 && tbl.simple_cell_frames();

    let mut cols = resolve_cols(
        tbl,
        body_w,
        fonts,
        default_pt,
        &ctx.page_refs,
        ctx.default_tab,
        ctx.compat_mode,
    );
    // An inner table's containing region is the padded outer cell, not the page.
    // Constrain overwide grids rather than allowing them to cover adjacent cells.
    if depth > 0 {
        let sum: f32 = cols.iter().sum();
        if sum > body_w && sum > 0.0 {
            let scale = body_w / sum;
            for col in &mut cols {
                *col *= scale;
            }
        }
    }
    let pad_l = tbl.cell_pad_l;
    let pad_r = tbl.cell_pad_r;
    let pad_top = tbl.cell_pad_top.unwrap_or(tbl.cell_pad_tb);
    let pad_bottom = tbl.cell_pad_bottom.unwrap_or(tbl.cell_pad_tb);
    let cols_total: f32 = cols.iter().sum();

    // Collect multi-row `vMerge` groups by matching grid column and span on continuation rows.
    let find_slot = |r: usize, col0: usize, span: usize| -> Option<usize> {
        let mut gc = 0usize;
        for (ci, c) in tbl.row_items[r].cells.iter().enumerate() {
            let s = c.span.max(1);
            if gc == col0 && s == span {
                return Some(ci);
            }
            if gc > col0 {
                return None;
            }
            gc += s;
        }
        None
    };
    let mut vm_in_group: Vec<Vec<bool>> = tbl
        .row_items
        .iter()
        .map(|r| vec![false; r.cells.len()])
        .collect();
    let mut vm_has_next = vm_in_group.clone();
    let mut vm_groups: Vec<(usize, Vec<usize>)> = Vec::new();
    for ri in 0..tbl.row_items.len() {
        let mut col0 = 0usize;
        for (ci, cell) in tbl.row_items[ri].cells.iter().enumerate() {
            let span = cell.span.max(1);
            if cell.vmerge == Some(true) {
                let mut indices = vec![ci];
                let mut rj = ri + 1;
                while rj < tbl.row_items.len() {
                    let next = find_slot(rj, col0, span)
                        .filter(|&cj| tbl.row_items[rj].cells[cj].vmerge == Some(false));
                    match next {
                        Some(cj) => {
                            indices.push(cj);
                            rj += 1;
                        }
                        None => break,
                    }
                }
                if indices.len() > 1 {
                    for (k, &slot) in indices.iter().enumerate() {
                        vm_in_group[ri + k][slot] = true;
                        vm_has_next[ri + k][slot] = k + 1 < indices.len();
                    }
                    vm_groups.push((ri, indices));
                }
            }
            col0 += span;
        }
    }

    let cell_rules = resolve_cell_rules(tbl, &cols, body_w, &vm_groups, ctx.compat_mode);
    let mut all_boxes: Vec<Vec<CellBox>> = Vec::with_capacity(tbl.row_items.len());
    for (ri, row) in tbl.row_items.iter().enumerate() {
        let (row_top_pad, row_bottom_pad) = row_vertical_margins(tbl, row);
        let mut boxes: Vec<CellBox> = Vec::new();
        for (ci, cell) in row.cells.iter().enumerate() {
            let rule = &cell_rules[ri][ci];
            let (x, w) = (rule.x, rule.w);

            let c_l = cell.pad_l.unwrap_or(pad_l);
            let c_r = cell.pad_r.unwrap_or(pad_r);
            let (c_top, c_bottom) = if vm_in_group[ri][ci] {
                (
                    cell.pad_top.or(cell.pad_tb).unwrap_or(pad_top),
                    cell.pad_bottom.or(cell.pad_tb).unwrap_or(pad_bottom),
                )
            } else {
                (row_top_pad, row_bottom_pad)
            };
            let mut edges = rule.raw.map(BorderStroke::effective_width);
            let strokes = rule.raw.map(|s| s.needs_paint().then_some(s));
            edges[0] = rule.horizontal_metric[0];
            edges[2] = rule.horizontal_metric[1];
            // Each side's horizontal inset from its border center is at least half the border
            // thickness and at least the cell margin; Word deducts no extra border width.
            let spaced = tbl.row_spacing(row);
            let inset = |pad: f32, edge: f32| {
                if spaced.is_some_and(|v| v > 0.0) {
                    pad + edge * 0.5
                } else {
                    pad.max(edge * 0.5)
                }
            };
            let pad_l_w = inset(c_l, edges[1]);
            let pad_r_w = inset(c_r, edges[3]);
            let mut lines: Vec<CellLine> = Vec::new();
            let cell_w = (w - pad_l_w - pad_r_w).max(1.0);
            let mut prev: Option<&crate::model::Paragraph> = None;
            let mut content = cell.content().peekable();
            while let Some(block) = content.next() {
                match block {
                    CellContent::Para(p) => {
                        let gap0 = paragraph_gap(prev, p);
                        let frame = if frames_allowed && tbl.cell_frame_row_supported(row, cell) {
                            p.cell_bottom_frame().map(|edge| {
                                let joins = content.peek().is_some_and(|next|
                                    matches!(next, CellContent::Para(q) if q.cell_bottom_frame().is_some() && same_frame(p,q)));
                                CellParagraphFrame { bottom: if joins { None } else { Some(edge) } }
                            })
                        } else {
                            None
                        };
                        append_cell_para(
                            ctx,
                            p,
                            fonts,
                            default_pt,
                            &mut lines,
                            CellParagraphLayout {
                                cell_w,
                                gap0,
                                frame,
                            },
                        );
                        prev = Some(p);
                    }
                    CellContent::Table(t) => {
                        let gap = prev
                            .filter(|p| !p.contextual)
                            .map(|p| p.after.max(0.0))
                            .unwrap_or(0.0);
                        append_nested_table(
                            ctx,
                            t,
                            fonts,
                            default_pt,
                            cell_w,
                            depth + 1,
                            gap,
                            &mut lines,
                        );
                        prev = None;
                    }
                }
            }
            if lines.is_empty() {
                lines.push(CellLine {
                    frame: None,
                    shade: None,
                    raw: Rc::new(RawLine {
                        glyphs: Vec::new(),
                        images: Vec::new(),
                        img_h: 0.0,
                        size: default_pt,
                        slot_hint: 0,
                        lh: default_pt * fonts.base_lh[0],
                        align: Align::Left,
                        width: 0.0,
                    }),
                    nested: None,
                    gap_before: 0.0,
                    rule: LineRule::Auto,
                    image_baseline: None,
                    left: 0.0,
                    width: (w - pad_l_w - pad_r_w).max(1.0),
                    para_start: true,
                    widow: false,
                });
            }
            let lines_h: f32 = lines.iter().map(|cl| cl.gap_before + cl.raw.lh).sum();
            // With contextualSpacing the trailing space-after is suppressed at the cell end.
            let trailing_after = cell
                .last_paragraph()
                .filter(|p| !p.contextual)
                .map(|p| p.after.max(0.0))
                .unwrap_or(0.0);
            let content_h = lines_h + trailing_after;

            boxes.push(CellBox {
                x,
                w,
                lines,
                height: content_h,
                valign: if ctx.compat_mode < 15 {
                    cell.legacy_valign.unwrap_or(cell.valign)
                } else {
                    cell.valign
                },
                exact_row: row.height.is_some() && !row.at_least,
                shade: cell.paint(),
                pad_l: pad_l_w,
                pad_top: c_top,
                pad_bottom: c_bottom,
                edges,
                strokes,
                raw_horizontal: [rule.raw[0].effective_width(), rule.raw[2].effective_width()],
                horizontal: rule.horizontal.clone(),
                vertical: rule.vertical,
                explicit_edges: spaced.is_some()
                    || rule.horizontal.iter().any(Option::is_some)
                    || rule.vertical.iter().any(Option::is_some)
                    || tbl.has_distinct_edges()
                    || row.exception_borders.iter().any(Option::is_some)
                    || strokes.iter().any(Option::is_some)
                    || cell.borders.iter().any(Option::is_some),
                after_gap: 0.0,
                spaced_frame: None,
                vm_group: vm_in_group[ri][ci],
                merge_continues: vm_has_next[ri][ci],
                vm_offset_y: 0.0,
            });
        }
        all_boxes.push(boxes);
    }

    // Separate the row's inner geometry from the following gap and table frame.
    // Keeping the gap in the same planned band preserves the pagination budget.
    for ri in 0..all_boxes.len() {
        let row = &tbl.row_items[ri];
        let next = tbl.row_items.get(ri + 1);
        let spacing = tbl.row_spacing(row);
        let next_spacing = next.and_then(|r| tbl.row_spacing(r));
        let next_top = all_boxes.get(ri + 1).map_or(0.0, |b| row_top_rule(b));
        let inner_top = row_top_rule(&all_boxes[ri]);
        let inner_bot = all_boxes[ri]
            .iter()
            .map(|b| b.edges[2])
            .fold(0.0f32, f32::max);
        let (frame, tail) = if let Some(space) = spacing {
            let outer = std::array::from_fn(|i| table_raw_edge(tbl, row, i));
            let ot = outer[0].effective_width();
            let ob = outer[2].effective_width();
            let direct_top = row.cells.iter().any(|c| c.borders[0].is_some());
            let direct_bot = row.cells.iter().any(|c| c.borders[2].is_some());
            let start_extra = 2.0 * space
                + ot
                + if direct_top {
                    0.0
                } else {
                    (ot - inner_top).max(0.0)
                };
            let tail = if next.is_some() {
                space + next_spacing.unwrap_or(0.0) + next_top
            } else {
                2.0 * space
                    + ob
                    + if direct_bot {
                        0.0
                    } else {
                        (ob - inner_bot).max(0.0)
                    }
            };
            (
                Some(Rc::new(SpacedFrame {
                    outer,
                    start_extra,
                    space,
                    first: ri == 0,
                    half_start: false,
                    last: next.is_none(),
                })),
                tail,
            )
        } else {
            (None, next_spacing.unwrap_or(0.0))
        };
        for b in &mut all_boxes[ri] {
            b.after_gap = tail;
            b.spaced_frame = frame.clone();
        }
    }
    let fallback_lh = ctx.line_h(default_pt, 0);
    let row_height_of = |ri: usize, boxes: &[CellBox]| -> f32 {
        let row = &tbl.row_items[ri];
        let content_h = boxes
            .iter()
            .filter(|b| !b.vm_group)
            .fold(0.0f32, |a, b| a.max(b.height + (b.pad_top + b.pad_bottom)));
        // Text starts below the top rule. A following row or paragraph starts
        // below the bottom rule, including the final outer rule.
        let own_bot = boxes.iter().map(|b| b.edges[2]).fold(0.0f32, f32::max);
        let next_top = all_boxes
            .get(ri + 1)
            .map(|next| row_top_rule(next))
            .unwrap_or(0.0);
        let tail = row_after_gap(boxes);
        let top_rule = row_top_rule(boxes);
        if let Some(frame) = boxes.first().and_then(|b| b.spaced_frame.as_ref()) {
            let natural = content_h + own_bot + tail;
            return if let Some(h) = row.height {
                if row.at_least {
                    natural.max(
                        h + own_bot
                            + tail
                            + boxes
                                .iter()
                                .filter(|b| !b.vm_group)
                                .map(|b| b.pad_top + b.pad_bottom)
                                .fold(0.0f32, f32::max),
                    )
                } else {
                    let bottom_pad = boxes
                        .iter()
                        .filter(|b| !b.vm_group)
                        .map(|b| b.pad_bottom)
                        .fold(0.0f32, f32::max);
                    let exact = if frame.last {
                        h - top_rule - own_bot + bottom_pad + tail
                    } else {
                        h + bottom_pad
                    };
                    natural.max(exact)
                }
            } else {
                natural.max(0.01)
            };
        }
        let bot_rule = own_bot.max(next_top);
        let mut row_h = content_h + bot_rule;
        if let Some(h) = row.height {
            row_h = if row.at_least {
                // A minimum row height measures the interior, before the bottom rule.
                row_h.max(h + bot_rule)
            } else {
                // An exact row measures from the outside of its top rule to
                // the inside of the bottom rule. Our cursor is inside the top.
                let bottom_pad = boxes
                    .iter()
                    .filter(|b| !b.vm_group)
                    .map(|b| b.pad_bottom)
                    .fold(0.0f32, f32::max);
                (h - top_rule + bot_rule + bottom_pad).max(content_h + bot_rule)
            };
        }
        if row_h <= 0.0 {
            fallback_lh + tail
        } else {
            row_h + tail
        }
    };

    let mut all_row_h: Vec<f32> = all_boxes
        .iter()
        .enumerate()
        .map(|(ri, boxes)| row_height_of(ri, boxes))
        .collect();

    for (start, indices) in &vm_groups {
        let ri0 = *start;
        let ri_end = ri0 + indices.len() - 1;
        let group_h_sum: f32 = all_row_h[ri0..=ri_end].iter().sum();
        let (cell_h, pad_sum, taken_h) = {
            let b = &all_boxes[ri0][indices[0]];
            (
                b.height + b.pad_top + b.pad_bottom,
                b.pad_top + b.pad_bottom,
                b.height,
            )
        };
        if cell_h > group_h_sum {
            all_row_h[ri_end] += cell_h - group_h_sum;
        }
        let total_h: f32 = all_row_h[ri0..=ri_end].iter().sum();
        let b = &mut all_boxes[ri0][indices[0]];
        // Separated merged cells center within their visible interior, not the bottom stroke.
        let merged_end_rule = if b.spaced_frame.is_some() {
            cell_rules[ri_end][indices[indices.len() - 1]].raw[2].effective_width()
        } else {
            0.0
        };
        let slack = (total_h - pad_sum - taken_h - merged_end_rule).max(0.0);
        let want_gap = match b.valign {
            VAlign::Top => 0.0,
            VAlign::Center => slack * 0.5,
            VAlign::Bottom => slack,
        };
        // Compensate for what place_segment already applies for this row's own height.
        let row_slack = (all_row_h[ri0] - pad_sum - taken_h).max(0.0);
        let row_gap = match b.valign {
            VAlign::Top => 0.0,
            VAlign::Center => row_slack * 0.5,
            VAlign::Bottom => row_slack,
        };
        b.vm_offset_y = want_gap - row_gap;
    }

    Some(TablePlan {
        all_boxes,
        all_row_h,
        vm_groups,
        cols_total,
    })
}

fn simple_column_table(ctx: &Ctx, tbl: &Table) -> bool {
    if !ctx.columns.active()
        || ctx.columns.unequal()
        || !ctx.fn_cache.is_empty()
        || !ctx.wrap_bands.is_empty()
        || !tbl.fixed_layout
        || tbl.cols.is_empty()
        || tbl.row_items.is_empty()
    {
        return false;
    }
    let width = tbl.edge_width(0);
    let uniform = |edge: Option<BorderStroke>| {
        edge.is_none_or(|e| {
            e.kind == crate::model::BorderKind::Solid
                && e.color == 0
                && (e.effective_width() - width).abs() < 0.01
        })
    };
    if (0..6).any(|i| (tbl.edge_width(i) - width).abs() > 0.01 || !uniform(tbl.border_strokes[i])) {
        return false;
    }
    tbl.row_items.iter().all(|r| {
        !r.header
            && tbl.row_spacing(r).is_none()
            && r.exception_borders.iter().all(Option::is_none)
            && r.cells.len() == tbl.cols.len()
            && r.cells.iter().all(|c| {
                c.span <= 1
                    && c.vmerge.is_none()
                    && c.nested_tables.is_empty()
                    && c.borders.iter().all(Option::is_none)
                    && c.border_strokes.iter().all(Option::is_none)
                    && c.legacy_top_border.is_none()
                    && c.paras.iter().all(|p| {
                        !p.keep_next
                            && !p.keep_lines
                            && !p.page_break_before
                            && p.bookmarks.is_empty()
                            && !p.borders.active()
                            && !p
                                .runs
                                .iter()
                                .any(|r| r.note.is_some() || r.image.is_some() || r.math.is_some())
                    })
            })
    })
}
fn record_column_row(
    ctx: &mut Ctx,
    start_line: usize,
    start_rect: usize,
    row_h: f32,
    row_gap: f32,
    row_start: f32,
    eligible: bool,
) {
    if !ctx.columns.active() {
        return;
    }
    if !eligible {
        ctx.columns.balance_ok = false;
        return;
    }
    ctx.columns.placed.push(ColumnLine {
        index: start_line,
        line_count: ctx.lines.len() - start_line,
        rect_index: start_rect,
        rect_count: ctx.rects.len() - start_rect,
        row_gap,
        row_start,
        row: true,
        column: ctx.columns.index,
        top: ctx.y,
        height: row_h,
        meta: None,
    });
}
fn layout_table(
    ctx: &mut Ctx,
    tbl: &Table,
    fonts: &Fonts<'_>,
    default_pt: f32,
    table_gap: f32,
    balance_table: bool,
) {
    let body_w = ctx.body_w;
    let Some(TablePlan {
        mut all_boxes,
        mut all_row_h,
        vm_groups,
        cols_total,
    }) = plan_table(ctx, tbl, fonts, default_pt, body_w, 0)
    else {
        return;
    };
    // Leading tblHeader rows replay at the top of each new page.
    let mut head_rows: Vec<(Vec<CellBox>, f32)> = Vec::new();
    // Rows stay bound to the next row when marked keepNext in their paragraphs or as header rows.
    // A row only needs to fit beside the first line of the next row, not the whole next row.
    let row_keep_next: Vec<bool> = tbl
        .row_items
        .iter()
        .map(|row| {
            row.header
                || row
                    .cells
                    .iter()
                    .any(|c| c.last_paragraph().is_some_and(|p| p.keep_next))
        })
        .collect();
    let first_line_h = |boxes: &[CellBox]| -> f32 {
        boxes
            .iter()
            .filter_map(|b| {
                b.lines
                    .first()
                    .map(|l| l.gap_before + l.raw.lh + b.pad_top + b.pad_bottom)
            })
            .fold(0.0f32, f32::max)
    };

    let mut deferred_vm: Vec<Vec<(usize, Vec<CellLine>)>> = vec![Vec::new(); tbl.row_items.len()];
    let mut vm_next_slot: Vec<Vec<Option<usize>>> = tbl
        .row_items
        .iter()
        .map(|r| vec![None; r.cells.len()])
        .collect();
    for (start, indices) in &vm_groups {
        for k in 0..indices.len().saturating_sub(1) {
            vm_next_slot[start + k][indices[k]] = Some(indices[k + 1]);
        }
    }

    let mut in_head = true;
    let mut spaced_end = None;
    for (ri, row) in tbl.row_items.iter().enumerate() {
        let row_h = all_row_h[ri];
        // On a fresh page the top border is drawn inside the page top margin, so the first row's
        // inner top starts below that top rule rather than on the page margin line.
        if ri == 0 && row_start_reserve(&all_boxes[ri]) > 0.0 {
            ctx.y -= row_start_reserve(&all_boxes[ri]);
        }
        let page_h = ctx.region_top() - ctx.limit();
        let avail_now = ctx.y - ctx.limit();
        if row_keep_next[ri] && !ctx.flow_empty() {
            let mut need = 0.0f32;
            let mut k = ri;
            while k < tbl.row_items.len() && row_keep_next[k] {
                need += all_row_h[k];
                k += 1;
            }
            if k < tbl.row_items.len() {
                let nk = if tbl.row_items[k].no_split
                    || (tbl.row_items[k].height.is_some() && !tbl.row_items[k].at_least)
                {
                    all_row_h[k]
                } else {
                    first_line_h(&all_boxes[k])
                };
                need += nk;
            }
            if need <= page_h + 0.01 && need > avail_now + 0.01 && ctx.region_has_items() {
                new_page(
                    ctx,
                    tbl,
                    &head_rows,
                    cols_total,
                    &mut all_boxes[ri],
                    &mut spaced_end,
                    true,
                );
            }
        }
        // Deliver merged-cell lines deferred from the previous page onto this continuation row.
        for (slot, mut lines) in deferred_vm[ri].drain(..) {
            if slot >= all_boxes[ri].len() || lines.is_empty() {
                continue;
            }
            let b = &mut all_boxes[ri][slot];
            if b.lines
                .iter()
                .all(|cl| cl.raw.glyphs.is_empty() && cl.nested.is_none())
            {
                b.lines = lines;
            } else {
                b.lines.append(&mut lines);
            }
            b.height = b.lines.iter().map(|cl| cl.gap_before + cl.raw.lh).sum();
            b.valign = VAlign::Top;
            b.vm_offset_y = 0.0;
            let need_h = b.height + (b.pad_top + b.pad_bottom) + 0.75;
            if all_row_h[ri] < need_h {
                all_row_h[ri] = need_h;
            }
        }

        // A vertical-merge cell starts its text in the restart row and flows down across the merged
        // band. If that band crosses a page boundary, lines that fall below the current page bottom
        // continue on the next page inside the first continuation row rather than past the margin.
        // Only partial spills move; rows whose first merged line also sits at the margin keep the
        // normal row placement untouched.
        if all_row_h[ri] <= ctx.y - ctx.limit() + 0.01 {
            for slot in 0..all_boxes[ri].len() {
                let Some(next_slot) = vm_next_slot[ri][slot] else {
                    continue;
                };
                if ri + 1 >= tbl.row_items.len() {
                    continue;
                }
                let (avail_y, shift_y_orig) = {
                    let b = &all_boxes[ri][slot];
                    let slack = (all_row_h[ri] - (b.pad_top + b.pad_bottom) - b.height).max(0.0);
                    let shift_y = match b.valign {
                        VAlign::Top => 0.0,
                        VAlign::Center => slack * 0.5,
                        VAlign::Bottom => slack,
                    };
                    (
                        (ctx.y - b.pad_top - shift_y - b.vm_offset_y - ctx.limit()).max(0.0),
                        shift_y,
                    )
                };
                let mut acc = 0.0f32;
                let mut n_fit = 0usize;
                for cl in &all_boxes[ri][slot].lines {
                    acc += cl.gap_before + cl.raw.lh;
                    if acc <= avail_y + 0.01 {
                        n_fit += 1;
                    } else {
                        break;
                    }
                }
                let total = all_boxes[ri][slot].lines.len();
                if n_fit > 0 && n_fit < total {
                    let b = &mut all_boxes[ri][slot];
                    let rest = b.lines.split_off(n_fit);
                    let rest_h: f32 = rest.iter().map(|cl| cl.gap_before + cl.raw.lh).sum();
                    b.height = (b.height - rest_h).max(0.0);
                    b.valign = VAlign::Top;
                    b.vm_offset_y += shift_y_orig;
                    deferred_vm[ri + 1].push((next_slot, rest));
                }
            }
        }

        let mut boxes = std::mem::take(&mut all_boxes[ri]);

        if in_head && row.header {
            head_rows.push((boxes.clone(), row_h));
        } else {
            in_head = false;
        }

        let page_h = ctx.region_top() - ctx.limit();
        let avail = ctx.y - ctx.limit();
        let mut cursors = vec![0usize; boxes.len()];
        let whole_takes: Vec<usize> = boxes.iter().map(|b| b.lines.len()).collect();
        let indivisible_row = balance_table
            && (row.no_split
                || (row.height.is_some() && !row.at_least)
                || boxes.iter().all(|b| b.lines.len() <= 1));
        let row_fresh = segment_notes(ctx, &boxes, &cursors, &whole_takes);
        let row_area = ctx.fn_area(&row_fresh);
        let row_min = ctx.fn_min_area(&row_fresh);

        // Word lets the separated frame extend below the body margin when
        // the cell perimeter itself fits. It does not reserve the next
        // row's top stroke on the old page.
        let fit_h = if row_area <= 0.0 {
            if let Some(f) = boxes
                .first()
                .and_then(|b| b.spaced_frame.as_ref())
                .filter(|f| !f.last)
            {
                // At a page boundary a nonfinal row closes with half the
                // spacing. A complete table retains its full bottom gap.
                (row_h - row_after_gap(&boxes) + f.space + f.outer[2].effective_width()).min(row_h)
            } else {
                row_h
            }
        } else {
            row_h
        };
        if fit_h <= avail && fit_h <= page_h && ctx.body_line_fits(ctx.y, fit_h, row_area, row_min)
        {
            commit_notes(ctx, &row_fresh);
            let start_line = ctx.lines.len();
            let start_rect = ctx.rects.len();
            place_segment(
                ctx,
                tbl,
                &boxes,
                &whole_takes,
                &mut cursors,
                row_h,
                cols_total,
                true,
                &mut spaced_end,
            );
            let reserve = row_start_reserve(&boxes);
            record_column_row(
                ctx,
                start_line,
                start_rect,
                row_h,
                if ri == 0 { table_gap + reserve } else { 0.0 },
                reserve,
                indivisible_row,
            );
            ctx.y -= row_h;
        } else if (row.height.is_some()
            && !row.at_least
            && (row_h <= page_h
                || !boxes
                    .iter()
                    .any(|b| b.lines.iter().any(|cl| cl.nested.is_some()))))
            || ((row.no_split || indivisible_row) && row_h <= page_h)
        {
            // The row must stay whole: exact height, or cantSplit. A row taller than the page
            // still splits, or it would never fit.
            if ctx.region_has_items() {
                new_page(
                    ctx,
                    tbl,
                    &head_rows,
                    cols_total,
                    &mut boxes,
                    &mut spaced_end,
                    true,
                );
            }
            commit_notes(ctx, &row_fresh);
            let start_line = ctx.lines.len();
            let start_rect = ctx.rects.len();
            place_segment(
                ctx,
                tbl,
                &boxes,
                &whole_takes,
                &mut cursors,
                row_h,
                cols_total,
                true,
                &mut spaced_end,
            );
            let reserve = row_start_reserve(&boxes);
            record_column_row(
                ctx,
                start_line,
                start_rect,
                row_h,
                if ri == 0 { table_gap + reserve } else { 0.0 },
                reserve,
                indivisible_row,
            );
            ctx.y -= row_h;
        } else {
            if ctx.columns.active() {
                ctx.columns.balance_ok = false;
            }
            // Rows may split: cut at whole lines inside the remaining space; slices share row borders.
            let mut retried = false;
            let mut placed_h = 0.0f32;
            let content_h_row = boxes
                .iter()
                .filter(|b| !b.vm_group)
                .fold(0.0f32, |a, b| a.max(b.height + (b.pad_top + b.pad_bottom)));
            let seg_rule =
                boxes.iter().map(|b| b.edges[2]).fold(0.0f32, f32::max) + row_after_gap(&boxes);
            // A row framed on only its top or sides still uses Word's minimum
            // slice height, including when its bottom is nil before a vMerge
            // continuation. The frame's existence is independent of its paint.
            let framed_row = boxes.iter().any(|b| b.edges.iter().any(|&w| w > 0.0));
            loop {
                let remaining: usize = boxes
                    .iter()
                    .enumerate()
                    .map(|(i, b)| b.lines.len() - cursors[i])
                    .sum();
                if remaining == 0 {
                    break;
                }
                let pad = boxes
                    .iter()
                    .filter(|b| !b.vm_group)
                    .map(|b| b.pad_top + b.pad_bottom)
                    .fold(0.0f32, f32::max);
                let mut takes = vec![0usize; boxes.len()];
                let mut heights = vec![0.0f32; boxes.len()];
                let mut splits: Vec<Option<BandSplit>> = vec![None; boxes.len()];
                // An explicit `atLeast` line spacing in a non-vm cell sets a minimum line-band
                // height for the row slice budget (images or oversized glyph metrics do not).
                let atleast_floor = boxes
                    .iter()
                    .enumerate()
                    .filter(|(i, b)| !b.vm_group && cursors[*i] < b.lines.len())
                    .fold(0.0f32, |a, (i, b)| match b.lines[cursors[i]].rule {
                        crate::model::LineRule::AtLeast(pt) => a.max(pt),
                        _ => a,
                    });
                let line_step = |cl: &CellLine| {
                    let lh = if matches!(cl.rule, crate::model::LineRule::Exact(_)) {
                        cl.raw.lh
                    } else {
                        let reserve = cl.frame.map_or(0., |f| edge_room(f.bottom, false));
                        (cl.raw.lh - reserve).max(atleast_floor) + reserve
                    };
                    cl.gap_before + lh
                };
                // A slice brings the footnotes referenced by its lines; reserve that area and
                // re-trim the line counts until the reserved area and the line set agree.
                let mut slice_area = ctx.fn_area(&[]);
                for _ in 0..4 {
                    let avail = (ctx.y - ctx.bottom - slice_area).max(0.0);
                    takes.fill(0);
                    splits.fill(None);
                    for (i, b) in boxes.iter().enumerate() {
                        let budget = (avail - b.pad_top - b.pad_bottom - seg_rule).max(0.0);
                        let cursor = cursors[i];
                        if b.vm_group {
                            // Merged-band lines flow down from this row's top across the merge band
                            // and never inflate the slice height of a single row.
                            takes[i] = b.lines.len() - cursor;
                            heights[i] = 0.0;
                            continue;
                        }
                        let mut h = 0.0f32;
                        while cursor + takes[i] < b.lines.len() {
                            let cl = &b.lines[cursor + takes[i]];
                            let step = line_step(cl);
                            if h + step > budget + 0.01 {
                                if let Some((head, tail)) = split_nested_band(cl, budget - h) {
                                    let idx = cursor + takes[i];
                                    h += line_step(&head);
                                    takes[i] += 1;
                                    splits[i] = Some((idx, head, tail));
                                }
                                break;
                            }
                            h += step;
                            takes[i] += 1;
                        }
                        // Honor paragraph widow/orphan control when a row slice splits a paragraph.
                        if splits[i].is_none() && takes[i] > 0 && cursor + takes[i] < b.lines.len()
                        {
                            let idx = cursor + takes[i];
                            if !b.lines[idx].para_start && b.lines[idx].widow {
                                // Count lines of the split paragraph itself (not the whole cell):
                                // an orphan (<2 lines of that paragraph on this page) or widow (<2 on
                                // the next) is resolved by moving that paragraph's partial lines
                                // onto the next page, which lands on a paragraph start.
                                let mut ps = idx;
                                while ps > cursor && !b.lines[ps].para_start {
                                    ps -= 1;
                                }
                                let mut p_end = idx;
                                while p_end < b.lines.len() && !b.lines[p_end].para_start {
                                    p_end += 1;
                                }
                                if idx - ps < 2 || p_end - idx < 2 {
                                    let keep = ps - cursor;
                                    if keep < takes[i] {
                                        takes[i] = keep;
                                        h = b.lines[cursor..cursor + keep]
                                            .iter()
                                            .map(&line_step)
                                            .sum();
                                    }
                                }
                            }
                        }
                        heights[i] = h;
                    }
                    let fresh = segment_notes_planned(ctx, &boxes, &cursors, &takes, &splits);
                    let area = ctx.fn_area(&fresh).min(ctx.fn_min_area(&fresh));
                    if (area - slice_area).abs() < 0.01 {
                        slice_area = area;
                        break;
                    }
                    slice_area = area;
                }
                let avail = (ctx.y - ctx.bottom - slice_area).max(0.0);
                // The first line band of a row stays whole across cells; never cut inside line one.
                let first_seg = cursors
                    .iter()
                    .enumerate()
                    .all(|(i, &c)| boxes[i].vm_group || c == 0);
                let orphan_first = first_seg
                    && boxes
                        .iter()
                        .enumerate()
                        .any(|(i, b)| !b.vm_group && cursors[i] < b.lines.len() && takes[i] == 0);
                let all_zero = boxes
                    .iter()
                    .enumerate()
                    .filter(|(i, b)| !b.vm_group && cursors[*i] < b.lines.len())
                    .all(|(i, _)| takes[i] == 0);
                let seg_inner = if all_zero || orphan_first {
                    if !retried {
                        retried = true;
                        new_page(
                            ctx,
                            tbl,
                            &head_rows,
                            cols_total,
                            &mut boxes,
                            &mut spaced_end,
                            placed_h <= 0.0,
                        );
                        continue;
                    }
                    // Fresh page still cannot hold one line (line taller than the text area): force one.
                    let mut mx = 0.0f32;
                    for (i, b) in boxes.iter().enumerate() {
                        if !b.vm_group && cursors[i] < b.lines.len() {
                            takes[i] = 1;
                            splits[i] = None;
                            if b.lines[cursors[i]].nested.is_some() {
                                // Indivisible nested content is larger than a fresh page.
                                ctx.stats.skipped_tables += 1;
                            }
                            mx = mx.max(b.lines[cursors[i]].raw.lh + b.pad_top + b.pad_bottom);
                        }
                    }
                    mx
                } else {
                    (0..boxes.len())
                        .filter(|&i| !boxes[i].vm_group)
                        .map(|i| heights[i] + boxes[i].pad_top + boxes[i].pad_bottom)
                        .fold(0.0f32, f32::max)
                };
                // The final slice still honors the row's minimum height (`atLeast` trHeight) and bottom rule.
                let base_h = seg_inner + seg_rule;
                let finished = splits.iter().all(Option::is_none)
                    && boxes
                        .iter()
                        .enumerate()
                        .all(|(i, b)| cursors[i] + takes[i] >= b.lines.len());
                let slice_min_h = row
                    .height
                    .filter(|h| row.at_least && framed_row && *h <= content_h_row + 1.0)
                    .map(|h| h + pad + seg_rule);
                // A framed `atLeast` row splits on the current page once the remaining space
                // covers its minimum outer slice height (trHeight plus both horizontal rules);
                // otherwise the whole row moves to the next page. Continuation slices keep the
                // minimum height via `slice_min_h`.
                let below_min_slice =
                    !finished && slice_min_h.is_some_and(|min_h| avail + 0.02 < min_h + seg_rule);
                if below_min_slice && !retried {
                    retried = true;
                    new_page(
                        ctx,
                        tbl,
                        &head_rows,
                        cols_total,
                        &mut boxes,
                        &mut spaced_end,
                        placed_h <= 0.0,
                    );
                    continue;
                }
                let seg_h = if let Some(min_h) = slice_min_h {
                    base_h.max(min_h)
                } else if finished {
                    (row_h - placed_h).max(base_h)
                } else {
                    base_h
                };
                // Framed slice exceeds the space left on the page while a fresh page holds it
                // whole: move the row once instead of painting past the bottom margin.
                if seg_h > avail + 0.01 && !retried {
                    retried = true;
                    if ctx.region_has_items() {
                        new_page(
                            ctx,
                            tbl,
                            &head_rows,
                            cols_total,
                            &mut boxes,
                            &mut spaced_end,
                            placed_h <= 0.0,
                        );
                    }
                    continue;
                }
                // Commit split previews only after all page-break retries.
                for (i, split) in splits.into_iter().enumerate() {
                    if let Some((idx, head, tail)) = split {
                        boxes[i].lines[idx] = head;
                        boxes[i].lines.insert(idx + 1, tail);
                    }
                }
                // Commit step (all page-break retries are done): merged lines that fall below
                // this page's bottom continue in the next row's continuation slot.
                for (i, b) in boxes.iter_mut().enumerate() {
                    if !b.vm_group || cursors[i] >= b.lines.len() {
                        continue;
                    }
                    let vm_room = (ctx.y - ctx.limit() - b.pad_top - b.vm_offset_y).max(0.0);
                    let mut vh = 0.0f32;
                    let mut keep = 0usize;
                    while cursors[i] + keep < b.lines.len() {
                        let cl = &b.lines[cursors[i] + keep];
                        let step = cl.gap_before + cl.raw.lh;
                        if vh + step > vm_room + 0.01 {
                            break;
                        }
                        vh += step;
                        keep += 1;
                    }
                    if keep < b.lines.len() - cursors[i] {
                        if let Some(next_slot) =
                            vm_next_slot[ri][i].filter(|_| ri + 1 < tbl.row_items.len())
                        {
                            let rest = b.lines.split_off(cursors[i] + keep);
                            takes[i] = keep;
                            deferred_vm[ri + 1].push((next_slot, rest));
                        }
                    }
                }
                defer_nested_merges(ctx, &mut boxes, &cursors, &takes);
                commit_notes(ctx, &segment_notes(ctx, &boxes, &cursors, &takes));
                place_segment(
                    ctx,
                    tbl,
                    &boxes,
                    &takes,
                    &mut cursors,
                    seg_h,
                    cols_total,
                    false,
                    &mut spaced_end,
                );
                ctx.y -= seg_h;
                placed_h += seg_h;
                retried = false;
            }
        }
    }
}

/// Left border offset from the left text margin.
/// `compatibilityMode >= 15` measures `tblInd` (defaulting to 0 when omitted) from the border.
/// Earlier modes measure an explicit `tblInd` from first-cell text (placing the border one left
/// cell margin further out), while an omitted `tblInd` keeps the border on the left margin.
fn table_offset(tbl: &Table, body_w: f32, cols_total: f32, compat_mode: u32) -> f32 {
    let row = tbl.row_items.first();
    let first = row.and_then(|r| r.cells.first());
    let last = row.and_then(|r| r.cells.last());
    let outer = |i| {
        row.and_then(|r| r.exception_borders[i])
            .map(BorderStroke::effective_width)
            .unwrap_or(tbl.edge_width(i))
    };
    if let Some(space) = row.and_then(|r| tbl.row_spacing(r)) {
        let l = outer(1);
        let r = outer(3);
        let first_rule = first.and_then(|c| c.borders[1]).unwrap_or(l);
        let last_rule = last.and_then(|c| c.borders[3]).unwrap_or(r);
        match tbl.jc.as_deref() {
            Some("center") => {
                return (body_w - cols_total) * 0.5
                    + if compat_mode >= 15 {
                        (first_rule - last_rule) * 0.25
                    } else {
                        0.0
                    }
            }
            Some("right" | "end") if compat_mode >= 15 => {
                return body_w - cols_total - last_rule * 0.5
            }
            Some("right" | "end") => {
                // Legacy right alignment uses the same first-cell anchor
                // (left margin and rule) as left alignment.
                return body_w - cols_total
                    + 2.0 * space
                    + first_rule
                    + tbl
                        .legacy_anchor_l
                        .or_else(|| first.and_then(|c| c.pad_l))
                        .unwrap_or(tbl.cell_pad_l);
            }
            _ => {}
        }
        if compat_mode >= 15 {
            return tbl.indent.unwrap_or(0.0) + first_rule * 0.5;
        }
        return tbl.indent.map_or(0.0, |ind| {
            ind - 2.0 * space
                - first_rule
                - tbl
                    .legacy_anchor_l
                    .or_else(|| first.and_then(|c| c.pad_l))
                    .unwrap_or(tbl.cell_pad_l)
        });
    }
    let half_left = first.and_then(|c| c.borders[1]).unwrap_or_else(|| outer(1)) * 0.5;
    let half_right = last.and_then(|c| c.borders[3]).unwrap_or_else(|| outer(3)) * 0.5;
    match tbl.jc.as_deref() {
        Some("center") => return (body_w - cols_total) * 0.5,
        Some("right" | "end") if compat_mode >= 15 => return body_w - cols_total - half_right,
        Some("right" | "end") => {
            let pad = tbl
                .legacy_anchor_r
                .or_else(|| last.and_then(|c| c.pad_r))
                .unwrap_or(tbl.cell_pad_r);
            return body_w - cols_total + pad;
        }
        _ => {}
    }
    if compat_mode >= 15 {
        // Modern indentation locates the outside of the left rule, while
        // grid coordinates are rule centers.
        return tbl.indent.unwrap_or(0.0) + half_left;
    }
    let Some(ind) = tbl.indent else {
        // Omitted indentation in legacy mode locates the center of the rule.
        return 0.0;
    };
    let pad = tbl
        .legacy_anchor_l
        .or_else(|| first.and_then(|c| c.pad_l))
        .unwrap_or(tbl.cell_pad_l);
    ind - pad.max(half_left)
}

/// Draws one row segment at the cursor, consuming the lines listed in `takes`.
#[allow(clippy::too_many_arguments)]
fn place_segment(
    ctx: &mut Ctx,
    tbl: &Table,
    boxes: &[CellBox],
    takes: &[usize],
    cursors: &mut [usize],
    seg_h: f32,
    cols_total: f32,
    respect_valign: bool,
    spaced_end: &mut Option<SpacedPageEnd>,
) {
    let top = ctx.y;
    let dx = table_offset(tbl, ctx.body_w, cols_total, ctx.compat_mode);
    let end = draw_row(
        ctx,
        tbl.border,
        boxes,
        takes,
        cursors,
        seg_h,
        cols_total,
        respect_valign,
        top,
        dx,
    );
    let completed = boxes
        .iter()
        .zip(cursors.iter())
        .all(|(b, &c)| c >= b.lines.len());
    *spaced_end = if completed
        && boxes
            .first()
            .is_some_and(|b| b.spaced_frame.as_ref().is_some_and(|f| f.last))
    {
        None
    } else {
        end
    };
}

#[allow(clippy::too_many_arguments)]
fn draw_row(
    ctx: &mut Ctx,
    border: Border,
    boxes: &[CellBox],
    takes: &[usize],
    cursors: &mut [usize],
    seg_h: f32,
    cols_total: f32,
    respect_valign: bool,
    top: f32,
    dx: f32,
) -> Option<SpacedPageEnd> {
    let top_rule = row_top_rule(boxes);
    let bot_rule = boxes.iter().map(|b| b.edges[2]).fold(0.0f32, f32::max);
    let full_seg = seg_h;
    let seg_h = (full_seg - row_after_gap(boxes)).max(0.0);
    let mut page_end = None;
    if let Some(frame) = boxes.first().and_then(|b| b.spaced_frame.as_ref()) {
        let outside_top = top
            + top_rule
            + if frame.first {
                frame.start_extra - if frame.half_start { frame.space } else { 0.0 }
            } else {
                0.0
            };
        let outside_bot = top - full_seg;
        let ot = frame.outer[0].effective_width();
        let ob = frame.outer[2].effective_width();
        let y1 = outside_top - if frame.first { ot * 0.5 } else { 0.0 };
        let y0 = outside_bot + if frame.last { ob * 0.5 } else { 0.0 };
        let mut indices = [None; 4];
        for (i, x, y, w, h, outward) in [
            (0, dx, y1, cols_total, 0.0, true),
            (1, dx, y0, 0.0, (y1 - y0).max(0.0), false),
            (2, dx, y0, cols_total, 0.0, false),
            (3, dx + cols_total, y0, 0.0, (y1 - y0).max(0.0), true),
        ] {
            let rule = frame.outer[i];
            let lw = rule.effective_width();
            if lw > 0.0 && (i != 0 || frame.first) && (i != 2 || frame.last) {
                indices[i] = Some(ctx.rects.len());
                ctx.rects.push(Rect {
                    x,
                    y,
                    w,
                    h,
                    lw,
                    fill: None,
                    pattern: None,
                    paragraph_band: false,
                    border_paint: rule.needs_paint().then_some((rule, outward)),
                });
            }
        }
        let rule = frame.outer[2];
        page_end = Some(SpacedPageEnd {
            sides: [indices[1], indices[3]],
            bottom_index: indices[2],
            bottom: Rect {
                x: dx,
                y: top - seg_h - frame.space - ob * 0.5,
                w: cols_total,
                h: 0.0,
                lw: ob,
                fill: None,
                pattern: None,
                paragraph_band: false,
                border_paint: rule.needs_paint().then_some((rule, false)),
            },
        });
    }
    for (i, b) in boxes.iter().enumerate() {
        let take = takes[i];
        let taken_h: f32 = b.lines[cursors[i]..cursors[i] + take]
            .iter()
            .map(|cl| cl.gap_before + cl.raw.lh)
            .sum();
        let exact_lines = b.lines[cursors[i]..cursors[i] + take]
            .iter()
            .all(|cl| matches!(cl.rule, LineRule::Exact(_)));
        let reserved_bottom = if !b.vm_group && (b.exact_row || exact_lines) {
            bot_rule
        } else {
            0.0
        };
        let slack = (seg_h - reserved_bottom - (b.pad_top + b.pad_bottom) - taken_h).max(0.0);
        let shift_y = if respect_valign {
            match b.valign {
                VAlign::Top => 0.0,
                VAlign::Center => slack / 2.0,
                VAlign::Bottom => slack,
            }
        } else {
            0.0
        };
        if let Some(c) = b.shade {
            let merge_gap = if b.spaced_frame.is_some() && b.merge_continues {
                b.after_gap
            } else {
                0.0
            };
            ctx.rects.push(Rect {
                x: b.x + dx,
                y: top - seg_h - merge_gap,
                w: b.w,
                h: seg_h + merge_gap,
                lw: 0.0,
                fill: c.rgb(),
                pattern: c.pattern(),
                paragraph_band: false,
                border_paint: None,
            });
        }
        let mut y = top - b.pad_top - shift_y - b.vm_offset_y;
        let mut prev_shade_bottom = None;
        for cl in &b.lines[cursors[i]..cursors[i] + take] {
            y -= cl.gap_before;
            let line = &cl.raw;
            let mut glyphs: Vec<Glyph> = Vec::new();
            let shift = ctx.align_shift(line.width, cl.width, line.align);
            let line_x = b.x + dx + b.pad_l + cl.left + shift;
            if let Some(nested) = &cl.nested {
                prev_shade_bottom = None;
                let takes: Vec<_> = nested.boxes.iter().map(|b| b.lines.len()).collect();
                let mut cur = vec![0; takes.len()];
                draw_row(
                    ctx,
                    nested.border,
                    &nested.boxes,
                    &takes,
                    &mut cur,
                    nested.height,
                    nested.cols_total,
                    true,
                    y - nested.top_inset,
                    line_x + nested.dx,
                );
                y -= line.lh;
                continue;
            }
            if !line.glyphs.is_empty() {
                for g in &line.glyphs {
                    glyphs.push(Glyph {
                        body_field_id: 0,
                        gid: g.gid,
                        ch: g.ch,
                        slot: g.slot,
                        x: line_x + g.x,
                        adv: g.adv,
                        size: g.size,
                        dec: g.dec,
                        link: g.link,
                        rise: g.rise,
                        pos_rise: g.pos_rise,
                        note: g.note,
                        color: g.color,
                        highlight: g.highlight,
                        pattern: g.pattern,
                    });
                }
            }
            let lh = line.lh;
            let frame_bottom = cl.frame.and_then(|f| f.bottom);
            let border_room = edge_room(frame_bottom, false);
            let content_lh = (lh - border_room).max(0.0);
            let (plain_lh, plain_off) = cell_text_metrics(ctx, line);
            // Word places plain text in exact line boxes at 80% of the fixed height. Outside
            // exact spacing a `w:position` line puts normal text at its envelope top offset `up`,
            // while each positioned glyph shifts from there by its own `rise` (never double-counted).
            let baseline_off = if let LineRule::Exact(pt) = cl.rule {
                pt * 0.8
            } else if let Some((flh, up, down)) = ctx.pos_envelope(&line.glyphs) {
                up + (flh - up - down).max(0.0) * 0.5
            } else {
                plain_off
            };
            let baseline_off = cl.image_baseline.unwrap_or(baseline_off);
            let baseline = y - baseline_off;
            if let Some(color) = cl.shade.filter(ParagraphShade::is_paint) {
                // The 1.5 pt paragraph overhang stops at the cell boundary,
                // including for unframed text in a zero-padding cell.
                let left = b.x + dx + b.pad_l + cl.left;
                let shade_l = (left - 1.5).max(b.x + dx);
                let mut shade_r = (left + cl.width + 1.5).min(b.x + dx + b.w);
                let shade_bottom = if cl.frame.is_some() {
                    // Framed shading also fills through the bottom spacing.
                    shade_r = shade_r.min(b.x + dx + b.w - b.edges[3]);
                    y - content_lh - frame_bottom.map_or(0., |e| e.space)
                } else {
                    y - lh
                };
                ctx.paragraph_band(
                    color,
                    shade_l,
                    shade_r - shade_l,
                    y,
                    shade_bottom,
                    prev_shade_bottom,
                );
                prev_shade_bottom = Some(shade_bottom);
            } else {
                prev_shade_bottom = None;
            }
            if let Some(edge) = frame_bottom {
                let ink_h = edge.stroke.effective_width();
                ctx.rects.push(Rect {
                    x: b.x + dx + b.pad_l + cl.left - 1.5,
                    y: y - content_lh - edge.space - ink_h,
                    w: cl.width + 3.0,
                    h: ink_h,
                    lw: 0.0,
                    fill: Some(edge.stroke.color),
                    pattern: None,
                    paragraph_band: false,
                    border_paint: None,
                });
            }
            ctx.lines.push(Line {
                baseline,
                size: line.size,
                glyphs,
                box_offsets: Some([baseline_off, baseline_off - content_lh]),
                background_height: match cl.rule {
                    LineRule::Multiple(m) if m > 1.0 => {
                        let natural = if line.img_h > 0.0 {
                            cell_image_box(ctx, line, LineRule::Auto, false).0
                        } else if let Some((flh, up, down)) = ctx.pos_envelope(&line.glyphs) {
                            flh.max(up + down)
                        } else {
                            plain_lh
                        };
                        natural.min(content_lh)
                    }
                    _ => content_lh,
                },
            });
            for &(ix, w, h, id) in &line.images {
                // A compressed or exact line box clips any portion above
                // its top; never extend that image into the preceding row.
                let visible_h = h.min(baseline_off.max(0.0));
                if visible_h > 0.0 {
                    ctx.images.push(PlacedImage {
                        id,
                        x: line_x + ix,
                        y: baseline,
                        w,
                        h: visible_h,
                        rotation: 0.0,
                        crop: [0.0, 1.0 - visible_h / h, 0.0, 0.0],
                    });
                    ctx.stats.images += 1;
                }
            }
            ctx.stats.lines += 1;
            ctx.stats.glyphs += without_tabs(&line.glyphs).count();
            y -= lh;
        }

        let left_edge = b.x <= 0.5;
        let right_edge = (b.x + b.w) >= (cols_total - 0.5);
        let lw = if left_edge || right_edge {
            border.outer.max(border.inner)
        } else {
            border.inner
        };
        if b.explicit_edges || b.vm_group {
            let merge_gap = if b.spaced_frame.is_some() && b.merge_continues {
                b.after_gap
            } else {
                0.0
            };
            let v_bot = top - seg_h + b.edges[2] * 0.5 - merge_gap;
            let v_h = (seg_h - (b.edges[0] + b.edges[2]) * 0.5).max(0.0) + merge_gap;
            for (side, index, base, max_width, outward) in [
                (0, 0, top, top_rule, true),
                (2, 1, top - seg_h, bot_rule, false),
            ] {
                if let Some(runs) = &b.horizontal[index] {
                    for run in runs {
                        let lw = run.rule.stroke.effective_width();
                        let raw_w = b.raw_horizontal[index];
                        let raw = b.strokes[side];
                        ctx.shared_ends.push(PageSharedEnd {
                            index: ctx.rects.len(),
                            top: side == 0,
                            local: Rect {
                                x: run.x + dx,
                                y: base + max_width - raw_w * 0.5,
                                w: run.w,
                                h: 0.0,
                                lw: raw_w,
                                fill: None,
                                pattern: None,
                                paragraph_band: false,
                                border_paint: raw.map(|s| (s, outward)),
                            },
                        });
                        ctx.rects.push(Rect {
                            x: run.x + dx,
                            y: base + max_width - lw * 0.5,
                            w: run.w,
                            h: 0.0,
                            lw,
                            fill: None,
                            pattern: None,
                            paragraph_band: false,
                            border_paint: run
                                .rule
                                .stroke
                                .needs_paint()
                                .then_some((run.rule.stroke, run.rule.outward_positive)),
                        });
                    }
                } else if b.edges[side] > 0.0 {
                    ctx.rects.push(Rect {
                        x: b.x + dx,
                        y: base + b.edges[side] * 0.5,
                        w: b.w,
                        h: 0.0,
                        lw: b.edges[side],
                        fill: None,
                        pattern: None,
                        paragraph_band: false,
                        border_paint: b.strokes[side].map(|s| (s, outward)),
                    });
                }
            }
            for (side, index, x, outward) in [(1, 0, b.x + dx, false), (3, 1, b.x + dx + b.w, true)]
            {
                if let Some(rule) = b.vertical[index] {
                    let lw = rule.stroke.effective_width();
                    if lw > 0.0 {
                        ctx.rects.push(Rect {
                            x,
                            y: top - seg_h + bot_rule,
                            w: 0.0,
                            h: (seg_h - bot_rule).max(0.0),
                            lw,
                            fill: None,
                            pattern: None,
                            paragraph_band: false,
                            border_paint: rule
                                .stroke
                                .needs_paint()
                                .then_some((rule.stroke, rule.outward_positive)),
                        });
                    }
                } else if b.edges[side] > 0.0 {
                    ctx.rects.push(Rect {
                        x,
                        y: v_bot,
                        w: 0.0,
                        h: v_h,
                        lw: b.edges[side],
                        fill: None,
                        pattern: None,
                        paragraph_band: false,
                        border_paint: b.strokes[side].map(|s| (s, outward)),
                    });
                }
            }
        } else if lw > 0.0 {
            ctx.rects.push(Rect {
                x: b.x + dx,
                y: top - seg_h + b.edges[2] * 0.5,
                w: b.w,
                h: seg_h + (b.edges[0] - b.edges[2]) * 0.5,
                lw,
                fill: None,
                pattern: None,
                paragraph_band: false,
                border_paint: None,
            });
        }
        cursors[i] += take;
    }
    page_end
}

/// The two neighboring rows may be on different pages, so each retains
/// its copy of the resolved horizontal runs. On one page paint a matching
/// native rule only once; do not remove fills or closed rectangular frames.
fn dedup_rule_rects(rects: &mut Vec<Rect>) {
    let mut seen = std::collections::HashSet::new();
    rects.retain(|r| {
        if r.fill.is_some() || r.pattern.is_some() || r.lw <= 0.0 || (r.w != 0.0 && r.h != 0.0) {
            return true;
        }
        let q = |v: f32| (v * 100.0).round() as i64;
        let (kind, width, color, outward) = r
            .border_paint
            .map(|(s, d)| (s.kind as u8, q(s.width), s.color, d))
            .unwrap_or((crate::model::BorderKind::Solid as u8, q(r.lw), 0, false));
        seen.insert((
            q(r.x),
            q(r.y),
            q(r.w),
            q(r.h),
            q(r.lw),
            kind,
            width,
            color,
            outward,
        ))
    });
}

/// Line spacing of a paragraph, resolved from its font metrics and `w:spacing`.
fn para_spacing(p: &crate::model::Paragraph) -> Spacing {
    let base = match p.line_rule {
        LineRule::Auto => Spacing::Auto,
        LineRule::Multiple(m) => Spacing::Multiple(m),
        LineRule::Exact(pt) => Spacing::Fixed(pt),
        LineRule::AtLeast(pt) => Spacing::AtLeast(pt),
    };
    if p.snap_to_grid || matches!(base, Spacing::Fixed(_) | Spacing::AtLeast(_)) {
        base
    } else {
        Spacing::Ungridded(p.line_rule)
    }
}

/// The body can deliberately use a tab stop in its right margin. Regions such as
/// tables, headers, footers and endnotes keep their own layout boundary.
fn body_tab_limit(ctx: &Ctx, p: &crate::model::Paragraph) -> Option<f32> {
    (!ctx.track_para_boxes
        && !ctx.en_flow
        && !p.in_table
        && matches!(p.align, Align::Left | Align::Justify))
    .then_some(if ctx.columns.active() {
        ctx.body_w - p.left_indent
    } else {
        ctx.setup.width - ctx.setup.margin_left - p.left_indent
    })
}

/// Wrap a paragraph at measure `max_w`; a blank paragraph yields one empty line.
#[allow(clippy::too_many_arguments)]
fn wrap_para_avail(
    ctx: &mut Ctx,
    p: &crate::model::Paragraph,
    fonts: &Fonts<'_>,
    default_pt: f32,
    nums: PageNums,
    max_w: f32,
    squeeze_band: (f32, f32),
    margin_limit: Option<f32>,
) -> Vec<RawLine> {
    let size = p
        .runs
        .iter()
        .filter_map(|r| r.format.size_hp)
        .map(|v| v as f32 / 2.0)
        .fold(default_pt, f32::max);
    if p.runs
        .iter()
        .all(|r| r.text.is_empty() && r.image.is_none())
    {
        let mark_pt = p.mark.size_hp.map(|v| v as f32 / 2.0).unwrap_or(size);
        let mark_slot = p
            .mark
            .font_ascii
            .as_deref()
            .and_then(|n| fonts.names.get(n).copied())
            .unwrap_or(0);
        return vec![RawLine {
            glyphs: Vec::new(),
            images: Vec::new(),
            img_h: 0.0,
            size: mark_pt,
            slot_hint: mark_slot,
            lh: 0.0,
            align: Align::Left,
            width: 0.0,
        }];
    }
    let tab = TabCfg {
        stops: &p.tabs,
        step: ctx.default_tab,
        left: p.left_indent,
        margin_limit,
        ptab_right_indent: ctx.wrap_bands.is_empty().then_some(p.right_indent),
    };
    let mut raw = wrap_runs(
        &p.runs,
        p.auto_space,
        fonts,
        default_pt,
        max_w,
        p.align == Align::Justify,
        matches!(p.align, Align::Left | Align::Justify) && p.overflow_punct,
        squeeze_band,
        p.first_indent,
        nums,
        &tab,
        &mut ctx.links,
        &ctx.page_refs,
    );
    if p.align == Align::Justify {
        finish_justified(&mut raw, max_w);
    }
    raw
}

/// Height of the first row of a table for `keepNext` lookahead.
fn first_table_row_h(
    ctx: &mut Ctx,
    tbl: &Table,
    fonts: &Fonts<'_>,
    default_pt: f32,
    nums: PageNums,
) -> f32 {
    let Some(row) = tbl.row_items.first() else {
        return 0.0;
    };
    if row.cells.iter().any(|c| !c.nested_tables.is_empty())
        || row.exception_borders.iter().any(Option::is_some)
        || tbl.row_spacing(row).is_some()
    {
        let saved = ctx.stats;
        let w = ctx.body_w;
        let h = plan_table(ctx, tbl, fonts, default_pt, w, 0)
            .and_then(|plan| {
                plan.all_row_h
                    .first()
                    .map(|h| h + row_start_reserve(&plan.all_boxes[0]))
            })
            .unwrap_or(0.0);
        ctx.stats = saved;
        return h;
    }
    let cols = resolve_cols(
        tbl,
        ctx.body_w,
        fonts,
        default_pt,
        &ctx.page_refs,
        ctx.default_tab,
        ctx.compat_mode,
    );
    let mut col = 0usize;
    let mut max_cell_h = 0.0f32;
    let (row_top_pad, row_bottom_pad) = row_vertical_margins(tbl, row);
    for (ci, cell) in row.cells.iter().enumerate() {
        let span = cell.span.max(1);
        let mut w: f32 = (0..span)
            .map(|i| cols.get(col + i).copied().unwrap_or(0.0))
            .sum();
        if w <= 0.0 {
            w = cell.width.unwrap_or(ctx.body_w);
        }
        col += span;
        let pad_l_w = cell
            .pad_l
            .unwrap_or(tbl.cell_pad_l)
            .max(cell.borders[1].unwrap_or(tbl.edge_width(if ci == 0 { 1 } else { 5 })) * 0.5);
        let pad_r_w = cell.pad_r.unwrap_or(tbl.cell_pad_r).max(
            cell.borders[3].unwrap_or(tbl.edge_width(if ci + 1 == row.cells.len() {
                3
            } else {
                5
            })) * 0.5,
        );
        let mut cell_h = 0.0f32;
        for p in &cell.paras {
            let inner_w = (w - pad_l_w - pad_r_w - p.left_indent - p.right_indent).max(1.0);
            ctx.spacing = para_spacing(p);
            let lines =
                wrap_para_avail(ctx, p, fonts, default_pt, nums, inner_w, CELL_SQUEEZE, None);
            for (i, l) in lines.iter().enumerate() {
                cell_h += if l.img_h > 0.0 {
                    cell_image_box(ctx, l, p.line_rule, i + 1 == lines.len()).0
                } else {
                    ctx.line_box(l, l.size, l.img_h).lh
                };
            }
        }
        max_cell_h = max_cell_h.max(cell_h + row_top_pad + row_bottom_pad);
    }
    let top = row
        .cells
        .iter()
        .map(|c| c.borders[0].unwrap_or(tbl.edge_width(0)))
        .fold(0.0f32, f32::max);
    let bottom = row
        .cells
        .iter()
        .map(|c| {
            c.borders[2].unwrap_or(tbl.edge_width(if tbl.row_items.len() == 1 { 2 } else { 4 }))
        })
        .fold(0.0f32, f32::max);
    match row.height {
        Some(h) if row.at_least => max_cell_h.max(h) + top + bottom,
        Some(h) => (max_cell_h + top).max(h + row_bottom_pad) + bottom,
        None => max_cell_h + top + bottom,
    }
}

/// Whether the keepNext chain of non-table paragraphs `cs..=ce` (inclusive) fits on the current
/// page from cursor `y_start` (first paragraph's before gap already applied). When the chain's
/// last paragraph has keepNext before a table, the table's first row must also fit.
#[allow(clippy::too_many_arguments)]
fn chain_fits_here(
    ctx: &mut Ctx,
    blocks: &[Block],
    cs: usize,
    ce: usize,
    y_start: f32,
    fonts: &Fonts<'_>,
    default_pt: f32,
    nums: PageNums,
) -> bool {
    let saved_spacing = ctx.spacing;
    let links_len = ctx.links.uris.len();
    let mut y = y_start;
    let mut extra_notes: Vec<u32> = Vec::new();
    let mut prev_after = 0.0f32;
    let mut prev_style: Option<&str> = None;
    let mut fits = true;

    for k in cs..=ce {
        let Some(Block::Para(q)) = blocks.get(k) else {
            fits = false;
            break;
        };
        if q.in_table {
            fits = false;
            break;
        }
        if k > cs {
            // Empty style key represents the default paragraph style (`w:pStyle` omitted).
            let same_style =
                q.contextual && prev_style == Some(q.style_id.as_deref().unwrap_or(""));
            let qb = if same_style { 0.0 } else { q.before.max(0.0) };
            y -= if same_style { 0.0 } else { prev_after.max(qb) };
        }
        ctx.spacing = para_spacing(q);
        let avail = (ctx.body_w - q.left_indent - q.right_indent).max(1.0);
        let limit = body_tab_limit(ctx, q);
        let lines = wrap_para_avail(ctx, q, fonts, default_pt, nums, avail, BODY_SQUEEZE, limit);
        let total = lines.len();
        let mut y_local = y;
        let mut extra_local = extra_notes.clone();
        let mut n_fit = 0usize;
        for l in &lines {
            let mut new_here = Vec::new();
            for g in &l.glyphs {
                if g.note != NO_NOTE {
                    let num = g.note as u32;
                    if !ctx.fn_page.contains(&num)
                        && !extra_local.contains(&num)
                        && !new_here.contains(&num)
                    {
                        new_here.push(num);
                    }
                }
            }
            let mut trial_notes = extra_local.clone();
            let area_old = ctx.fn_area(&extra_local);
            trial_notes.extend(new_here.iter().copied());
            let area = ctx.fn_area(&trial_notes);
            let min_area = ctx.fn_min_area(&trial_notes);
            let b = ctx.line_box(l, l.size, l.img_h);
            y_local = avoid_wrap_bands(&ctx.wrap_bands, ctx.pages.len(), y_local, b.edge);
            if !ctx.body_text_fits(
                y_local,
                b.edge,
                b.ascent + b.extra,
                NoteFit {
                    area,
                    min_area,
                    area_old,
                    has_new: !new_here.is_empty(),
                },
            ) {
                break;
            }
            y_local -= b.lh;
            extra_local = trial_notes;
            n_fit += 1;
        }
        if n_fit > 0 && n_fit < total && q.widow && total >= 2 {
            if total - n_fit == 1 {
                n_fit -= 1;
            }
            if n_fit == 1 {
                n_fit = 0;
            }
        }
        if n_fit > 0 && n_fit < total && q.keep_lines {
            n_fit = 0;
        }
        if n_fit == 0 {
            fits = false;
            break;
        }
        if !q.keep_lines && n_fit < total {
            break;
        }
        y = y_local;
        extra_notes = extra_local;
        prev_after = q.after.max(0.0);
        prev_style = Some(q.style_id.as_deref().unwrap_or(""));
    }

    if fits {
        if let Some(Block::Para(q_last)) = blocks.get(ce) {
            if q_last.keep_next {
                if let Some(Block::Table(t)) = blocks.get(ce + 1) {
                    ctx.spacing = para_spacing(q_last);
                    let th = first_table_row_h(ctx, t, fonts, default_pt, nums);
                    let need_y = y - q_last.after.max(0.0);
                    let area = ctx.fn_area(&extra_notes);
                    let min_area = ctx.fn_min_area(&extra_notes);
                    if !ctx.body_line_fits(need_y, th, area, min_area) {
                        fits = false;
                    }
                }
            }
        }
    }

    ctx.links.uris.truncate(links_len);
    ctx.spacing = saved_spacing;
    fits
}

/// Section-end endnotes grouped by section, laid out before each section break when active.
struct SectEndNotes<'a> {
    sep: &'a [Block],
    notes: &'a [Vec<Block>],
}

/// Footnote reservation budgets for one candidate body line.
#[derive(Clone, Copy)]
struct NoteFit {
    area: f32,
    min_area: f32,
    area_old: f32,
    has_new: bool,
}

/// Mutable page-flow state of `Ctx` saved around a trial run. Append-only collections are
/// rolled back by length and `pages` by `truncate` so pre-existing pages stay untouched.
struct FlowSnap {
    pages_len: usize,
    region_seq: usize,
    lines: Vec<Line>,
    rects: Vec<Rect>,
    shared_ends: Vec<PageSharedEnd>,
    images: Vec<PlacedImage>,
    y: f32,
    top: f32,
    bottom: f32,
    body_w: f32,
    spacing: Spacing,
    stats: Stats,
    prev_style: Option<String>,
    pending_after: f32,
    links_len: usize,
    anchors_len: usize,
    setup: PageSetup,
    physical_setup: PageSetup,
    section_setup: PageSetup,
    columns: ColumnFlow,
    section_before: Option<SectionBefore>,
    section_forced_page: bool,
    sec: usize,
    hf_sec: usize,
    num_offset: i32,
    page_is_sec_start: bool,
    sec_title_pg: bool,
    fn_page: Vec<u32>,
    fn_carry: Vec<FnLine>,
    fn_separator_usage: [SeparatorUsage; 2],
    en_flow: bool,
    en_cont_pages_len: usize,
    used_endnote_cont: bool,
    keep_trailing_break_page: bool,
    fn_area_body: bool,
    fn_mode_decided: bool,
}

impl FlowSnap {
    fn capture(ctx: &Ctx) -> Self {
        Self {
            pages_len: ctx.pages.len(),
            region_seq: ctx.region_seq,
            lines: ctx.lines.clone(),
            rects: ctx.rects.clone(),
            shared_ends: ctx.shared_ends.clone(),
            images: ctx.images.clone(),
            y: ctx.y,
            top: ctx.top,
            bottom: ctx.bottom,
            body_w: ctx.body_w,
            spacing: ctx.spacing,
            stats: ctx.stats,
            prev_style: ctx.prev_style.clone(),
            pending_after: ctx.pending_after,
            links_len: ctx.links.uris.len(),
            anchors_len: ctx.anchors.len(),
            setup: ctx.setup,
            physical_setup: ctx.physical_setup,
            section_setup: ctx.section_setup,
            columns: ctx.columns.clone(),
            section_before: ctx.section_before,
            section_forced_page: ctx.section_forced_page,
            sec: ctx.sec,
            hf_sec: ctx.hf_sec,
            num_offset: ctx.num_offset,
            page_is_sec_start: ctx.page_is_sec_start,
            sec_title_pg: ctx.sec_title_pg,
            fn_page: ctx.fn_page.clone(),
            fn_carry: ctx.fn_carry.clone(),
            fn_separator_usage: ctx.printed_separators.usage,
            en_flow: ctx.en_flow,
            en_cont_pages_len: ctx.en_cont_pages_len,
            used_endnote_cont: ctx.used_endnote_cont,
            keep_trailing_break_page: ctx.keep_trailing_break_page,
            fn_area_body: ctx.fn_area_body,
            fn_mode_decided: ctx.fn_mode_decided,
        }
    }

    fn restore(&self, ctx: &mut Ctx) {
        ctx.pages.truncate(self.pages_len);
        ctx.region_seq = self.region_seq;
        ctx.lines = self.lines.clone();
        ctx.rects = self.rects.clone();
        ctx.shared_ends = self.shared_ends.clone();
        ctx.images = self.images.clone();
        ctx.y = self.y;
        ctx.top = self.top;
        ctx.bottom = self.bottom;
        ctx.body_w = self.body_w;
        ctx.spacing = self.spacing;
        ctx.stats = self.stats;
        ctx.prev_style = self.prev_style.clone();
        ctx.pending_after = self.pending_after;
        ctx.links.uris.truncate(self.links_len);
        ctx.anchors.truncate(self.anchors_len);
        ctx.setup = self.setup;
        ctx.physical_setup = self.physical_setup;
        ctx.section_setup = self.section_setup;
        ctx.columns = self.columns.clone();
        ctx.section_before = self.section_before;
        ctx.section_forced_page = self.section_forced_page;
        ctx.sec = self.sec;
        ctx.hf_sec = self.hf_sec;
        ctx.num_offset = self.num_offset;
        ctx.page_is_sec_start = self.page_is_sec_start;
        ctx.sec_title_pg = self.sec_title_pg;
        ctx.fn_page = self.fn_page.clone();
        ctx.fn_carry = self.fn_carry.clone();
        ctx.printed_separators.usage = self.fn_separator_usage;
        ctx.en_flow = self.en_flow;
        ctx.en_cont_pages_len = self.en_cont_pages_len;
        ctx.used_endnote_cont = self.used_endnote_cont;
        ctx.keep_trailing_break_page = self.keep_trailing_break_page;
        ctx.fn_area_body = self.fn_area_body;
        ctx.fn_mode_decided = self.fn_mode_decided;
    }
}

/// Word reserves full footnote height on a page unless doing so pushes a footnote reference off
/// the page that the minimum-area layout keeps there. Trial both modes on the live layout state
/// up to the next page break, then keep one mode for the open page.
#[allow(clippy::too_many_arguments)]
fn decide_page_fn_mode(
    ctx: &mut Ctx,
    blocks: &[Block],
    bi: usize,
    fonts: &Fonts<'_>,
    default_pt: f32,
    nums: PageNums,
    secs: &[Section],
    sect_end: Option<&SectEndNotes<'_>>,
) {
    let snap = FlowSnap::capture(ctx);
    let target_regions = snap.region_seq + 1;

    let run_trial = |ctx: &mut Ctx, area_mode: bool| -> Vec<u32> {
        snap.restore(ctx);
        ctx.fn_trial = true;
        ctx.fn_area_body = area_mode;
        ctx.fn_mode_decided = true;
        ctx.trial_stop_regions = target_regions;
        ctx.trial_region_notes.clear();
        layout_blocks(ctx, &blocks[bi..], fonts, default_pt, nums, secs, sect_end);
        if ctx.region_seq >= target_regions {
            ctx.trial_region_notes.clone()
        } else {
            ctx.fn_page.clone()
        }
    };

    let notes_a = run_trial(ctx, true);
    let notes_m = run_trial(ctx, false);

    snap.restore(ctx);
    ctx.fn_trial = false;
    ctx.trial_stop_regions = 0;
    ctx.trial_region_notes.clear();
    ctx.fn_area_body = notes_m.iter().all(|n| notes_a.contains(n));
    ctx.fn_mode_decided = true;
}

/// Record a paragraph's bookmarks on the page holding its first placed line. Called after
/// `push_line` returns so page moves from `keepNext` chains, `keepLines`, widow control or
/// footnote area fitting are reflected in both `PAGEREF` fields and internal link targets.
fn record_para_bookmarks(ctx: &mut Ctx, names: &[Box<str>]) {
    for name in names {
        if let Some(id) = name
            .strip_prefix(crate::doc::body_shapes::MARKER)
            .and_then(|s| s.parse::<usize>().ok())
            .filter(|i| *i < ctx.body_shape_count)
        {
            if !ctx.fn_trial {
                ctx.body_shape_positions
                    .push((id, ctx.pages.len(), ctx.last_line_top, ctx.setup));
            }
        } else {
            ctx.anchors.push((name.clone(), ctx.pages.len() as u32));
        }
    }
}

/// Subtract rectangular floating exclusions from the paragraph's horizontal
/// measure for this physical row. The result is ordered in reading direction.
fn square_intervals(
    bands: &[WrapBand],
    page: usize,
    y: f32,
    edge: f32,
    left: f32,
    right: f32,
) -> Vec<(f32, f32)> {
    let mut intervals = vec![(left, right)];
    for b in bands
        .iter()
        .filter(|b| b.page == page && y > b.bottom + 0.01 && y - edge < b.top - 0.01)
    {
        let Some((bl, br, side)) = b.square else {
            continue;
        };
        let side = if side == WrapSide::Largest {
            if (bl - left).max(0.) >= (right - br).max(0.) {
                WrapSide::Left
            } else {
                WrapSide::Right
            }
        } else {
            side
        };
        let mut next = Vec::new();
        for (l, r) in intervals {
            if matches!(side, WrapSide::Both | WrapSide::Left) {
                let end = r.min(bl);
                if end - l >= 1. {
                    next.push((l, end));
                }
            }
            if matches!(side, WrapSide::Both | WrapSide::Right) {
                let start = l.max(br);
                if r - start >= 1. {
                    next.push((start, r));
                }
            }
        }
        intervals = next;
    }
    intervals
}

/// Reflow a paragraph using the existing word breaker and the actual horizontal
/// intervals available on each planned row. Multiple intervals on one row become
/// one line box, not separate vertically stacked lines. The first supported scope
/// is uniform-height, left-aligned text; unverified keep/widow or overfull
/// intervals retain ordinary text flow with an explicit diagnostic.
#[allow(clippy::too_many_arguments)]
fn reflow_square(
    ctx: &mut Ctx,
    p: &crate::model::Paragraph,
    raw: &[RawLine],
    fonts: &Fonts<'_>,
    default_pt: f32,
    avail: f32,
    nums: PageNums,
    tab: &TabCfg<'_>,
) -> Result<Option<Vec<RawLine>>, ()> {
    let page = ctx.pages.len();
    if !ctx
        .wrap_bands
        .iter()
        .any(|b| b.page >= page && b.square.is_some())
        || raw.is_empty()
    {
        return Ok(None);
    }
    let first = &raw[0];
    let lb = ctx.line_box(first, first.size, first.img_h);
    let available_here = ctx.count_fit(raw);
    let capacity = (((ctx.top - ctx.bottom) / lb.lh.max(0.1)).floor() as usize).max(1);
    let predicted_last_page =
        page + raw.len().saturating_sub(available_here).div_ceil(capacity) + 1;
    let intersects = ctx.wrap_bands.iter().any(|b| {
        b.square.is_some()
            && ((b.page == page
                && ctx.y > b.bottom + 0.01
                && ctx.y - raw.len() as f32 * lb.lh < b.top)
                || (available_here < raw.len() && b.page > page && b.page <= predicted_last_page))
    });
    if !intersects {
        return Ok(None);
    }
    if p.align != Align::Left
        || p.first_indent.abs() > 0.01
        || p.keep_lines
        || p.keep_next
        || lb.lh <= 0.0
        || !lb.lh.is_finite()
        || p.runs.iter().any(|r| {
            r.image.is_some()
                || r.note.is_some()
                || r.text.chars().any(|c| c.is_control() || c == '\u{ad}')
        })
    {
        return Err(());
    }
    if raw.iter().any(|l| {
        let b = ctx.line_box(l, l.size, l.img_h);
        (b.lh - lb.lh).abs() > 0.01
            || (b.edge - lb.edge).abs() > 0.01
            || (b.ascent + b.extra - lb.ascent - lb.extra).abs() > 0.01
    }) {
        return Err(());
    }
    let left = ctx.setup.margin_left + p.left_indent;
    let right = left + avail;
    if ctx.top - ctx.bottom < lb.edge - 0.01 {
        return Err(());
    }
    let mut slots = Vec::<(usize, usize, f32, f32)>::new();
    let mut y = ctx.y;
    let mut row = 0;
    let mut planned_page = page;
    let row_limit = raw.len().saturating_mul(16).saturating_add(64).min(4096);
    while row < row_limit && planned_page.saturating_sub(page) < 256 {
        y = avoid_wrap_bands(&ctx.wrap_bands, planned_page, y, lb.edge);
        if y - lb.edge < ctx.bottom - 0.01 {
            planned_page += 1;
            y = ctx.top;
            continue;
        }
        let intervals = square_intervals(&ctx.wrap_bands, planned_page, y, lb.edge, left, right);
        // A wholly excluded row or one too narrow to carry text requires more
        // complex vertical advancement, currently reported as partial.
        if intervals.is_empty() {
            break;
        }
        for (a, b) in intervals {
            if b - a >= lb.lh.max(4.) {
                slots.push((row, planned_page, a - left, b - a));
            }
        }
        if slots.last().is_none_or(|s| s.0 != row) {
            break;
        }
        y -= lb.lh;
        row += 1;
    }
    if slots.is_empty() {
        return Err(());
    }
    let widths: Vec<_> = slots.iter().map(|s| s.3).collect();
    let fragments = wrap_runs_profiled(
        &p.runs,
        p.auto_space,
        fonts,
        default_pt,
        avail,
        false,
        false,
        BODY_SQUEEZE,
        0.,
        nums,
        tab,
        &mut ctx.links,
        &ctx.page_refs,
        &widths,
    );
    if fragments.len() > slots.len() {
        return Err(());
    }
    let chars = |lines: &[RawLine]| {
        lines
            .iter()
            .flat_map(|l| l.glyphs.iter())
            .filter(|g| !g.ch.is_whitespace() && g.dec & (MATH_RULE | MATH_EXTENT) == 0)
            .map(|g| g.ch)
            .collect::<String>()
    };
    if chars(raw) != chars(&fragments) {
        return Err(());
    }
    let mut merged: Vec<RawLine> = Vec::new();
    let mut last_row = None;
    let mut row_pages = Vec::new();
    for (mut frag, (row, row_page, offset, width)) in fragments.into_iter().zip(slots) {
        if frag
            .glyphs
            .iter()
            .filter(|g| !g.ch.is_whitespace() && g.dec & (MATH_RULE | MATH_EXTENT) == 0)
            .any(|g| g.x < -0.1 || g.x + g.adv > width + 0.1)
        {
            return Err(());
        }
        for g in &mut frag.glyphs {
            g.x += offset;
        }
        frag.width += offset;
        if last_row == Some(row) {
            let Some(prev) = merged.last_mut() else {
                return Err(());
            };
            prev.width = prev.width.max(frag.width);
            prev.size = prev.size.max(frag.size);
            prev.lh = prev.lh.max(frag.lh);
            prev.glyphs.extend(frag.glyphs);
        } else {
            merged.push(frag);
            row_pages.push(row_page);
            last_row = Some(row);
        }
    }
    if merged.len() != last_row.map_or(0, |v| v + 1)
        || ctx.count_fit(&merged) != row_pages.iter().take_while(|&&p| p == page).count()
        || (p.widow && row_pages.first() != row_pages.last())
        || merged.iter().any(|l| {
            let b = ctx.line_box(l, l.size, l.img_h);
            (b.lh - lb.lh).abs() > 0.01
                || (b.edge - lb.edge).abs() > 0.01
                || (b.ascent + b.extra - lb.ascent - lb.extra).abs() > 0.01
        })
    {
        return Err(());
    }
    Ok(Some(merged))
}

/// Predicted placement of one line in an unequal-width section. The prediction
/// uses the same line boxes and keep/widow constraints as the body loop below;
/// accepted profiles must agree with the actual placement at runtime.
#[derive(Debug, Clone, Copy, PartialEq)]
struct ColumnSlot {
    page: usize,
    column: usize,
    y: f32,
    body_width: f32,
}
fn next_column_page_top(ctx: &Ctx, page: usize, old_top: f32) -> f32 {
    if ctx.hdr_bottom.is_empty() {
        return old_top;
    }
    let slots = ctx
        .hdr_bottom
        .get(ctx.sec)
        .copied()
        .unwrap_or([f32::INFINITY; 3]);
    let slot = hf_slot(
        ctx.sec_title_pg,
        ctx.even_odd,
        page == 0,
        page as i32 + 1 + ctx.num_offset,
    );
    (ctx.section_setup.height - ctx.section_setup.margin_top).min(slots[slot])
}
fn plan_unequal_columns(
    ctx: &Ctx,
    p: &crate::model::Paragraph,
    lines: &[RawLine],
) -> Option<Vec<ColumnSlot>> {
    const MAX_PROFILE_LINES: usize = 16_384;
    if lines.is_empty() || lines.len() > MAX_PROFILE_LINES {
        return None;
    }
    let metrics: Vec<_> = lines
        .iter()
        .map(|l| ctx.line_box(l, l.size, l.img_h))
        .collect();
    if metrics
        .iter()
        .any(|b| !b.lh.is_finite() || b.lh <= 0.0 || !b.edge.is_finite())
    {
        return None;
    }
    let mut result = Vec::with_capacity(lines.len());
    let mut page = ctx.pages.len();
    let mut column = ctx.columns.index;
    let mut y = ctx.y;
    let mut top = ctx.region_top();
    let mut bottom = ctx.bottom;
    let mut empty = ctx.flow_empty();
    let mut at = 0;
    let mut advances = 0;
    let fit = |start: f32, bottom: f32, at: usize| {
        let mut cursor = start;
        metrics[at..]
            .iter()
            .take_while(|b| {
                let yes = cursor - b.edge - bottom >= -0.01;
                cursor -= b.lh;
                yes
            })
            .count()
    };
    while at < metrics.len() {
        let total = metrics.len() - at;
        let raw_fit = fit(y, bottom, at);
        let mut take = raw_fit;
        if take > 0 && take < total && p.keep_lines && !p.in_table && fit(top, bottom, at) >= total
        {
            take = 0;
        }
        if take < total && p.widow && !p.in_table && total >= 2 {
            if total - take == 1 {
                take -= 1;
            }
            if take == 1 {
                take = 0;
            }
        }
        if take == 0 {
            if empty {
                // A physically over-height first line is not a valid width
                // prediction, even though ordinary body flow retains it.
                if raw_fit == 0 {
                    return None;
                }
                take = 1;
            } else {
                advances += 1;
                if advances > metrics.len() + ctx.columns.widths.len() {
                    return None;
                }
                column += 1;
                if column == ctx.columns.widths.len() {
                    column = 0;
                    page += 1;
                    top = next_column_page_top(ctx, page, top);
                    bottom = ctx.section_setup.margin_bottom;
                }
                y = top;
                empty = true;
                continue;
            }
        }
        let (_, body_width) = *ctx.columns.widths.get(column)?;
        for b in &metrics[at..at + take] {
            result.push(ColumnSlot {
                page,
                column,
                y,
                body_width,
            });
            y -= b.lh;
        }
        at += take;
        empty = false;
    }
    Some(result)
}

/// Reuse the normal breaker with a per-line column-width profile. Changes in
/// wrapping can move a widow or a tall line across a column boundary, so the
/// profile is planned again from the actual line boxes until it is stable.
/// A capped iteration count and a text/geometry audit ensure that nonconverging
/// or unsupported cases do not silently claim exact support.
#[allow(clippy::too_many_arguments)]
fn reflow_unequal_columns(
    ctx: &mut Ctx,
    p: &crate::model::Paragraph,
    raw: &[RawLine],
    fonts: &Fonts<'_>,
    default_pt: f32,
    nums: PageNums,
    tab: &TabCfg<'_>,
) -> Option<(Vec<RawLine>, Vec<ColumnSlot>)> {
    if !ctx.fn_page.is_empty()
        || !ctx.fn_carry.is_empty()
        || !ctx.wrap_bands.is_empty()
        || p.runs.iter().any(|r| {
            r.image.is_some()
                || r.note.is_some()
                || r.text
                    .chars()
                    .any(|ch| (ch.is_control() && ch != '\n') || ch == '\u{ad}')
        })
    {
        return None;
    }
    let min_body = ctx
        .columns
        .widths
        .iter()
        .map(|(_, w)| *w)
        .fold(ctx.body_w, f32::min);
    let min_avail = (min_body - p.left_indent - p.right_indent).max(1.0);
    let hang_punct = matches!(p.align, Align::Left | Align::Justify) && p.overflow_punct;
    let mut plan = plan_unequal_columns(ctx, p, raw)?;
    let mut seen = Vec::new();
    for _ in 0..8 {
        if seen.contains(&plan) {
            return None;
        }
        let widths: Vec<_> = plan
            .iter()
            .map(|slot| (slot.body_width - p.left_indent - p.right_indent).max(1.0))
            .collect();
        let candidate = wrap_runs_profiled(
            &p.runs,
            p.auto_space,
            fonts,
            default_pt,
            min_avail,
            p.align == Align::Justify,
            hang_punct,
            BODY_SQUEEZE,
            p.first_indent,
            nums,
            tab,
            &mut ctx.links,
            &ctx.page_refs,
            &widths,
        );
        let actual = plan_unequal_columns(ctx, p, &candidate)?;
        if actual == plan {
            // Spaces may be consumed at a wrap, but all non-space characters
            // (including punctuation and case) must occur in the same order.
            let same = candidate
                .iter()
                .flat_map(|l| l.glyphs.iter().map(|g| g.ch))
                .filter(|c| !c.is_whitespace())
                .eq(raw
                    .iter()
                    .flat_map(|l| l.glyphs.iter().map(|g| g.ch))
                    .filter(|c| !c.is_whitespace()));
            let fits = candidate.iter().zip(&actual).all(|(line, slot)| {
                let avail = (slot.body_width - p.left_indent - p.right_indent).max(1.);
                let last = line.glyphs.last();
                let allowance = if hang_punct && last.is_some_and(|g| matches!(g.ch, ',' | '.')) {
                    last.map_or(0.25, |g| g.adv + 0.25)
                } else {
                    0.25
                };
                line.width <= avail + allowance
                    && line.glyphs.iter().all(|g| g.x + g.adv <= avail + allowance)
            });
            return (same && fits).then_some((candidate, actual));
        }
        seen.push(plan);
        plan = actual;
    }
    None
}

/// A connected Word paragraph frame requires identical resolved edges and indent bounds.
fn same_frame(p: &crate::model::Paragraph, q: &crate::model::Paragraph) -> bool {
    p.borders.active()
        && p.borders == q.borders
        && (p.left_indent - q.left_indent).abs() < 0.01
        && (p.right_indent - q.right_indent).abs() < 0.01
}
fn frame_edge(p: &crate::model::Paragraph, i: usize) -> Option<ParagraphEdge> {
    p.borders.edges[i].filter(|e| e.stroke.width > 0.0)
}
fn edge_room(edge: Option<ParagraphEdge>, both_sides: bool) -> f32 {
    edge.map_or(0., |e| {
        e.stroke.effective_width() + e.space * if both_sides { 2. } else { 1. }
    })
}
fn frame_lead(p: &crate::model::Paragraph, connected: bool) -> f32 {
    edge_room(frame_edge(p, if connected { 4 } else { 0 }), connected)
}
fn frame_trail(p: &crate::model::Paragraph, connected: bool) -> f32 {
    if connected {
        0.
    } else {
        edge_room(frame_edge(p, 2), false)
    }
}
/// Paint the final line box's share of a paragraph frame. Split paragraphs
/// do not invent new horizontal borders on continuation pages.
fn paint_paragraph_frame(
    ctx: &mut Ctx,
    p: &crate::model::Paragraph,
    first: bool,
    last: bool,
    connected: (bool, bool),
    same_region_before: bool,
    remaining_before: f32,
) {
    let (connected_before, connected_after) = connected;
    if !p.borders.active() {
        return;
    }
    let Some(line) = ctx.lines.last() else { return };
    let Some([t, b]) = line.box_offsets else {
        return;
    };
    let top = line.baseline + t;
    let bottom = line.baseline + b;
    let prev_bottom = ctx
        .lines
        .iter()
        .rev()
        .nth(1)
        .and_then(|l| l.box_offsets.map(|b| l.baseline + b[1]));
    let l = p.left_indent - 1.5;
    let r = ctx.body_w - p.right_indent + 1.5;
    let left = frame_edge(p, 1);
    let right = frame_edge(p, 3);
    let x0 = l - edge_room(left, false);
    let x1 = r + edge_room(right, false);
    let mut side_top = top;
    let mut side_bottom = bottom;
    let mut rects = Vec::new();
    let mut ink = |x: f32, y: f32, w: f32, h: f32, color: u32| {
        if w > 0. && h > 0. {
            rects.push(Rect {
                x,
                y,
                w,
                h,
                lw: 0.,
                fill: Some(color),
                border_paint: None,
                pattern: None,
                paragraph_band: false,
            });
        }
    };
    // Compound width reserves the full envelope, but the white gap is not ink.
    // At corners the inner bands join without crossing the outer band's gap.
    let double = |edge: Option<ParagraphEdge>| {
        edge.filter(|e| e.stroke.kind == crate::model::BorderKind::Double)
            .map_or(0., |e| e.stroke.width)
    };
    let mut inner_top_inset = 0.;
    let mut inner_bottom_inset = 0.;
    let mut horizontal = |e: ParagraphEdge, y: f32, cap: bool, top_cap: bool| {
        let h = e.stroke.effective_width();
        if e.stroke.kind != crate::model::BorderKind::Double {
            ink(x0, y, x1 - x0, h, e.stroke.color);
            return;
        }
        let w = e.stroke.width;
        let (a, b) = if cap {
            (x0 + 2. * double(left), x1 - 2. * double(right))
        } else {
            (
                x0 + left.map_or(0., |l| l.stroke.effective_width()),
                x1 - right.map_or(0., |r| r.stroke.effective_width()),
            )
        };
        if cap {
            let outer = if top_cap { y + 2. * w } else { y };
            let inner = if top_cap { y } else { y + 2. * w };
            ink(x0, outer, x1 - x0, w, e.stroke.color);
            ink(a, inner, b - a, w, e.stroke.color);
        } else {
            ink(a, y, b - a, w, e.stroke.color);
            ink(a, y + 2. * w, b - a, w, e.stroke.color);
        }
    };
    if first {
        if connected_before && same_region_before {
            side_top = prev_bottom.unwrap_or(top).max(top);
            if let Some(e) = frame_edge(p, 4) {
                let h = e.stroke.effective_width();
                // Word positions a double between-rule after the preceding
                // paragraph's after-space; only the remaining collapsed
                // before-space belongs below the rule.
                let y = top
                    + e.space
                    + if e.stroke.kind == crate::model::BorderKind::Double {
                        remaining_before
                    } else {
                        0.
                    };
                horizontal(e, y, false, true);
                side_top = side_top.max(y + h);
            }
        } else if !connected_before {
            if let Some(e) = frame_edge(p, 0) {
                let h = e.stroke.effective_width();
                let y = top + e.space;
                horizontal(e, y, true, true);
                side_top = y + h;
                inner_top_inset = 2. * double(Some(e));
            }
        }
    }
    if last && !connected_after {
        if let Some(e) = frame_edge(p, 2) {
            let h = e.stroke.effective_width();
            let y = bottom - e.space - h;
            horizontal(e, y, true, false);
            side_bottom = y;
            inner_bottom_inset = 2. * double(Some(e));
        }
    }
    for (edge, is_right) in [(left, false), (right, true)] {
        if let Some(e) = edge {
            let w = e.stroke.effective_width();
            let x = if is_right { x1 - w } else { x0 };
            if e.stroke.kind == crate::model::BorderKind::Double {
                let band = e.stroke.width;
                let outer = if is_right { x + 2. * band } else { x };
                let inner = if is_right { x } else { x + 2. * band };
                ink(
                    outer,
                    side_bottom,
                    band,
                    side_top - side_bottom,
                    e.stroke.color,
                );
                ink(
                    inner,
                    side_bottom + inner_bottom_inset,
                    band,
                    side_top - side_bottom - inner_bottom_inset - inner_top_inset,
                    e.stroke.color,
                );
            } else {
                ink(x, side_bottom, w, side_top - side_bottom, e.stroke.color);
            }
        }
    }
    ctx.rects.extend(rects);
}
fn layout_blocks(
    ctx: &mut Ctx,
    blocks: &[Block],
    fonts: &Fonts<'_>,
    default_pt: f32,
    nums: PageNums,
    secs: &[Section],
    sect_end: Option<&SectEndNotes<'_>>,
) {
    for (bi, block) in blocks.iter().enumerate() {
        if ctx.fn_trial && ctx.region_seq >= ctx.trial_stop_regions {
            break;
        }
        let decide_here = !ctx.fn_trial
            && !ctx.en_flow
            && !ctx.fn_mode_decided
            && !ctx.fn_cache.is_empty()
            && (!ctx.fn_carry.is_empty()
                || match block {
                    Block::Para(p) if !p.in_table => p
                        .runs
                        .iter()
                        .any(|r| r.note.is_some_and(|n| !ctx.fn_page.contains(&n))),
                    _ => false,
                });
        if decide_here {
            decide_page_fn_mode(ctx, blocks, bi, fonts, default_pt, nums, secs, sect_end);
        }
        let section_before = ctx.section_before.take();
        let prev_section_forced = std::mem::take(&mut ctx.section_forced_page);
        match block {
            Block::Para(p) => {
                let framed = p.borders.active();
                let connected_before = framed
                    && bi
                        .checked_sub(1)
                        .and_then(|i| blocks.get(i))
                        .is_some_and(|b| matches!(b, Block::Para(q) if same_frame(p,q)));
                let connected_after = framed
                    && blocks
                        .get(bi + 1)
                        .is_some_and(|b| matches!(b, Block::Para(q) if same_frame(p,q)));
                let lead = frame_lead(p, connected_before);
                let trail = frame_trail(p, connected_after);
                let frame_origin = (ctx.pages.len(), ctx.columns.index);
                let paragraph_before = if let Some(s) = section_before.filter(|_| !p.in_table) {
                    (p.before - s.subtract).max(0.0)
                } else {
                    p.before.max(0.0)
                };
                // `w:pageBreakBefore` starts a new page unless already at a fresh page top
                // (document start, after an explicit break, or after a section break).
                let broke_for_pbb = p.page_break_before
                    && !p.in_table
                    && !ctx.en_flow
                    && (ctx.top - ctx.y > 0.05 || ctx.columns.index > 0);
                // After `w:pageBreakBefore`, Word keeps only `max(0, before - prev_after)` above
                // the first line rather than full space-before or zero.
                let pbb_before = if broke_for_pbb {
                    (paragraph_before - ctx.pending_after).max(0.0)
                } else {
                    0.0
                };
                if broke_for_pbb {
                    ctx.end_page();
                    ctx.prev_style = None;
                }
                let mut body_w = ctx.body_w;
                let size = p
                    .runs
                    .iter()
                    .filter_map(|r| r.format.size_hp)
                    .map(|v| v as f32 / 2.0)
                    .fold(default_pt, f32::max);
                // Line height depends only on font metrics and `w:spacing`; docGrid linePitch stays out.
                ctx.spacing = para_spacing(p);
                ctx.para_pt = p
                    .mark
                    .size_hp
                    .or(p.para_rpr.size_hp)
                    .map(|v| v as f32 / 2.0)
                    .unwrap_or(default_pt);
                // `w:contextualSpacing` suppresses space-before only between same-style paragraphs; space-after still applies.
                // Word keeps space-before at document start. A fresh section or
                // invisible continuous break suppresses it; ordinary flow also
                // suppresses it when pushing a paragraph to a new page.
                let same_style = p.contextual
                    && !p.in_table
                    && ctx.prev_style.as_deref() == Some(p.style_id.as_deref().unwrap_or(""));
                // On one page adjacent paragraph spacing is max(after, before); a fresh page top
                // starts with `pending_after` already cleared, so only space-before applies there.
                // With `w:contextualSpacing` between matching styles both sides' spacing is ignored.
                let before = if same_style { 0.0 } else { paragraph_before };
                let pending_after = if same_style { 0.0 } else { ctx.pending_after };
                let paragraph_gap = if section_before.is_some_and(|s| s.additive_after) {
                    pending_after + before
                } else {
                    pending_after.max(before)
                };
                if ctx.columns.active() && (!p.bookmarks.is_empty() || p.page_break_before) {
                    ctx.columns.balance_ok = false;
                }
                let keeps_next = |b: &Block| -> bool {
                    match b {
                        Block::Para(q) => !q.in_table && q.keep_next,
                        Block::Table(t) => t.row_items.last().is_some_and(|row| {
                            row.cells
                                .iter()
                                .any(|c| c.last_paragraph().is_some_and(|p| p.keep_next))
                        }),
                        _ => false,
                    }
                };
                let linked_from_prev = bi > 0 && keeps_next(&blocks[bi - 1]);
                let mut ce = bi;
                while matches!(blocks.get(ce), Some(Block::Para(q)) if !q.in_table && q.keep_next)
                    && matches!(blocks.get(ce + 1), Some(Block::Para(q)) if !q.in_table)
                {
                    ce += 1;
                }
                let body_page_nonempty = ctx.region_top() - ctx.y > 0.05;
                // A keepNext chain moves to the next page only as a whole from its start when it
                // cannot fit on the current page; once a chain has begun on a page (also across a
                // keepNext-bound table), later paragraphs flow by their own keepLines and widow rules.
                let mut broke_for_chain = false;
                if !linked_from_prev && p.keep_next && body_page_nonempty {
                    let start_y = ctx.y - paragraph_gap;
                    if !chain_fits_here(ctx, blocks, bi, ce, start_y, fonts, default_pt, nums) {
                        ctx.end_region();
                        body_w = ctx.body_w;
                        broke_for_chain = true;
                    }
                }
                ctx.y -= if broke_for_pbb {
                    pbb_before
                } else if broke_for_chain {
                    pending_after
                } else {
                    paragraph_gap
                };
                ctx.pending_after = 0.0;
                // The gap between content and the frame consumes vertical flow, but
                // left/right borders extend outward and do not reduce the text measure.
                ctx.y -= lead;
                if framed && ctx.columns.active() {
                    ctx.columns.balance_ok = false;
                    ctx.stats.partial_columns += 1;
                }
                // `relativeFrom="paragraph"` uses this first line-box top, after
                // resolving the preceding after/before gap.
                let para_top = ctx.y;
                let line_meta = |line: usize, total: usize| ColumnLineMeta {
                    paragraph: bi,
                    line,
                    total,
                    gap_before: if line == 0 { paragraph_gap } else { 0.0 },
                    keep_next: p.keep_next,
                    keep_lines: p.keep_lines,
                    widow: p.widow,
                };
                let left = p.left_indent;
                let mut avail = (body_w - left - p.right_indent).max(1.0);
                if p.runs
                    .iter()
                    .all(|r| r.text.is_empty() && r.image.is_none())
                {
                    // An empty paragraph's line box is sized by its paragraph mark (w:pPr/w:rPr),
                    // not by a neighbouring run's size or the document default font.
                    let mark_pt = p.mark.size_hp.map(|v| v as f32 / 2.0).unwrap_or(size);
                    let mark_slot = p
                        .mark
                        .font_ascii
                        .as_deref()
                        .and_then(|n| fonts.names.get(n).copied())
                        .unwrap_or(0);
                    if ctx.columns.active() {
                        ctx.columns.next_meta = Some(line_meta(0, 1));
                    }
                    ctx.push_line(
                        Vec::new(),
                        Vec::new(),
                        0.0,
                        mark_pt,
                        Align::Left,
                        body_w - p.right_indent,
                        left,
                        mark_slot,
                        0.0,
                    );
                    ctx.shade_body_line(p);
                    paint_paragraph_frame(
                        ctx,
                        p,
                        true,
                        true,
                        (connected_before, connected_after),
                        frame_origin == (ctx.pages.len(), ctx.columns.index),
                        (paragraph_gap - pending_after).max(0.),
                    );
                    record_para_bookmarks(ctx, &p.bookmarks);
                } else {
                    let tab = TabCfg {
                        stops: &p.tabs,
                        step: ctx.default_tab,
                        left,
                        margin_limit: body_tab_limit(ctx, p),
                        ptab_right_indent: ctx.wrap_bands.is_empty().then_some(p.right_indent),
                    };
                    let mut pending = wrap_runs(
                        &p.runs,
                        p.auto_space,
                        fonts,
                        default_pt,
                        avail,
                        p.align == Align::Justify,
                        matches!(p.align, Align::Left | Align::Justify) && p.overflow_punct,
                        BODY_SQUEEZE,
                        p.first_indent,
                        nums,
                        &tab,
                        &mut ctx.links,
                        &ctx.page_refs,
                    );
                    let mut column_plan = None;
                    if ctx.columns.unequal() && ctx.count_fit(&pending) < pending.len() {
                        if let Some((wrapped, plan)) =
                            reflow_unequal_columns(ctx, p, &pending, fonts, default_pt, nums, &tab)
                        {
                            pending = wrapped;
                            column_plan = Some(plan);
                        } else {
                            // Preserve all content with a conservative minimum measure
                            // when complex columns cannot be profiled safely.
                            ctx.stats.partial_columns += 1;
                            body_w = ctx
                                .columns
                                .widths
                                .iter()
                                .map(|(_, w)| *w)
                                .fold(body_w, f32::min);
                            avail = (body_w - left - p.right_indent).max(1.0);
                            let narrow_tab = TabCfg {
                                margin_limit: Some(body_w - left),
                                ptab_right_indent: None,
                                ..tab
                            };
                            pending = wrap_runs(
                                &p.runs,
                                p.auto_space,
                                fonts,
                                default_pt,
                                avail,
                                p.align == Align::Justify,
                                matches!(p.align, Align::Left | Align::Justify) && p.overflow_punct,
                                BODY_SQUEEZE,
                                p.first_indent,
                                nums,
                                &narrow_tab,
                                &mut ctx.links,
                                &ctx.page_refs,
                            );
                        }
                    }
                    match reflow_square(ctx, p, &pending, fonts, default_pt, avail, nums, &tab) {
                        Ok(Some(lines)) => pending = lines,
                        Ok(None) => {}
                        Err(()) => ctx.stats.partial_shapes += 1,
                    }
                    if p.align == Align::Justify {
                        if let Some(plan) = &column_plan {
                            let nonfinal = pending.len().saturating_sub(1);
                            for (line, slot) in pending.iter_mut().zip(plan).take(nonfinal) {
                                justify_line(
                                    line,
                                    (slot.body_width - left - p.right_indent).max(1.0),
                                );
                            }
                        } else {
                            finish_justified(&mut pending, avail);
                        }
                    }
                    let align_tabs = matches!(p.align, Align::Right | Align::Center)
                        && p.runs.iter().any(|r| r.text.contains('\t'));
                    let para_line_total = pending.len();
                    // Widow and orphan control: Word keeps two lines of a paragraph together
                    // across a page break, so a lone line at either edge moves to the next page.
                    // `keepLines` moves the whole paragraph when it fits on one page.
                    let mut bm_recorded = p.bookmarks.is_empty();
                    let mut line_index = 0;
                    while !pending.is_empty() {
                        let total = pending.len();
                        let mut fit = ctx.count_fit(&pending);
                        if framed {
                            // Border padding must remain above the bottom margin. Count
                            // full line boxes, not just their ink/baseline envelopes.
                            let mut y = ctx.y;
                            let mut n = 0;
                            for (i, l) in pending.iter().take(fit).enumerate() {
                                let h = ctx.line_box(l, l.size, l.img_h).lh;
                                let extra = if i + 1 == pending.len() { trail } else { 0. };
                                if y - h - extra < ctx.bottom - 0.01 {
                                    break;
                                }
                                y -= h;
                                n += 1;
                            }
                            fit = n;
                        }
                        let mut take = fit;
                        if take > 0
                            && take < total
                            && p.keep_lines
                            && !p.in_table
                            && ctx.count_fit_from(ctx.region_top(), &pending, ctx.pages.len() + 1)
                                >= total
                        {
                            take = 0;
                        }
                        if take < total && p.widow && !p.in_table && total >= 2 {
                            if total - take == 1 {
                                take -= 1;
                            }
                            if take == 1 {
                                take = 0;
                            }
                        }
                        if take == 0 {
                            if ctx.only_cont_sep_on_page()
                                && ctx.fn_page.is_empty()
                                && ctx.fn_carry.is_empty()
                            {
                                take = fit.max(1);
                            } else if ctx.flow_empty()
                                && ctx.fn_page.is_empty()
                                && ctx.fn_carry.is_empty()
                            {
                                take = 1;
                            } else {
                                let balance_ok = ctx.columns.balance_ok;
                                ctx.end_region();
                                if framed && line_index == 0 {
                                    ctx.y -= lead;
                                }
                                ctx.columns.balance_ok &= balance_ok;
                                if ctx.columns.active()
                                    && !ctx.fn_cache.is_empty()
                                    && !ctx.fn_trial
                                    && !ctx.fn_mode_decided
                                    && (!ctx.fn_carry.is_empty()
                                        || pending
                                            .iter()
                                            .any(|l| l.glyphs.iter().any(|g| g.note != NO_NOTE)))
                                {
                                    if line_index == 0
                                        && p.before <= 0.01
                                        && !p.page_break_before
                                        && !p.keep_next
                                    {
                                        // Retry the footnote reservation trial at the new
                                        // column when no fragment of this paragraph has
                                        // been emitted and its top gap is already zero.
                                        decide_page_fn_mode(
                                            ctx, blocks, bi, fonts, default_pt, nums, secs,
                                            sect_end,
                                        );
                                    } else {
                                        ctx.stats.partial_columns += 1;
                                    }
                                }
                                continue;
                            }
                        }
                        for mut l in pending.drain(..take) {
                            let mut line_body_w = body_w;
                            if let Some(plan) = &column_plan {
                                if let Some(slot) = plan.get(line_index) {
                                    line_body_w = slot.body_width;
                                    if slot.page != ctx.pages.len()
                                        || slot.column != ctx.columns.index
                                        || (slot.y - ctx.y).abs() > 0.05
                                        || (slot.body_width - ctx.body_w).abs() > 0.05
                                    {
                                        ctx.stats.partial_columns += 1;
                                    }
                                } else {
                                    ctx.stats.partial_columns += 1;
                                }
                            }
                            if ctx.columns.active() {
                                ctx.columns.next_meta =
                                    Some(line_meta(line_index, para_line_total));
                            }
                            line_index += 1;
                            ctx.stats.glyphs += without_tabs(&l.glyphs).count();
                            ctx.push_line(
                                l.glyphs,
                                std::mem::take(&mut l.images),
                                l.img_h,
                                l.size,
                                p.align,
                                line_body_w - p.right_indent,
                                left,
                                0,
                                if align_tabs { l.width } else { 0.0 },
                            );
                            ctx.shade_body_line(p);
                            paint_paragraph_frame(
                                ctx,
                                p,
                                line_index == 1,
                                line_index == para_line_total,
                                (connected_before, connected_after),
                                frame_origin == (ctx.pages.len(), ctx.columns.index),
                                (paragraph_gap - pending_after).max(0.),
                            );
                            if !bm_recorded {
                                record_para_bookmarks(ctx, &p.bookmarks);
                                bm_recorded = true;
                            }
                        }
                    }
                    if !bm_recorded {
                        record_para_bookmarks(ctx, &p.bookmarks);
                    }
                }
                ctx.y -= trail;
                if ctx.track_para_boxes {
                    ctx.para_boxes.push((para_top, ctx.y));
                }
                ctx.pending_after = p.after.max(0.0);
                ctx.prev_style = Some(p.style_id.clone().unwrap_or_default());
                ctx.spacing = Spacing::Auto;
            }
            Block::Table(t) => {
                let table_gap = ctx.pending_after;
                ctx.y -= table_gap;
                ctx.pending_after = 0.0;
                ctx.prev_style = None;
                let balance_table = secs
                    .get(ctx.sec + 1)
                    .is_some_and(|next| next.break_type == SectBreak::Continuous)
                    && simple_column_table(ctx, t);
                if ctx.columns.active() && !balance_table {
                    ctx.columns.balance_ok = false;
                }
                if ctx.columns.unequal() {
                    ctx.stats.partial_columns += 1;
                    ctx.body_w = ctx
                        .columns
                        .widths
                        .iter()
                        .map(|(_, w)| *w)
                        .fold(ctx.body_w, f32::min);
                }
                layout_table(ctx, t, fonts, default_pt, table_gap, balance_table);
                if ctx.columns.active() {
                    ctx.body_w = ctx.setup.body_width();
                }
                ctx.pending_after = 0.0;
            }
            Block::Image(img) => {
                if ctx.columns.active() {
                    ctx.columns.balance_ok = false;
                }
                ctx.y -= ctx.pending_after;
                ctx.pending_after = 0.0;
                ctx.prev_style = None;
                let mut body_w = ctx.body_w;
                let mut w = img.w.min(body_w);
                let mut h = if img.w > 0.0 {
                    img.h * (w / img.w)
                } else {
                    img.h
                };
                if h > 0.0 && h <= ctx.region_top() - ctx.limit() {
                    ctx.spacing = Spacing::Auto;
                    if ctx.region_has_items() && ctx.y - h < ctx.limit() {
                        ctx.end_region();
                        body_w = ctx.body_w;
                        w = img.w.min(body_w);
                        h = img.h * (w / img.w);
                        if h > ctx.region_top() - ctx.limit() {
                            ctx.stats.skipped_images += 1;
                            continue;
                        }
                    }
                    let x = match img.align {
                        Align::Center => (body_w - w) / 2.0,
                        Align::Right => body_w - w,
                        _ => 0.0,
                    };
                    ctx.images.push(PlacedImage {
                        id: img.id,
                        x,
                        y: ctx.y - h,
                        w,
                        h,
                        rotation: 0.0,
                        crop: [0.0; 4],
                    });
                    ctx.stats.images += 1;
                    ctx.y -= h;
                } else {
                    ctx.stats.skipped_images += 1;
                }
            }
            Block::PageBreakLine(p) => {
                // A single invisible break paragraph has to fit a line box
                // before its explicit break, but does not paint or consume a
                // line in the output. Its space-after belongs to neither page.
                let nonempty = ctx.top - ctx.y > 0.05;
                if p.page_break_before && !ctx.en_flow && nonempty {
                    ctx.end_page();
                } else if nonempty {
                    let same_style = p.contextual
                        && ctx.prev_style.as_deref() == Some(p.style_id.as_deref().unwrap_or(""));
                    let before = if same_style {
                        0.0
                    } else {
                        ctx.pending_after.max(p.before.max(0.0))
                    };
                    ctx.spacing = para_spacing(p);
                    let size = p
                        .mark
                        .size_hp
                        .or(p.para_rpr.size_hp)
                        .map(|v| v as f32 / 2.0)
                        .unwrap_or(default_pt);
                    ctx.para_pt = size;
                    let slot_hint = p
                        .mark
                        .font_ascii
                        .as_deref()
                        .and_then(|n| fonts.names.get(n).copied())
                        .unwrap_or(0);
                    let probe = RawLine {
                        glyphs: Vec::new(),
                        images: Vec::new(),
                        img_h: 0.0,
                        size,
                        slot_hint,
                        lh: 0.0,
                        align: Align::Left,
                        width: 0.0,
                    };
                    let line = ctx.line_box(&probe, size, 0.0);
                    if !ctx.body_line_fits(
                        ctx.y - before,
                        line.lh,
                        ctx.fn_area(&[]),
                        ctx.fn_min_area(&[]),
                    ) {
                        ctx.end_page();
                    }
                }
                ctx.pending_after = 0.0;
                ctx.prev_style = None;
                ctx.end_page();
            }
            Block::ColumnBreak => {
                ctx.columns.balance_ok = false;
                ctx.pending_after = 0.0;
                ctx.prev_style = None;
                ctx.end_region();
            }
            Block::PageBreak => {
                ctx.pending_after = 0.0;
                ctx.prev_style = None;
                ctx.explicit_page_break();
            }
            // Section break: flush this section's endnotes when placed at `sectEnd`, then start the
            // next section on a new page. Word ends the page after section-end notes even for `continuous`.
            Block::SectionBreak(k) => {
                let Some(sec) = secs.get(*k) else { continue };
                let mut notes_flushed_page = false;
                let prev_notes = sect_end.and_then(|se| se.notes.get(k.saturating_sub(1)));
                if let (Some(se), Some(sn)) = (sect_end, prev_notes) {
                    if !sn.is_empty() {
                        // Keep the preceding paragraph's space-after before the leading separator,
                        // matching the document-final endnote stream.
                        layout_endnote_stream(ctx, se.sep, sn, fonts, default_pt, nums, secs);
                        ctx.pending_after = 0.0;
                        if !ctx.lines.is_empty() || !ctx.rects.is_empty() || !ctx.images.is_empty()
                        {
                            ctx.end_page();
                        }
                        notes_flushed_page = true;
                    }
                }
                let body_empty =
                    ctx.lines.is_empty() && ctx.rects.is_empty() && ctx.images.is_empty();
                let must_close = !notes_flushed_page && (prev_section_forced || !body_empty);
                let media_changes = ctx.physical_setup.width != sec.page.width
                    || ctx.physical_setup.height != sec.page.height
                    || ctx.physical_setup.landscape != sec.page.landscape;
                if sec.break_type == SectBreak::NextColumn {
                    let (next_cols, bad) = ColumnFlow::resolve(sec);
                    if !bad
                        && ctx.section_setup == sec.page
                        && ctx.columns.widths == next_cols.widths
                        && ctx.columns.separator == next_cols.separator
                        && ctx.columns.active()
                        && !notes_flushed_page
                        && sec.pg_num_start.is_none()
                        && secs.get(k.saturating_sub(1)).is_some_and(|prev| {
                            prev.header_slot == sec.header_slot
                                && prev.footer_slot == sec.footer_slot
                                && prev.title_pg == sec.title_pg
                                && prev.pg_num_fmt == sec.pg_num_fmt
                        })
                    {
                        let old_page = ctx.pages.len();
                        ctx.end_region();
                        ctx.columns.balance_ok = false;
                        if ctx.pages.len() != old_page {
                            ctx.hf_sec = *k;
                            ctx.page_is_sec_start = true;
                        }
                        ctx.sec = *k;
                        ctx.sec_title_pg = sec.title_pg;
                        ctx.prev_style = None;
                        ctx.pending_after = 0.0;
                        continue;
                    }
                    if ctx.columns.active() || next_cols.active() || bad {
                        ctx.stats.partial_columns += 1;
                    }
                }
                let outgoing_columns = ctx.columns.active() && !body_empty;
                let balanced = sec.break_type == SectBreak::Continuous
                    && outgoing_columns
                    && !media_changes
                    && !notes_flushed_page
                    && ctx.balance_columns();
                if sec.break_type == SectBreak::Continuous && outgoing_columns && !balanced {
                    ctx.stats.partial_columns += 1;
                }
                let shares_page = sec.break_type == SectBreak::Continuous
                    && (!outgoing_columns || balanced)
                    && !notes_flushed_page
                    && !media_changes;
                if shares_page {
                    // Continuous sections with the same paper may change body
                    // margins, but cannot discard the geometry of prior content.
                    // An invisible carrier suppresses the following before gap,
                    // while an inline carrier uses ordinary max(after,before).
                    if let Some(prev) = secs.get(k.saturating_sub(1)).filter(|s| s.end_break_empty)
                    {
                        ctx.section_before = Some(SectionBefore {
                            subtract: prev.end_break_after,
                            additive_after: true,
                        });
                        ctx.prev_style = None;
                    }
                    if body_empty {
                        apply_pg_num_restart(ctx, sec);
                    }
                    ctx.enter_section(sec, *k, body_empty);
                } else {
                    if must_close {
                        ctx.end_page();
                    }
                    ctx.pending_after = 0.0;
                    ctx.prev_style = None;
                    apply_pg_num_restart(ctx, sec);
                    ctx.enter_section(sec, *k, true);
                    if matches!(sec.break_type, SectBreak::OddPage | SectBreak::EvenPage) {
                        let want_odd = sec.break_type == SectBreak::OddPage;
                        let next_no = ctx.pages.len() as i32 + 1 + ctx.num_offset;
                        let on_parity = next_no.rem_euclid(2) == if want_odd { 1 } else { 0 };
                        if !on_parity {
                            ctx.end_blank_page();
                        }
                    }
                    ctx.section_before = Some(SectionBefore {
                        subtract: secs
                            .get(k.saturating_sub(1))
                            .map_or(0.0, |s| s.end_break_after),
                        additive_after: false,
                    });
                    ctx.section_forced_page = true;
                }
            }
        }
    }
}

/// Lay out one endnote run in body flow: leading separator paragraph and rule, then note paragraphs.
/// Pages entered while note paragraphs are being placed receive the continuation separator at page top.
fn layout_endnote_stream(
    ctx: &mut Ctx,
    sep: &[Block],
    notes: &[Block],
    fonts: &Fonts<'_>,
    default_pt: f32,
    nums: PageNums,
    secs: &[Section],
) {
    if notes.is_empty() {
        return;
    }
    if !sep.is_empty() {
        // Word lays out the separator pseudo-paragraph outside the docGrid: its line box
        // keeps the natural font height even when it inherits snap-to-grid.
        let mut sep_blocks = sep.to_vec();
        for b in &mut sep_blocks {
            if let Block::Para(p) = b {
                p.snap_to_grid = false;
            }
        }
        layout_blocks(ctx, &sep_blocks, fonts, default_pt, nums, secs, None);
        if let Some(base) = ctx.lines.last().map(|l| l.baseline) {
            ctx.rects.push(Rect {
                x: 0.0,
                y: base + 2.4 - 0.36,
                w: NOTE_SEP_WIDTH.min(ctx.body_w),
                h: 0.72,
                lw: 0.0,
                fill: Some(0),
                pattern: None,
                paragraph_band: false,
                border_paint: None,
            });
        }
    }
    ctx.en_flow = true;
    layout_blocks(ctx, notes, fonts, default_pt, nums, secs, None);
    ctx.en_flow = false;
    ctx.en_cont_pages_len = usize::MAX;
}

/// Lay out every footnote at the body width once; the page pass only moves the lines it needs.
/// Effective gap above a footnote line: footnote-start lines take `max(prev after, lead)`, the first line takes 0.
fn eff_note_gap(l: &FnLine, prev_trail: Option<f32>) -> f32 {
    match prev_trail {
        None => 0.0,
        Some(pt) if l.note_start => pt.max(l.lead),
        Some(_) => l.gap,
    }
}

/// Returns (sum of line heights and effective gaps, trailing `after` of the last line).
fn note_block<'a>(it: impl Iterator<Item = &'a FnLine>) -> (f32, f32) {
    let mut h = 0.0f32;
    let mut prev_trail: Option<f32> = None;
    for l in it {
        h += l.lh + eff_note_gap(l, prev_trail);
        prev_trail = Some(l.trail);
    }
    (h, prev_trail.unwrap_or(0.0))
}

/// Base offset from the footnote text block top up to the separator rule, excluding the
/// rule's offset above the separator paragraph baseline: separator space-after plus the
/// distance from the separator line-box baseline down to its box bottom.
fn sep_base_offset_x(
    size: f32,
    slot: usize,
    after: f32,
    rule: LineRule,
    base_lh: &[f32],
    ascent: &[f32],
    descent: &[f32],
) -> f32 {
    let blh = base_lh.get(slot).copied().unwrap_or(1.0);
    let asc = size * ascent.get(slot).copied().unwrap_or(0.75);
    let desc = size * descent.get(slot).copied().unwrap_or(0.2);
    let font_lh = size * blh;
    let (lh, base_off) = match rule {
        LineRule::Exact(h) => (h, h * 0.8),
        LineRule::AtLeast(h) => {
            let lh = font_lh.max(h);
            let extra = (font_lh - asc - desc).max(0.0) * 0.5;
            (lh, asc + extra)
        }
        LineRule::Auto => {
            let extra = (font_lh - asc - desc).max(0.0) * 0.5;
            (font_lh, asc + extra)
        }
        LineRule::Multiple(m) => {
            let lh = font_lh * m;
            let extra = (font_lh - asc - desc).max(0.0) * 0.5;
            (lh, asc + extra)
        }
    };
    after.max(0.0) + (lh - base_off).max(0.0)
}

fn stitch_note_gaps(lines: &mut [FnLine]) {
    let mut prev_trail: Option<f32> = None;
    for (i, l) in lines.iter_mut().enumerate() {
        l.gap = if i == 0 {
            0.0
        } else {
            eff_note_gap(l, prev_trail)
        };
        prev_trail = Some(l.trail);
    }
}

fn wrap_footnotes(ctx: &mut Ctx, doc: &Doc, fonts: &Fonts<'_>, default_pt: f32) {
    // A note uses the text area of its first reference. The first section's
    // width can differ from that of later pages or newspaper columns.
    let initial = ctx.setup;
    let mut by_note = HashMap::new();
    if doc.sections.len() > 1 {
        let mut setup = initial;
        for block in &doc.blocks {
            if let Block::SectionBreak(index) = block {
                if let Some(section) = doc.sections.get(*index) {
                    setup = section.page;
                    if ctx.allow_columns {
                        let (columns, _) = ColumnFlow::resolve(section);
                        if let Some(&(_, w)) = columns.widths.first() {
                            setup.margin_right = setup.width - setup.margin_left - w;
                        }
                    }
                }
                continue;
            }
            crate::visit_block_paras(std::slice::from_ref(block), &mut |p| {
                for n in p.runs.iter().filter_map(|r| r.note) {
                    by_note.entry(n).or_insert(setup);
                }
            });
        }
    }
    let mut para_id = 0usize;
    for (&num, blocks) in &doc.footnotes {
        ctx.setup = by_note.get(&num).copied().unwrap_or(initial);
        let mut out: Vec<FnLine> = Vec::new();
        let mut pending_gap = 0.0f32;
        let mut last_after = 0.0f32;
        for block in blocks {
            let Block::Para(p) = block else { continue };
            let this_para = para_id;
            para_id += 1;
            let fn_base = match p.line_rule {
                LineRule::Auto => Spacing::Auto,
                LineRule::Multiple(m) => Spacing::Multiple(m),
                LineRule::Exact(pt) => Spacing::Fixed(pt),
                LineRule::AtLeast(pt) => Spacing::AtLeast(pt),
            };
            ctx.spacing =
                if p.snap_to_grid || matches!(fn_base, Spacing::Fixed(_) | Spacing::AtLeast(_)) {
                    fn_base
                } else {
                    Spacing::Ungridded(p.line_rule)
                };
            let left = p.left_indent;
            let shade = p.shade.filter(ParagraphShade::is_paint);
            // Shaded footnote line measures must stay within their painted
            // right indent. Preserve the legacy wrapping of ordinary notes.
            let shade_right = if shade.is_some() || p.runs.iter().any(|r| r.position_tab.is_some())
            {
                p.right_indent
            } else {
                0.0
            };
            let avail = ctx.setup.body_width() - left - shade_right;
            let tab = TabCfg {
                stops: &p.tabs,
                step: ctx.default_tab,
                left,
                margin_limit: None,
                ptab_right_indent: Some(p.right_indent),
            };
            let mut raw = wrap_runs(
                &p.runs,
                p.auto_space,
                fonts,
                default_pt,
                avail,
                p.align == Align::Justify,
                matches!(p.align, Align::Left | Align::Justify) && p.overflow_punct,
                FOOTNOTE_SQUEEZE,
                p.first_indent,
                PageNums::DISABLED,
                &tab,
                &mut ctx.links,
                &ctx.page_refs,
            );
            if raw.is_empty()
                && p.runs
                    .iter()
                    .all(|r| r.text.is_empty() && r.image.is_none())
            {
                raw.push(RawLine {
                    glyphs: Vec::new(),
                    images: Vec::new(),
                    img_h: 0.0,
                    size: default_pt,
                    slot_hint: 0,
                    lh: default_pt * fonts.base_lh[0],
                    align: p.align,
                    width: 0.0,
                });
            }
            let is_note_first = out.is_empty();
            let mut first = true;
            if p.align == Align::Justify {
                finish_justified(&mut raw, avail);
            }
            let n_raw = raw.len();
            for (li, mut l) in raw.into_iter().enumerate() {
                l.align = p.align;
                let b = ctx.line_box(&l, l.size, l.img_h);
                // Space before the first footnote is dropped; later paragraphs keep their spacing.
                let gap = if first {
                    if out.is_empty() {
                        0.0
                    } else {
                        pending_gap.max(p.before)
                    }
                } else {
                    0.0
                };
                let shade_top_trim =
                    if is_note_first && first && matches!(p.line_rule, LineRule::AtLeast(_)) {
                        (b.lh - l.lh).max(0.0)
                    } else {
                        0.0
                    };
                out.push(FnLine {
                    edge: b.edge.min(b.lh),
                    shade_top_trim,
                    shade,
                    shade_right,
                    paragraph_after: if li + 1 == n_raw {
                        p.after.max(0.0)
                    } else {
                        0.0
                    },
                    raw: l,
                    lh: b.lh,
                    ascent: b.ascent,
                    extra: b.extra,
                    align: p.align,
                    left,
                    avail,
                    gap,
                    lead: if is_note_first && first {
                        p.before.max(0.0)
                    } else {
                        0.0
                    },
                    trail: 0.0,
                    note_start: is_note_first && first,
                    para: this_para,
                    widow: p.widow,
                });
                first = false;
            }
            pending_gap = p.after.max(0.0);
            last_after = pending_gap;
        }
        if let Some(last) = out.last_mut() {
            last.trail = last_after;
        }
        ctx.fn_cache.insert(num, out);
    }
    ctx.setup = initial;
    ctx.spacing = Spacing::Auto;
}

/// Fit a VML text watermark into its shape box. `fitpath` stretches glyph ink to the box in both
/// axes; older textpath markup fixes the font size to the shape height and the advance to its width.
fn place_watermark(
    wm: &TextWatermark,
    fonts: &Fonts<'_>,
    setup: &PageSetup,
    page_refs: &HashMap<Box<str>, PageRef>,
) -> Option<PageMark> {
    let fmt = Format {
        font_ascii: wm.font.clone(),
        font_ea: wm.font.clone(),
        size_hp: Some(200),
        bold: wm.bold.then_some(true),
        italic: wm.italic.then_some(true),
        ..Format::default()
    };
    let run = Run {
        text: wm.text.clone(),
        format: fmt,
        ..Run::default()
    };
    let mut links = Links::default();
    let tab = TabCfg {
        stops: &[],
        step: 36.0,
        left: 0.0,
        margin_limit: None,
        ptab_right_indent: None,
    };
    let raw = wrap_runs(
        std::slice::from_ref(&run),
        false,
        fonts,
        100.0,
        1.0e7,
        false,
        false,
        (1.0, 0.0),
        0.0,
        PageNums::DISABLED,
        &tab,
        &mut links,
        page_refs,
    );
    let line = raw.first()?;
    if line.glyphs.is_empty() {
        return None;
    }
    let mut glyphs = line.glyphs.clone();
    let mut min_x = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for g in &glyphs {
        let Some(face) = fonts.faces.get(g.slot as usize).and_then(|f| f.as_ref()) else {
            continue;
        };
        let upem = fonts.metrics[g.slot as usize].upem;
        let Some(b) = face.glyph_bounding_box(ttf_parser::GlyphId(g.gid)) else {
            continue;
        };
        let s = g.size / upem;
        min_x = min_x.min(g.x + b.x_min as f32 * s);
        max_x = max_x.max(g.x + b.x_max as f32 * s);
        min_y = min_y.min(b.y_min as f32 * s);
        max_y = max_y.max(b.y_max as f32 * s);
    }
    if !(min_x.is_finite() && max_x > min_x && max_y > min_y) {
        return None;
    }
    let (size_em, hscale) = if wm.fit_path {
        let size_em = 100.0 * wm.height / (max_y - min_y);
        let ink_w = (max_x - min_x) * size_em / 100.0;
        (size_em, wm.width / ink_w)
    } else {
        let size_em = wm.height;
        let advance_w = line.width * size_em / 100.0;
        (size_em, wm.width / advance_w)
    };
    if !(size_em.is_finite() && hscale.is_finite() && hscale > 0.0) {
        return None;
    }
    let scale = size_em / 100.0;
    let center_x = (min_x + max_x) * 0.5 * scale;
    let baseline_offset = -(min_y + max_y) * 0.5 * scale;
    for g in &mut glyphs {
        g.x = g.x * scale - center_x;
        g.adv *= scale;
        g.size = size_em;
        g.rise = 0.0;
        g.pos_rise = 0.0;
        g.link = u16::MAX;
    }
    let cx = if wm.page_x {
        setup.width * 0.5
    } else {
        setup.margin_left + setup.body_width() * 0.5
    };
    let cy = if wm.page_y {
        setup.height * 0.5
    } else {
        setup.margin_bottom + setup.body_height() * 0.5
    };
    let deg = (360.0 - wm.rotation.rem_euclid(360.0)).rem_euclid(360.0);
    let rad = deg.to_radians();
    let (sin, cos) = rad.sin_cos();
    Some(PageMark {
        glyphs,
        size: size_em,
        hscale,
        rotation: deg,
        x: cx - sin * baseline_offset,
        y: cy + cos * baseline_offset,
        color: wm.color,
        alpha: wm.alpha,
    })
}

pub fn layout(
    doc: &Doc,
    set: &FontSet,
    names: &HashMap<String, usize>,
    default_pt: f32,
    page_refs: &HashMap<Box<str>, PageRef>,
) -> (Layout, Stats) {
    let (layout, stats, _) =
        layout_with_body_fields(doc, set, names, default_pt, page_refs, &HashMap::new());
    (layout, stats)
}

#[derive(Clone, Copy, Default)]
pub(crate) struct SeparatorUsage {
    pub used: bool,
    pub partial: bool,
}

/// Only the final pagination pass determines which optional stories appeared.
/// A repeated header or separator counts once, regardless of page count.
pub(crate) struct StoryUsage {
    pub headers: Vec<bool>,
    pub footers: Vec<bool>,
    pub endnote_cont: bool,
    pub footnote_separators: [SeparatorUsage; 2],
    pub partial_soft_hyphen: bool,
}

pub(crate) fn layout_with_body_fields(
    doc: &Doc,
    set: &FontSet,
    names: &HashMap<String, usize>,
    default_pt: f32,
    page_refs: &HashMap<Box<str>, PageRef>,
    body_values: &HashMap<u32, String>,
) -> (Layout, Stats, StoryUsage) {
    let (first, mut stats, mut plan, usage) =
        layout_once(doc, set, names, default_pt, page_refs, &[], body_values);
    let count = doc
        .shapes
        .iter()
        .filter(|s| s.wrap_top_bottom.is_some() || s.wrap_square.is_some())
        .count();
    if count == 0 {
        return (first, stats, usage);
    }
    let supported = doc.sections.len() <= 1
        && doc.footnotes.is_empty()
        && doc.endnotes.is_empty()
        && doc.blocks.iter().all(|b| {
            !matches!(
                b,
                Block::Table(_) | Block::Image(_) | Block::SectionBreak(_)
            )
        });
    if !supported || plan.len() != count {
        stats.partial_shapes += count;
        return (first, stats, usage);
    }
    // The anchor page can change after exclusion. A small deterministic fixed
    // point loop is safer than keeping a stale exclusion on the previous page.
    let mut seen = vec![plan.clone()];
    for _ in 0..4 {
        let (candidate, candidate_stats, next, candidate_usage) =
            layout_once(doc, set, names, default_pt, page_refs, &plan, body_values);
        if next == plan {
            return (candidate, candidate_stats, candidate_usage);
        }
        if next.len() != count || seen.contains(&next) {
            break;
        }
        seen.push(next.clone());
        plan = next;
    }
    stats.partial_shapes += count;
    (first, stats, usage)
}

#[derive(Default, PartialEq)]
struct SeparatorCounts {
    total: usize,
    sections: Vec<usize>,
}

// Cell wrapping normally uses stored results. Resolve separator fields before
// measuring cell widths, including nested tables, using the same values and
// number switches as top-level paragraphs on the page.
fn separator_table_fields(
    table: &mut Table,
    nums: PageNums,
    refs: &HashMap<Box<str>, PageRef>,
    body_values: &HashMap<u32, String>,
) {
    for cell in table.row_items.iter_mut().flat_map(|row| &mut row.cells) {
        for run in cell.paras.iter_mut().flat_map(|p| &mut p.runs) {
            if run.text.contains(['\u{2}', '\u{3}', '\u{4}']) {
                run.text = rendered_field_text(run, refs, body_values, nums).into_owned();
            }
        }
        for nested in &mut cell.nested_tables {
            separator_table_fields(&mut nested.table, nums, refs, body_values);
        }
    }
}

fn layout_once(
    doc: &Doc,
    set: &FontSet,
    names: &HashMap<String, usize>,
    default_pt: f32,
    page_refs: &HashMap<Box<str>, PageRef>,
    bands: &[WrapBand],
    body_values: &HashMap<u32, String>,
) -> (Layout, Stats, Vec<WrapBand>, StoryUsage) {
    let mut counts = SeparatorCounts::default();
    // A changing page count can alter line breaks inside a repeated story.
    // Only documents that actually print such a field require another pass.
    for pass in 0..4 {
        let mut next = SeparatorCounts::default();
        let mut result = layout_pass(
            doc,
            set,
            names,
            default_pt,
            page_refs,
            bands,
            body_values,
            &counts,
            &mut next,
        );
        if next == counts {
            return result;
        }
        if pass == 3 {
            for (s, usage) in doc
                .footnote_separators
                .iter()
                .zip(&mut result.3.footnote_separators)
            {
                usage.partial |= usage.used && s.dynamic;
            }
            return result;
        }
        counts = next;
    }
    unreachable!()
}

#[allow(clippy::too_many_arguments)]
fn layout_pass(
    doc: &Doc,
    set: &FontSet,
    names: &HashMap<String, usize>,
    default_pt: f32,
    page_refs: &HashMap<Box<str>, PageRef>,
    bands: &[WrapBand],
    body_values: &HashMap<u32, String>,
    counts: &SeparatorCounts,
    next_counts: &mut SeparatorCounts,
) -> (Layout, Stats, Vec<WrapBand>, StoryUsage) {
    let mut fonts = Fonts::new(set, names);
    fonts.body_field_values = body_values.clone();
    let ascent: Vec<f32> = fonts.metrics.iter().map(|m| m.ascent).collect();
    let descent: Vec<f32> = fonts.metrics.iter().map(|m| -m.descender).collect();
    let base_lh = fonts.base_lh.clone();

    // Lay out blocks at the given top cursor y; used for header/footer regions outside body margins.
    let region =
        |blocks: &[Block], y0: f32, nums: PageNums, pw: f32, setup: &PageSetup| -> RegionResult {
            let mut c = Ctx {
                pages: Vec::new(),
                lines: Vec::new(),
                rects: Vec::new(),
                shared_ends: Vec::new(),
                images: Vec::new(),
                y: y0,
                top: y0,
                // Header and footer boxes flow without page breaks; the caller anchors the result.
                bottom: f32::NEG_INFINITY,
                ascent: ascent.clone(),
                descent: descent.clone(),
                body_w: pw,
                base_lh: base_lh.clone(),
                spacing: Spacing::Auto,
                para_pt: default_pt,
                stats: Stats::default(),
                default_tab: doc.default_tab,
                compat_mode: doc.compat_mode,
                hdr_bottom: Vec::new(),
                sec_title_pg: false,
                even_odd: false,
                num_offset: 0,
                hf_sec: 0,
                page_is_sec_start: true,
                setup: *setup,
                physical_setup: *setup,
                section_setup: *setup,
                columns: ColumnFlow::default(),
                allow_columns: false,
                section_before: None,
                section_forced_page: false,
                sec: 0,
                prev_style: None,
                pending_after: 0.0,
                para_boxes: Vec::new(),
                track_para_boxes: true,
                links: Links::default(),
                anchors: Vec::new(),
                body_shape_count: 0,
                wrap_bands: Vec::new(),
                native_inline_ids: Default::default(),
                body_shape_positions: Vec::new(),
                last_line_top: y0,
                page_refs: page_refs.clone(),
                fn_cache: HashMap::new(),
                fn_page: Vec::new(),
                fn_carry: Vec::new(),
                fn_size: 0.0,
                fn_sep_base_x: 0.0,
                measure_separator: None,
                printed_separators: Default::default(),
                en_cont_lines: Vec::new(),
                en_cont_rects: Vec::new(),
                en_cont_bottom: 0.0,
                en_cont_after: 0.0,
                en_flow: false,
                en_cont_pages_len: usize::MAX,
                used_endnote_cont: false,
                keep_trailing_break_page: false,
                fn_area_body: false,
                fn_mode_decided: false,
                fn_trial: false,
                region_seq: 0,
                trial_stop_regions: 0,
                trial_region_notes: Vec::new(),
            };
            layout_blocks(&mut c, blocks, &fonts, default_pt, nums, &[], None);
            let end_y = c.y;
            let para_boxes = std::mem::take(&mut c.para_boxes);
            let (p, stats, _) = c.finish();
            let mut lines = Vec::new();
            let mut images = Vec::new();
            let mut rects = Vec::new();
            for x in p {
                lines.extend(x.lines);
                images.extend(x.images);
                rects.extend(x.rects);
            }
            // Header and footer links would index into the body table; drop them instead of mapping wrongly.
            for l in &mut lines {
                for g in &mut l.glyphs {
                    g.link = u16::MAX;
                }
            }
            dedup_rule_rects(&mut rects);
            RegionResult {
                lines,
                images,
                rects,
                end_y,
                para_boxes,
                stats,
            }
        };

    // Floating header/footer shapes: resolve anchor coordinates against the section page box,
    // paint rectangles/rules below page text, and flow text box paragraphs through `region`.
    let place_shapes = |shapes: &[HeaderShape],
                        setup: &PageSetup,
                        nums: PageNums,
                        is_footer: bool,
                        footer_top_page: f32,
                        para_boxes: &[(f32, f32)]|
     -> (Vec<Line>, Vec<PlacedImage>, Vec<PageGraphic>, Stats) {
        let mut lines = Vec::new();
        let mut images = Vec::new();
        let mut graphics = Vec::new();
        let mut shape_stats = Stats::default();
        let page_w = setup.width;
        let page_h = setup.height;
        let marg_l = setup.margin_left;
        let marg_r = page_w - setup.margin_right;
        let marg_t = setup.margin_top;
        let marg_b = page_h - setup.margin_bottom;
        let h_region = |from: AnchorFrom| -> (f32, f32) {
            match from {
                AnchorFrom::Page => (0.0, page_w),
                _ => (marg_l, marg_r),
            }
        };
        let para_v_box = |idx: usize| para_boxes.get(idx).copied();
        let v_region = |from: AnchorFrom, para_idx: usize| -> (f32, f32) {
            match from {
                AnchorFrom::Page => (0.0, page_h),
                AnchorFrom::Margin => (marg_t, marg_b),
                AnchorFrom::Paragraph | AnchorFrom::Line | AnchorFrom::Character => {
                    if let Some((top, bottom)) = para_v_box(para_idx) {
                        (top, bottom)
                    } else if is_footer {
                        (
                            footer_top_page,
                            footer_top_page + (marg_b - marg_t).max(0.0),
                        )
                    } else {
                        (setup.header_dist, marg_b.max(setup.header_dist))
                    }
                }
                AnchorFrom::BottomMargin | AnchorFrom::OutsideMargin => (marg_b, page_h),
                _ => (marg_t, marg_b),
            }
        };
        let h_origin = |from: AnchorFrom| -> f32 {
            match from {
                AnchorFrom::Page => 0.0,
                AnchorFrom::RightMargin | AnchorFrom::OutsideMargin => marg_r,
                _ => marg_l,
            }
        };
        let v_origin = |from: AnchorFrom, para_idx: usize| -> f32 {
            match from {
                AnchorFrom::Page => 0.0,
                AnchorFrom::Margin => marg_t,
                AnchorFrom::Paragraph | AnchorFrom::Line | AnchorFrom::Character => {
                    if let Some((top, _)) = para_v_box(para_idx) {
                        top
                    } else if is_footer {
                        footer_top_page
                    } else {
                        setup.header_dist
                    }
                }
                AnchorFrom::BottomMargin | AnchorFrom::OutsideMargin => marg_b,
                _ => marg_t,
            }
        };
        for sh in shapes {
            if sh.kind == HeaderShapeKind::Other {
                continue;
            }
            let (hl, hr) = h_region(sh.from_h);
            let x = match sh.align_h {
                Some(AnchorAlign::Center) => {
                    let vis = sh.w + sh.effect[0] + sh.effect[2];
                    hl + (hr - hl - vis) * 0.5 + sh.effect[0]
                }
                Some(AnchorAlign::Right | AnchorAlign::Outside) => hr - sh.w - sh.effect[2],
                Some(
                    AnchorAlign::Left
                    | AnchorAlign::Inside
                    | AnchorAlign::Top
                    | AnchorAlign::Bottom,
                ) => hl + sh.effect[0],
                None => h_origin(sh.from_h) + sh.off_h,
            };
            let (vt, vb) = v_region(sh.from_v, sh.anchor_para);
            // Word treats vertical `align` on a paragraph-relative header/footer
            // anchor as top alignment; only margin/page regions use the full box.
            let y_top = if sh.from_v == AnchorFrom::Paragraph && sh.align_v.is_some() {
                v_origin(sh.from_v, sh.anchor_para) + sh.effect[1]
            } else {
                match sh.align_v {
                    Some(AnchorAlign::Center) => {
                        let vis = sh.h + sh.effect[1] + sh.effect[3];
                        vt + (vb - vt - vis) * 0.5 + sh.effect[1]
                    }
                    Some(AnchorAlign::Bottom | AnchorAlign::Outside) => vb - sh.h - sh.effect[3],
                    Some(
                        AnchorAlign::Top
                        | AnchorAlign::Inside
                        | AnchorAlign::Left
                        | AnchorAlign::Right,
                    ) => vt + sh.effect[1],
                    None => v_origin(sh.from_v, sh.anchor_para) + sh.off_v,
                }
            };
            if sh.kind != HeaderShapeKind::Line
                && (sh.head_end.kind != LineEndKind::None || sh.tail_end.kind != LineEndKind::None)
            {
                shape_stats.partial_shapes += 1;
            }
            match sh.kind {
                HeaderShapeKind::Picture => {
                    if let Some(id) = sh.image {
                        images.push(PlacedImage {
                            id,
                            x: x - marg_l,
                            y: page_h - y_top - sh.h,
                            w: sh.w,
                            h: sh.h,
                            rotation: sh.rotation,
                            crop: sh.crop,
                        });
                    }
                }
                HeaderShapeKind::Line => {
                    if let Some(c) = sh.stroke {
                        if sh.stroke_w > 0.0 {
                            let cx = x + sh.w * 0.5;
                            let cy = y_top + sh.h * 0.5;
                            let mut x1 = x + if sh.flip_h { sh.w } else { 0.0 };
                            let mut y1 = y_top + if sh.flip_v { sh.h } else { 0.0 };
                            let mut x2 = x + if sh.flip_h { 0.0 } else { sh.w };
                            let mut y2 = y_top + if sh.flip_v { 0.0 } else { sh.h };
                            if sh.rotation != 0.0 {
                                let rad = sh.rotation.to_radians();
                                let (s, co) = (rad.sin(), rad.cos());
                                for (px, py) in [(&mut x1, &mut y1), (&mut x2, &mut y2)] {
                                    let dx = *px - cx;
                                    let dy = *py - cy;
                                    *px = cx + dx * co - dy * s;
                                    *py = cy + dx * s + dy * co;
                                }
                            }
                            let start = (x1, page_h - y1);
                            let finish = (x2, page_h - y2);
                            let dx = finish.0 - start.0;
                            let dy = finish.1 - start.1;
                            let len = dx.hypot(dy);
                            let has_ends = sh.head_end.kind != LineEndKind::None
                                || sh.tail_end.kind != LineEndKind::None;
                            let mut ends = Vec::new();
                            let mut shaft_start = start;
                            let mut shaft_finish = finish;
                            if has_ends {
                                if len <= 0.0 || !len.is_finite() || !sh.stroke_w.is_finite() {
                                    shape_stats.partial_shapes += 1;
                                } else {
                                    let uv = (dx / len, dy / len);
                                    let mut trims = [0.; 2];
                                    for (i, (end, tip, inward)) in [
                                        (sh.head_end, start, uv),
                                        (sh.tail_end, finish, (-uv.0, -uv.1)),
                                    ]
                                    .into_iter()
                                    .enumerate()
                                    {
                                        if let Some((commands, trim)) =
                                            connector_end(end, tip, inward, sh.stroke_w)
                                        {
                                            ends.extend(commands);
                                            trims[i] = trim;
                                        } else if end.kind != LineEndKind::None {
                                            shape_stats.partial_shapes += 1;
                                        }
                                    }
                                    if trims[0] + trims[1] < len {
                                        shaft_start =
                                            (start.0 + uv.0 * trims[0], start.1 + uv.1 * trims[0]);
                                        shaft_finish = (
                                            finish.0 - uv.0 * trims[1],
                                            finish.1 - uv.1 * trims[1],
                                        );
                                    } else {
                                        shape_stats.partial_shapes += 1;
                                        shaft_start = (start.0 + dx * 0.5, start.1 + dy * 0.5);
                                        shaft_finish = shaft_start;
                                    }
                                    if !ends.is_empty() {
                                        let nx = -uv.1 * sh.stroke_w * 0.5;
                                        let ny = uv.0 * sh.stroke_w * 0.5;
                                        let mut commands = vec![
                                            PathCommand::Move(
                                                shaft_start.0 + nx,
                                                shaft_start.1 + ny,
                                            ),
                                            PathCommand::Line(
                                                shaft_finish.0 + nx,
                                                shaft_finish.1 + ny,
                                            ),
                                            PathCommand::Line(
                                                shaft_finish.0 - nx,
                                                shaft_finish.1 - ny,
                                            ),
                                            PathCommand::Line(
                                                shaft_start.0 - nx,
                                                shaft_start.1 - ny,
                                            ),
                                            PathCommand::Close,
                                        ];
                                        commands.extend(ends.iter().copied());
                                        graphics.push(PageGraphic::Path {
                                            commands,
                                            fill: Some(c.rgb),
                                            stroke: None,
                                            alpha: c.alpha,
                                        });
                                    }
                                }
                            }
                            // Ordinary lines retain their original PDF operators byte-for-byte.
                            if ends.is_empty() {
                                graphics.push(PageGraphic::Line {
                                    x1: shaft_start.0,
                                    y1: shaft_start.1,
                                    x2: shaft_finish.0,
                                    y2: shaft_finish.1,
                                    color: c.rgb,
                                    alpha: c.alpha,
                                    width: sh.stroke_w,
                                });
                            }
                        }
                    }
                }
                HeaderShapeKind::Rect
                | HeaderShapeKind::Ellipse
                | HeaderShapeKind::RoundRect
                | HeaderShapeKind::Triangle
                | HeaderShapeKind::RightArrow
                | HeaderShapeKind::Star5
                | HeaderShapeKind::TextBox => {
                    let stroke = sh
                        .stroke
                        .filter(|_| sh.stroke_w > 0.0)
                        .map(|c| (c.rgb, c.alpha, sh.stroke_w));
                    let fill = sh.fill.map(|c| (c.rgb, c.alpha));
                    if fill.is_some() || stroke.is_some() {
                        let geometry = match sh.kind {
                            HeaderShapeKind::Ellipse => ShapeGeometry::Ellipse,
                            HeaderShapeKind::RoundRect => ShapeGeometry::RoundRect,
                            HeaderShapeKind::Triangle => ShapeGeometry::Triangle,
                            HeaderShapeKind::RightArrow => ShapeGeometry::RightArrow,
                            HeaderShapeKind::Star5 => ShapeGeometry::Star5,
                            _ => ShapeGeometry::Rect,
                        };
                        graphics.push(PageGraphic::Rect {
                            x,
                            y: page_h - y_top - sh.h,
                            w: sh.w,
                            h: sh.h,
                            geometry,
                            round_radius: sh.round_radius,
                            rotation: sh.rotation,
                            fill,
                            stroke,
                        });
                    }
                    if !sh.text.is_empty() {
                        let (l_ins, t_ins, r_ins, b_ins) =
                            (sh.insets[0], sh.insets[1], sh.insets[2], sh.insets[3]);
                        let inner_w = (sh.w - l_ins - r_ins).max(1.0);
                        let inner_h = (sh.h - t_ins - b_ins).max(0.0);
                        let inner_top = page_h - y_top - t_ins;
                        let RegionResult {
                            lines: mut ls,
                            images: mut im,
                            rects: rs,
                            end_y,
                            stats: regional,
                            ..
                        } = region(&sh.text, inner_top, nums, inner_w, setup);
                        shape_stats.tables += regional.tables;
                        shape_stats.skipped_tables += regional.skipped_tables;
                        let tail_after = match sh.text.last() {
                            Some(Block::Para(p)) => p.after.max(0.0),
                            _ => 0.0,
                        };
                        let block_h = (inner_top - end_y) + tail_after;
                        if block_h > inner_h + 0.5 {
                            shape_stats.partial_shapes += 1;
                        }
                        let extra = if sh.vert_anchor == 1 {
                            ((inner_h - block_h) * 0.5).max(0.0)
                        } else if sh.vert_anchor == 2 {
                            (inner_h - block_h).max(0.0)
                        } else {
                            0.0
                        };
                        let dx = x + l_ins - marg_l;
                        for l in ls.iter_mut() {
                            l.baseline -= extra;
                            for g in l.glyphs.iter_mut() {
                                g.x += dx;
                            }
                        }
                        for i in im.iter_mut() {
                            i.x += dx;
                            i.y -= extra;
                        }
                        // Text-box tables share the text-box origin. Their borders/fills
                        // must follow the shape background, but precede the text itself.
                        for r in rs {
                            let x = r.x + dx + marg_l;
                            let y = r.y - extra;
                            if let Some(pattern) = r.pattern {
                                graphics.push(PageGraphic::PatternRect {
                                    x,
                                    y,
                                    w: r.w,
                                    h: r.h,
                                    pattern,
                                });
                            } else if let Some((stroke, outward_positive)) = r.border_paint {
                                graphics.push(PageGraphic::TableEdge {
                                    x1: x,
                                    y1: y,
                                    x2: x + r.w,
                                    y2: y + r.h,
                                    stroke,
                                    outward_positive,
                                });
                            } else if r.lw > 0.0 && (r.w == 0.0 || r.h == 0.0) {
                                graphics.push(PageGraphic::Line {
                                    x1: x,
                                    y1: y,
                                    x2: x + r.w,
                                    y2: y + r.h,
                                    color: 0,
                                    alpha: 1.0,
                                    width: r.lw,
                                });
                            } else {
                                graphics.push(PageGraphic::Rect {
                                    x,
                                    y,
                                    w: r.w,
                                    h: r.h,
                                    geometry: ShapeGeometry::Rect,
                                    round_radius: 0.0,
                                    rotation: 0.0,
                                    fill: r.fill.map(|c| (c, 1.0)),
                                    stroke: (r.lw > 0.0).then_some((0, 1.0, r.lw)),
                                });
                            }
                        }
                        lines.extend(ls);
                        images.extend(im);
                    }
                }
                HeaderShapeKind::Other => {}
            }
        }
        (lines, images, graphics, shape_stats)
    };

    // Header line-box bottoms from each page bottom, so low headers push body text below them.
    let mut hdr_bottom = Vec::with_capacity(doc.sections.len());
    for sec in &doc.sections {
        let setup = sec.page;
        let mut slots = [f32::INFINITY; 3];
        for (slot_i, part) in sec.header_slot.iter().enumerate() {
            if let Some(k) = part.and_then(|k| doc.headers.get(k)) {
                let RegionResult { end_y, .. } = region(
                    k.blocks.as_slice(),
                    setup.height - setup.header_dist,
                    PageNums {
                        active: true,
                        page: 1,
                        total: 1,
                        sec_pages: 1,
                        fmt: sec.pg_num_fmt,
                    },
                    setup.body_width(),
                    &setup,
                );
                // Word places body text below the header's trailing paragraph
                // space-after as well as below its last line box.
                let tail_after = match k.blocks.last() {
                    Some(Block::Para(p)) => p.after.max(0.0),
                    _ => 0.0,
                };
                slots[slot_i] = end_y - tail_after;
            }
        }
        hdr_bottom.push(slots);
    }

    let first = doc.sections.first().map(|s| s.page).unwrap_or_default();
    // Precompute the continuation separator lines and rule geometry once so page-break hooks
    // can stamp them without font wrapping inside `end_page`.
    let (en_cont_lines, en_cont_rects, en_cont_bottom, en_cont_after) =
        if doc.endnote_cont_sep.is_empty() {
            (Vec::new(), Vec::new(), 0.0, 0.0)
        } else {
            // Compatibility mode 15 suppresses continuation-separator space-before at page top;
            // earlier modes (and absent compatibilityMode) keep it above the line box.
            let cs_before = if doc.compat_mode >= 15 {
                0.0
            } else {
                doc.endnote_cont_sep
                    .iter()
                    .find_map(|b| match b {
                        Block::Para(p) => Some(p.before.max(0.0)),
                        _ => None,
                    })
                    .unwrap_or(0.0)
            };
            let mut cs = doc.endnote_cont_sep.clone();
            if let Some(Block::Para(p)) = cs.iter_mut().find(|b| matches!(b, Block::Para(_))) {
                p.before = 0.0;
                // Like the leading separator, Word keeps the continuation separator off the docGrid.
                p.snap_to_grid = false;
            }
            let RegionResult {
                lines: ls,
                mut rects,
                end_y,
                ..
            } = region(&cs, 0.0, PageNums::DISABLED, first.body_width(), &first);
            let base_bottom = (-end_y).max(0.0);
            let first_dy = ls.first().map(|l| -l.baseline).unwrap_or(0.0);
            // `w:continuationSeparator` acts as a default-size mark on the line box.
            let mark_box: Option<(f32, f32)> = if doc.endnote_cont_has_mark {
                cs.iter()
                    .find_map(|b| match b {
                        Block::Para(p0) => Some(p0),
                        _ => None,
                    })
                    .map(|p0| {
                        let mrun = p0
                            .runs
                            .iter()
                            .find(|r| r.text.is_empty() && r.image.is_none());
                        let mark_pt_sz = mrun
                            .and_then(|r| r.format.size_hp)
                            .or(p0.mark.size_hp)
                            .or(p0.para_rpr.size_hp)
                            .map(|v| v as f32 / 2.0)
                            .unwrap_or(default_pt);
                        let fname = mrun
                            .and_then(|r| r.format.font_ascii.as_deref())
                            .or(p0.mark.font_ascii.as_deref())
                            .or(p0.para_rpr.font_ascii.as_deref());
                        let slot = fname
                            .and_then(|n| names.get(n).copied())
                            .or_else(|| {
                                ls.first()
                                    .and_then(|l| {
                                        l.glyphs.iter().find(|g| {
                                            !g.ch.is_whitespace()
                                                && g.dec & (MATH_RULE | MATH_EXTENT) == 0
                                        })
                                    })
                                    .map(|g| g.slot as usize)
                            })
                            .unwrap_or(0);
                        let flh = mark_pt_sz * base_lh.get(slot).copied().unwrap_or(1.0);
                        let asc = mark_pt_sz * ascent.get(slot).copied().unwrap_or(0.75);
                        let desc = mark_pt_sz * descent.get(slot).copied().unwrap_or(0.2);
                        let sp = para_spacing(p0);
                        let on_grid = first.grid.is_some() && !matches!(sp, Spacing::Ungridded(_));
                        let snap = |x: f32| match first.grid {
                            Some(g) if g > 0.0 => ((x / g - 1e-4).ceil() * g).max(g),
                            _ => x,
                        };
                        if let Spacing::Fixed(h) = sp {
                            (h, h * 0.8)
                        } else {
                            let lh = match sp {
                                Spacing::Auto => snap(flh),
                                Spacing::Multiple(m) => grid_multiple_pitch(flh, first.grid, m),
                                Spacing::AtLeast(h) => flh.max(h),
                                Spacing::Ungridded(LineRule::Multiple(m)) => flh * m,
                                _ => flh,
                            };
                            let extra = if on_grid {
                                (lh - asc - desc).max(0.0) * 0.5
                            } else {
                                (flh - asc - desc).max(0.0) * 0.5
                            };
                            (lh, asc + extra)
                        }
                    })
            } else {
                None
            };
            // Pen end per wrapped line includes tab stops and trailing spaces that leave no glyph.
            let mut pen_ends: Vec<f32> = Vec::with_capacity(ls.len());
            for b in &cs {
                if let Block::Para(p) = b {
                    if p.runs
                        .iter()
                        .all(|r| r.text.is_empty() && r.image.is_none())
                    {
                        pen_ends.push(p.left_indent.max(0.0));
                        continue;
                    }
                    let left = p.left_indent;
                    let avail = (first.body_width() - left - p.right_indent).max(1.0);
                    let tab = TabCfg {
                        stops: &p.tabs,
                        step: doc.default_tab,
                        left,
                        margin_limit: None,
                        ptab_right_indent: Some(p.right_indent),
                    };
                    let mut rls = wrap_runs(
                        &p.runs,
                        p.auto_space,
                        &fonts,
                        default_pt,
                        avail,
                        p.align == Align::Justify,
                        matches!(p.align, Align::Left | Align::Justify) && p.overflow_punct,
                        BODY_SQUEEZE,
                        p.first_indent,
                        PageNums::DISABLED,
                        &tab,
                        &mut Links::default(),
                        page_refs,
                    );
                    if p.align == Align::Justify {
                        finish_justified(&mut rls, avail);
                    }
                    let mut ends: Vec<f32> = rls.iter().map(|rl| rl.width).collect();
                    if let (Some(last), Some(end)) = (rls.last(), ends.last_mut()) {
                        *end = cont_sep_pen_end(last);
                    }
                    pen_ends.extend(ends);
                }
            }
            let mut pen_iter = pen_ends.into_iter();
            let mut lines: Vec<(Line, f32)> = ls
                .into_iter()
                .map(|l| {
                    let end_x = pen_iter.next().unwrap_or_else(|| {
                        l.glyphs.iter().map(|g| g.x + g.adv).fold(0.0f32, f32::max)
                    });
                    (l, end_x)
                })
                .collect();
            let after = doc
                .endnote_cont_sep
                .iter()
                .rev()
                .find_map(|b| match b {
                    Block::Para(p) => Some(p.after.max(0.0)),
                    _ => None,
                })
                .unwrap_or(0.0);
            let mut bottom = base_bottom + cs_before;
            let mut offset = cs_before;
            if let Some((lh_m, off_m)) = mark_box {
                if lh_m > base_bottom + 1e-3 {
                    offset += (off_m - first_dy).max(0.0);
                    bottom += lh_m - base_bottom;
                }
            }
            for (line, _) in &mut lines {
                line.baseline -= offset;
            }
            for rect in &mut rects {
                // A taller continuation mark expands the line box even when the
                // textual part of the separator has a smaller font.
                if rect.paragraph_band
                    && (rect.y + rect.h).abs() < 0.05
                    && (rect.y + base_bottom).abs() < 0.05
                {
                    rect.y = -bottom;
                    rect.h = bottom - cs_before;
                } else {
                    rect.y -= offset;
                }
            }
            (lines, rects, bottom, after)
        };
    let sep_fn_size = if doc.note_sep_size > 0.0 {
        doc.note_sep_size
    } else {
        10.0
    };
    let sep_slot = doc
        .note_sep_font
        .as_deref()
        .and_then(|n| names.get(n).copied())
        .unwrap_or(0);
    let fn_sep_base_x = sep_base_offset_x(
        sep_fn_size,
        sep_slot,
        doc.note_sep_after,
        doc.note_sep_rule,
        &base_lh,
        &ascent,
        &descent,
    );
    // Section 0 starting on `evenPage` without a restart takes printed page number 2 on physical
    // page 1; pgNumType/@w:start takes start (shifted for odd/even parity) on physical page 1.
    let first_num_offset: i32 = match doc.sections.first() {
        Some(s) => match s.pg_num_start {
            Some(st) => adjusted_pg_start(st, s.break_type) - 1,
            None if s.break_type == SectBreak::EvenPage => 1,
            None => 0,
        },
        None => 0,
    };
    let column_notes_supported = !doc.footnote_layout_unmodelled
        && doc.sections.iter().any(|s| s.columns.count > 1)
        && doc.sections.iter().all(|s| s.columns.equal)
        && doc.sections.iter().skip(1).all(|s| {
            matches!(
                s.break_type,
                SectBreak::NextPage | SectBreak::OddPage | SectBreak::EvenPage
            )
        })
        && doc.blocks.iter().all(|b| match b {
            Block::Para(p) => !p.in_table && p.runs.iter().all(|r| r.image.is_none()),
            Block::PageBreak
            | Block::PageBreakLine(_)
            | Block::ColumnBreak
            | Block::SectionBreak(_) => true,
            _ => false,
        })
        && doc.footnotes.values().all(|blocks| {
            blocks.iter().all(|b| match b {
                Block::Para(p) => {
                    !p.in_table && p.runs.iter().all(|r| r.image.is_none() && r.note.is_none())
                }
                _ => false,
            })
        });
    // Rule-only Word separators in newspaper columns use single
    // spacing and no Normal paragraph space-after. Keep the existing
    // single-column geometry untouched.
    let fn_sep_base_x = if column_notes_supported && !doc.footnotes.is_empty() {
        sep_base_offset_x(
            sep_fn_size,
            sep_slot,
            0.0,
            LineRule::Auto,
            &base_lh,
            &ascent,
            &descent,
        )
    } else {
        fn_sep_base_x
    };
    // Keep only the last geometry for each story. A plain, unchanging story
    // is measured once. Section and column changes invalidate stale widths.
    let separator_cache = std::cell::RefCell::new([None::<Rc<MeasuredSeparator>>, None]);
    let measure_separator = |index: usize, setup: PageSetup, page: i32, sec: usize| {
        let sep = &doc.footnote_separators[index];
        if sep.blocks.is_empty() {
            return None;
        }
        let nums = if sep.dynamic {
            PageNums {
                active: true,
                page,
                total: counts.total.max(1),
                sec_pages: counts.sections.get(sec).copied().unwrap_or(1).max(1),
                fmt: doc
                    .sections
                    .get(sec)
                    .map(|s| s.pg_num_fmt)
                    .unwrap_or_default(),
            }
        } else {
            PageNums::DISABLED
        };
        if let Some(cached) = &separator_cache.borrow()[index] {
            if cached.setup == setup && cached.nums == nums {
                return Some(Rc::clone(cached));
            }
        }
        let mut updated;
        let blocks = if sep.dynamic && sep.blocks.iter().any(|b| matches!(b, Block::Table(_))) {
            updated = sep.blocks.clone();
            for block in &mut updated {
                if let Block::Table(t) = block {
                    separator_table_fields(t, nums, page_refs, body_values);
                }
            }
            &updated
        } else {
            &sep.blocks
        };
        // Trial layout must not leak diagnostics from an unused continuation.
        let tabs = fonts.ptab_partial.replace(false);
        let hyphens = fonts.partial_soft_hyphen.replace(false);
        let mut s = region(blocks, 0.0, nums, setup.body_width(), &setup);
        let partial_tabs = fonts.ptab_partial.replace(tabs);
        let partial_hyphens = fonts.partial_soft_hyphen.replace(hyphens);
        if let Some(Block::Para(last)) = blocks.last() {
            s.end_y -= last.after.max(0.0);
        }
        for g in s.lines.iter_mut().flat_map(|l| &mut l.glyphs) {
            if matches!(g.ch, FOOTNOTE_RULE | CONTINUATION_RULE) {
                // Rules paint over the run background without emitting text.
                g.dec = MATH_RULE;
                g.rise += g.size * 0.23;
                g.size = (g.size * 0.044).max(0.4);
                s.stats.glyphs = s.stats.glyphs.saturating_sub(1);
            }
        }
        let layout = Rc::new(MeasuredSeparator {
            setup,
            nums,
            partial: partial_tabs
                || partial_hyphens
                || s.stats.partial_columns > 0
                || s.stats.partial_shapes > 0
                || s.stats.partial_tabs > 0,
            region: s,
            has_shapes: !sep.shapes.is_empty(),
        });
        separator_cache.borrow_mut()[index] = Some(Rc::clone(&layout));
        Some(layout)
    };
    let mut ctx = Ctx {
        pages: Vec::new(),
        lines: Vec::new(),
        rects: Vec::new(),
        shared_ends: Vec::new(),
        y: first.height - first.margin_top,
        top: first.height - first.margin_top,
        bottom: first.margin_bottom,
        ascent: ascent.clone(),
        descent: descent.clone(),
        body_w: first.body_width(),
        base_lh: base_lh.clone(),
        spacing: Spacing::Auto,
        para_pt: default_pt,
        images: Vec::new(),
        stats: Stats {
            partial_shapes: 0,
            partial_columns: 0,
            partial_tabs: 0,
            pages: 0,
            lines: 0,
            glyphs: 0,
            tables: 0,
            skipped_tables: 0,
            images: 0,
            skipped_images: doc.dropped_images
                + doc
                    .headers
                    .iter()
                    .chain(doc.footers.iter())
                    .map(|d| d.dropped_images)
                    .sum::<usize>(),
        },
        default_tab: doc.default_tab,
        compat_mode: doc.compat_mode,
        hdr_bottom: hdr_bottom.clone(),
        sec_title_pg: doc.sections.first().map(|s| s.title_pg).unwrap_or(false),
        even_odd: doc.even_odd,
        num_offset: first_num_offset,
        hf_sec: 0,
        page_is_sec_start: true,
        setup: first,
        physical_setup: first,
        section_setup: first,
        columns: ColumnFlow::default(),
        // Equal-width plain-text notes use the same column measure and
        // reserve/continue per column. Mixed geometry, tables and anchored
        // objects retain the previously diagnosed fallback.
        allow_columns: (doc.footnotes.is_empty() || column_notes_supported)
            && doc.endnotes.is_empty()
            && doc.shapes.is_empty(),
        section_before: None,
        section_forced_page: false,
        sec: 0,
        prev_style: None,
        pending_after: 0.0,
        para_boxes: Vec::new(),
        track_para_boxes: false,
        links: Links::default(),
        anchors: Vec::new(),
        body_shape_count: doc.shapes.len(),
        wrap_bands: bands.to_vec(),
        native_inline_ids: doc.inline_shapes.keys().copied().collect(),
        body_shape_positions: Vec::new(),
        last_line_top: 0.0,
        page_refs: page_refs.clone(),
        fn_cache: HashMap::new(),
        fn_page: Vec::new(),
        fn_carry: Vec::new(),
        fn_size: sep_fn_size,
        fn_sep_base_x,
        measure_separator: Some(&measure_separator),
        printed_separators: Default::default(),
        en_cont_lines,
        en_cont_rects,
        en_cont_bottom,
        en_cont_after,
        en_flow: false,
        en_cont_pages_len: usize::MAX,
        used_endnote_cont: false,
        keep_trailing_break_page: false,
        fn_area_body: true,
        fn_mode_decided: false,
        fn_trial: false,
        region_seq: 0,
        trial_stop_regions: 0,
        trial_region_notes: Vec::new(),
    };
    ctx.recalc_top();
    ctx.y = ctx.top;
    if let Some(s) = doc.sections.first() {
        ctx.open_columns(s);
    }
    if !doc.footnotes.is_empty() {
        wrap_footnotes(&mut ctx, doc, &fonts, default_pt);
    }

    let sect_notes: Vec<Vec<Block>> = if doc.endnote_pos_sect {
        (0..doc.sections.len())
            .map(|s| {
                let mut v = Vec::new();
                if let Some(ids) = doc.endnote_sec_ids.get(s) {
                    for id in ids {
                        if let Some(bs) = doc.endnotes.get(id) {
                            v.extend_from_slice(bs);
                        }
                    }
                }
                v
            })
            .collect()
    } else {
        Vec::new()
    };
    let sect_plan = if doc.endnote_pos_sect {
        Some(SectEndNotes {
            sep: &doc.endnote_sep,
            notes: &sect_notes,
        })
    } else {
        None
    };
    layout_blocks(
        &mut ctx,
        &doc.blocks,
        &fonts,
        default_pt,
        PageNums::DISABLED,
        &doc.sections,
        sect_plan.as_ref(),
    );
    // Endnotes continue body flow: separator paragraph and rule, then notes in reference order;
    // `docEnd` places all notes after the body, `sectEnd` places each section's notes at its break.
    if !doc.endnote_order.is_empty() {
        if doc.endnote_pos_sect {
            if let Some(last) = sect_notes.last() {
                layout_endnote_stream(
                    &mut ctx,
                    &doc.endnote_sep,
                    last,
                    &fonts,
                    default_pt,
                    PageNums::DISABLED,
                    &doc.sections,
                );
            }
        } else {
            let mut all = Vec::new();
            for id in &doc.endnote_order {
                if let Some(bs) = doc.endnotes.get(id) {
                    all.extend_from_slice(bs);
                }
            }
            layout_endnote_stream(
                &mut ctx,
                &doc.endnote_sep,
                &all,
                &fonts,
                default_pt,
                PageNums::DISABLED,
                &doc.sections,
            );
        }
    }

    let links = std::mem::take(&mut ctx.links);
    let anchors = std::mem::take(&mut ctx.anchors);
    let shape_positions = std::mem::take(&mut ctx.body_shape_positions);
    ctx.keep_trailing_break_page = matches!(
        doc.blocks.last(),
        Some(Block::PageBreak | Block::PageBreakLine(_) | Block::ColumnBreak)
    );
    // A trailing non-continuous section break whose last section holds no body blocks still
    // emits that section's own page with its header and footer (as Word does).
    let trailing_empty_sect = matches!(doc.blocks.last(), Some(Block::SectionBreak(_)))
        && ctx.section_forced_page
        && !ctx.pages.is_empty()
        && ctx.lines.is_empty()
        && ctx.rects.is_empty()
        && ctx.images.is_empty();
    if trailing_empty_sect && doc.endnote_order.is_empty() {
        ctx.keep_trailing_break_page = true;
    }
    let endnote_cont = ctx.used_endnote_cont;
    let body_pages = ctx.pages.len() + 1;
    let (mut pages, mut stats, printed) = ctx.finish();
    let mut usage = StoryUsage {
        headers: vec![false; doc.headers.len()],
        footers: vec![false; doc.footers.len()],
        endnote_cont,
        footnote_separators: printed.usage,
        partial_soft_hyphen: false,
    };
    if doc
        .footnote_separators
        .iter()
        .zip(printed.usage)
        .any(|(s, u)| s.dynamic && u.used)
    {
        // Word includes continuation-only pages in NUMPAGES, but not in
        // SECTIONPAGES as evaluated by a footnote separator.
        next_counts.total = pages.len();
        next_counts.sections.resize(doc.sections.len(), 0);
        for p in pages.iter().take(body_pages).filter(|p| !p.no_hf) {
            if let Some(n) = next_counts.sections.get_mut(p.sec) {
                *n += 1;
            }
        }
    }
    // Audit actual body glyphs where a square exclusion was planned, including
    // paragraphs carried onto this page by ordinary pagination. Strict mode must
    // not claim a collision-free wrap when an unsupported flow bypassed reflow.
    for b in bands.iter().filter(|b| b.square.is_some()) {
        let Some(page) = pages.get(b.page) else {
            continue;
        };
        let Some((l, r, side)) = b.square else {
            continue;
        };
        let (left, right) = (
            page.setup.margin_left,
            page.setup.width - page.setup.margin_right,
        );
        let side = if side == WrapSide::Largest {
            if l - left >= right - r {
                WrapSide::Left
            } else {
                WrapSide::Right
            }
        } else {
            side
        };
        if page.lines.iter().any(|line| {
            line.glyphs
                .iter()
                .filter(|g| !g.ch.is_whitespace() && g.dec & (MATH_RULE | MATH_EXTENT) == 0)
                .any(|g| {
                    let baseline = line.baseline + g.rise;
                    let asc = ascent.get(g.slot as usize).copied().unwrap_or(0.75) * g.size;
                    let des = descent.get(g.slot as usize).copied().unwrap_or(0.25) * g.size;
                    if baseline + asc <= b.bottom + 0.1 || baseline - des >= b.top - 0.1 {
                        return false;
                    }
                    let x = page.setup.margin_left + g.x;
                    match side {
                        WrapSide::Both | WrapSide::Largest => x < r - 0.1 && x + g.adv > l + 0.1,
                        WrapSide::Left => x + g.adv > l + 0.1,
                        WrapSide::Right => x < r - 0.1,
                    }
                })
        }) {
            stats.partial_shapes += 1;
        }
    }
    let mut next_bands: Vec<WrapBand> = shape_positions
        .iter()
        .filter_map(|(id, pi, _, setup)| {
            let sh = doc.shapes.get(*id)?;
            let (dt, db, square) = if let Some(sq) = sh.wrap_square {
                let [dl, dt, dr, db] = sq.distance;
                (
                    dt,
                    db,
                    Some((
                        sh.off_h - sh.effect[0] - dl,
                        sh.off_h + sh.w + sh.effect[2] + dr,
                        sq.side,
                    )),
                )
            } else {
                let [dt, db] = sh.wrap_top_bottom?;
                (dt, db, None)
            };
            let top = setup.height - sh.off_v + sh.effect[1] + dt;
            let bottom = setup.height - sh.off_v - sh.h - sh.effect[3] - db;
            if !top.is_finite() || !bottom.is_finite() || top <= bottom || *pi >= pages.len() {
                return None;
            }
            Some(WrapBand {
                id: *id,
                page: *pi,
                top,
                bottom,
                square,
            })
        })
        .collect();
    next_bands.sort_by_key(|b| b.id);
    next_bands.dedup_by_key(|b| b.id);

    // First placed line after keep/widow/footnote moves owns the drawing.
    let mut rendered = std::collections::BTreeSet::new();
    for (id, pi, top, setup) in shape_positions {
        if !rendered.insert(id) {
            stats.partial_shapes += 1;
            continue;
        }
        let (Some(shape), Some(page)) = (doc.shapes.get(id), pages.get_mut(pi)) else {
            stats.partial_shapes += 1;
            continue;
        };
        let top_page = setup.height - top;
        let (mut ls, mut ims, gs, ss) = place_shapes(
            std::slice::from_ref(shape),
            &setup,
            PageNums::DISABLED,
            false,
            0.0,
            &[(top_page, top_page)],
        );
        let dx = setup.margin_left - page.setup.margin_left;
        for l in &mut ls {
            for g in &mut l.glyphs {
                g.x += dx;
            }
        }
        for i in &mut ims {
            i.x += dx;
        }
        stats.tables += ss.tables;
        stats.skipped_tables += ss.skipped_tables;
        stats.partial_shapes += ss.partial_shapes;
        stats.images += ims.len();
        stats.lines += ls.len();
        stats.glyphs += ls.iter().flat_map(|l| without_tabs(&l.glyphs)).count();
        page.shape_layers.push(ShapeLayer {
            behind: shape.behind,
            inline: false,
            z_order: shape.z_order,
            document_order: id,
            graphics: gs,
            lines: ls,
            images: ims,
        });
    }
    // Native inline shapes consume real laid out image slots. Their geometry
    // uses the slot's baseline and x, not the paragraph's first-line anchor.
    // This also handles slots displaced to another line/page by normal flow.
    if !doc.inline_shapes.is_empty() {
        for page in &mut pages {
            let mut retained = Vec::new();
            for im in std::mem::take(&mut page.images) {
                let Some(slot) = doc.inline_shapes.get(&im.id) else {
                    retained.push(im);
                    continue;
                };
                stats.images = stats.images.saturating_sub(1);
                let (w, h) = (
                    slot.extent.0 + slot.effect[0] + slot.effect[2],
                    slot.extent.1 + slot.effect[1] + slot.effect[3],
                );
                let (sx, sy) = (im.w / w, im.h / h);
                if (sx - 1.).abs() > 0.002 || (sy - 1.).abs() > 0.002 {
                    stats.partial_shapes += 1;
                }
                for id in slot.shapes.clone() {
                    if !rendered.insert(id) {
                        stats.partial_shapes += 1;
                        continue;
                    }
                    let Some(original) = doc.shapes.get(id) else {
                        stats.partial_shapes += 1;
                        continue;
                    };
                    let mut sh = original.clone();
                    if im.crop.iter().any(|v| v.abs() > 0.001) {
                        stats.partial_shapes += 1;
                    }
                    sh.from_h = AnchorFrom::Page;
                    sh.from_v = AnchorFrom::Page;
                    sh.align_h = None;
                    sh.align_v = None;
                    sh.off_h = (sh.off_h + slot.effect[0]) * sx + im.x + page.setup.margin_left;
                    sh.off_v = (sh.off_v + slot.effect[1]) * sy + page.setup.height - im.y - im.h;
                    sh.w *= sx;
                    sh.h *= sy;
                    sh.insets[0] *= sx;
                    sh.insets[2] *= sx;
                    sh.insets[1] *= sy;
                    sh.insets[3] *= sy;
                    let (ls, ims, gs, ss) = place_shapes(
                        std::slice::from_ref(&sh),
                        &page.setup,
                        PageNums::DISABLED,
                        false,
                        0.0,
                        &[],
                    );
                    stats.tables += ss.tables;
                    stats.skipped_tables += ss.skipped_tables;
                    stats.partial_shapes += ss.partial_shapes;
                    stats.images += ims.len();
                    stats.lines += ls.len();
                    stats.glyphs += ls.iter().flat_map(|l| without_tabs(&l.glyphs)).count();
                    page.shape_layers.push(ShapeLayer {
                        behind: false,
                        inline: true,
                        z_order: 0,
                        document_order: id,
                        graphics: gs,
                        lines: ls,
                        images: ims,
                    });
                }
            }
            page.images = retained;
        }
    }
    // Anchor only the stories retained by final pagination. The region's
    // paragraph boxes are y-up offsets. Shape positioning uses page y-down.
    for anchor in printed.anchors {
        let page = &mut pages[anchor.page];
        let s = &anchor.layout;
        let boxes: Vec<_> = s
            .region
            .para_boxes
            .iter()
            .map(|(a, b)| (anchor.top - a, anchor.top - b))
            .collect();
        let dx = s.setup.margin_left - page.setup.margin_left;
        let status = &mut usage.footnote_separators[anchor.index];
        for (id, shape) in doc.footnote_separators[anchor.index]
            .shapes
            .iter()
            .enumerate()
        {
            status.partial |= shape.anchor_para >= boxes.len();
            let (mut lines, mut images, graphics, ss) = place_shapes(
                std::slice::from_ref(shape),
                &s.setup,
                s.nums,
                true,
                anchor.top,
                &boxes,
            );
            for g in lines.iter_mut().flat_map(|l| &mut l.glyphs) {
                g.x += dx;
            }
            for im in &mut images {
                im.x += dx;
            }
            status.partial |= ss.partial_shapes > 0;
            stats.tables += ss.tables;
            stats.skipped_tables += ss.skipped_tables;
            stats.images += images.len();
            stats.lines += lines.len();
            stats.glyphs += lines.iter().flat_map(|l| without_tabs(&l.glyphs)).count();
            page.shape_layers.push(ShapeLayer {
                behind: shape.behind,
                inline: false,
                z_order: shape.z_order,
                document_order: doc.shapes.len() + id,
                graphics,
                lines,
                images,
            });
        }
    }
    for page in &mut pages {
        page.shape_layers.sort_by_key(|l| {
            (
                if l.behind {
                    0
                } else if l.inline {
                    1
                } else {
                    2
                },
                l.z_order,
                l.document_order,
            )
        });
    }
    stats.partial_shapes += doc.shapes.len().saturating_sub(rendered.len());

    // Lay out the header and footer once per page with that page's numbers and format.
    let total = pages.len();
    let mut sec_page_counts = vec![0usize; doc.sections.len()];
    for p in &pages {
        if !p.no_hf {
            if let Some(c) = sec_page_counts.get_mut(p.sec) {
                *c += 1;
            }
        }
    }
    // Header lines keep the spacing produced inside the header box; the last footer line box
    // bottom sits at footer_dist above the page edge.
    // First uses first with `titlePg` on the section's starting page; even uses even on even printed numbers.
    let pick = |slots: [Option<usize>; 3],
                title_pg: bool,
                first_of_sec: bool,
                page_num: i32|
     -> Option<usize> {
        slots[hf_slot(title_pg, doc.even_odd, first_of_sec, page_num)]
    };
    for p in pages.iter_mut() {
        if fonts.has_tab_leaders.get() {
            for line in p
                .lines
                .iter_mut()
                .chain(p.shape_layers.iter_mut().flat_map(|layer| &mut layer.lines))
            {
                let delta = expand_tab_leaders(line, &fonts, p.setup.margin_left);
                stats.glyphs = stats.glyphs.saturating_add_signed(delta);
            }
        }
        let body_lines = p.lines.len();
        if p.no_hf {
            continue;
        }
        let setup = p.setup;
        let pw = setup.body_width();
        let sec = doc.sections.get(p.sec);
        let nums = PageNums {
            active: true,
            page: p.page_num,
            total,
            sec_pages: sec_page_counts.get(p.sec).copied().unwrap_or(total),
            fmt: sec.map(|s| s.pg_num_fmt).unwrap_or_default(),
        };
        if let Some(k) =
            sec.and_then(|s| pick(s.header_slot, s.title_pg, p.first_of_sec, p.page_num))
        {
            usage.headers[k] = true;
            let RegionResult {
                lines: ls,
                images: im,
                rects: rs,
                para_boxes,
                stats: regional,
                end_y,
            } = region(
                doc.headers[k].blocks.as_slice(),
                setup.height - setup.header_dist,
                nums,
                pw,
                &setup,
            );
            let dynamic_ptab = doc.headers[k].blocks.iter().any(|b| match b {
                Block::Para(p) => {
                    p.runs.iter().any(|r| r.position_tab.is_some())
                        && p.runs
                            .iter()
                            .any(|r| r.text.contains(['\u{2}', '\u{3}', '\u{4}']))
                }
                _ => false,
            });
            if dynamic_ptab {
                let slot = hf_slot(
                    sec.is_some_and(|s| s.title_pg),
                    doc.even_odd,
                    p.first_of_sec,
                    p.page_num,
                );
                let tail = match doc.headers[k].blocks.last() {
                    Some(Block::Para(q)) => q.after.max(0.0),
                    _ => 0.0,
                };
                let base = setup.height - setup.margin_top;
                let estimated = base.min(hdr_bottom.get(p.sec).map_or(f32::INFINITY, |v| v[slot]));
                let actual = base.min(end_y - tail);
                if actual < estimated - 0.05 {
                    fonts.ptab_partial.set(true);
                }
            }
            stats.images += im.len();
            stats.tables += regional.tables;
            stats.skipped_tables += regional.skipped_tables;
            p.lines.extend(ls);
            p.images.extend(im);
            p.rects.extend(rs);
            for wm in &doc.headers[k].watermarks {
                if let Some(m) = place_watermark(wm, &fonts, &setup, page_refs) {
                    p.marks.push(m);
                }
            }
            let para_boxes_page: Vec<(f32, f32)> = para_boxes
                .iter()
                .map(|(top, bottom)| (setup.height - *top, setup.height - *bottom))
                .collect();
            let (sls, sims, sgs, shape_stats) = place_shapes(
                &doc.headers[k].shapes,
                &setup,
                nums,
                false,
                0.0,
                &para_boxes_page,
            );
            stats.images += sims.len();
            stats.tables += shape_stats.tables;
            stats.skipped_tables += shape_stats.skipped_tables;
            stats.partial_shapes += shape_stats.partial_shapes;
            p.lines.extend(sls);
            p.images.extend(sims);
            p.graphics.extend(sgs);
        }
        if let Some(k) =
            sec.and_then(|s| pick(s.footer_slot, s.title_pg, p.first_of_sec, p.page_num))
        {
            usage.footers[k] = true;
            let RegionResult {
                lines: mut ls,
                images: mut im,
                rects: mut rs,
                end_y,
                para_boxes,
                stats: regional,
            } = region(doc.footers[k].blocks.as_slice(), 0.0, nums, pw, &setup);
            // Word anchors the footer paragraph box including its trailing space-after at the
            // footer distance, so that spacing sits below the last line box.
            let tail_after = match doc.footers[k].blocks.last() {
                Some(Block::Para(p)) => p.after.max(0.0),
                _ => 0.0,
            };
            let footer_shift = setup.footer_dist - end_y + tail_after;
            let footer_top_page = setup.height - footer_shift;
            let dynamic_ptab = doc.footers[k].blocks.iter().any(|b| match b {
                Block::Para(p) => {
                    p.runs.iter().any(|r| r.position_tab.is_some())
                        && p.runs
                            .iter()
                            .any(|r| r.text.contains(['\u{2}', '\u{3}', '\u{4}']))
                }
                _ => false,
            });
            if dynamic_ptab && p.lines.iter().any(|l| l.baseline < footer_shift - 0.05) {
                fonts.ptab_partial.set(true);
            }
            if !ls.is_empty() {
                for l in ls.iter_mut() {
                    l.baseline += footer_shift;
                }
            }
            for image in &mut im {
                image.y += footer_shift;
            }
            for rect in &mut rs {
                rect.y += footer_shift;
            }
            stats.images += im.len();
            stats.tables += regional.tables;
            stats.skipped_tables += regional.skipped_tables;
            p.lines.extend(ls);
            p.images.extend(im);
            p.rects.extend(rs);
            for wm in &doc.footers[k].watermarks {
                if let Some(m) = place_watermark(wm, &fonts, &setup, page_refs) {
                    p.marks.push(m);
                }
            }
            let para_boxes_page: Vec<(f32, f32)> = para_boxes
                .iter()
                .map(|(top, bottom)| (footer_top_page - *top, footer_top_page - *bottom))
                .collect();
            let (sls, sims, sgs, shape_stats) = place_shapes(
                &doc.footers[k].shapes,
                &setup,
                nums,
                true,
                footer_top_page,
                &para_boxes_page,
            );
            stats.images += sims.len();
            stats.tables += shape_stats.tables;
            stats.skipped_tables += shape_stats.skipped_tables;
            stats.partial_shapes += shape_stats.partial_shapes;
            p.lines.extend(sls);
            p.images.extend(sims);
            p.graphics.extend(sgs);
        }
        // Header and footer glyphs are excluded from the main-story statistics.
        if fonts.has_tab_leaders.get() {
            for line in &mut p.lines[body_lines..] {
                expand_tab_leaders(line, &fonts, setup.margin_left);
            }
        }
    }

    for page in &mut pages {
        dedup_rule_rects(&mut page.rects);
    }
    stats.partial_tabs += usize::from(fonts.ptab_partial.get());
    usage.partial_soft_hyphen = fonts.partial_soft_hyphen.get();
    (
        Layout {
            pages,
            page: first,
            links,
            anchors,
        },
        stats,
        next_bands,
        usage,
    )
}

#[derive(Default)]
pub(crate) struct ChartPaintStats {
    pub count: usize,
    pub skipped: usize,
    pub partial: usize,
    pub lines: usize,
    pub glyphs: usize,
}

pub(crate) fn paint_charts(
    layout: &mut Layout,
    media: &[crate::image::Media],
    charts: &HashMap<usize, crate::chart::Chart>,
    set: &FontSet,
    names: &HashMap<String, usize>,
) -> ChartPaintStats {
    let mut stats = ChartPaintStats::default();
    if !media.iter().any(|m| m.kind == crate::image::Kind::Chart) {
        return stats;
    }
    let fonts = Fonts::new(set, names);
    let tab = TabCfg {
        stops: &[],
        step: 36.,
        left: 0.,
        margin_limit: None,
        ptab_right_indent: None,
    };
    let refs = HashMap::new();
    let label_line = |text: &str, style: &crate::chart::TextStyle| {
        let mut format = style.format.clone();
        format.size_hp = None;
        let run = crate::model::Run {
            text: text.into(),
            format,
            ..Default::default()
        };
        wrap_runs(
            &[run],
            false,
            &fonts,
            style.size,
            100000.,
            false,
            false,
            (0., 0.),
            0.,
            PageNums::DISABLED,
            &tab,
            &mut Links::default(),
            &refs,
        )
    };
    for page in &mut layout.pages {
        for im in std::mem::take(&mut page.images) {
            if !media
                .get(im.id)
                .is_some_and(|m| m.kind == crate::image::Kind::Chart)
            {
                page.images.push(im);
                continue;
            }
            if stats.count >= 256 || im.rotation != 0. || im.crop.iter().any(|v| *v != 0.) {
                stats.skipped += 1;
                continue;
            }
            let Some(chart) = charts.get(&im.id) else {
                stats.skipped += 1;
                continue;
            };
            let Some(scene) = chart.scene(
                page.setup.margin_left + im.x,
                im.y,
                im.w,
                im.h,
                |text, style| label_line(text, style).first().map_or(0., |l| l.width),
            ) else {
                stats.skipped += 1;
                continue;
            };
            page.graphics.extend(scene.graphics);
            let mut partial = scene.partial;
            let mut lines = Vec::new();
            for lb in scene.labels {
                let raw = label_line(&lb.text, &lb.style);
                if raw.len() != 1 {
                    partial = true;
                }
                if let Some(mut l) = raw.into_iter().next() {
                    if lb.rotation.abs() > 0.0001 {
                        let offset = match lb.align {
                            Align::Center => l.width / 2.,
                            Align::Right => l.width,
                            _ => 0.,
                        };
                        for g in &mut l.glyphs {
                            g.x -= offset;
                        }
                        stats.glyphs += without_tabs(&l.glyphs).count();
                        stats.lines += 1;
                        // Reuse the native rotated text primitive; the chart's
                        // date labels remain text, not outlined glyph pictures.
                        page.marks.push(PageMark {
                            glyphs: l.glyphs,
                            size: lb.style.size,
                            hscale: 1.,
                            rotation: lb.rotation,
                            x: lb.x,
                            y: lb.baseline,
                            color: lb.style.format.color.unwrap_or(0),
                            alpha: 1.,
                        });
                        continue;
                    }
                    let start = lb.x
                        - page.setup.margin_left
                        - match lb.align {
                            Align::Center => l.width / 2.,
                            Align::Right => l.width,
                            _ => 0.,
                        };
                    for g in &mut l.glyphs {
                        g.x += start;
                    }
                    stats.glyphs += without_tabs(&l.glyphs).count();
                    lines.push(Line {
                        baseline: lb.baseline,
                        size: lb.style.size,
                        glyphs: l.glyphs,
                        box_offsets: None,
                        background_height: 0.0,
                    });
                }
            }
            stats.lines += lines.len();
            let at = page
                .lines
                .iter()
                .position(|l| l.baseline < im.y - 0.01)
                .unwrap_or(page.lines.len());
            page.lines.splice(at..at, lines);
            stats.count += 1;
            stats.partial += usize::from(partial);
        }
    }
    stats
}

#[cfg(test)]
mod connector_tests {
    use super::*;
    #[test]
    fn measured_connector_endpoint_sizes_and_trims() {
        let end = LineEnd {
            kind: LineEndKind::Triangle,
            width: 2.,
            length: 5.,
        };
        let (p, trim) = connector_end(end, (100., 50.), (0., 1.), 3.).unwrap();
        assert!((trim - 13.5).abs() < 0.001);
        assert!(matches!(p[0],PathCommand::Move(x,y) if x==100. && y==50.));
        assert!(matches!(p[1],PathCommand::Line(x,y) if x==97. && y==65.));
        for (width, length, expected) in [(3., 3., 2.98), (2., 5., 5.60), (5., 2., 1.92)] {
            let (path, trim) = connector_end(
                LineEnd {
                    kind: LineEndKind::Arrow,
                    width,
                    length,
                },
                (0., 0.),
                (1., 0.),
                3.,
            )
            .unwrap();
            assert!((trim - expected).abs() < 0.02);
            assert_eq!(
                path.iter()
                    .filter(|c| matches!(c, PathCommand::Cubic(..)))
                    .count(),
                4
            );
        }
        assert!(connector_end(
            LineEnd {
                kind: LineEndKind::Unknown,
                ..Default::default()
            },
            (0., 0.),
            (1., 0.),
            3.
        )
        .is_none());
    }
}

#[cfg(test)]
mod wrap_band_tests {
    use super::*;
    #[test]
    fn square_intervals_reserve_both_sides_and_respect_side_policy() {
        let mut b = WrapBand {
            id: 0,
            page: 1,
            top: 400.,
            bottom: 300.,
            square: Some((200., 390., WrapSide::Both)),
        };
        assert_eq!(
            square_intervals(&[b], 1, 390., 18., 72., 540.),
            vec![(72., 200.), (390., 540.)]
        );
        assert_eq!(
            square_intervals(&[b], 0, 390., 18., 72., 540.),
            vec![(72., 540.)]
        );
        b.square = Some((200., 390., WrapSide::Left));
        assert_eq!(
            square_intervals(&[b], 1, 390., 18., 72., 540.),
            vec![(72., 200.)]
        );
        b.square = Some((200., 390., WrapSide::Right));
        assert_eq!(
            square_intervals(&[b], 1, 390., 18., 72., 540.),
            vec![(390., 540.)]
        );
        b.square = Some((200., 390., WrapSide::Largest));
        assert_eq!(
            square_intervals(&[b], 1, 390., 18., 72., 540.),
            vec![(390., 540.)]
        );
    }

    #[test]
    fn overlapping_bands_are_skipped_without_page_leakage() {
        let bands = [
            WrapBand {
                id: 1,
                page: 2,
                top: 500.,
                bottom: 450.,
                square: None,
            },
            WrapBand {
                id: 0,
                page: 2,
                top: 460.,
                bottom: 400.,
                square: None,
            },
            WrapBand {
                id: 3,
                page: 5,
                top: 500.,
                bottom: 200.,
                square: None,
            },
        ];
        assert_eq!(avoid_wrap_bands(&bands, 2, 520., 10.), 520.);
        assert_eq!(avoid_wrap_bands(&bands, 2, 505., 10.), 400.);
        assert_eq!(avoid_wrap_bands(&bands, 2, 400., 10.), 400.);
        assert_eq!(avoid_wrap_bands(&bands, 1, 505., 10.), 505.);
        assert_eq!(avoid_wrap_bands(&bands, 5, 505., 10.), 200.);
    }
}
