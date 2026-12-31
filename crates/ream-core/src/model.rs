use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
    Justify,
}

impl Align {
    pub fn from_jc(v: &str) -> Option<Align> {
        match v {
            "left" | "start" => Some(Align::Left),
            "center" => Some(Align::Center),
            "right" | "end" => Some(Align::Right),
            "both" | "distribute" => Some(Align::Justify),
            _ => None,
        }
    }
}

/// Vertical run position from `w:vertAlign`; Word shrinks scripts to 65 % on Latin faces and half of the integer point size on CJK faces.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Vert {
    Baseline,
    Superscript,
    Subscript,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Highlight {
    Clear,
    Rgb(u32),
    Unsupported,
}

impl Highlight {
    pub fn rgb(self) -> Option<u32> {
        match self {
            Self::Rgb(rgb) => Some(rgb),
            _ => None,
        }
    }
}

/// Character-level formatting. `None` means unset here; the enclosing layer supplies the value.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Format {
    /// East Asian font name, from `w:rFonts/@w:eastAsia` or the theme East Asian font.
    pub font_ea: Option<String>,
    /// Latin font name, from `w:rFonts/@w:ascii` or the theme Latin font.
    pub font_ascii: Option<String>,
    /// Half-points: `w:sz` counts half-points, so 24 is 12 pt.
    pub size_hp: Option<u16>,
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub underline: Option<bool>,
    pub strike: Option<bool>,
    /// Word hidden text (w:vanish); normal PDF print excludes this run.
    pub hidden: Option<bool>,
    /// `w:caps`: render letters in capitals while leaving punctuation and digits unchanged.
    pub caps: Option<bool>,
    /// 0xRRGGBB
    pub color: Option<u32>,
    /// Explicit w:color="auto" clears inherited color, including on dark fills.
    pub auto_color: bool,
    pub highlight: Option<Highlight>,
    /// Run shading, underneath any active text highlight.
    pub shade: Option<ParagraphShade>,
    pub vert: Option<Vert>,
    /// w:position in half-points: positive raises text off the baseline, size unchanged.
    pub position: Option<i32>,
    /// `w:kern` minimum font size for pair kerning in half-points. Absent or `0` disables kerning.
    pub kern_hp: Option<u16>,
    /// Semantic character and original Windows symbol cmap code in a generated label.
    /// Unicode extraction follows the former; drawing follows the latter when available.
    pub legacy_symbol: Option<(char, char)>,
}

fn automatic_ink(rgb: u32) -> u32 {
    let [_, r, g, b] = rgb.to_be_bytes();
    if 30 * u32::from(r) + 59 * u32::from(g) + 11 * u32::from(b) < 6000 {
        0xffffff
    } else {
        0
    }
}

impl Format {
    pub(crate) fn resolve_background_ink(&mut self, backdrop: u32) {
        if (self.color.is_none() || self.auto_color)
            && !matches!(
                self.shade,
                Some(ParagraphShade::Solid(_) | ParagraphShade::Pattern(_))
            )
            && automatic_ink(backdrop) != 0
        {
            self.color = Some(0xffffff);
        }
    }

    /// Word selects automatic ink from the underlying shade, before highlight.
    /// A hatch uses black ink. A transparent run retains the cell's ink.
    pub(crate) fn text_ink(&self) -> Option<u32> {
        if self.color.is_some() && !self.auto_color {
            return self.color;
        }
        match self.shade {
            Some(ParagraphShade::Solid(rgb)) => Some(automatic_ink(rgb)),
            Some(ParagraphShade::Pattern(_)) => Some(0),
            _ => self.color,
        }
    }

    /// The highlight takes precedence even when it is inherited. An explicit
    /// "none" highlight exposes the run shading again.
    pub(crate) fn text_background(&self) -> Option<u32> {
        match (self.highlight, self.shade) {
            (Some(Highlight::Rgb(rgb)), _) | (_, Some(ParagraphShade::Solid(rgb))) => Some(rgb),
            _ => None,
        }
    }

    pub(crate) fn text_pattern(&self) -> Option<ShadingPattern> {
        match (self.highlight, self.shade) {
            (Some(Highlight::Rgb(_)), _) => None,
            (_, Some(ParagraphShade::Pattern(pattern))) => Some(pattern),
            _ => None,
        }
    }

    /// Overwrite fields set in `other`.
    pub fn overlay(&mut self, other: &Format) {
        if other.font_ea.is_some() {
            self.font_ea = other.font_ea.clone();
        }
        if other.font_ascii.is_some() {
            self.font_ascii = other.font_ascii.clone();
        }
        macro_rules! ov {
            ($f:ident) => {
                if other.$f.is_some() {
                    self.$f = other.$f;
                }
            };
        }
        ov!(size_hp);
        ov!(bold);
        ov!(italic);
        ov!(underline);
        ov!(strike);
        ov!(hidden);
        ov!(caps);
        if other.color.is_some() {
            self.color = other.color;
            self.auto_color = other.auto_color;
        }
        ov!(highlight);
        ov!(shade);
        ov!(vert);
        ov!(position);
        ov!(kern_hp);
        ov!(legacy_symbol);
    }

