use std::collections::HashMap;

use quick_xml::events::{BytesStart, Event};

use crate::model::{
    Align, Border, BorderKind, BorderStroke, Format, Highlight, LineRule, ParaFormat,
    ParagraphBorders, ParagraphEdge, ParagraphShade, Table, VAlign, Vert,
};
use crate::theme::Theme;
use crate::xml::{attr, attr_bool, parse_color, reader};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StyleKind {
    Paragraph,
    Character,
    Other,
}

/// Conditional formatting inside `w:tblStylePr`; `fmt` cascades by layer and `shade` is paint-only.
#[derive(Debug, Clone, Default)]
pub struct CondProps {
    pub fmt: Format,
    pub shade: Option<u32>,
    /// Paragraph shading declared by this region, independent of tcPr and rPr.
    pub paragraph_shade: Option<ParagraphShade>,
    pub cell: CellStyleProps,
}

/// Cell properties from a style, distinct from direct cell properties.
#[derive(Debug, Clone, Default)]
pub struct CellStyleProps {
    pub(crate) margins: [Option<f32>; 4],
    pub(crate) valign: Option<VAlign>,
    pub(crate) shade: Option<ParagraphShade>,
    pub(crate) borders: [Option<BorderStroke>; 6],
}
impl CellStyleProps {
    pub(crate) fn is_empty(&self) -> bool {
        self.margins.iter().all(Option::is_none)
            && self.valign.is_none()
            && self.shade.is_none()
            && self.borders.iter().all(Option::is_none)
    }
    pub(crate) fn overlay_row(&mut self, other: &Self) {
        for (a, b) in self.margins.iter_mut().zip(other.margins) {
            if b.is_some() {
                *a = b;
            }
        }
        if other.valign.is_some() {
            self.valign = other.valign;
        }
    }
    fn overlay(&mut self, other: &Self) {
        self.overlay_row(other);
        if other.shade.is_some() {
            self.shade = other.shade;
        }
        for (a, b) in self.borders.iter_mut().zip(other.borders) {
            if b.is_some() {
                *a = b;
            }
        }
    }
    fn margin(&mut self, name: &[u8], e: &BytesStart<'_>) {
        let i = match name {
            b"top" => 0,
            b"left" | b"start" => 1,
            b"bottom" => 2,
            b"right" | b"end" => 3,
            _ => return,
        };
        let v = if attr(e, b"type").as_deref() == Some("nil") {
            Some(0.)
        } else {
            attr(e, b"w")
                .and_then(|x| x.parse::<f32>().ok())
                .filter(|x| x.is_finite())
                .map(|x| (x / 20.).max(0.))
        };
        if v.is_some() {
            self.margins[i] = v;
        }
    }
    fn border(&mut self, name: &[u8], e: &BytesStart<'_>, theme: &Theme) {
        let i = match name {
            b"top" => 0,
            b"left" | b"start" => 1,
            b"bottom" => 2,
            b"right" | b"end" => 3,
            b"insideH" => 4,
            b"insideV" => 5,
            _ => return,
        };
        self.borders[i] = Some(table_border_stroke(e, theme));
    }
    fn property(&mut self, name: &[u8], e: &BytesStart<'_>, theme: &Theme) {
        match name {
            b"vAlign" => {
                self.valign = Some(match attr(e, b"val").as_deref() {
                    Some("center") => VAlign::Center,
                    Some("bottom") => VAlign::Bottom,
                    _ => VAlign::Top,
                })
            }
            b"shd" => {
                // In a table style Word treats nil as a reset of the parent
                // style's shading. Direct cell nil leaves the style in force.
                self.shade = Some(parse_cell_shade(e, theme).unwrap_or(ParagraphShade::Clear));
            }
            _ => {}
        }
    }
}

/// Legacy producers sometimes omit the pattern on a cell with an explicit fill.
pub(crate) fn parse_cell_shade(e: &BytesStart<'_>, theme: &Theme) -> Option<ParagraphShade> {
    if attr(e, b"val").is_none() {
        return Some(clear_shade(e, theme));
    }
    parse_shade(e, theme)
}

/// Declared table properties; unset values inherit and explicit zero/auto wins.
#[derive(Debug, Clone, Default)]
pub struct TableProps {
    cell_spacing: Option<f32>,
    width: Option<(Option<f32>, Option<f32>)>,
    indent: Option<f32>,
    jc: Option<String>,
    fixed: Option<bool>,
    pad_l: Option<f32>,
    pad_r: Option<f32>,
    pad_top: Option<f32>,
    pad_bottom: Option<f32>,
    row_band: Option<u8>,
    col_band: Option<u8>,
    // Top, left, bottom, right, insideH, insideV. Keep edges distinct while
    // cascading so a direct nil removes the corresponding inherited edge.
    borders: [Option<BorderStroke>; 6],
    named_style: bool,
}

pub(crate) fn table_cell_spacing(e: &BytesStart<'_>) -> Option<f32> {
    // Word treats percentage and auto as an explicit zero.
    if matches!(attr(e, b"type").as_deref(), Some("pct" | "auto" | "nil")) {
        return Some(0.0);
    }
    attr(e, b"w")
        .and_then(|v| v.parse::<f32>().ok())
        .filter(|v| v.is_finite())
        .map(|v| (v / 20.0).clamp(0.0, 1584.0))
}