    /// Whether pair kerning applies at `size_pt` under `w:kern`: a positive `w:val` sets the
    /// minimum font size in half-points, while unset `w:kern` and `w:val="0"` leave it off.
    pub fn kern_enabled(&self, size_pt: f32) -> bool {
        match self.kern_hp {
            Some(k) if k > 0 => size_pt * 2.0 + 1e-3 >= k as f32,
            _ => false,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Run {
    /// Native positional tab carried by a dedicated tab run.
    pub position_tab: Option<PositionTab>,
    /// Cached run with a native body page-number field.
    pub body_page_field: Option<BodyPageField>,
    pub math: Option<Box<crate::math::Expr>>,
    pub text: String,
    pub format: Format,
    /// Character properties declared by this run's `rStyle` chain and direct `w:rPr`.
    pub run_rpr: Format,
    /// Inline image; when set, `text` is empty and the run occupies the image width.
    pub image: Option<Image>,
    /// External target of a `w:hyperlink` run, emitted as a PDF link annotation.
    pub link: Option<Box<str>>,
    /// Bookmark of a `PAGEREF` field, whose placeholder resolves to the page holding it.
    pub page_ref: Option<Box<str>>,
    /// Explicit numeric format override from a `PAGEREF` `\*` switch, if present.
    pub page_ref_fmt: Option<PageNumFmt>,
    /// Footnote number whose reference mark this run opens; the noted text sits at the page bottom.
    pub note: Option<u32>,
}

/// Line spacing rule behind `w:spacing/@w:lineRule`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum LineRule {
    /// Multiple of single spacing (1.0, 1.5, …), also the default when unset.
    #[default]
    Auto,
    Multiple(f32),
    Exact(f32),
    AtLeast(f32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParagraphShade {
    Solid(u32),
    Pattern(ShadingPattern),
    Clear,
    Unsupported,
}

impl ParagraphShade {
    pub(crate) fn is_paint(&self) -> bool {
        matches!(self, Self::Solid(_) | Self::Pattern(_))
    }

    pub(crate) fn rgb(self) -> Option<u32> {
        match self {
            Self::Solid(rgb) => Some(rgb),
            _ => None,
        }
    }

    pub(crate) fn pattern(self) -> Option<ShadingPattern> {
        match self {
            Self::Pattern(pattern) => Some(pattern),
            _ => None,
        }
    }
}

/// Two-color shading. RGB triples keep the paint compact on every glyph.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct ShadingPattern {
    pub hatch: Hatch,
    pub foreground: [u8; 3],
    pub background: [u8; 3],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Hatch {
    HorzStripe,
    VertStripe,
    ReverseDiagStripe,
    DiagStripe,
    HorzCross,
    DiagCross,
    ThinHorzStripe,
    ThinVertStripe,
    ThinReverseDiagStripe,
    ThinDiagStripe,
    ThinHorzCross,
    ThinDiagCross,
}

/// Paragraph border: stroke width and the distance from paragraph content to ink.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ParagraphEdge {
    pub stroke: BorderStroke,
    pub space: f32,
}
/// top, left, bottom, right, between, bar (Word order).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ParagraphBorders {
    pub edges: [Option<ParagraphEdge>; 6],
}
impl ParagraphBorders {
    pub fn active(self) -> bool {
        self.edges.iter().flatten().any(|e| e.stroke.width > 0.)
    }
    pub fn overlay(&mut self, other: Self) {
        for (a, b) in self.edges.iter_mut().zip(other.edges) {
            if b.is_some() {
                *a = b;
            }
        }
    }
}

/// Paragraph-level formatting; `None` means unset at this layer.
#[derive(Debug, Clone, Default)]
pub struct ParaFormat {
    pub borders: ParagraphBorders,
    pub shade: Option<ParagraphShade>,
    pub before: Option<f32>,
    pub after: Option<f32>,
    pub line_rule: Option<LineRule>,
    /// First-line indent in pt; negative values come from `w:hanging`.
    pub first_indent: Option<f32>,
    pub left_indent: Option<f32>,
    pub right_indent: Option<f32>,
    /// `w:numPr/w:numId`; `Some(0)` disables numbering inherited from a style.
    pub num_id: Option<u32>,
    /// `w:numPr/w:ilvl`, 0–8.
    pub num_ilvl: Option<u8>,
    pub align: Option<Align>,
    /// `w:contextualSpacing`: drop space-before between paragraphs of the same style.
    pub contextual: Option<bool>,
    /// `w:widowControl`; absence inherits the style, then defaults to true.
    pub widow: Option<bool>,
    /// `w:keepNext`; keeps the paragraph on the same page as the next block.
    pub keep_next: Option<bool>,
    /// `w:pageBreakBefore`; starts the paragraph on a new page.
    pub page_break_before: Option<bool>,
    /// `w:keepLines`; keeps every line of the paragraph on one page.
    pub keep_lines: Option<bool>,
    /// `w:snapToGrid`; false disables `docGrid` rounding for this paragraph.
    pub snap_to_grid: Option<bool>,
    /// `w:overflowPunct`; false disables trailing comma/period hanging at the right margin.
    pub overflow_punct: Option<bool>,
}

impl ParaFormat {
    pub fn overlay(&mut self, other: &ParaFormat) {
        macro_rules! ov {
            ($f:ident) => {
                if other.$f.is_some() {
                    self.$f = other.$f;
                }
            };
        }
        self.borders.overlay(other.borders);
        ov!(shade);
        ov!(before);
        ov!(after);
        ov!(line_rule);
        ov!(first_indent);
        ov!(left_indent);
        ov!(right_indent);
        ov!(num_id);
        ov!(num_ilvl);
        ov!(align);
        ov!(contextual);
        ov!(widow);
        ov!(keep_next);
        ov!(page_break_before);
        ov!(keep_lines);
        ov!(snap_to_grid);
        ov!(overflow_punct);
    }
}

/// Alignment of a custom tab stop.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum TabAlign {
    #[default]
    Left,
    Center,
    Right,
    Decimal,
}

/// Tab stop leader.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Leader {
    #[default]
    None,
    Dot,
    Hyphen,
    Underscore,
    MidDot,
}

/// A dynamic body field, evaluated only after its actual page is known.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BodyPageFieldKind {
    Page,
    NumPages,
    SectionPages,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BodyPageField {
    /// Unique within the main story (zero is reserved for ordinary glyphs).
    pub id: u32,
    pub kind: BodyPageFieldKind,
    pub fmt: Option<PageNumFmt>,
}

/// A Word positional tab is relative to current geometry rather than an
/// ordinary paragraph tab stop list.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PositionTab {
    pub align: TabAlign,
    pub relative_margin: bool,
    pub leader: Leader,
}

/// `w:tabs/w:tab`; `pos` is measured from the text-area left edge, in pt.
#[derive(Debug, Clone, Copy)]
pub struct TabStop {
    pub pos: f32,
    pub align: TabAlign,
    pub leader: Leader,
}

#[derive(Debug, Clone, Default)]
pub struct Paragraph {
    pub borders: ParagraphBorders,
    pub shade: Option<ParagraphShade>,
    pub style_id: Option<String>,
    pub align: Align,
    /// Space before and after, in pt.
    pub before: f32,
    pub after: f32,
    pub line_rule: LineRule,
    /// First-line and left indent, in pt.
    pub first_indent: f32,
    pub left_indent: f32,
    pub right_indent: f32,
    pub runs: Vec<Run>,
    pub in_table: bool,
    /// Drop space-before when the previous paragraph shares the style; see `w:contextualSpacing`.
    pub contextual: bool,
    /// `w:widowControl`, on by default: keep two lines of a paragraph on each side of a page break.
    pub widow: bool,
    /// `w:keepNext`: keep this paragraph on the same page as the start of the next block.
    pub keep_next: bool,
    /// `w:pageBreakBefore`: start this paragraph at the top of a new page.
    pub page_break_before: bool,
    /// `w:keepLines`: keep all lines of this paragraph on one page.
    pub keep_lines: bool,
    /// `w:snapToGrid`, on by default: round auto line heights to `docGrid` linePitch.
    pub snap_to_grid: bool,
    /// `w:overflowPunct`, on by default: allow trailing `,` or `.` to hang past the right margin.
    pub overflow_punct: bool,
    /// Paragraph-mark `w:rPr` (`w:pPr/w:rPr` over the style defaults); sizes blank paragraphs.
    pub mark: Format,
    /// Character properties declared by `pStyle`'s `basedOn` chain, excluding `docDefaults` and paragraph-mark `rPr`.
    pub para_rpr: Format,
    /// `w:autoSpaceDE` and `w:autoSpaceDN`, on by default: a quarter em between Han and Latin text.
    pub auto_space: bool,
    pub tabs: Vec<TabStop>,
    /// Bookmark names starting in this paragraph, targets of `w:hyperlink/@w:anchor`.
    pub bookmarks: Vec<Box<str>>,
}

impl Paragraph {
    /// Verified cell-fragment subset: a single solid bottom paragraph rule,
    /// with no side/between/bar rule and no compound paragraph constraints.
    pub(crate) fn cell_bottom_frame(&self) -> Option<ParagraphEdge> {
        let bottom = self.borders.edges[2].filter(|e| e.stroke.width > 0.0)?;
        if bottom.stroke.kind != BorderKind::Solid
            || self
                .borders
                .edges
                .iter()
                .enumerate()
                .any(|(i, e)| i != 2 && e.is_some_and(|e| e.stroke.width > 0.0))
            || self.keep_lines
            || self.keep_next
            || self.page_break_before
            || self
                .runs
                .iter()
                .any(|r| r.note.is_some() || r.image.is_some() || r.math.is_some())
        {
            return None;
        }
        Some(bottom)
    }
    pub fn text_len(&self) -> usize {
        self.runs.iter().map(|r| r.text.chars().count()).sum()
    }
    pub fn text(&self) -> String {
        self.runs.iter().map(|r| r.text.as_str()).collect()
    }
}

#[derive(Debug, Clone, Default)]
pub struct Table {
    pub rows: usize,
    pub cells: usize,
    /// Column widths in `tblGrid` order, in pt.
    pub cols: Vec<f32>,
    pub row_items: Vec<Row>,
    pub border: Border,
    /// tblCellSpacing: absent collapses cell rules; explicit zero is meaningful.
    pub cell_spacing: Option<f32>,
    /// Actual resolved widths: top, left, bottom, right, insideH, insideV.
    /// None preserves the aggregate border for callers constructing the model manually.
    pub border_edges: Option<[f32; 6]>,
    /// Non-default ink for the six table edges (black single strokes need no descriptor).
    pub border_strokes: [Option<BorderStroke>; 6],
    /// Absolute `tblW`, in pt.
    pub width: Option<f32>,
    /// Fractional `tblW`, 0–1 of the text-area width.
    pub pct: Option<f32>,
    /// Cell left and right padding, in pt.
    pub cell_pad_l: f32,
    pub cell_pad_r: f32,
    pub cell_pad_tb: f32,
    /// Individually declared top and bottom margins; unset uses the symmetric legacy value.
    pub cell_pad_top: Option<f32>,
    pub cell_pad_bottom: Option<f32>,
    /// `tblInd` in pt (`None` when omitted): border offset under Word 2013+ compatibility;
    /// under earlier modes explicit values are first-cell text offsets and `None` keeps the border at the margin.
    pub indent: Option<f32>,
    /// Legacy explicit indentation anchors to the base/direct first-cell margin,
    /// not the margin propagated from a conditional region.
    pub legacy_anchor_l: Option<f32>,
    pub legacy_anchor_r: Option<f32>,
    /// Horizontal alignment from `w:tblPr/w:jc` (`left`, `center`, `right`); `None` is left.
    pub jc: Option<String>,
    /// True when `tblLayout` is `fixed`; `false` for `autofit` or when omitted.
    pub fixed_layout: bool,
}