impl TableProps {
    pub(crate) fn property(&mut self, name: &[u8], e: &BytesStart<'_>) {
        let twips = || {
            attr(e, b"w")
                .and_then(|x| x.parse::<f32>().ok())
                .filter(|v| v.is_finite())
                .map(|v| v / 20.0)
        };
        match name {
            b"tblW" => match attr(e, b"type").as_deref() {
                Some("pct") => {
                    if let Some(p) = attr(e, b"w")
                        .and_then(|v| v.parse::<f32>().ok())
                        .filter(|v| v.is_finite() && *v > 0.0)
                    {
                        self.width = Some((None, Some(p / 5000.0)));
                    }
                }
                Some("auto" | "nil") => self.width = Some((None, None)),
                _ => {
                    if let Some(w) = twips().filter(|w| *w > 0.0) {
                        self.width = Some((Some(w), None));
                    }
                }
            },
            b"tblInd" if attr(e, b"type").as_deref() != Some("pct") => {
                if let Some(v) = twips() {
                    self.indent = Some(v);
                }
            }
            b"jc" => {
                if let Some(v) = attr(e, b"val") {
                    self.jc = Some(v);
                }
            }
            b"tblLayout" => self.fixed = Some(attr(e, b"type").as_deref() == Some("fixed")),
            b"tblCellSpacing" => self.cell_spacing = table_cell_spacing(e),
            b"tblStyleRowBandSize" | b"tblStyleColBandSize" => {
                if let Some(v) = attr(e, b"val")
                    .and_then(|x| x.parse::<i32>().ok())
                    .map(|x| x.clamp(0, 3) as u8)
                {
                    if name == b"tblStyleRowBandSize" {
                        self.row_band = Some(v)
                    } else {
                        self.col_band = Some(v)
                    }
                }
            }
            _ => {}
        }
    }

    pub(crate) fn margin(&mut self, name: &[u8], e: &BytesStart<'_>) {
        if let Some(v) = attr(e, b"w")
            .and_then(|x| x.parse::<f32>().ok())
            .filter(|v| v.is_finite())
        {
            let v = (v / 20.0).max(0.0);
            match name {
                b"left" | b"start" => self.pad_l = Some(v),
                b"right" | b"end" => self.pad_r = Some(v),
                b"top" => self.pad_top = Some(v),
                b"bottom" => self.pad_bottom = Some(v),
                _ => {}
            }
        }
    }

    pub(crate) fn border(&mut self, name: &[u8], stroke: BorderStroke) {
        let i = match name {
            b"top" => 0,
            b"left" | b"start" => 1,
            b"bottom" => 2,
            b"right" | b"end" => 3,
            b"insideH" => 4,
            b"insideV" => 5,
            _ => return,
        };
        self.borders[i] = Some(stroke);
    }

    pub(crate) fn overlay(&mut self, other: &Self) {
        macro_rules! inherit {
            ($($field:ident),+) => { $(if other.$field.is_some() { self.$field = other.$field.clone(); })+ };
        }
        inherit!(
            width,
            indent,
            jc,
            fixed,
            pad_l,
            pad_r,
            pad_top,
            pad_bottom,
            row_band,
            col_band,
            cell_spacing
        );
        for (a, b) in self.borders.iter_mut().zip(other.borders) {
            if b.is_some() {
                *a = b;
            }
        }
    }

    pub(crate) fn bands(&self) -> (usize, usize) {
        // Word [MS-OI29500] 17.7.6.5/.7 uses zero when no size is declared.
        (
            self.row_band.unwrap_or(0) as usize,
            self.col_band.unwrap_or(0) as usize,
        )
    }
    pub(crate) fn apply(self, table: &mut Table) {
        if let Some((width, pct)) = self.width {
            table.width = width;
            table.pct = pct;
        }
        table.cell_spacing = self.cell_spacing;
        table.indent = self.indent;
        table.jc = self.jc;
        if let Some(v) = self.fixed {
            table.fixed_layout = v;
        }
        // Word's explicit custom table styles with no margin declarations
        // start at zero, whereas its implicit unnamed fallback is 0.5 pt.
        let default_pad = if self.named_style { 0.0 } else { 0.5 };
        table.cell_pad_l = self.pad_l.unwrap_or(default_pad);
        table.cell_pad_r = self.pad_r.unwrap_or(default_pad);
        table.cell_pad_top = self.pad_top;
        table.cell_pad_bottom = self.pad_bottom;
        if let (Some(t), Some(b)) = (self.pad_top, self.pad_bottom) {
            if t == b {
                table.cell_pad_tb = t;
            }
        }
        let widths = self
            .borders
            .map(|w| w.map(BorderStroke::effective_width).unwrap_or(0.0));
        table.border_strokes = self.borders.map(|s| s.filter(|s| s.needs_paint()));
        let max_width = |edges: &[f32]| edges.iter().copied().fold(0.0, f32::max);
        table.border = Border {
            outer: max_width(&widths[..4]),
            inner: max_width(&widths[4..]),
            inner_h_explicit: self.borders[4].is_some(),
        };
        table.border_edges = Some(widths);
    }
}

/// Resolve the foreground or background through the Word theme aliases.
/// A real theme color supersedes cached RGB. A tint or shade cannot select
/// a theme color by itself.
fn word_theme_color(e: &BytesStart<'_>, theme: &Theme, fill: bool) -> Option<u32> {
    let (color, tint, shade): (&[u8], &[u8], &[u8]) = if fill {
        (b"themeFill", b"themeFillTint", b"themeFillShade")
    } else {
        (b"themeColor", b"themeTint", b"themeShade")
    };
    let key = attr(e, color)?;
    let rgb = theme.scheme_color(match key.as_str() {
        "dark1" | "text1" => "dk1",
        "light1" | "background1" => "lt1",
        "dark2" | "text2" => "dk2",
        "light2" | "background2" => "lt2",
        "hyperlink" => "hlink",
        "followedHyperlink" => "folHlink",
        x => x,
    })?;
    let modifier = |k| attr(e, k).and_then(|s| u8::from_str_radix(&s, 16).ok());
    let (tint, shade) = (modifier(tint), modifier(shade));
    if tint.is_none() && shade.is_none() {
        return Some(rgb);
    }
    let (h, s, mut l) = crate::doc::rgb_to_hsl(rgb);
    if let Some(t) = tint {
        l = 1.0 - (1.0 - l) * (t as f32 / 255.0);
    }
    if let Some(t) = shade {
        l *= t as f32 / 255.0;
    }
    Some(crate::doc::pack_rgb_channels(crate::doc::hsl_to_rgb(
        h, s, l,
    )))
}

fn border_color(e: &BytesStart<'_>, theme: &Theme) -> u32 {
    word_theme_color(e, theme, false)
        .or_else(|| attr(e, b"color").and_then(|s| parse_color(&s)))
        .unwrap_or(0)
}

pub(crate) fn table_border_stroke(e: &BytesStart<'_>, theme: &Theme) -> BorderStroke {
    use BorderKind::*;
    let val = attr(e, b"val");
    let kind = match val.as_deref() {
        None | Some("nil" | "none" | "single") => Solid,
        Some("thick") => Thick,
        Some("dashed") => Dashed,
        Some("dotted") => Dotted,
        Some("dotDash") => DotDash,
        Some("dotDotDash") => DotDotDash,
        Some("dashSmallGap") => DashSmallGap,
        Some("double") => Double,
        Some("triple") => Triple,
        Some("thinThickSmallGap") => ThinThickSmall,
        Some("thickThinSmallGap") => ThickThinSmall,
        Some("thinThickThinSmallGap") => ThinThickThinSmall,
        Some("thinThickMediumGap") => ThinThickMedium,
        Some("thickThinMediumGap") => ThickThinMedium,
        Some("thinThickThinMediumGap") => ThinThickThinMedium,
        Some("thinThickLargeGap") => ThinThickLarge,
        Some("thickThinLargeGap") => ThickThinLarge,
        Some("thinThickThinLargeGap") => ThinThickThinLarge,
        Some("wave") => Wave,
        Some("doubleWave") => DoubleWave,
        Some("dashDotStroked") => DashDotStroked,
        _ => Unsupported,
    };
    let width = if matches!(val.as_deref(), Some("none" | "nil")) {
        0.0
    } else {
        attr(e, b"sz")
            .and_then(|v| v.parse::<f32>().ok())
            .filter(|v| v.is_finite())
            .map(|v| (v / 8.0).clamp(0.0, 96.0))
            .unwrap_or(0.5)
    };
    BorderStroke {
        kind,
        width,
        color: border_color(e, theme),
    }
}

#[derive(Debug, Clone, Default)]
pub struct StyleDef {
    pub name: Option<String>,
    pub based_on: Option<String>,
    pub fmt: Format,
    pub para: ParaFormat,
    pub kind: Option<StyleKind>,
    pub conds: HashMap<String, CondProps>,
    pub table: TableProps,
    pub cell: CellStyleProps,
}

#[derive(Debug, Clone, Default)]
pub struct StyleTable {
    pub defaults: Format,
    pub para_defaults: ParaFormat,
    pub defs: HashMap<String, StyleDef>,
    /// Style with `type="paragraph" default="1"`: what a paragraph without `pStyle` gets.
    pub default_para: Option<String>,
    /// Style with `type="character" default="1"`.
    pub default_char: Option<String>,
    /// Style with `type="table" default="1"`.
    pub default_table: Option<String>,
    /// Whether `docDefaults` declares a `pPrDefault` block.
    pub has_ppr_default: bool,
    /// Whether `docDefaults` declares an `rPrDefault` block.
    pub has_rpr_default: bool,
}

impl StyleTable {
    /// Fold along the `basedOn` chain from root to leaf, starting at `docDefaults`.
    pub fn resolve(&self, id: &str) -> Format {
        let mut chain = Vec::new();
        let mut cur = Some(id.to_string());
        let mut depth = 0;
        while let Some(c) = cur {
            if depth > 12 {
                break;
            }
            match self.defs.get(&c) {
                Some(d) => {
                    chain.push(d.fmt.clone());
                    cur = d.based_on.clone();
                }
                None => break,
            }
            depth += 1;
        }
        let mut out = self.defaults.clone();
        for f in chain.into_iter().rev() {
            out.overlay(&f);
        }
        out
    }

    /// Paragraph properties along the `basedOn` chain, starting at `docDefaults`.
    pub fn resolve_para(&self, id: &str) -> ParaFormat {
        let mut chain = Vec::new();
        let mut cur = Some(id.to_string());
        let mut depth = 0;
        while let Some(c) = cur {
            if depth > 12 {
                break;
            }
            match self.defs.get(&c) {
                Some(d) => {
                    chain.push(d.para.clone());
                    cur = d.based_on.clone();
                }
                None => break,
            }
            depth += 1;
        }
        let mut out = self.para_defaults.clone();
        for f in chain.into_iter().rev() {
            out.overlay(&f);
        }
        out
    }

    /// Fill spacing and font-size defaults that Word supplies when `docDefaults` omits them.
    pub fn apply_word_builtin_defaults(&mut self, theme: &Theme) {
        if self.para_defaults.before.is_none() {
            self.para_defaults.before = Some(0.0);
        }
        if self.has_ppr_default {
            if self.para_defaults.after.is_none() {
                self.para_defaults.after = Some(0.0);
            }
            if self.para_defaults.line_rule.is_none() {
                self.para_defaults.line_rule = Some(LineRule::Multiple(1.0));
            }
        } else {
            if self.para_defaults.after.is_none() {
                self.para_defaults.after = Some(8.0);
            }
            if self.para_defaults.line_rule.is_none() {
                self.para_defaults.line_rule = Some(LineRule::Multiple(278.0 / 240.0));
            }
        }
        if self.defaults.size_hp.is_none() {
            self.defaults.size_hp = Some(if self.has_rpr_default { 20 } else { 22 });
        }
        if self.defaults.font_ascii.is_none() {
            self.defaults.font_ascii = Some(if self.has_rpr_default {
                "Times New Roman".to_string()
            } else if !theme.minor.latin.is_empty() {
                theme.minor.latin.clone()
            } else {
                "等线".to_string()
            });
        }
        if self.defaults.font_ea.is_none() {
            self.defaults.font_ea = theme
                .east_asian_for("minorEastAsia")
                .filter(|s| !s.is_empty())
                .or_else(|| (!theme.minor.hans.is_empty()).then(|| theme.minor.hans.clone()))
                .or_else(|| (!theme.minor.ea.is_empty()).then(|| theme.minor.ea.clone()))
                .or_else(|| Some("等线".to_string()));
        }
    }