impl Table {
    /// Cell frame reserves belong to plain grid cells; merged/nested/spaced
    /// tables use different fragment boundaries and remain partial.
    pub(crate) fn simple_cell_frames(&self) -> bool {
        self.row_items.iter().all(|row| {
            self.row_spacing(row).is_none()
                && row
                    .cells
                    .iter()
                    .all(|c| c.vmerge.is_none() && c.span <= 1 && c.nested_tables.is_empty())
        })
    }
    /// A bottom frame may be included in the natural row-flow height.
    /// Exact clipping, bottom anchor, and prescribed center slack with
    /// vertical cell margins need separate Word geometry verification.
    pub(crate) fn cell_frame_row_supported(&self, row: &Row, cell: &Cell) -> bool {
        if row.height.is_some() && !row.at_least {
            return false;
        }
        let valign = cell.legacy_valign.unwrap_or(cell.valign);
        if valign == VAlign::Bottom || cell.valign == VAlign::Bottom {
            return false;
        }
        if valign == VAlign::Center || cell.valign == VAlign::Center {
            let top = self.cell_pad_top.unwrap_or(self.cell_pad_tb);
            let bottom = self.cell_pad_bottom.unwrap_or(self.cell_pad_tb);
            if row.cells.iter().any(|c| {
                c.pad_top.or(c.pad_tb).unwrap_or(top) > 0.01
                    || c.pad_bottom.or(c.pad_tb).unwrap_or(bottom) > 0.01
            }) {
                return false;
            }
            // A nonbinding minimum row height cannot create extra prescribed
            // center slack. The sum of declared minimum line pitches gives
            // a lower bound even if each paragraph wraps to more lines.
            let min_text: f32 = cell
                .paras
                .iter()
                .map(|p| match p.line_rule {
                    LineRule::Exact(v) | LineRule::AtLeast(v) => v.max(0.),
                    _ => 0.,
                })
                .sum();
            if row.height.is_some_and(|h| h > min_text + 0.01) {
                return false;
            }
        }
        true
    }
    pub fn row_spacing(&self, row: &Row) -> Option<f32> {
        row.cell_spacing
            .or(row.exception_spacing)
            .or(self.cell_spacing)
    }

    pub fn edge_width(&self, edge: usize) -> f32 {
        self.border_edges.map(|e| e[edge]).unwrap_or(if edge < 4 {
            self.border.outer
        } else {
            self.border.inner
        })
    }

    pub fn has_distinct_edges(&self) -> bool {
        self.border_edges
            .is_some_and(|e| e[1..].iter().any(|w| *w != e[0]))
    }
}

#[derive(Debug, Clone, Default)]
pub struct Row {
    pub cells: Vec<Cell>,
    /// Row-local table border defaults (tblPrEx); individual cell rules still win.
    /// Top, left, bottom, right, insideH, insideV.
    pub exception_borders: [Option<BorderStroke>; 6],
    /// Row table-margin defaults, top/left/bottom/right. Cell properties
    /// (including the resolved table-style tcPr) take precedence.
    pub exception_margins: [Option<f32>; 4],
    /// Row table default and direct trPr spacing, respectively.
    pub exception_spacing: Option<f32>,
    pub cell_spacing: Option<f32>,
    /// Height from `trHeight`, in pt.
    pub height: Option<f32>,
    /// true for the minimum rule, false for exact.
    pub at_least: bool,
    /// `tblHeader`: repeat the row across pages.
    pub header: bool,
    /// `cantSplit`: keep the row on one page.
    pub no_split: bool,
}

#[derive(Debug, Clone, Default)]
pub struct Cell {
    /// Direct cell paragraphs. Nested tables are not flattened into this list.
    pub paras: Vec<Paragraph>,
    /// Nested tables in document order, indexed by the number of direct
    /// paragraphs preceding them. Paragraphs and tables each have one owner.
    pub nested_tables: Vec<NestedTable>,
    /// `shd` fill, 0xRRGGBB.
    pub shade: Option<u32>,
    /// Two-color hatch instead of a solid RGB cell fill.
    pub pattern: Option<ShadingPattern>,
    /// An invalid effective shading declaration is diagnosed only for used stories.
    pub unsupported_shade: bool,
    /// An explicit fill or clear/auto overrides a style fill. Word ignores nil.
    pub shade_explicit: bool,
    /// `tcMar` overriding table-level padding, in pt.
    pub pad_l: Option<f32>,
    pub pad_r: Option<f32>,
    pub pad_tb: Option<f32>,
    pub pad_top: Option<f32>,
    pub pad_bottom: Option<f32>,
    /// `gridSpan`; 1 when absent.
    pub span: usize,
    /// `tcW` in dxa, in pt; `None` for `auto`, `pct`, zero, or missing `tcW`.
    pub width: Option<f32>,
    /// Fractional `tcW` (`w:type="pct"`, fraction of preferred table width).
    pub width_pct: Option<f32>,
    pub valign: VAlign,
    /// Distinguish an explicit top alignment from an absent direct property.
    pub valign_explicit: bool,
    /// Older Word applies conditional style alignment after the base style.
    pub legacy_valign: Option<VAlign>,
    /// `tcBorders` widths in `top, left, bottom, right` order, in pt; `None` inherits the table default.
    pub borders: [Option<f32>; 4],
    pub border_strokes: [Option<BorderStroke>; 4],
    /// Legacy Word applies conditional insideH on the preceding row's bottom;
    /// Some(None) restores the table's raw top edge instead of a synthetic top.
    pub legacy_top_border: Option<Option<BorderStroke>>,
    /// `vMerge`: `Some(true)` starts a vertical merge, `Some(false)` continues one, `None` is unmerged.
    pub vmerge: Option<bool>,
}

/// An owned nested table at its insertion point in the parent cell.
#[derive(Debug, Clone)]
pub struct NestedTable {
    pub before_paragraph: usize,
    pub table: Box<Table>,
}