    pub fn kind_of(&self, id: &str) -> Option<StyleKind> {
        self.defs.get(id).and_then(|d| d.kind)
    }

    /// Fold `id`'s `basedOn` chain over `base` instead of over `docDefaults`, so a character
    /// style changes only what it declares and keeps the paragraph's own formatting.
    pub fn resolve_over(&self, id: &str, base: &Format) -> Format {
        let mut chain = Vec::new();
        let mut cur = Some(id.to_string());
        let mut depth = 0;
        while let Some(c) = cur {
            if depth > 12 {
                break;
            }
            match self.defs.get(&c) {
                Some(d) => {
                    chain.push(d.fmt.clone());
                    cur = d.based_on.clone();
                }
                None => break,
            }
            depth += 1;
        }
        let mut out = base.clone();
        for f in chain.into_iter().rev() {
            out.overlay(&f);
        }
        out
    }

    /// Word paints TOC entries in the TOC paragraph style, ignoring Hyperlink rStyle ink and underline.
    pub fn suppress_hyperlink_rstyle(&self, para_style: Option<&str>, char_style: &str) -> bool {
        let name_of = |id: &str| self.defs.get(id).and_then(|d| d.name.as_deref());
        let toc = para_style
            .and_then(name_of)
            .map(str::to_ascii_lowercase)
            .is_some_and(|n| {
                n.strip_prefix("toc ")
                    .is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
            });
        let link = name_of(char_style).is_some_and(|n| n.eq_ignore_ascii_case("Hyperlink"))
            || (name_of(char_style).is_none() && char_style.eq_ignore_ascii_case("Hyperlink"));
        toc && link
    }

    /// Character format for a run that names no `rStyle` and inherits no paragraph style.
    pub fn base_format(&self) -> Format {
        match &self.default_para {
            Some(id) => self.resolve(id),
            None => self.defaults.clone(),
        }
    }

    /// Paragraph format for a paragraph that names no `pStyle`.
    pub fn base_para(&self) -> ParaFormat {
        match &self.default_para {
            Some(id) => self.resolve_para(id),
            None => self.para_defaults.clone(),
        }
    }

    /// Paragraph properties declared by `id`'s `basedOn` chain alone, excluding `docDefaults`.
    pub fn style_only_para(&self, id: &str) -> ParaFormat {
        let mut chain = Vec::new();
        let mut cur = Some(id.to_string());
        let mut depth = 0;
        while let Some(c) = cur {
            if depth > 12 {
                break;
            }
            match self.defs.get(&c) {
                Some(d) => {
                    chain.push(d.para.clone());
                    cur = d.based_on.clone();
                }
                None => break,
            }
            depth += 1;
        }
        let mut out = ParaFormat::default();
        for f in chain.into_iter().rev() {
            out.overlay(&f);
        }
        out
    }

    /// Table geometry is inherited root-to-leaf, separately from paragraph/run styles.
    pub(crate) fn resolve_table(&self, id: Option<&str>) -> TableProps {
        let mut chain = Vec::new();
        let mut cur = id
            .filter(|c| self.defs.contains_key(*c))
            .or(self.default_table.as_deref());
        while let Some(c) = cur {
            if chain.len() >= 13 {
                break;
            }
            let Some(d) = self.defs.get(c) else {
                break;
            };
            chain.push(&d.table);
            cur = d.based_on.as_deref();
        }
        let mut out = TableProps {
            named_style: !chain.is_empty(),
            ..TableProps::default()
        };
        for p in chain.into_iter().rev() {
            // A nonempty style tblBorders replaces the inherited group (Word
            // omits unspecified sides); empty groups inherit and direct formatting merges sides.
            if p.borders.iter().any(Option::is_some) {
                out.borders = [None; 6];
            }
            out.overlay(p);
        }
        out
    }

    pub(crate) fn resolve_cell_style(&self, id: &str) -> CellStyleProps {
        let mut chain = Vec::new();
        let mut cur = Some(id);
        while let Some(c) = cur {
            if chain.len() >= 13 {
                break;
            }
            let Some(d) = self.defs.get(c) else {
                break;
            };
            chain.push(&d.cell);
            cur = d.based_on.as_deref();
        }
        let mut result = CellStyleProps::default();
        for p in chain.into_iter().rev() {
            result.overlay(p);
        }
        result
    }

    /// Table conditional styles along `basedOn` from root to leaf; child properties win within each region.
    pub fn resolve_conds(&self, id: &str) -> HashMap<String, CondProps> {
        let mut chain = Vec::new();
        let mut cur = Some(id.to_string());
        let mut depth = 0;
        while let Some(c) = cur {
            if depth > 12 {
                break;
            }
            match self.defs.get(&c) {
                Some(d) => {
                    chain.push(&d.conds);
                    cur = d.based_on.clone();
                }
                None => break,
            }
            depth += 1;
        }
        let mut out: HashMap<String, CondProps> = HashMap::new();
        for m in chain.into_iter().rev() {
            for (k, v) in m {
                let e = out.entry(k.clone()).or_default();
                e.fmt.overlay(&v.fmt);
                e.paragraph_shade = v.paragraph_shade.or(e.paragraph_shade);
                // Word replaces the inherited conditional tcPr group if a child
                // supplies a nonempty cell-property group. Empty/rPr-only children
                // retain the inherited cell declarations.
                if !v.cell.is_empty() {
                    e.cell = v.cell.clone();
                    e.shade = v.shade;
                } else if v.shade.is_some() {
                    e.shade = v.shade;
                }
            }
        }
        out
    }
}