#[derive(Debug, Clone, Copy)]
pub enum CellContent<'a> {
    Para(&'a Paragraph),
    Table(&'a Table),
}

impl Cell {
    pub(crate) fn set_shade(&mut self, shade: ParagraphShade) {
        self.shade = shade.rgb();
        self.pattern = shade.pattern();
        self.unsupported_shade = shade == ParagraphShade::Unsupported;
    }

    pub(crate) fn paint(&self) -> Option<ParagraphShade> {
        self.pattern
            .map(ParagraphShade::Pattern)
            .or_else(|| self.shade.map(ParagraphShade::Solid))
    }

    pub fn push_table(&mut self, table: Table) {
        self.nested_tables.push(NestedTable {
            before_paragraph: self.paras.len(),
            table: Box::new(table),
        });
    }

    /// Walk direct paragraphs and nested tables in their original order.
    pub fn content(&self) -> impl Iterator<Item = CellContent<'_>> {
        let (mut p, mut t) = (0, 0);
        std::iter::from_fn(move || {
            if let Some(nested) = self.nested_tables.get(t) {
                if nested.before_paragraph <= p || p >= self.paras.len() {
                    t += 1;
                    return Some(CellContent::Table(&nested.table));
                }
            }
            let paragraph = self.paras.get(p)?;
            p += 1;
            Some(CellContent::Para(paragraph))
        })
    }

    pub fn last_paragraph(&self) -> Option<&Paragraph> {
        match self.content().last()? {
            CellContent::Para(p) => Some(p),
            CellContent::Table(_) => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum VAlign {
    #[default]
    Top,
    Center,
    Bottom,
}

/// Native PDF table border vocabulary. The compound bands are measured from
/// the outside of a cell towards its interior, alternating ink and gaps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BorderKind {
    Solid,
    Thick,
    Dashed,
    Dotted,
    DotDash,
    DotDotDash,
    DashSmallGap,
    Double,
    Triple,
    ThinThickSmall,
    ThickThinSmall,
    ThinThickThinSmall,
    ThinThickMedium,
    ThickThinMedium,
    ThinThickThinMedium,
    ThinThickLarge,
    ThickThinLarge,
    ThinThickThinLarge,
    // Special Word border patterns, rendered natively rather than tiled images.
    Wave,
    DoubleWave,
    DashDotStroked,
    Unsupported,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BorderStroke {
    pub kind: BorderKind,
    /// The nominal w:sz (one eighth of a point), not the total compound thickness.
    pub width: f32,
    pub color: u32,
}

impl BorderStroke {
    /// MS-OI29500 17.4.66: use nominal eighth-point width, not the painted
    /// compound-band envelope. Dashed/dotted have a fixed weight of one.
    /// Real Word also lets a positive adjacent border win over nil/none.
    pub fn wins_over(self, other: Self) -> bool {
        use BorderKind::*;
        if self.width <= 0.0 {
            return other.width <= 0.0;
        }
        if other.width <= 0.0 {
            return true;
        }
        let rank = |k| match k {
            Solid | Unsupported => 1,
            Thick => 2,
            Double => 3,
            Dotted => 6,
            Dashed => 7,
            DotDash => 8,
            DotDotDash => 9,
            Triple => 10,
            ThinThickSmall => 11,
            ThickThinSmall => 12,
            ThinThickThinSmall => 13,
            ThinThickMedium => 14,
            ThickThinMedium => 15,
            ThinThickThinMedium => 16,
            ThinThickLarge => 17,
            ThickThinLarge => 18,
            ThinThickThinLarge => 19,
            Wave => 20,
            DoubleWave => 21,
            DashSmallGap => 22,
            DashDotStroked => 23,
        };
        let weight = |s: Self| {
            if matches!(s.kind, Dotted | Dashed) {
                1
            } else {
                ((s.width * 8.0).round() as u32).saturating_mul(rank(s.kind))
            }
        };
        let a = (weight(self), rank(self.kind));
        let b = (weight(other), rank(other.kind));
        if a != b {
            return a > b;
        }
        let brightness = |c: u32| {
            let (r, g, b) = ((c >> 16) & 255, (c >> 8) & 255, c & 255);
            (r + b + 2 * g, b + 2 * g, g)
        };
        brightness(self.color) <= brightness(other.color)
    }

    pub fn is_unsupported(self) -> bool {
        self.kind == BorderKind::Unsupported
    }

    /// Word uses fixed pattern periods for these border kinds, independent of
    /// nominal w:sz. The native renderer keeps its work bounded for hostile
    /// over-sized page geometry; a real PDF page fits well within this bound.
    pub fn special_period(self) -> Option<f32> {
        match self.kind {
            BorderKind::Wave => Some(6.0),
            BorderKind::DoubleWave => Some(5.25),
            BorderKind::DashDotStroked => Some(5.76),
            _ => None,
        }
    }

    pub fn is_unsupported_for_length(self, length: f32) -> bool {
        self.is_unsupported()
            || self
                .special_period()
                .is_some_and(|period| !length.is_finite() || length / period > 4096.0)
    }

    pub fn needs_paint(self) -> bool {
        self.width > 0.0 && (self.kind != BorderKind::Solid || self.color != 0)
    }

    pub fn bands(self) -> ([f32; 5], usize) {
        use BorderKind::*;
        let w = self.width;
        let small = 0.75_f32.min(w);
        let medium = w * 0.5;
        let large_thin = 0.75;
        let large_thick = 1.5;
        match self.kind {
            Double => ([w, w, w, 0.0, 0.0], 3),
            Triple => ([w, w, w, w, w], 5),
            ThinThickSmall => ([w, small, small, 0.0, 0.0], 3),
            ThickThinSmall => ([small, small, w, 0.0, 0.0], 3),
            ThinThickThinSmall => ([small, small, w, small, small], 5),
            ThinThickMedium => ([w, medium, medium, 0.0, 0.0], 3),
            ThickThinMedium => ([medium, medium, w, 0.0, 0.0], 3),
            ThinThickThinMedium => ([medium, medium, w, medium, medium], 5),
            ThinThickLarge => ([large_thick, w, large_thin, 0.0, 0.0], 3),
            ThickThinLarge => ([large_thin, w, large_thick, 0.0, 0.0], 3),
            ThinThickThinLarge => ([large_thin, w, large_thick, w, large_thin], 5),
            _ => ([w, 0.0, 0.0, 0.0, 0.0], 1),
        }
    }

    pub fn effective_width(self) -> f32 {
        if self.width <= 0.0 {
            return 0.0;
        }
        match self.kind {
            BorderKind::Wave | BorderKind::DashDotStroked => 3.0,
            BorderKind::DoubleWave => 5.25,
            _ => {
                let (bands, n) = self.bands();
                bands[..n].iter().sum()
            }
        }
    }
}

/// Line width in pt; 0 skips the edge.
#[derive(Debug, Clone, Copy, Default)]
pub struct Border {
    pub outer: f32,
    pub inner: f32,
    /// True when `insideH` was explicitly declared rather than defaulted.
    pub inner_h_explicit: bool,
}

#[derive(Debug, Clone)]
pub struct Image {
    /// Index into `word/media`, used to fetch the original bytes.
    pub id: usize,
    /// Displayed size in pt, from the `wp:extent` EMU values.
    pub w: f32,
    pub h: f32,
    pub align: Align,
}

#[derive(Debug, Clone)]
pub enum Block {
    Para(Paragraph),
    Table(Table),
    Image(Image),
    /// Forced page break from `w:br/@w:type="page"`.
    PageBreak,
    /// A paragraph containing only one forced page break needs its own line
    /// box on the current page before the break, even though it paints no text.
    PageBreakLine(Paragraph),
    /// Explicit column break, distinct from a physical page break.
    ColumnBreak,
    /// Section break: following content lays out as section k of `Doc::sections`.
    SectionBreak(usize),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PageSetup {
    pub width: f32,
    pub height: f32,
    pub margin_top: f32,
    pub margin_right: f32,
    pub margin_bottom: f32,
    pub margin_left: f32,
    pub header_dist: f32,
    pub footer_dist: f32,
    pub landscape: bool,
    /// `docGrid` line pitch in pt when the section snaps lines to a grid.
    pub grid: Option<f32>,
}

impl Default for PageSetup {
    /// A4 with 2.54 cm top/bottom and 3.18 cm left/right, the usual Word default.
    fn default() -> Self {
        PageSetup {
            width: 595.28,
            height: 841.89,
            margin_top: 72.0,
            margin_right: 90.0,
            margin_bottom: 72.0,
            margin_left: 90.0,
            grid: None,
            header_dist: 42.55,
            footer_dist: 49.61,
            landscape: false,
        }
    }
}

impl PageSetup {
    /// Text-area width, in pt.
    pub fn body_width(&self) -> f32 {
        self.width - self.margin_left - self.margin_right
    }
    /// Text-area height, in pt.
    pub fn body_height(&self) -> f32 {
        self.height - self.margin_top - self.margin_bottom
    }
}

/// Endnote numbering settings of one `sectPr/w:endnotePr`. Word reads numbering per section
/// from `sectPr` (`settings.xml` supplies only the placement `pos` and separator references).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EndnoteSecPr {
    pub fmt: String,
    pub start: u32,
    pub each_sect: bool,
}

impl Default for EndnoteSecPr {
    fn default() -> Self {
        Self {
            fmt: "lowerRoman".to_string(),
            start: 1,
            each_sect: false,
        }
    }
}

/// Page number format of `w:pgNumType/@w:fmt` (`decimal` when absent or unmodelled).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PageNumFmt {
    /// `decimal` (1, 2, 3, …).
    #[default]
    Decimal,
    LowerRoman,
    UpperRoman,
    LowerLetter,
    UpperLetter,
    DecimalZero,
}

impl PageNumFmt {
    pub fn from_ooxml(val: &str) -> Self {
        match val {
            "lowerRoman" => Self::LowerRoman,
            "upperRoman" => Self::UpperRoman,
            "lowerLetter" => Self::LowerLetter,
            "upperLetter" => Self::UpperLetter,
            "decimalZero" => Self::DecimalZero,
            _ => Self::Decimal,
        }
    }

    /// Format name accepted by `numbering::format_num`.
    pub fn format_name(self) -> &'static str {
        match self {
            Self::Decimal => "decimal",
            Self::LowerRoman => "lowerRoman",
            Self::UpperRoman => "upperRoman",
            Self::LowerLetter => "lowerLetter",
            Self::UpperLetter => "upperLetter",
            Self::DecimalZero => "decimalZero",
        }
    }
}

/// How a section starts, from `w:sectPr/w:type/@w:val`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SectBreak {
    /// `nextPage` (also used for absent or unmodelled values).
    #[default]
    NextPage,
    /// `continuous`: continues on the current page when it holds body content.
    Continuous,
    /// `nextColumn`: beginning in the next text column.
    NextColumn,
    /// `oddPage`: starts on an odd-numbered page.
    OddPage,
    /// `evenPage`: starts on an even-numbered page.
    EvenPage,
}