struct Ctx {
    in_pbdr: bool,
    theme: Theme,
    in_defaults: bool,
    /// Sits in `docDefaults/pPrDefault` or inside a style `pPr`.
    in_ppr: bool,
    in_numpr: bool,
    cur: Option<(String, StyleDef)>,
    /// Active `tblStylePr` region type while collecting its conditional properties.
    cur_cond: Option<(String, CondProps)>,
    in_rpr: bool,
    tbl_pr: bool,
    tbl_mar: bool,
    tbl_borders: bool,
    tc_pr: bool,
    tc_mar: bool,
    tc_borders: bool,
    depth: usize,
}

/// Pattern colors are independent. An absent or automatic color uses the
/// default ink (black) or paper (white). Invalid colors remain diagnosable.
fn pattern_color(e: &BytesStart<'_>, theme: &Theme, fill: bool) -> Option<u32> {
    let (key, theme_key, auto): (&[u8], &[u8], u32) = if fill {
        (b"fill", b"themeFill", 0xffffff)
    } else {
        (b"color", b"themeColor", 0)
    };
    // In Word, explicit theme "none" selects the automatic channel instead
    // of the cached RGB. An omitted theme attribute still uses that RGB.
    let themed = attr(e, theme_key);
    if themed.as_deref() == Some("none") {
        return Some(auto);
    }
    if let Some(rgb) = word_theme_color(e, theme, fill) {
        return Some(rgb);
    }
    match attr(e, key).as_deref() {
        Some("auto") | None => themed.is_none().then_some(auto),
        Some(rgb) => parse_color(rgb),
    }
}

/// ST_Shd names four half-percent boundaries by truncation. Word rounds
/// the signed change from the background independently on each channel.
fn percentage_shade(value: &str, fg: u32, bg: u32) -> Option<u32> {
    let per_mille = match value.strip_prefix("pct")? {
        "12" => 125,
        "37" => 375,
        "62" => 625,
        "87" => 875,
        p => {
            let n = p.parse::<i32>().ok()?;
            if !(5..=95).contains(&n) || n % 5 != 0 || p.starts_with(['0', '+']) {
                return None;
            }
            n * 10
        }
    };
    let channel = |shift: u32| {
        let base = ((bg >> shift) & 255) as i32;
        let delta = ((fg >> shift) & 255) as i32 - base;
        let change = (delta.abs() * per_mille + 500) / 1000;
        ((base + delta.signum() * change) as u32) << shift
    };
    Some(channel(16) | channel(8) | channel(0))
}

fn resolve_pattern(value: &str, fg: u32, bg: u32) -> Option<ParagraphShade> {
    use crate::model::{Hatch::*, ShadingPattern};
    if let Some(rgb) = percentage_shade(value, fg, bg) {
        return Some(ParagraphShade::Solid(rgb));
    }
    let hatch = match value {
        "horzStripe" => HorzStripe,
        "vertStripe" => VertStripe,
        "reverseDiagStripe" => ReverseDiagStripe,
        "diagStripe" => DiagStripe,
        "horzCross" => HorzCross,
        "diagCross" => DiagCross,
        "thinHorzStripe" => ThinHorzStripe,
        "thinVertStripe" => ThinVertStripe,
        "thinReverseDiagStripe" => ThinReverseDiagStripe,
        "thinDiagStripe" => ThinDiagStripe,
        "thinHorzCross" => ThinHorzCross,
        "thinDiagCross" => ThinDiagCross,
        _ => return None,
    };
    let rgb = |c: u32| [(c >> 16) as u8, (c >> 8) as u8, c as u8];
    Some(ParagraphShade::Pattern(ShadingPattern {
        hatch,
        foreground: rgb(fg),
        background: rgb(bg),
    }))
}

/// A clear pattern shows only the fill. A solid pattern shows only the foreground.
pub(crate) fn parse_shade(e: &BytesStart<'_>, theme: &Theme) -> Option<ParagraphShade> {
    use ParagraphShade::{Solid, Unsupported};
    let shade = match attr(e, b"val").as_deref() {
        Some("clear") => Some(clear_shade(e, theme)),
        Some("nil") => return None,
        Some("solid") => pattern_color(e, theme, false).map(Solid),
        Some(value) => pattern_color(e, theme, false)
            .zip(pattern_color(e, theme, true))
            .and_then(|(fg, bg)| resolve_pattern(value, fg, bg)),
        None => None,
    };
    Some(shade.unwrap_or(Unsupported))
}

fn clear_shade(e: &BytesStart<'_>, theme: &Theme) -> ParagraphShade {
    if let Some(rgb) = word_theme_color(e, theme, true) {
        return ParagraphShade::Solid(rgb);
    }
    match attr(e, b"themeFill").as_deref() {
        Some("none") => {} // Explicit automatic fill overrides cached RGB.
        Some(_) => return ParagraphShade::Unsupported,
        None => {
            if let Some(rgb) = attr(e, b"fill").filter(|v| v != "auto") {
                return parse_color(&rgb)
                    .map(ParagraphShade::Solid)
                    .unwrap_or(ParagraphShade::Unsupported);
            }
        }
    }
    // With an automatic background and an explicitly selected foreground,
    // Word paints opaque white even though clear has no visible pattern.
    // Automatic foreground and background together leave the layer transparent.
    let explicit_foreground = attr(e, b"themeColor").as_deref() != Some("none")
        && (word_theme_color(e, theme, false).is_some()
            || attr(e, b"color").as_deref().and_then(parse_color).is_some());
    if explicit_foreground {
        ParagraphShade::Solid(0xffffff)
    } else {
        ParagraphShade::Clear
    }
}

/// Parse a standalone property with the default theme. Document readers pass the
/// actual theme to the common character, paragraph and cell shading resolver.
pub fn parse_paragraph_shade(e: &BytesStart<'_>) -> Option<ParagraphShade> {
    parse_shade(e, &Theme::default())
}