/// Newspaper columns of a section, in left-to-right order.
#[derive(Debug, Clone)]
pub struct SectionColumns {
    pub count: usize,
    pub equal: bool,
    pub gap: f32,
    pub separator: bool,
    /// Explicit column widths and following gaps, in points.
    pub explicit: Vec<(f32, f32)>,
}
impl Default for SectionColumns {
    fn default() -> Self {
        Self {
            count: 1,
            equal: true,
            gap: 36.0,
            separator: false,
            explicit: Vec::new(),
        }
    }
}
/// One layout section: page geometry and header/footer references from a single `sectPr`.
#[derive(Debug, Clone, Default)]
pub struct Section {
    pub page: PageSetup,
    pub columns: SectionColumns,
    /// `(w:type, r:id)`, resolved into `header_slot` once parts are parsed.
    pub header_refs: Vec<(String, String)>,
    pub footer_refs: Vec<(String, String)>,
    /// Header part slot: 0 default, 1 first, 2 even.
    pub header_slot: [Option<usize>; 3],
    pub footer_slot: [Option<usize>; 3],
    pub title_pg: bool,
    /// `sectPr/w:type` section start behaviour (`nextPage`, `continuous`, `oddPage`, `evenPage`).
    pub break_type: SectBreak,
    /// This section ends with a separate invisible section-break paragraph,
    /// rather than a section break on the previous ordinary paragraph.
    pub end_break_empty: bool,
    /// Resolved space-after of the section-break carrier paragraph, deducted
    /// from the following paragraph's space-before by Word at the boundary.
    pub end_break_after: f32,
    /// `sectPr/w:pgNumType/@w:start`: explicit starting page number for this section.
    pub pg_num_start: Option<i32>,
    /// `sectPr/w:pgNumType/@w:fmt`: format of this section's `PAGE` numbers (not inherited across sections).
    pub pg_num_fmt: PageNumFmt,
    /// `sectPr/w:endnotePr` numbering properties of this section.
    pub endnote_pr: EndnoteSecPr,
}