pub(crate) fn paragraph_border(
    b: &mut ParagraphBorders,
    name: &[u8],
    e: &BytesStart<'_>,
    theme: &Theme,
) {
    let i = match name {
        b"top" => 0,
        b"left" | b"start" => 1,
        b"bottom" => 2,
        b"right" | b"end" => 3,
        b"between" => 4,
        b"bar" => 5,
        _ => return,
    };
    b.edges[i] = Some(ParagraphEdge {
        stroke: table_border_stroke(e, theme),
        space: attr(e, b"space")
            .and_then(|v| v.parse::<f32>().ok())
            .filter(|v| v.is_finite())
            .unwrap_or(0.)
            .clamp(0., 31.),
    });
}

pub fn apply_ppr(pf: &mut ParaFormat, name: &[u8], e: &BytesStart<'_>) {
    apply_ppr_with_theme(pf, name, e, &Theme::default());
}

fn apply_ppr_with_theme(pf: &mut ParaFormat, name: &[u8], e: &BytesStart<'_>, theme: &Theme) {
    match name {
        b"shd" => {
            if let Some(shade) = parse_shade(e, theme) {
                pf.shade = Some(shade);
            }
        }
        b"spacing" => {
            if let Some(v) = attr(e, b"before").and_then(|v| v.parse::<f32>().ok()) {
                pf.before = Some(v / 20.0);
            }
            if let Some(v) = attr(e, b"after").and_then(|v| v.parse::<f32>().ok()) {
                pf.after = Some(v / 20.0);
            }
            if let Some(v) = attr(e, b"line").and_then(|v| v.parse::<f32>().ok()) {
                let pt = v / 20.0;
                pf.line_rule = Some(match attr(e, b"lineRule").as_deref() {
                    Some("exact") => LineRule::Exact(pt),
                    Some("atLeast") => LineRule::AtLeast(pt),
                    _ => LineRule::Multiple(pt / 12.0),
                });
            }
        }
        b"ind" => {
            let chars = |k: &[u8]| attr(e, k).and_then(|v| v.parse::<f32>().ok());
            pf.first_indent = chars(b"firstLineChars")
                .map(|v| v / 100.0 * 10.5)
                .or_else(|| chars(b"firstLine").map(|v| v / 20.0))
                .or_else(|| chars(b"hangingChars").map(|v| -v / 100.0 * 10.5))
                .or_else(|| chars(b"hanging").map(|v| -v / 20.0));
            pf.left_indent = chars(b"leftChars").map(|v| v / 100.0 * 10.5).or_else(|| {
                attr(e, b"left")
                    .and_then(|v| v.parse::<f32>().ok())
                    .map(|v| v / 20.0)
            });
            pf.right_indent = chars(b"rightChars").map(|v| v / 100.0 * 10.5).or_else(|| {
                attr(e, b"right")
                    .and_then(|v| v.parse::<f32>().ok())
                    .map(|v| v / 20.0)
            });
        }
        b"jc" => {
            if let Some(v) = attr(e, b"val").and_then(|v| Align::from_jc(&v)) {
                pf.align = Some(v);
            }
        }
        b"contextualSpacing" => {
            pf.contextual = Some(!matches!(
                attr(e, b"val").as_deref(),
                Some("0") | Some("false")
            ));
        }
        b"widowControl" => {
            pf.widow = Some(!matches!(
                attr(e, b"val").as_deref(),
                Some("0") | Some("false")
            ));
        }
        b"keepNext" => {
            pf.keep_next = Some(!matches!(
                attr(e, b"val").as_deref(),
                Some("0") | Some("false")
            ));
        }
        b"keepLines" => {
            pf.keep_lines = Some(!matches!(
                attr(e, b"val").as_deref(),
                Some("0") | Some("false")
            ));
        }
        b"pageBreakBefore" => {
            pf.page_break_before = Some(!matches!(
                attr(e, b"val").as_deref(),
                Some("0") | Some("false") | Some("off")
            ));
        }
        b"snapToGrid" => {
            pf.snap_to_grid = Some(!matches!(
                attr(e, b"val").as_deref(),
                Some("0") | Some("false")
            ));
        }
        b"overflowPunct" => {
            pf.overflow_punct = Some(!matches!(
                attr(e, b"val").as_deref(),
                Some("0") | Some("false") | Some("off")
            ));
        }
        _ => {}
    }
}