/// VML text watermark (`v:shape` with `v:textpath`) anchored in a header or footer part.
#[derive(Debug, Clone, Default)]
pub struct TextWatermark {
    pub text: String,
    pub font: Option<String>,
    pub color: u32,
    pub alpha: f32,
    pub width: f32,
    pub height: f32,
    /// VML `rotation` in degrees clockwise.
    pub rotation: f32,
    /// Anchor box follows the page instead of the margin box.
    pub page_x: bool,
    pub page_y: bool,
    /// `v:textpath/@fitpath` or `@trim`: glyph ink fills the shape box in both dimensions.
    pub fit_path: bool,
    pub bold: bool,
    pub italic: bool,
}

/// Reference box of a floating header/footer shape (`wp:positionH|V/@relativeFrom`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AnchorFrom {
    #[default]
    Margin,
    Page,
    Column,
    Paragraph,
    Line,
    Character,
    LeftMargin,
    RightMargin,
    TopMargin,
    BottomMargin,
    InsideMargin,
    OutsideMargin,
    Other,
}

/// Alignment form of `wp:positionH|V` (`wp:align`); `None` means an explicit offset.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnchorAlign {
    Left,
    Center,
    Right,
    Top,
    Bottom,
    Inside,
    Outside,
}

/// Solid fill or stroke colour with opacity (`a:srgbClr` / theme `a:schemeClr` + `a:alpha`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShapeColor {
    pub rgb: u32,
    pub alpha: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HeaderShapeKind {
    #[default]
    Rect,
    Ellipse,
    RoundRect,
    Triangle,
    RightArrow,
    Star5,
    Line,
    Picture,
    TextBox,
    Other,
}

/// DrawingML connector endpoint ornaments. Size values are multiples of line width.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LineEndKind {
    #[default]
    None,
    Triangle,
    Stealth,
    Diamond,
    Oval,
    Arrow,
    Unknown,
}