fn on_element(table: &mut StyleTable, ctx: &mut Ctx, name: &[u8], e: &BytesStart<'_>) {
    if name == b"tblStylePr" {
        ctx.cur_cond = attr(e, b"type").map(|ty| (ty, CondProps::default()));
        ctx.in_rpr = false;
        return;
    }
    if let Some((_, cp)) = ctx.cur_cond.as_mut() {
        match name {
            b"pPr" => ctx.in_ppr = true,
            b"rPr" => ctx.in_rpr = true,
            b"shd" if ctx.in_ppr && !ctx.in_rpr => {
                cp.paragraph_shade = parse_shade(e, &ctx.theme).or(cp.paragraph_shade);
            }
            _ if ctx.in_ppr => {}
            _ if ctx.in_rpr => {
                let theme = ctx.theme.clone();
                apply_rpr(&mut cp.fmt, name, e, &theme);
            }
            b"tcPr" => ctx.tc_pr = true,
            b"tcMar" if ctx.tc_pr => ctx.tc_mar = true,
            b"tcBorders" if ctx.tc_pr => ctx.tc_borders = true,
            _ if ctx.tc_mar => cp.cell.margin(name, e),
            _ if ctx.tc_borders => cp.cell.border(name, e, &ctx.theme),
            _ if ctx.tc_pr => {
                cp.cell.property(name, e, &ctx.theme);
                if let Some(shade) = cp.cell.shade {
                    cp.shade = shade.rgb();
                }
            }
            _ => {}
        }
        return;
    }
    if name == b"tcPr" && ctx.cur.is_some() {
        ctx.tc_pr = true;
        return;
    }
    if ctx.tc_pr {
        if let Some((_, d)) = ctx.cur.as_mut() {
            match name {
                b"tcMar" => ctx.tc_mar = true,
                // Word ignores unconditional table-style tcBorders.
                b"tcBorders" => ctx.tc_borders = true,
                _ if ctx.tc_mar => d.cell.margin(name, e),
                _ if ctx.tc_borders => {}
                _ => d.cell.property(name, e, &ctx.theme),
            }
        }
        return;
    }
    // A conditional region has already returned above; only the style's
    // unconditional tblPr contributes to table-wide geometry.
    if name == b"tblPr" && ctx.cur.is_some() {
        ctx.tbl_pr = true;
        return;
    }
    if ctx.tbl_pr {
        if let Some((_, d)) = ctx.cur.as_mut() {
            match name {
                b"tblCellMar" => ctx.tbl_mar = true,
                b"tblBorders" => ctx.tbl_borders = true,
                _ if ctx.tbl_mar => d.table.margin(name, e),
                _ if ctx.tbl_borders => d.table.border(name, table_border_stroke(e, &ctx.theme)),
                _ => d.table.property(name, e),
            }
        }
        return;
    }
    if ctx.in_pbdr {
        let p = match ctx.cur.as_mut() {
            Some((_, d)) => &mut d.para,
            None => &mut table.para_defaults,
        };
        paragraph_border(&mut p.borders, name, e, &ctx.theme);
        return;
    }
    match name {
        b"pBdr" if ctx.in_ppr => ctx.in_pbdr = true,
        b"rPrDefault" => {
            table.has_rpr_default = true;
            ctx.in_defaults = true;
        }
        b"pPrDefault" => {
            table.has_ppr_default = true;
            ctx.in_ppr = true;
        }
        b"pPr" => {
            ctx.in_ppr = true;
            ctx.in_numpr = false;
        }
        b"rPr" => ctx.in_rpr = true,
        // Paragraph-mark shading is neither a paragraph fill nor a run default.
        b"shd" if ctx.in_ppr && ctx.in_rpr => {}
        b"numPr" if ctx.in_ppr => ctx.in_numpr = true,
        b"numId" if ctx.in_numpr => {
            let v = attr(e, b"val").and_then(|s| s.parse::<u32>().ok());
            let tgt = match ctx.cur.as_mut() {
                Some((_, d)) => &mut d.para,
                None => &mut table.para_defaults,
            };
            if v.is_some() {
                tgt.num_id = v;
            }
        }
        b"ilvl" if ctx.in_numpr => {
            let v = attr(e, b"val")
                .and_then(|s| s.parse::<u8>().ok())
                .map(|v| v.min(8));
            let tgt = match ctx.cur.as_mut() {
                Some((_, d)) => &mut d.para,
                None => &mut table.para_defaults,
            };
            if v.is_some() {
                tgt.num_ilvl = v;
            }
        }
        b"style" => {
            let id = attr(e, b"styleId").unwrap_or_default();
            let kind = match attr(e, b"type").as_deref() {
                Some("paragraph") => Some(StyleKind::Paragraph),
                Some("character") => Some(StyleKind::Character),
                _ => Some(StyleKind::Other),
            };
            if matches!(
                attr(e, b"default").as_deref(),
                Some("1") | Some("true") | Some("on")
            ) {
                match kind {
                    Some(StyleKind::Paragraph) => table.default_para = Some(id.clone()),
                    Some(StyleKind::Character) => table.default_char = Some(id.clone()),
                    _ => {
                        if attr(e, b"type").as_deref() == Some("table") {
                            table.default_table = Some(id.clone());
                        }
                    }
                }
            }
            ctx.cur = Some((
                id,
                StyleDef {
                    name: None,
                    based_on: None,
                    fmt: Format::default(),
                    para: ParaFormat::default(),
                    kind,
                    conds: HashMap::new(),
                    table: TableProps::default(),
                    cell: CellStyleProps::default(),
                },
            ));
            ctx.depth += 1;
        }
        b"basedOn" => {
            if let (Some((_, d)), Some(v)) = (ctx.cur.as_mut(), attr(e, b"val")) {
                d.based_on = Some(v);
            }
        }
        b"name" if !ctx.in_ppr && ctx.depth == 1 => {
            if let (Some((_, d)), Some(v)) = (ctx.cur.as_mut(), attr(e, b"val")) {
                d.name = Some(v);
            }
        }
        b"shd" | b"spacing" | b"ind" | b"jc" | b"contextualSpacing" | b"widowControl"
        | b"keepNext" | b"keepLines" | b"snapToGrid" | b"overflowPunct" | b"pageBreakBefore"
            if ctx.in_ppr =>
        {
            let tgt = match ctx.cur.as_mut() {
                Some((_, d)) => &mut d.para,
                None => &mut table.para_defaults,
            };
            apply_ppr_with_theme(tgt, name, e, &ctx.theme);
        }
        _ => {
            let theme = ctx.theme.clone();
            let tgt = match ctx.cur.as_mut() {
                Some((_, d)) => &mut d.fmt,
                None if ctx.in_defaults => &mut table.defaults,
                None => return,
            };
            apply_rpr(tgt, name, e, &theme);
        }
    }
}

pub fn parse_styles(xml: &str, theme: &Theme) -> StyleTable {
    let mut table = StyleTable::default();
    let mut ctx = Ctx {
        theme: theme.clone(),
        in_defaults: false,
        in_ppr: false,
        in_pbdr: false,
        in_numpr: false,
        cur: None,
        cur_cond: None,
        in_rpr: false,
        tbl_pr: false,
        tbl_mar: false,
        tbl_borders: false,
        tc_pr: false,
        tc_mar: false,
        tc_borders: false,
        depth: 0,
    };
    let mut r = reader(xml);
    while let Ok(ev) = r.read_event() {
        // Empty property groups must leave exactly the same parser state as
        // an adjacent start/end pair, including pPr and pPrDefault.
        let name = match &ev {
            Event::Start(e) | Event::Empty(e) => {
                let name = e.local_name().into_inner();
                on_element(&mut table, &mut ctx, name, e);
                if matches!(ev, Event::Start(_)) {
                    continue;
                }
                name
            }
            Event::End(e) => e.local_name().into_inner(),
            Event::Eof => break,
            _ => continue,
        };
        match name {
            b"tblPr" if ctx.cur_cond.is_none() => ctx.tbl_pr = false,
            b"tblCellMar" if ctx.cur_cond.is_none() => ctx.tbl_mar = false,
            b"tblBorders" if ctx.cur_cond.is_none() => ctx.tbl_borders = false,
            b"tcPr" => ctx.tc_pr = false,
            b"tcMar" => ctx.tc_mar = false,
            b"tcBorders" => ctx.tc_borders = false,
            b"rPrDefault" => ctx.in_defaults = false,
            b"pPrDefault" => ctx.in_ppr = false,
            b"tblStylePr" => {
                if let Some((ty, cp)) = ctx.cur_cond.take() {
                    if let Some((_, d)) = ctx.cur.as_mut() {
                        d.conds.insert(ty, cp);
                    }
                }
                ctx.in_rpr = false;
            }
            b"rPr" => ctx.in_rpr = false,
            b"pBdr" => ctx.in_pbdr = false,
            b"pPr" => {
                ctx.in_pbdr = false;
                ctx.in_ppr = false;
                ctx.in_numpr = false;
            }
            b"numPr" => ctx.in_numpr = false,
            b"style" => {
                if ctx.depth > 0 {
                    ctx.depth -= 1;
                }
                if ctx.depth == 0 {
                    if let Some((id, d)) = ctx.cur.take() {
                        if !id.is_empty() {
                            table.defs.insert(id, d);
                        }
                    }
                }
            }
            _ => {}
        }
    }
    table.apply_word_builtin_defaults(theme);
    table
}

pub fn apply_rpr(fmt: &mut Format, name: &[u8], e: &BytesStart<'_>, theme: &Theme) {
    match name {
        b"b" => fmt.bold = attr_bool(e),
        b"i" => fmt.italic = attr_bool(e),
        b"u" => {
            fmt.underline = match attr(e, b"val").as_deref() {
                Some("none") | Some("0") | Some("false") => Some(false),
                Some(_) => Some(true),
                None => Some(true),
            }
        }
        b"strike" => fmt.strike = attr_bool(e),
        b"caps" => fmt.caps = attr_bool(e),
        b"vanish" => fmt.hidden = attr_bool(e),
        b"shd" => {
            if let Some(shade) = parse_shade(e, theme) {
                fmt.shade = Some(shade);
            }
        }
        b"vertAlign" => {
            fmt.vert = match attr(e, b"val").as_deref() {
                Some("superscript") => Some(Vert::Superscript),
                Some("subscript") => Some(Vert::Subscript),
                Some(_) => Some(Vert::Baseline),
                None => None,
            }
        }
        b"position" => {
            fmt.position = attr(e, b"val").and_then(|v| v.parse::<i32>().ok());
        }
        b"kern" => {
            fmt.kern_hp = Some(
                attr(e, b"val")
                    .and_then(|v| v.parse::<u16>().ok())
                    .unwrap_or(0),
            );
        }
        b"sz" => {
            if let Some(v) = attr(e, b"val").and_then(|s| s.parse::<u16>().ok()) {
                fmt.size_hp = Some(v);
            }
        }
        b"highlight" => {
            fmt.highlight = Some(match attr(e, b"val").as_deref() {
                Some("none") => Highlight::Clear,
                Some("black") => Highlight::Rgb(0x000000),
                Some("blue") => Highlight::Rgb(0x0000ff),
                Some("cyan") => Highlight::Rgb(0x00ffff),
                Some("green") => Highlight::Rgb(0x00ff00),
                Some("magenta") => Highlight::Rgb(0xff00ff),
                Some("red") => Highlight::Rgb(0xff0000),
                Some("yellow") => Highlight::Rgb(0xffff00),
                Some("white") => Highlight::Rgb(0xffffff),
                Some("darkBlue") => Highlight::Rgb(0x000080),
                Some("darkCyan") => Highlight::Rgb(0x008080),
                Some("darkGreen") => Highlight::Rgb(0x008000),
                Some("darkMagenta") => Highlight::Rgb(0x800080),
                Some("darkRed") => Highlight::Rgb(0x800000),
                Some("darkYellow") => Highlight::Rgb(0x808000),
                Some("darkGray") => Highlight::Rgb(0x808080),
                Some("lightGray") => Highlight::Rgb(0xc0c0c0),
                _ => Highlight::Unsupported,
            });
        }
        b"color" => {
            if let Some(v) = attr(e, b"val") {
                // Explicit `auto` breaks color inheritance from a base style; None keeps inheriting.
                fmt.auto_color = v == "auto";
                fmt.color = if fmt.auto_color {
                    Some(0)
                } else {
                    parse_color(&v)
                };
            }
        }
        b"rFonts" => {
            let direct = |k: &[u8]| attr(e, k).filter(|v| !v.is_empty());
            let ea = direct(b"eastAsia")
                .or_else(|| attr(e, b"eastAsiaTheme").and_then(|k| theme.east_asian_for(&k)));
            let ascii = direct(b"ascii")
                .or_else(|| attr(e, b"asciiTheme").and_then(|k| theme.latin_for(&k)))
                .or_else(|| direct(b"hAnsi"));
            if ea.is_some() {
                fmt.font_ea = ea;
            }
            if ascii.is_some() {
                fmt.font_ascii = ascii;
            }
        }
        _ => {}
    }
}