#[derive(Debug, Clone, Copy)]
pub struct LineEnd {
    pub kind: LineEndKind,
    pub width: f32,
    pub length: f32,
}
impl Default for LineEnd {
    fn default() -> Self {
        Self {
            kind: LineEndKind::None,
            width: 3.,
            length: 3.,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WrapSide {
    Both,
    Left,
    Right,
    Largest,
}
#[derive(Debug, Clone, Copy)]
pub struct SquareWrap {
    pub distance: [f32; 4],
    pub side: WrapSide,
}

/// Floating drawing anchored in a header or footer part (`wp:anchor`): picture, rectangle,
/// straight connector, or text box. Coordinates are relative to a page/margin/header/footer box.
#[derive(Debug, Clone, Default)]
pub struct HeaderShape {
    pub kind: HeaderShapeKind,
    pub from_h: AnchorFrom,
    pub from_v: AnchorFrom,
    /// Zero-based index of the containing top-level header/footer paragraph.
    pub anchor_para: usize,
    /// `wp:posOffset` in pt when `align_h` / `align_v` is absent.
    pub off_h: f32,
    pub off_v: f32,
    pub align_h: Option<AnchorAlign>,
    pub align_v: Option<AnchorAlign>,
    /// Shape width and height in pt (`wp:extent`).
    pub w: f32,
    pub h: f32,
    /// `wp:effectExtent` l/t/r/b in pt; alignment centres use the visual extent including effects.
    pub effect: [f32; 4],
    /// `a:xfrm/@rot` clockwise degrees.
    pub rotation: f32,
    pub flip_h: bool,
    pub flip_v: bool,
    /// `behindDoc="1"`: draw below body text.
    pub behind: bool,
    /// DrawingML anchor stacking order. Higher values paint later within the same plane.
    pub z_order: u32,
    /// Top/bottom text exclusion clearance in points (anchor distT/distB).
    pub wrap_top_bottom: Option<[f32; 2]>,
    /// Left/top/right/bottom anchor clearance for rectangular text exclusion.
    pub wrap_square: Option<SquareWrap>,
    pub fill: Option<ShapeColor>,
    pub stroke: Option<ShapeColor>,
    pub stroke_w: f32,
    pub head_end: LineEnd,
    pub tail_end: LineEnd,
    /// Resolved media index for `Picture` shapes.
    pub image: Option<usize>,
    /// Explicit rounded-corner radius in pt; zero selects the format default.
    pub round_radius: f32,
    /// `a:srcRect` crop fractions l/t/r/b of the source image (0..1).
    pub crop: [f32; 4],
    /// Text box paragraphs parsed from `w:txbxContent`.
    pub text: Vec<Block>,
    /// Text box insets l/t/r/b in pt.
    pub insets: [f32; 4],
    /// Text box vertical anchor: 0 top, 1 center, 2 bottom.
    pub vert_anchor: u8,
}

#[derive(Debug, Clone)]
pub struct NativeInline {
    pub shapes: std::ops::Range<usize>,
    pub extent: (f32, f32),
    pub effect: [f32; 4],
}

// Like the page field controls, these are internal placeholders excluded from XML 1.0.
pub(crate) const FOOTNOTE_RULE: char = '\u{5}';
pub(crate) const CONTINUATION_RULE: char = '\u{6}';

#[derive(Debug, Clone, Default)]
pub(crate) struct FootnoteSeparator {
    /// Empty for a standard rule handled by the calibrated layout path.
    pub blocks: Vec<Block>,
    pub shapes: Vec<HeaderShape>,
    /// Resolve page fields after pagination, including those inside table cells.
    pub dynamic: bool,
    /// Count unsupported content once, and only when this story is printed.
    pub partial: bool,
}

impl FootnoteSeparator {
    pub fn stories(&self) -> impl Iterator<Item = &Vec<Block>> {
        std::iter::once(&self.blocks).chain(self.shapes.iter().map(|s| &s.text))
    }
}

#[derive(Debug, Clone, Default)]
pub struct Doc {
    pub(crate) native_math: usize,
    /// Fields/inline controls whose stored result or spacing is only partial.
    pub(crate) unmodelled_inline_items: usize,
    pub(crate) body_page_field_count: usize,
    pub blocks: Vec<Block>,
    pub page: PageSetup,
    /// Resolved header and footer parts.
    pub headers: Vec<Box<Doc>>,
    pub footers: Vec<Box<Doc>>,
    /// Text watermarks anchored in this header/footer part (empty for the body).
    pub watermarks: Vec<TextWatermark>,
    /// Shapes in the body or header/footer part. Body IDs attach to paragraph markers.
    pub shapes: Vec<HeaderShape>,
    /// Synthetic media ID -> body shape indices occupying one native inline slot.
    pub inline_shapes: HashMap<usize, NativeInline>,
    /// Per-section page geometry and header/footer references; at least one section.
    pub sections: Vec<Section>,
    /// `w:evenAndOddHeaders` from `settings.xml`: even pages take the even header and footer.
    pub even_odd: bool,
    /// Images dropped while parsing: missing/unsupported media, invalid size, or unsupported floating cell drawings.
    pub dropped_images: usize,
    /// `w:defaultTabStop` from `settings.xml`, in pt.
    pub default_tab: f32,
    /// `w:compatSetting` `compatibilityMode` from `settings.xml`; defaults to 14 when absent.
    pub compat_mode: u32,
    /// Footnote blocks by printed number, starting at 1; taken from `word/footnotes.xml`.
    pub footnotes: HashMap<u32, Vec<Block>>,
    /// Ordinary and continuation separators, indexed by whether a note carried over.
    pub(crate) footnote_separators: [FootnoteSeparator; 2],
    /// Footnote configuration not covered by equal-width newspaper-column flow.
    pub footnote_layout_unmodelled: bool,
    /// Footnote ids in order of first reference; index plus one is the printed number.
    pub note_order: Vec<u32>,
    /// Font size of the Normal style, in pt, which sizes the separator line and its slot.
    pub note_sep_size: f32,
    /// Space-after of the separator footnote paragraph (default paragraph style), in pt.
    pub note_sep_after: f32,
    /// Line spacing rule of the separator footnote paragraph (default paragraph style).
    pub note_sep_rule: LineRule,
    /// Latin font name of the separator footnote paragraph (default paragraph style).
    pub note_sep_font: Option<String>,
    /// Endnote ids in order of first reference in the body.
    pub endnote_order: Vec<u32>,
    /// Printed mark of each referenced endnote id, formatted per its section's numbering.
    pub endnote_marks: HashMap<u32, String>,
    /// Referenced endnote ids per section, in order of first reference within that section.
    pub endnote_sec_ids: Vec<Vec<u32>>,
    /// True when `settings.xml` `w:endnotePr/w:pos` is `sectEnd` (place notes at each section end).
    pub endnote_pos_sect: bool,
    /// Endnote text blocks keyed by `w:id` from `word/endnotes.xml` (referenced ids only).
    pub endnotes: HashMap<u32, Vec<Block>>,
    /// Separator paragraphs preceding an endnote run when non-empty.
    pub endnote_sep: Vec<Block>,
    /// Continuation separator paragraphs placed at the top of continuation pages.
    pub endnote_cont_sep: Vec<Block>,
    /// True when `word/endnotes.xml` continuationSeparator contains a `w:continuationSeparator` mark.
    pub endnote_cont_has_mark: bool,
}

impl Doc {
    pub fn paragraphs(&self) -> impl Iterator<Item = &Paragraph> {
        self.blocks.iter().filter_map(|b| match b {
            Block::Para(p) => Some(p),
            _ => None,
        })
    }
    pub fn tables(&self) -> impl Iterator<Item = &Table> {
        self.blocks.iter().filter_map(|b| match b {
            Block::Table(t) => Some(t),
            _ => None,
        })
    }
}
