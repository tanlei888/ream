pub(crate) mod body_shapes;
use std::collections::{HashMap, HashSet};

use quick_xml::events::{BytesStart, Event};

use crate::model::{
    Align, AnchorAlign, AnchorFrom, Block, Cell, Doc, EndnoteSecPr, FootnoteSeparator, Format,
    HeaderShape, HeaderShapeKind, Image, Leader, LineEnd, LineEndKind, LineRule, PageNumFmt,
    PageSetup, Paragraph, ParagraphBorders, ParagraphShade, Row, Run, SectBreak, Section,
    SectionColumns, ShapeColor, SquareWrap, TabAlign, TabStop, Table, TextWatermark, VAlign,
    WrapSide, CONTINUATION_RULE, FOOTNOTE_RULE,
};
use crate::numbering::{format_num, NumState, Numbering};
use crate::styles::{
    apply_rpr, paragraph_border, parse_cell_shade, parse_shade, table_border_stroke,
    table_cell_spacing, StyleKind, StyleTable, TableProps,
};
use crate::theme::Theme;
use crate::xml::{attr, attr_bool, next_text, parse_color, reader, unescape};

struct ParaBuild {
    borders: ParagraphBorders,
    shade: Option<ParagraphShade>,
    direct_shade: Option<ParagraphShade>,
    style_id: Option<String>,
    align: Align,
    before: f32,
    after: f32,
    line_rule: LineRule,
    line_explicit: bool,
    snap_to_grid: bool,
    overflow_punct: bool,
    before_explicit: bool,
    after_explicit: bool,
    first_indent: f32,
    left_indent: f32,
    right_indent: f32,
    num_id: Option<u32>,
    num_ilvl: Option<u8>,
    left_set: bool,
    first_set: bool,
    fmt: Format,
    run_base_fmt: Format,
    runs: Vec<Run>,
    in_table: bool,
    contextual: bool,
    widow: bool,
    keep_next: bool,
    page_break_before: bool,
    keep_lines: bool,
    auto_space: bool,
    tabs: Vec<TabStop>,
    bookmarks: Vec<Box<str>>,
}

struct RunBuild {
    body_page_field: Option<crate::model::BodyPageField>,
    text: String,
    fmt: Format,
    run_rpr: Format,
    /// `w:shd` of the run itself, which wins over `rStyle` in either element order.
    direct_shade: Option<ParagraphShade>,
    link: Option<Box<str>>,
    page_ref: Option<Box<str>>,
    page_ref_fmt: Option<PageNumFmt>,
    note: Option<u32>,
}

#[derive(Debug, Clone, Copy)]
struct TblLook {
    first_row: bool,
    last_row: bool,
    first_col: bool,
    last_col: bool,
    h_band: bool,
    v_band: bool,
}

impl Default for TblLook {
    fn default() -> Self {
        // ECMA-376 default look `04A0`: firstRow, firstColumn and horizontal bands enabled.
        TblLook {
            first_row: true,
            last_row: false,
            first_col: true,
            last_col: false,
            h_band: true,
            v_band: false,
        }
    }
}

struct TblBuild {
    table: Table,
    row: Option<Row>,
    cell: Option<Cell>,
    in_grid: bool,
    in_tbl_borders: bool,
    in_tc_borders: bool,
    in_tbl_pr_ex: bool,
    direct: TableProps,
    tbl_style: Option<String>,
    look: TblLook,
}

impl TblBuild {
    fn new() -> Self {
        TblBuild {
            table: Table {
                cell_pad_l: 5.4,
                cell_pad_r: 5.4,
                cell_pad_tb: 0.0,
                ..Table::default()
            },
            row: None,
            cell: None,
            in_grid: false,
            in_tbl_borders: false,
            in_tc_borders: false,
            in_tbl_pr_ex: false,
            direct: TableProps::default(),
            tbl_style: None,
            look: TblLook::default(),
        }
    }
}

/// Apply Word table style declarations after the complete grid is known.
fn apply_table_cond(table: &mut Table, style_id: Option<&str>, look: TblLook, styles: &StyleTable) {
    let Some(sid) = style_id
        .filter(|c| styles.defs.contains_key(*c))
        .or(styles.default_table.as_deref())
    else {
        return;
    };
    let conds = styles.resolve_conds(sid);
    let mut tbl_rpr = styles.resolve_over(sid, &Format::default());
    let base = styles.resolve_cell_style(sid);
    let table_paragraph_shade = styles.style_only_para(sid).shade;
    let (h_size, v_size) = styles.resolve_table(Some(sid)).bands();
    // A shading-only declaration needs no table geometry changes or full format replay.
    let tbl_shade = tbl_rpr.shade.take();
    if conds.is_empty() && tbl_rpr == Format::default() && base.is_empty() {
        if tbl_shade.is_some() || table_paragraph_shade.is_some() {
            let cells = table.row_items.iter_mut().flat_map(|r| &mut r.cells);
            for p in cells.flat_map(|c| &mut c.paras) {
                p.shade = p.shade.or(table_paragraph_shade);
                if tbl_shade.is_none() {
                    continue;
                }
                for r in &mut p.runs {
                    if r.run_rpr.shade.or(p.para_rpr.shade).is_none() {
                        r.format.shade = tbl_shade;
                    }
                }
            }
        }
        return;
    }
    tbl_rpr.shade = tbl_shade;
    if let Some(row) = table.row_items.first() {
        table.legacy_anchor_l = Some(
            row.cells
                .first()
                .and_then(|c| c.pad_l)
                .or(base.margins[1])
                .or(row.exception_margins[1])
                .unwrap_or(table.cell_pad_l),
        );
        table.legacy_anchor_r = Some(
            row.cells
                .last()
                .and_then(|c| c.pad_r)
                .or(base.margins[3])
                .or(row.exception_margins[3])
                .unwrap_or(table.cell_pad_r),
        );
    }
    let total_rows = table.row_items.len();
    if total_rows == 0 {
        return;
    }
    let ncols = table
        .row_items
        .iter()
        .map(|r| r.cells.iter().map(|c| c.span.max(1)).sum::<usize>())
        .max()
        .unwrap_or(table.cols.len())
        .max(1);
    let h_off = usize::from(look.first_row);
    let h_end = total_rows.saturating_sub(usize::from(look.last_row));
    let v_off = usize::from(look.first_col);
    let v_end = ncols.saturating_sub(usize::from(look.last_col));
    // Region bounds are physical grid intervals, not cell indices.
    #[derive(Clone, Copy)]
    struct Region {
        key: &'static str,
        r0: usize,
        r1: usize,
        c0: usize,
        c1: usize,
    }
    for (ri, row) in table.row_items.iter_mut().enumerate() {
        let mut ci = 0usize;
        let mut row_props = base.clone();
        for cell in &mut row.cells {
            let span = cell.span.max(1);
            let mut keys = Vec::with_capacity(5);
            let mut region = |key, r0, r1, c0, c1| {
                keys.push(Region {
                    key,
                    r0,
                    r1,
                    c0,
                    c1,
                })
            };
            // Word applies horizontal bands, then vertical, columns, rows, corners.
            // wholeTable conditional is ignored by Word (unconditional style tcPr applies).
            if look.h_band && h_size > 0 && ri >= h_off && ri < h_end {
                let band = (ri - h_off) / h_size;
                let start = h_off + band * h_size;
                region(
                    if band.is_multiple_of(2) {
                        "band1Horz"
                    } else {
                        "band2Horz"
                    },
                    start,
                    start + h_size,
                    0,
                    ncols,
                );
            }
            if look.v_band && v_size > 0 && ci >= v_off && ci < v_end {
                let band = (ci - v_off) / v_size;
                let start = v_off + band * v_size;
                region(
                    if band.is_multiple_of(2) {
                        "band1Vert"
                    } else {
                        "band2Vert"
                    },
                    0,
                    total_rows,
                    start,
                    start + v_size,
                );
            }
            let first_col = look.first_col && ci == 0;
            let last_col = look.last_col && ci + span >= ncols;
            let first_row = look.first_row && ri == 0;
            let last_row = look.last_row && ri + 1 == total_rows;
            if first_col {
                region("firstCol", 0, total_rows, 0, 1);
            }
            if last_col {
                region("lastCol", 0, total_rows, ncols - 1, ncols);
            }
            if first_row {
                region("firstRow", 0, 1, 0, ncols);
            }
            if last_row {
                region("lastRow", total_rows - 1, total_rows, 0, ncols);
            }
            if first_row && first_col {
                region("nwCell", 0, 1, 0, 1);
            }
            if first_row && last_col {
                region("neCell", 0, 1, ncols - 1, ncols);
            }
            if last_row && first_col {
                region("swCell", total_rows - 1, total_rows, 0, 1);
            }
            if last_row && last_col {
                region("seCell", total_rows - 1, total_rows, ncols - 1, ncols);
            }
            let mut cc_fmt = Format::default();
            let mut cs = base.shade;
            let mut paragraph_shade = table_paragraph_shade;
            let mut borders = [None; 4];
            let mut legacy_top = None;
            for k in keys {
                if let Some(p) = conds.get(k.key) {
                    cc_fmt.overlay(&p.fmt);
                    paragraph_shade = p.paragraph_shade.or(paragraph_shade);
                    if p.cell.shade.is_some() {
                        cs = p.cell.shade;
                    } else if p.shade.is_some() {
                        cs = p.shade.map(ParagraphShade::Solid);
                    }
                    // Word propagates margins and vertical alignment across the row,
                    // in cell order, but keeps borders and shading region-local.
                    row_props.overlay_row(&p.cell);
                    let sides = [
                        if ri <= k.r0 { 0 } else { 4 },
                        if ci <= k.c0 { 1 } else { 5 },
                        if ri + 1 >= k.r1 { 2 } else { 4 },
                        if ci + span >= k.c1 { 3 } else { 5 },
                    ];
                    for (i, side) in sides.into_iter().enumerate() {
                        if p.cell.borders[side].is_some() {
                            borders[i] = p.cell.borders[side];
                            if i == 0 && side == 0 {
                                legacy_top = p.cell.borders[side];
                            }
                        }
                    }
                }
            }
            if !cell.shade_explicit {
                if let Some(shade) = cs {
                    cell.set_shade(shade);
                }
            }
            if cell.borders[0].is_none() && borders[0] != legacy_top {
                // Word compatibility 14 does not synthesize a lower top
                // declaration from conditional insideH; the upper bottom
                // remains the sole conditional declaration. Real grid spans
                // therefore paint only the preceding cell's interval.
                cell.legacy_top_border = Some(legacy_top);
            }
            for (i, stroke) in borders.into_iter().enumerate() {
                if let Some(s) = stroke.filter(|_| cell.borders[i].is_none()) {
                    cell.borders[i] = Some(s.effective_width());
                    cell.border_strokes[i] = s.needs_paint().then_some(s);
                }
            }
            for p in &mut cell.paras {
                p.shade = p.shade.or(paragraph_shade);
                let mut layer = tbl_rpr.clone();
                layer.overlay(&cc_fmt);
                layer.overlay(&p.para_rpr);
                for r in &mut p.runs {
                    let mut f = layer.clone();
                    f.overlay(&r.run_rpr);
                    r.format.overlay(&f);
                }
            }
            ci += span;
        }
        // Explicit direct tcPr takes precedence over the propagated row style.
        for cell in &mut row.cells {
            if cell.pad_l.is_none() {
                cell.pad_l = row_props.margins[1];
            }
            if cell.pad_r.is_none() {
                cell.pad_r = row_props.margins[3];
            }
            if cell.pad_top.is_none() {
                cell.pad_top = row_props.margins[0];
            }
            if cell.pad_bottom.is_none() {
                cell.pad_bottom = row_props.margins[2];
            }
            if !cell.valign_explicit {
                // Word's table-wide style vAlign wins over conditional vAlign
                // if present; direct vAlign (even top) wins over both.
                cell.legacy_valign = row_props.valign;
                if let Some(v) = base.valign.or(row_props.valign) {
                    cell.valign = v;
                }
            }
        }
    }
}

fn twips(e: &BytesStart<'_>, k: &[u8]) -> Option<f32> {
    attr(e, k)
        .and_then(|v| v.parse::<f32>().ok())
        .map(|v| v / 20.0)
}

fn fld_kind_of(instr: &str) -> u8 {
    // Only the first instruction token names the field. Parameters, quoted
    // strings, bookmark and property names can contain any of these words.
    match instr
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_ascii_uppercase()
        .as_str()
    {
        "PAGE" => 1,
        "NUMPAGES" => 2,
        "PAGEREF" => 3,
        "SECTIONPAGES" => 4,
        _ => 0,
    }
}

/// Supported numeric switches for body PAGE/NUMPAGES/SECTIONPAGES.
fn body_page_format(instr: &str) -> Option<Option<PageNumFmt>> {
    let mut toks = instr.split_whitespace().skip(1);
    let mut fmt = None;
    while let Some(tok) = toks.next() {
        if tok != "\\*" {
            return None;
        }
        let opt = toks.next()?;
        match opt {
            "ROMAN" => fmt = Some(PageNumFmt::UpperRoman),
            "roman" => fmt = Some(PageNumFmt::LowerRoman),
            "ALPHABETIC" => fmt = Some(PageNumFmt::UpperLetter),
            "alphabetic" => fmt = Some(PageNumFmt::LowerLetter),
            _ if opt.eq_ignore_ascii_case("Arabic") => fmt = Some(PageNumFmt::Decimal),
            _ if opt.eq_ignore_ascii_case("MERGEFORMAT")
                || opt.eq_ignore_ascii_case("CHARFORMAT") => {}
            _ => return None,
        }
    }
    Some(fmt)
}

/// Bookmark a `PAGEREF` instruction points at, which is the first word after the field name.
fn fld_ref_of(instr: &str) -> Option<Box<str>> {
    instr
        .split_whitespace()
        .nth(1)
        .map(|name| name.trim_matches('"').trim_end_matches('\\').into())
}

/// Numeric format switch (`\* arabic`, `\* ROMAN`, …) of a `PAGEREF` instruction.
fn fld_pageref_fmt_of(instr: &str) -> Option<PageNumFmt> {
    let mut it = instr.split_whitespace().skip(2);
    while let Some(tok) = it.next() {
        if tok == "\\*" {
            return match it.next() {
                Some("arabic") => Some(PageNumFmt::Decimal),
                Some("roman") => Some(PageNumFmt::LowerRoman),
                Some("ROMAN") => Some(PageNumFmt::UpperRoman),
                Some("alphabetic") => Some(PageNumFmt::LowerLetter),
                Some("ALPHABETIC") => Some(PageNumFmt::UpperLetter),
                _ => None,
            };
        }
    }
    None
}

fn local_end_slice(q: &[u8]) -> &[u8] {
    match q.iter().rposition(|b| *b == b':') {
        Some(i) => &q[i + 1..],
        None => q,
    }
}

fn local_end(q: &[u8]) -> Vec<u8> {
    local_end_slice(q).to_vec()
}

#[cfg(test)]
mod tag_slice_tests {
    use super::*;

    #[test]
    fn closing_tag_local_slice_preserves_last_colon_rule() {
        // Byte-level suffix selection only, not an XML name/namespace validator.
        for (q, offset, expected) in [
            (b"p".as_slice(), 0, b"p".as_slice()),
            (b"w:p".as_slice(), 2, b"p".as_slice()),
            (b"other:p".as_slice(), 6, b"p".as_slice()),
            (b"a:b:p".as_slice(), 4, b"p".as_slice()),
        ] {
            let local = local_end_slice(q);
            assert_eq!(local, expected);
            assert_eq!(local.as_ptr(), q[offset..].as_ptr());
        }
    }

    #[test]
    fn borrowed_story_tags_keep_start_empty_end_and_prefix_semantics() {
        let ns = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
        let docs = [
            format!(
                r#"<document xmlns="{ns}"><body><p><r><t>A</t><tab/><t>B</t></r></p><p><r><t>C</t></r></p><sectPr/></body></document>"#
            ),
            format!(
                r#"<x:document xmlns:x="{ns}"><x:body><x:p><x:r><x:t>A</x:t><x:tab/><x:t>B</x:t></x:r></x:p><x:p><x:r><x:t>C</x:t></x:r></x:p><x:sectPr/></x:body></x:document>"#
            ),
        ];
        for xml in docs {
            let doc = parse_document(
                &xml,
                &StyleTable::default(),
                &Theme::default(),
                &HashMap::new(),
            );
            let paras: Vec<String> = doc
                .blocks
                .iter()
                .filter_map(|block| match block {
                    Block::Para(p) => Some(p.runs.iter().map(|r| r.text.as_str()).collect()),
                    _ => None,
                })
                .collect();
            assert_eq!(paras, ["A\tB", "C"]);
        }
    }
}

#[derive(Default)]
struct ImgBuild {
    anchored: bool,
    rid: String,
    w: f32,
    h: f32,
}

#[derive(Default)]
struct FieldFrame {
    body: Option<crate::model::BodyPageField>,
    instr: String,
    simple: bool,
    result: bool,
    kind: u8,
    target: Option<Box<str>>,
    fmt: Option<PageNumFmt>,
    emitted: bool,
    cached: bool,
}

struct State {
    in_pbdr: bool,
    theme: Theme,
    /// Image relationship id from `document.xml.rels` to the `word/media` index.
    media: HashMap<String, usize>,
    /// Hyperlink relationship id mapped to its external URI.
    links: HashMap<String, String>,
    /// Target of the `w:hyperlink` being read, copied onto every run inside it; an
    /// external URI, or `#name` for an in-document anchor.
    cur_link: Option<Box<str>>,
    /// Bookmark names read since the last paragraph; the next paragraph owns them.
    bookmarks: Vec<Box<str>>,
    para: Option<ParaBuild>,
    run: Option<RunBuild>,
    img: Option<ImgBuild>,
    tbls: Vec<TblBuild>,
    blocks: Vec<Block>,
    in_ppr: bool,
    in_tc_pr: bool,
    in_numpr: bool,
    num_state: Option<NumState>,
    in_t: bool,
    rpr_para: bool,
    page: PageSetup,
    title_pg: bool,
    /// Finished sections; the last `sectPr` appends on close.
    sec_list: Vec<Section>,
    /// In-paragraph section break: `Block::SectionBreak` follows when the paragraph closes.
    pending_section: Option<usize>,
    in_sect: bool,
    /// Previous block emitted was a forced `Block::PageBreak`; next paragraph's space-before is suppressed at page top.
    after_page_break: bool,
    /// `w:type` of the current `sectPr`; empty means nextPage.
    sec_type: String,
    /// `w:pgNumType/@w:start` of the current `sectPr`, if page numbering restarts here.
    sec_pg_start: Option<i32>,
    sec_pg_fmt: PageNumFmt,
    headers: Vec<(String, String)>,
    footers: Vec<(String, String)>,
    in_cell_mar: bool,
    in_tbl_cell_mar: bool,
    in_instr: bool,
    fields: Vec<FieldFrame>,
    // Field nesting is expressed by sibling runs rather than XML depth.
    field_overflow: usize,
    unmodelled_inline_items: usize,
    update_page_fields: bool,
    in_separator: bool,
    main_body_fields: bool,
    unknown_page_fmt: bool,
    next_body_field: u32,
    invalid_body_fields: HashSet<u32>,
    bookmark_names: HashSet<String>,
    /// Images parsed but not emitted.
    dropped: usize,
    native_math: usize,
    /// Printed number of the footnote whose text is being parsed, set while reading `footnotes.xml`.
    cur_note: Option<u32>,
    /// Footnote id to printed number, assigned in order of first reference.
    note_map: HashMap<u32, u32>,
    /// Footnote ids in order of first reference.
    note_order: Vec<u32>,
    /// Printed mark per referenced endnote id, precomputed from each section's `w:endnotePr`.
    endnote_marks: HashMap<u32, String>,
    /// Formatted mark for `w:endnoteRef`, set while reading one `w:endnote` body.
    cur_endnote_mark: Option<String>,
    /// Inside `sectPr/w:endnotePr`.
    in_sect_end_pr: bool,
    in_sect_fn_pr: bool,
    footnote_layout_unmodelled: bool,
    /// Numbering properties of the current `sectPr/w:endnotePr`.
    sec_end_pr: EndnoteSecPr,
    sec_cols: SectionColumns,
}

impl State {
    fn new(theme: &Theme, media: &HashMap<String, usize>, links: &HashMap<String, String>) -> Self {
        State {
            theme: theme.clone(),
            media: media.clone(),
            links: links.clone(),
            cur_link: None,
            bookmarks: Vec::new(),
            para: None,
            run: None,
            img: None,
            tbls: Vec::new(),
            blocks: Vec::new(),
            in_ppr: false,
            in_tc_pr: false,
            in_pbdr: false,
            in_numpr: false,
            num_state: None,
            in_t: false,
            rpr_para: false,
            page: PageSetup::default(),
            title_pg: false,
            sec_list: Vec::new(),
            pending_section: None,
            in_sect: false,
            after_page_break: false,
            sec_type: String::new(),
            sec_pg_start: None,
            sec_pg_fmt: PageNumFmt::Decimal,
            headers: Vec::new(),
            footers: Vec::new(),
            in_cell_mar: false,
            in_tbl_cell_mar: false,
            in_instr: false,
            fields: Vec::new(),
            field_overflow: 0,
            unmodelled_inline_items: 0,
            update_page_fields: false,
            in_separator: false,
            main_body_fields: false,
            unknown_page_fmt: false,
            next_body_field: 1,
            invalid_body_fields: HashSet::new(),
            bookmark_names: HashSet::new(),
            dropped: 0,
            native_math: 0,
            cur_note: None,
            note_map: HashMap::new(),
            note_order: Vec::new(),
            endnote_marks: HashMap::new(),
            cur_endnote_mark: None,
            in_sect_end_pr: false,
            in_sect_fn_pr: false,
            footnote_layout_unmodelled: false,
            sec_end_pr: EndnoteSecPr::default(),
            sec_cols: SectionColumns::default(),
        }
    }

    /// Printed number of a footnote id; ids are numbered by first reference in the body.
    fn note_number(&mut self, id: u32) -> u32 {
        if let Some(n) = self.note_map.get(&id) {
            return *n;
        }
        let n = self.note_order.len() as u32 + 1;
        self.note_map.insert(id, n);
        self.note_order.push(id);
        n
    }

    fn open(&mut self, name: &[u8], e: &BytesStart<'_>, styles: &StyleTable) {
        if self.in_pbdr {
            if let Some(pb) = self.para.as_mut() {
                paragraph_border(&mut pb.borders, name, e, &self.theme);
            }
            return;
        }
        if matches!(
            name,
            b"sym"
                | b"ptab"
                | b"tab"
                | b"br"
                | b"cr"
                | b"drawing"
                | b"softHyphen"
                | b"noBreakHyphen"
                | b"footnoteReference"
                | b"endnoteReference"
        ) {
            if let Some(f) = self.fields.last().and_then(|f| f.body) {
                self.invalidate_body_field(f.id);
            }
        }

        match name {
            b"pBdr" if self.in_ppr => self.in_pbdr = true,
            b"p" => {
                // A paragraph without `pStyle` still inherits the default paragraph style.
                let pd = styles.base_para();
                let fmt = styles.base_format();
                self.para = Some(ParaBuild {
                    // Delay docDefaults in table cells until the lower-priority
                    // table style has been resolved at the end of the table.
                    shade: if !self.tbls.is_empty() && styles.para_defaults.shade.is_some() {
                        styles
                            .default_para
                            .as_deref()
                            .and_then(|id| styles.style_only_para(id).shade)
                    } else {
                        pd.shade
                    },
                    direct_shade: None,
                    borders: pd.borders,
                    style_id: None,
                    align: pd.align.unwrap_or(Align::Left),
                    before: pd.before.unwrap_or(0.0),
                    after: pd.after.unwrap_or(0.0),
                    line_rule: pd.line_rule.unwrap_or(LineRule::Auto),
                    line_explicit: false,
                    snap_to_grid: pd.snap_to_grid.unwrap_or(true),
                    overflow_punct: pd.overflow_punct.unwrap_or(true),
                    before_explicit: false,
                    after_explicit: false,
                    first_indent: pd.first_indent.unwrap_or(0.0),
                    left_indent: pd.left_indent.unwrap_or(0.0),
                    right_indent: pd.right_indent.unwrap_or(0.0),
                    num_id: pd.num_id,
                    num_ilvl: pd.num_ilvl,
                    left_set: pd.left_indent.is_some(),
                    first_set: pd.first_indent.is_some(),
                    fmt: fmt.clone(),
                    run_base_fmt: fmt,
                    runs: Vec::new(),
                    in_table: !self.tbls.is_empty(),
                    contextual: pd.contextual.unwrap_or(false),
                    widow: pd.widow.unwrap_or(true),
                    keep_next: pd.keep_next.unwrap_or(false),
                    page_break_before: pd.page_break_before.unwrap_or(false),
                    keep_lines: pd.keep_lines.unwrap_or(false),
                    auto_space: true,
                    tabs: Vec::new(),
                    bookmarks: std::mem::take(&mut self.bookmarks),
                });
            }
            b"pPr" => self.in_ppr = true,
            b"tcPr" => self.in_tc_pr = true,
            b"pStyle" => {
                if let Some(v) = attr(e, b"val") {
                    if let Some(pb) = self.para.as_mut() {
                        pb.style_id = Some(v.clone());
                    }
                    // An undefined or non-paragraph `pStyle` falls back to the default paragraph style,
                    // which is already seeded in `pb` at paragraph open.
                    if styles.kind_of(&v) == Some(StyleKind::Paragraph) {
                        let pf = styles.resolve_para(&v);
                        let s_only = styles.style_only_para(&v);
                        if let Some(pb) = self.para.as_mut() {
                            pb.shade = pb.direct_shade.or(if pb.in_table {
                                s_only.shade
                            } else {
                                pf.shade
                            });
                            pb.borders = pf.borders;
                            pb.fmt = styles.resolve(&v);
                            pb.run_base_fmt = pb.fmt.clone();
                            if let Some(x) = pf.before {
                                pb.before = x;
                            }
                            if let Some(x) = pf.after {
                                pb.after = x;
                            }
                            if s_only.before.is_some() {
                                pb.before_explicit = true;
                            }
                            if s_only.after.is_some() {
                                pb.after_explicit = true;
                            }
                            if let Some(x) = s_only.line_rule {
                                pb.line_rule = x;
                                pb.line_explicit = true;
                            }
                            if let Some(x) = pf.snap_to_grid {
                                pb.snap_to_grid = x;
                            }
                            if let Some(x) = pf.overflow_punct {
                                pb.overflow_punct = x;
                            }
                            if let Some(x) = pf.first_indent {
                                pb.first_indent = x;
                                pb.first_set = true;
                            }
                            if let Some(x) = pf.left_indent {
                                pb.left_indent = x;
                                pb.left_set = true;
                            }
                            if pf.num_id.is_some() {
                                pb.num_id = pf.num_id;
                            }
                            if pf.num_ilvl.is_some() {
                                pb.num_ilvl = pf.num_ilvl;
                            }
                            if let Some(x) = pf.right_indent {
                                pb.right_indent = x;
                            }
                            if let Some(x) = pf.align {
                                pb.align = x;
                            }
                            if let Some(x) = pf.contextual {
                                pb.contextual = x;
                            }
                            // `resolve_para` already folds docDefaults and the basedOn chain; a style not
                            // based on the default paragraph style must not inherit its widowControl.
                            pb.widow = pf.widow.unwrap_or(true);
                            if let Some(x) = pf.keep_next {
                                pb.keep_next = x;
                            }
                            if let Some(x) = pf.page_break_before {
                                pb.page_break_before = x;
                            }
                            if let Some(x) = pf.keep_lines {
                                pb.keep_lines = x;
                            }
                        }
                    }
                }
            }
            b"spacing" if self.in_ppr => {
                if let Some(pb) = self.para.as_mut() {
                    if let Some(v) = twips(e, b"before") {
                        pb.before = v;
                        pb.before_explicit = true;
                    }
                    if let Some(v) = twips(e, b"after") {
                        pb.after = v;
                        pb.after_explicit = true;
                    }
                    if let Some(v) = attr(e, b"line").and_then(|v| v.parse::<f32>().ok()) {
                        let pt = v / 20.0;
                        pb.line_explicit = true;
                        pb.line_rule = match attr(e, b"lineRule").as_deref() {
                            Some("exact") => LineRule::Exact(pt),
                            Some("atLeast") => LineRule::AtLeast(pt),
                            _ => LineRule::Multiple(pt / 12.0),
                        };
                    }
                }
            }
            b"ind" if self.in_ppr => {
                if let Some(pb) = self.para.as_mut() {
                    let chars = |k: &[u8]| attr(e, k).and_then(|v| v.parse::<f32>().ok());
                    // 1 char counts as 10.5 pt; explicit twips apply only without a character unit.
                    pb.first_indent = chars(b"firstLineChars")
                        .map(|v| v / 100.0 * 10.5)
                        .or_else(|| twips(e, b"firstLine"))
                        .or_else(|| chars(b"hangingChars").map(|v| -v / 100.0 * 10.5))
                        .or_else(|| twips(e, b"hanging").map(|v| -v))
                        .unwrap_or(0.0);
                    pb.left_indent = chars(b"leftChars")
                        .map(|v| v / 100.0 * 10.5)
                        .or_else(|| twips(e, b"left"))
                        .unwrap_or(0.0);
                    pb.right_indent = chars(b"rightChars")
                        .map(|v| v / 100.0 * 10.5)
                        .or_else(|| twips(e, b"right"))
                        .unwrap_or(0.0);
                    if chars(b"left").is_some() || chars(b"leftChars").is_some() {
                        pb.left_set = true;
                    }
                    if chars(b"firstLine").is_some()
                        || chars(b"firstLineChars").is_some()
                        || chars(b"hanging").is_some()
                        || chars(b"hangingChars").is_some()
                    {
                        pb.first_set = true;
                    }
                }
            }
            b"numPr" if self.in_ppr => self.in_numpr = true,
            b"numId" if self.in_numpr => {
                if let (Some(v), Some(pb)) = (
                    attr(e, b"val").and_then(|s| s.parse::<u32>().ok()),
                    self.para.as_mut(),
                ) {
                    pb.num_id = Some(v);
                }
            }
            b"ilvl" if self.in_numpr => {
                if let (Some(v), Some(pb)) = (
                    attr(e, b"val")
                        .and_then(|s| s.parse::<u8>().ok())
                        .map(|v| v.min(8)),
                    self.para.as_mut(),
                ) {
                    pb.num_ilvl = Some(v);
                }
            }
            b"contextualSpacing" if self.in_ppr => {
                if let Some(pb) = self.para.as_mut() {
                    pb.contextual =
                        !matches!(attr(e, b"val").as_deref(), Some("0") | Some("false"));
                }
            }
            b"autoSpaceDE" | b"autoSpaceDN" if self.in_ppr => {
                if let Some(pb) = self.para.as_mut() {
                    pb.auto_space =
                        !matches!(attr(e, b"val").as_deref(), Some("0") | Some("false"));
                }
            }
            b"snapToGrid" if self.in_ppr => {
                if let Some(pb) = self.para.as_mut() {
                    pb.snap_to_grid =
                        !matches!(attr(e, b"val").as_deref(), Some("0") | Some("false"));
                }
            }
            b"overflowPunct" if self.in_ppr => {
                if let Some(pb) = self.para.as_mut() {
                    pb.overflow_punct = !matches!(
                        attr(e, b"val").as_deref(),
                        Some("0") | Some("false") | Some("off")
                    );
                }
            }
            b"widowControl" if self.in_ppr => {
                if let Some(pb) = self.para.as_mut() {
                    pb.widow = !matches!(attr(e, b"val").as_deref(), Some("0") | Some("false"));
                }
            }
            b"keepNext" if self.in_ppr => {
                if let Some(pb) = self.para.as_mut() {
                    pb.keep_next = !matches!(attr(e, b"val").as_deref(), Some("0") | Some("false"));
                }
            }
            b"pageBreakBefore" if self.in_ppr => {
                if let Some(pb) = self.para.as_mut() {
                    pb.page_break_before = !matches!(
                        attr(e, b"val").as_deref(),
                        Some("0") | Some("false") | Some("off")
                    );
                }
            }
            b"keepLines" if self.in_ppr => {
                if let Some(pb) = self.para.as_mut() {
                    pb.keep_lines =
                        !matches!(attr(e, b"val").as_deref(), Some("0") | Some("false"));
                }
            }
            b"jc" => {
                if self.in_ppr {
                    if let Some(v) = attr(e, b"val").and_then(|v| Align::from_jc(&v)) {
                        if let Some(pb) = self.para.as_mut() {
                            pb.align = v;
                        }
                    }
                } else if let Some(t) = self
                    .tbls
                    .last_mut()
                    .filter(|t| !t.in_tbl_pr_ex && t.row.is_none())
                {
                    t.direct.property(name, e);
                }
            }
            b"r" => {
                let base = self
                    .para
                    .as_ref()
                    .map(|p| p.run_base_fmt.clone())
                    .unwrap_or_default();
                self.run = Some(RunBuild {
                    body_page_field: None,
                    text: String::new(),
                    fmt: base,
                    run_rpr: Format::default(),
                    direct_shade: None,
                    link: self.cur_link.clone(),
                    page_ref: None,
                    page_ref_fmt: None,
                    note: None,
                });
            }
            b"hyperlink" => {
                // `w:anchor` names a bookmark in this document, `r:id` an external target.
                self.cur_link = match attr(e, b"anchor") {
                    Some(a) if !a.is_empty() => Some(format!("#{a}").into()),
                    _ => attr(e, b"id")
                        .and_then(|id| self.links.get(&id).cloned())
                        .map(Into::into),
                };
            }
            b"bookmarkStart" => {
                // Word writes `_GoBack` on the caret position; it is not a link target.
                if let Some(n) = attr(e, b"name") {
                    if !n.starts_with("_GoBack") {
                        if let Some(pb) = self.para.as_mut() {
                            pb.bookmarks.push(n.into());
                        } else {
                            self.bookmarks.push(n.into());
                        }
                    }
                }
            }
            b"rPr" => self.rpr_para = self.in_ppr || self.run.is_none(),
            b"rStyle" => {
                if let Some(v) = attr(e, b"val") {
                    if self.rpr_para {
                        if let Some(pb) = self.para.as_mut() {
                            pb.fmt = styles.resolve_over(&v, &pb.fmt);
                        }
                    } else if let Some(rb) = self.run.as_mut() {
                        let mut style = styles.resolve_over(&v, &Format::default());
                        let psid = self.para.as_ref().and_then(|p| p.style_id.as_deref());
                        // Suppress these properties in the character layer itself.
                        // Table formatting replays that layer once the grid is known.
                        if styles.suppress_hyperlink_rstyle(psid, &v) {
                            style.color = None;
                            style.auto_color = false;
                            style.underline = None;
                        }
                        // Word ignores character-style highlighting, but retains the paragraph's
                        // highlight and explicit run-level overrides.
                        style.highlight = None;
                        // Word resolves the last explicit hidden value in the
                        // character style basedOn chain, then toggles a true
                        // declaration against the paragraph's effective value.
                        if style.hidden == Some(true) {
                            style.hidden = Some(!rb.fmt.hidden.unwrap_or(false));
                        }
                        style.shade = rb.direct_shade.or(style.shade);
                        rb.fmt.overlay(&style);
                        rb.run_rpr.overlay(&style);
                    }
                }
            }
            b"b" | b"i" | b"u" | b"strike" | b"caps" | b"sz" | b"color" | b"rFonts"
            | b"vertAlign" | b"position" | b"kern" | b"highlight" | b"vanish" => {
                if self.rpr_para {
                    if let Some(pb) = self.para.as_mut() {
                        apply_rpr(&mut pb.fmt, name, e, &self.theme);
                    }
                } else if let Some(rb) = self.run.as_mut() {
                    apply_rpr(&mut rb.fmt, name, e, &self.theme);
                    apply_rpr(&mut rb.run_rpr, name, e, &self.theme);
                }
            }
            b"footnoteReference" => {
                self.footnote_layout_unmodelled |= attr(e, b"customMarkFollows")
                    .is_some_and(|v| !matches!(v.as_str(), "0" | "false" | "off"));
                // The reference mark prints the footnote number; the id only links to its text.
                if let Some(id) = attr(e, b"id").and_then(|v| v.parse::<u32>().ok()) {
                    if id > 0 {
                        let n = self.note_number(id);
                        if let Some(rb) = self.run.as_mut() {
                            rb.text.push_str(&n.to_string());
                            rb.note = Some(n);
                        }
                    }
                }
            }
            b"footnoteRef" => {
                // Inside the footnote text this stands for the note's own number.
                if let Some(n) = self.cur_note {
                    if let Some(rb) = self.run.as_mut() {
                        rb.text.push_str(&n.to_string());
                    }
                }
            }
            b"endnoteReference" => {
                // Endnote marks print the configured mark and take their styling from runs and rStyle, as footnotes do.
                if let Some(id) = attr(e, b"id").and_then(|v| v.parse::<u32>().ok()) {
                    if let Some(mark) = self.endnote_marks.get(&id) {
                        if let Some(rb) = self.run.as_mut() {
                            rb.text.push_str(mark);
                        }
                    }
                }
            }
            b"endnoteRef" => {
                if let Some(mark) = &self.cur_endnote_mark {
                    if let Some(rb) = self.run.as_mut() {
                        rb.text.push_str(mark);
                    }
                }
            }
            b"t" => self.in_t = true,
            b"noBreakHyphen" => {
                // Word's non-breaking hyphen is distinct from the optional hyphen.
                // U+2011 is deliberately not a break opportunity in the Latin layout.
                if let Some(rb) = self.run.as_mut() {
                    rb.text.push('\u{2011}');
                }
            }
            b"sym" => {
                if let (Some(font), Some(ch)) = (
                    attr(e, b"font").filter(|f| !f.is_empty()),
                    attr(e, b"char")
                        .and_then(|v| u32::from_str_radix(&v, 16).ok())
                        .and_then(char::from_u32),
                ) {
                    if let (Some(rb), Some(pb)) = (self.run.as_mut(), self.para.as_mut()) {
                        // An explicit symbol only changes this glyph's font, not its
                        // neighbours in the same w:r. Keep their original formatting.
                        if !rb.text.is_empty() {
                            let mut text = std::mem::take(&mut rb.text);
                            if rb.fmt.caps.unwrap_or(false) {
                                text = text.to_uppercase();
                            }
                            pb.runs.push(Run {
                                body_page_field: None,
                                position_tab: None,
                                math: None,
                                text,
                                format: rb.fmt.clone(),
                                run_rpr: rb.run_rpr.clone(),
                                image: None,
                                link: rb.link.clone(),
                                page_ref: rb.page_ref.clone(),
                                page_ref_fmt: rb.page_ref_fmt,
                                note: rb.note.take(),
                            });
                        }
                        let (semantic, legacy_symbol) =
                            crate::numbering::explicit_symbol(ch, &font);
                        let mut format = rb.fmt.clone();
                        format.font_ascii = Some(font);
                        format.font_ea = format.font_ascii.clone();
                        format.legacy_symbol = legacy_symbol;
                        let mut direct = rb.run_rpr.clone();
                        direct.font_ascii = format.font_ascii.clone();
                        direct.font_ea = format.font_ea.clone();
                        direct.legacy_symbol = legacy_symbol;
                        pb.runs.push(Run {
                            text: semantic.to_string(),
                            format,
                            run_rpr: direct,
                            link: rb.link.clone(),
                            ..Run::default()
                        });
                    }
                }
            }
            b"softHyphen" => {
                // Optional hyphen marker (U+00AD in run text): zero advance unless a wrap breaks there.
                if let Some(rb) = self.run.as_mut() {
                    rb.text.push('\u{ad}');
                }
            }
            b"ptab" => {
                let al = match attr(e, b"alignment").as_deref() {
                    Some("left") => Some(TabAlign::Left),
                    Some("center") => Some(TabAlign::Center),
                    Some("right") => Some(TabAlign::Right),
                    _ => None,
                };
                let rel = match attr(e, b"relativeTo").as_deref() {
                    Some("margin") => Some(true),
                    Some("indent") => Some(false),
                    _ => None,
                };
                let leader = match attr(e, b"leader").as_deref() {
                    Some("none") => Some(Leader::None),
                    Some("dot") => Some(Leader::Dot),
                    Some("hyphen") => Some(Leader::Hyphen),
                    Some("underscore") => Some(Leader::Underscore),
                    Some("middleDot") => Some(Leader::MidDot),
                    _ => None,
                };
                if let (Some(align), Some(relative_margin), Some(leader)) = (al, rel, leader) {
                    if let (Some(rb), Some(pb)) = (self.run.as_mut(), self.para.as_mut()) {
                        // A marker may occur between two w:t elements of one run.
                        // Split only this control, preserving both neighbouring formats.
                        if !rb.text.is_empty() {
                            let mut text = std::mem::take(&mut rb.text);
                            if rb.fmt.caps.unwrap_or(false) {
                                text = text.to_uppercase();
                            }
                            pb.runs.push(Run {
                                text,
                                format: rb.fmt.clone(),
                                run_rpr: rb.run_rpr.clone(),
                                link: rb.link.clone(),
                                page_ref: rb.page_ref.take(),
                                page_ref_fmt: rb.page_ref_fmt.take(),
                                note: rb.note.take(),
                                ..Run::default()
                            });
                        }
                        pb.runs.push(Run {
                            text: "\t".into(),
                            format: rb.fmt.clone(),
                            run_rpr: rb.run_rpr.clone(),
                            link: rb.link.clone(),
                            position_tab: Some(crate::model::PositionTab {
                                align,
                                relative_margin,
                                leader,
                            }),
                            ..Run::default()
                        });
                    } else {
                        self.unmodelled_inline_items += 1;
                    }
                } else {
                    self.unmodelled_inline_items += 1;
                    if let Some(rb) = self.run.as_mut() {
                        rb.text.push('\t');
                    }
                }
            }
            b"tab" => {
                // `w:tab` inside `pPr` defines a tab stop; inside a run it is the tab character.
                if self.in_ppr {
                    if let Some(pos) = attr(e, b"pos").and_then(|v| v.parse::<f32>().ok()) {
                        let val = attr(e, b"val").unwrap_or_default();
                        if val != "bar" && val != "clear" {
                            let align = match val.as_str() {
                                "center" => TabAlign::Center,
                                "right" => TabAlign::Right,
                                "decimal" => TabAlign::Decimal,
                                _ => TabAlign::Left,
                            };
                            let leader = match attr(e, b"leader").unwrap_or_default().as_str() {
                                "dot" => Leader::Dot,
                                "hyphen" => Leader::Hyphen,
                                "underscore" => Leader::Underscore,
                                "middleDot" => Leader::MidDot,
                                _ => Leader::None,
                            };
                            if let Some(pb) = self.para.as_mut() {
                                pb.tabs.push(TabStop {
                                    pos: pos / 20.0,
                                    align,
                                    leader,
                                });
                            }
                        }
                    }
                } else if let Some(rb) = self.run.as_mut() {
                    rb.text.push('\t');
                }
            }
            b"br" | b"cr" => {
                if attr(e, b"type").as_deref() == Some("page") {
                    // Record the exact position of a forced page break inside the paragraph text;
                    // `</w:p>` splits runs at this marker so text after the break starts on the new page.
                    if let Some(rb) = self.run.as_mut() {
                        rb.text.push('\u{000c}');
                    }
                } else if let Some(rb) = self.run.as_mut() {
                    rb.text
                        .push(if attr(e, b"type").as_deref() == Some("column") {
                            '\u{000b}'
                        } else {
                            '\n'
                        });
                }
            }
            b"drawing" => self.img = Some(ImgBuild::default()),
            b"anchor" => {
                if let Some(img) = self.img.as_mut() {
                    img.anchored = true;
                }
            }
            b"blip" => {
                if let (Some(v), Some(i)) = (attr(e, b"embed"), self.img.as_mut()) {
                    i.rid = v;
                }
            }
            b"svgBlip" => {
                // Modern Office stores an SVG beside a raster preview. Prefer
                // the native stream only if that internal relationship loaded.
                if let Some(v) = attr(e, b"embed") {
                    if self.media.contains_key(&v) {
                        if let Some(i) = self.img.as_mut() {
                            i.rid = v;
                        }
                    }
                }
            }
            b"chart" => {
                // Chart relationship IDs are resolved in the owning OPC part.
                // The chart occupies an inline visual slot, not a raster preview.
                if let (Some(v), Some(i)) = (attr(e, b"id"), self.img.as_mut()) {
                    i.rid = v;
                }
            }
            b"extent" => {
                if let Some(i) = self.img.as_mut() {
                    // EMU to pt: 914400 EMU per inch.
                    let emu = |k: &[u8]| attr(e, k).and_then(|v| v.parse::<f32>().ok());
                    if let (Some(cx), Some(cy)) = (emu(b"cx"), emu(b"cy")) {
                        i.w = cx / 12700.0;
                        i.h = cy / 12700.0;
                    }
                }
            }
            b"tbl" => self.tbls.push(TblBuild::new()),
            b"tblGrid" => {
                if let Some(t) = self.tbls.last_mut() {
                    t.in_grid = true;
                }
            }
            b"gridCol" => {
                if let Some(t) = self.tbls.last_mut() {
                    if t.in_grid {
                        if let Some(w) = twips(e, b"w") {
                            t.table.cols.push(w);
                        }
                    }
                }
            }
            b"tblPrEx" => {
                if let Some(t) = self.tbls.last_mut() {
                    t.in_tbl_pr_ex = t.row.is_some();
                }
            }
            b"tblCellSpacing" => {
                if let Some(t) = self.tbls.last_mut() {
                    if let Some(r) = t.row.as_mut() {
                        if t.in_tbl_pr_ex {
                            r.exception_spacing = table_cell_spacing(e);
                        } else if t.cell.is_none() {
                            r.cell_spacing = table_cell_spacing(e);
                        }
                    } else {
                        t.direct.property(name, e);
                    }
                }
            }
            b"tblW" | b"tblLayout" | b"tblInd" => {
                if let Some(t) = self
                    .tbls
                    .last_mut()
                    .filter(|t| !t.in_tbl_pr_ex && t.row.is_none())
                {
                    t.direct.property(name, e);
                }
            }
            b"tblBorders" => {
                if let Some(t) = self.tbls.last_mut() {
                    t.in_tbl_borders = true;
                }
            }
            b"tcBorders" => {
                if let Some(t) = self.tbls.last_mut() {
                    t.in_tc_borders = true;
                    t.in_tbl_borders = false;
                }
            }
            b"tblCellMar" => {
                self.in_cell_mar = true;
                self.in_tbl_cell_mar = true;
            }
            b"tblStyle" => {
                if let Some(t) = self.tbls.last_mut() {
                    t.tbl_style = attr(e, b"val");
                }
            }
            b"tblLook" => {
                if let Some(t) = self.tbls.last_mut().filter(|t| t.row.is_none()) {
                    let mut lk = t.look;
                    if let Some(v) = attr(e, b"val").and_then(|v| {
                        u32::from_str_radix(v.trim().trim_start_matches("0x"), 16).ok()
                    }) {
                        lk.first_row = v & 0x20 != 0;
                        lk.last_row = v & 0x40 != 0;
                        lk.first_col = v & 0x80 != 0;
                        lk.last_col = v & 0x100 != 0;
                        lk.h_band = v & 0x200 == 0;
                        lk.v_band = v & 0x400 == 0;
                    }
                    let flag = |k: &[u8], cur: bool| match attr(e, k).as_deref() {
                        Some("1") | Some("true") | Some("on") => true,
                        Some("0") | Some("false") | Some("off") => false,
                        _ => cur,
                    };
                    lk.first_row = flag(b"firstRow", lk.first_row);
                    lk.last_row = flag(b"lastRow", lk.last_row);
                    lk.first_col = flag(b"firstColumn", lk.first_col);
                    lk.last_col = flag(b"lastColumn", lk.last_col);
                    lk.h_band = !flag(b"noHBand", !lk.h_band);
                    lk.v_band = !flag(b"noVBand", !lk.v_band);
                    t.look = lk;
                }
            }
            b"tcW" => {
                if let Some(t) = self.tbls.last_mut() {
                    if let Some(c) = t.cell.as_mut() {
                        match attr(e, b"type").as_deref() {
                            Some("pct") => {
                                if let Some(p) = attr(e, b"w")
                                    .and_then(|x| x.parse::<f32>().ok())
                                    .filter(|p| *p > 0.0)
                                {
                                    c.width_pct = Some(p / 5000.0);
                                }
                                c.width = None;
                            }
                            Some("auto") => {
                                c.width = None;
                                c.width_pct = None;
                            }
                            _ => {
                                c.width_pct = None;
                                c.width = twips(e, b"w").filter(|w| *w > 0.0);
                            }
                        }
                    }
                }
            }
            b"gridSpan" => {
                if let Some(t) = self.tbls.last_mut() {
                    if let Some(c) = t.cell.as_mut() {
                        if let Some(v) = attr(e, b"val").and_then(|x| x.parse::<usize>().ok()) {
                            c.span = v.max(1);
                        }
                    }
                }
            }
            b"vAlign" => {
                if let Some(t) = self.tbls.last_mut() {
                    if let Some(c) = t.cell.as_mut() {
                        c.valign_explicit = true;
                        c.valign = match attr(e, b"val").as_deref() {
                            Some("center") => VAlign::Center,
                            Some("bottom") => VAlign::Bottom,
                            _ => VAlign::Top,
                        };
                    }
                }
            }
            b"vMerge" => {
                if let Some(t) = self.tbls.last_mut() {
                    if let Some(c) = t.cell.as_mut() {
                        c.vmerge = Some(matches!(attr(e, b"val").as_deref(), Some("restart")));
                    }
                }
            }
            b"tblHeader" => {
                if attr_bool(e).unwrap_or(true) {
                    if let Some(t) = self.tbls.last_mut() {
                        if let Some(r) = t.row.as_mut() {
                            r.header = true;
                        }
                    }
                }
            }
            b"shd" => {
                if self.in_ppr && !self.rpr_para {
                    if let Some(pb) = self.para.as_mut() {
                        if let Some(shade) = parse_shade(e, &self.theme) {
                            pb.direct_shade = Some(shade);
                            pb.shade = Some(shade);
                        }
                    }
                } else if self.in_ppr {
                    // Paragraph mark formatting: there is no text to shade.
                } else if let Some(rb) = self.run.as_mut() {
                    if let Some(shade) = parse_shade(e, &self.theme) {
                        rb.direct_shade = Some(shade);
                        rb.fmt.shade = Some(shade);
                        rb.run_rpr.shade = Some(shade);
                    }
                } else if self.in_tc_pr {
                    // A run property in an SDT's metadata is not a cell property.
                    if let (Some(c), Some(fill)) = (
                        self.tbls.last_mut().and_then(|t| t.cell.as_mut()),
                        parse_cell_shade(e, &self.theme),
                    ) {
                        c.shade_explicit = true;
                        c.set_shade(fill);
                    }
                }
            }
            b"tcMar" => {
                self.in_cell_mar = true;
                self.in_tbl_cell_mar = false;
            }
            b"left" | b"right" | b"start" | b"end" | b"top" | b"bottom" if self.in_cell_mar => {
                if let Some(v) = twips(e, b"w") {
                    if self.in_tbl_cell_mar {
                        if let Some(t) = self.tbls.last_mut() {
                            if t.in_tbl_pr_ex && v.is_finite() {
                                let i = match name {
                                    b"top" => 0,
                                    b"left" | b"start" => 1,
                                    b"bottom" => 2,
                                    b"right" | b"end" => 3,
                                    _ => return,
                                };
                                if let Some(r) = t.row.as_mut() {
                                    r.exception_margins[i] = Some(v.max(0.0));
                                }
                            } else if t.row.is_none() {
                                t.direct.margin(name, e);
                            }
                        }
                    } else if let Some(c) = self.tbls.last_mut().and_then(|t| t.cell.as_mut()) {
                        match name {
                            b"left" | b"start" => c.pad_l = Some(v),
                            b"right" | b"end" => c.pad_r = Some(v),
                            b"top" => c.pad_top = Some(v.max(0.0)),
                            b"bottom" => c.pad_bottom = Some(v.max(0.0)),
                            _ => {}
                        }
                    }
                }
            }
            b"trHeight" => {
                if let Some(t) = self.tbls.last_mut() {
                    if let Some(r) = t.row.as_mut() {
                        r.height = twips(e, b"val");
                        r.at_least = attr(e, b"hRule").as_deref() != Some("exact");
                    }
                }
            }
            b"cantSplit" => {
                if attr_bool(e).unwrap_or(true) {
                    if let Some(r) = self.tbls.last_mut().and_then(|t| t.row.as_mut()) {
                        r.no_split = true;
                    }
                }
            }
            b"sectPr" => {
                self.in_sect = true;
                self.sec_type.clear();
                self.sec_pg_start = None;
                self.sec_pg_fmt = PageNumFmt::Decimal;
                self.in_sect_end_pr = false;
                self.in_sect_fn_pr = false;
                self.sec_end_pr = EndnoteSecPr::default();
                self.sec_cols = SectionColumns::default();
            }
            b"cols" if self.in_sect => {
                let yes = |k: &[u8], default| {
                    attr(e, k).map_or(default, |v| !matches!(v.as_str(), "0" | "false" | "off"))
                };
                self.sec_cols.count = attr(e, b"num").and_then(|v| v.parse().ok()).unwrap_or(1);
                self.sec_cols.equal = yes(b"equalWidth", true);
                self.sec_cols.separator = yes(b"sep", false);
                self.sec_cols.gap = twips(e, b"space").unwrap_or(36.0);
            }
            b"col" if self.in_sect => {
                if self.sec_cols.explicit.len() < 46 {
                    self.sec_cols.explicit.push((
                        twips(e, b"w").unwrap_or(0.0),
                        twips(e, b"space").unwrap_or(0.0),
                    ));
                }
            }
            b"footnotePr" if self.in_sect => {
                self.in_sect_fn_pr = true;
            }
            b"pos" if self.in_sect_fn_pr => {
                self.footnote_layout_unmodelled |= attr(e, b"val").as_deref() != Some("pageBottom");
            }
            b"numFmt" if self.in_sect_fn_pr => {
                self.footnote_layout_unmodelled |= attr(e, b"val").as_deref() != Some("decimal");
            }
            b"numStart" if self.in_sect_fn_pr => {
                self.footnote_layout_unmodelled |= attr(e, b"val").as_deref() != Some("1");
            }
            b"numRestart" if self.in_sect_fn_pr => {
                self.footnote_layout_unmodelled |= attr(e, b"val").as_deref() != Some("continuous");
            }
            b"footnoteColumns" if self.in_sect => {
                self.footnote_layout_unmodelled |= attr(e, b"val").as_deref() != Some("0");
            }
            b"endnotePr" if self.in_sect => {
                self.in_sect_end_pr = true;
            }
            b"numFmt" if self.in_sect_end_pr => {
                if let Some(v) = attr(e, b"val") {
                    self.sec_end_pr.fmt = v;
                }
            }
            b"numStart" if self.in_sect_end_pr => {
                if let Some(v) = attr(e, b"val").and_then(|v| v.parse::<u32>().ok()) {
                    self.sec_end_pr.start = v;
                }
            }
            b"numRestart" if self.in_sect_end_pr => {
                self.sec_end_pr.each_sect = attr(e, b"val").as_deref() == Some("eachSect");
            }
            b"type" if self.in_sect => {
                if let Some(v) = attr(e, b"val") {
                    self.sec_type = v;
                }
            }
            b"pgNumType" if self.in_sect => {
                self.sec_pg_start = attr(e, b"start").and_then(|v| v.parse::<i32>().ok());
                let fmt = attr(e, b"fmt");
                self.unknown_page_fmt |= fmt.as_deref().is_some_and(|v| {
                    !matches!(
                        v,
                        "decimal"
                            | "decimalZero"
                            | "lowerRoman"
                            | "upperRoman"
                            | "lowerLetter"
                            | "upperLetter"
                    )
                });
                self.unknown_page_fmt |= attr(e, b"start").is_some() && self.sec_pg_start.is_none();
                self.sec_pg_fmt = fmt
                    .as_deref()
                    .map(PageNumFmt::from_ooxml)
                    .unwrap_or(PageNumFmt::Decimal);
            }
            b"separator" | b"continuationSeparator" if self.in_separator => {
                if let Some(run) = self.run.as_mut() {
                    run.text.push(if name == b"separator" {
                        FOOTNOTE_RULE
                    } else {
                        CONTINUATION_RULE
                    });
                } else {
                    self.unmodelled_inline_items += 1;
                }
            }
            b"instrText" => self.in_instr = true,
            b"fldChar" => match attr(e, b"fldCharType").as_deref() {
                Some("begin") => self.begin_field(FieldFrame::default()),
                Some("separate") => {
                    if self.field_overflow == 0 {
                        if let Some(mut f) = self.fields.pop() {
                            if f.result || f.simple {
                                self.unmodelled_inline_items += 1;
                            }
                            self.prepare_field(&mut f);
                            self.fields.push(f);
                        } else {
                            self.unmodelled_inline_items += 1;
                        }
                    }
                }
                Some("end") => self.finish_field(false),
                _ => self.unmodelled_inline_items += 1,
            },
            b"fldSimple" => {
                let mut f = FieldFrame {
                    instr: attr(e, b"instr").unwrap_or_default(),
                    simple: true,
                    ..FieldFrame::default()
                };
                self.prepare_field(&mut f);
                self.begin_field(f);
            }
            b"titlePg" => self.title_pg = true,
            b"headerReference" => {
                if let (Some(kind), Some(id)) = (attr(e, b"type"), attr(e, b"id")) {
                    self.headers.push((kind, id));
                }
            }
            b"footerReference" => {
                if let (Some(kind), Some(id)) = (attr(e, b"type"), attr(e, b"id")) {
                    self.footers.push((kind, id));
                }
            }
            b"pgSz" => {
                let w = attr(e, b"w").and_then(|v| v.parse::<f32>().ok());
                let h = attr(e, b"h").and_then(|v| v.parse::<f32>().ok());
                if let Some(w) = w {
                    self.page.width = w / 20.0;
                }
                if let Some(h) = h {
                    self.page.height = h / 20.0;
                }
                if attr(e, b"orient").as_deref() == Some("landscape") {
                    self.page.landscape = true;
                }
            }
            b"pgMar" => {
                let tw = |k: &[u8], d: f32| -> f32 {
                    attr(e, k)
                        .and_then(|v| v.parse::<f32>().ok())
                        .map(|v| v / 20.0)
                        .unwrap_or(d)
                };
                self.page.margin_top = tw(b"top", self.page.margin_top);
                self.page.margin_right = tw(b"right", self.page.margin_right);
                self.page.margin_bottom = tw(b"bottom", self.page.margin_bottom);
                self.page.margin_left = tw(b"left", self.page.margin_left);
                self.page.header_dist = tw(b"header", self.page.header_dist);
                self.page.footer_dist = tw(b"footer", self.page.footer_dist);
            }
            b"docGrid" if self.in_sect => {
                // Only `type="lines"` pins text baselines to whole line pitches; other types leave flow alone.
                self.page.grid = match attr(e, b"type").as_deref() {
                    Some("lines") => twips(e, b"linePitch").filter(|p| *p > 0.0),
                    _ => None,
                };
            }
            b"tr" => {
                if let Some(t) = self.tbls.last_mut() {
                    t.table.rows += 1;
                    t.row = Some(Row::default());
                    t.in_tbl_pr_ex = false;
                }
            }
            b"tc" => {
                if let Some(t) = self.tbls.last_mut() {
                    t.table.cells += 1;
                    t.cell = Some(Cell {
                        span: 1,
                        ..Cell::default()
                    });
                }
            }
            b"top" | b"left" | b"start" | b"bottom" | b"right" | b"end" | b"insideH"
            | b"insideV" => {
                if let Some(t) = self.tbls.last_mut() {
                    if t.in_tbl_borders || t.in_tc_borders {
                        let stroke = table_border_stroke(e, &self.theme);
                        if t.in_tc_borders {
                            let idx = match name {
                                b"top" => Some(0),
                                b"left" | b"start" => Some(1),
                                b"bottom" => Some(2),
                                b"right" | b"end" => Some(3),
                                _ => None,
                            };
                            if let (Some(idx), Some(c)) = (idx, t.cell.as_mut()) {
                                c.borders[idx] = Some(stroke.effective_width());
                                c.border_strokes[idx] = stroke.needs_paint().then_some(stroke);
                            }
                        } else if t.in_tbl_pr_ex {
                            let i = match name {
                                b"top" => 0,
                                b"left" | b"start" => 1,
                                b"bottom" => 2,
                                b"right" | b"end" => 3,
                                b"insideH" => 4,
                                b"insideV" => 5,
                                _ => return,
                            };
                            if let Some(r) = t.row.as_mut() {
                                r.exception_borders[i] = Some(stroke);
                            }
                        } else if t.row.is_none() {
                            t.direct.border(name, stroke);
                        }
                    }
                }
            }
            _ => {}
        }
    }

    /// Close the current paragraph and reopen a continuation, to insert an image or another block mid-paragraph.
    fn invalidate_body_field(&mut self, id: u32) {
        if self.invalid_body_fields.insert(id) {
            self.unmodelled_inline_items += 1;
        }
    }

    fn begin_field(&mut self, f: FieldFrame) {
        // Do not re-evaluate an inner field inside another cached result.
        if let Some(outer) = self.fields.last().and_then(|f| f.body) {
            self.invalidate_body_field(outer.id);
        }

        // Prevent malformed sequential begin markers from exhausting memory.
        if self.fields.len() >= 64 || self.field_overflow > 0 {
            self.field_overflow += 1;
            self.unmodelled_inline_items += 1;
        } else {
            self.fields.push(f);
        }
    }

    fn prepare_field(&mut self, f: &mut FieldFrame) {
        f.result = true;
        f.kind = fld_kind_of(&f.instr);
        if self.in_separator && !matches!(f.kind, 1 | 2 | 4) {
            // Preserve the cached text of unsupported instructions in this story.
            f.kind = 0;
            self.unmodelled_inline_items += 1;
            return;
        }
        if f.instr.trim().is_empty() {
            self.unmodelled_inline_items += 1;
        }
        if matches!(f.kind, 1 | 2 | 4) && self.update_page_fields {
            // Width and text both use the same verified numeric switch. For
            // numeric pictures or unknown switches keep the cached result.
            if let Some(fmt) = body_page_format(&f.instr) {
                f.fmt = fmt;
            } else {
                self.unmodelled_inline_items += 1;
                f.kind = 0;
            }
        }
        if matches!(f.kind, 1 | 2 | 4) && !self.update_page_fields {
            // Only the main story's ordinary, top-level cached-result run can
            // be tracked through pagination. Nested fields, table/shape/note
            // stories and unsupported switches retain the cache as partial.
            if self.main_body_fields
                && self.fields.is_empty()
                && self.tbls.is_empty()
                && self.para.is_some()
            {
                if let Some(fmt) = body_page_format(&f.instr) {
                    use crate::model::{BodyPageField, BodyPageFieldKind};
                    let kind = match f.kind {
                        1 => BodyPageFieldKind::Page,
                        2 => BodyPageFieldKind::NumPages,
                        _ => BodyPageFieldKind::SectionPages,
                    };
                    f.body = Some(BodyPageField {
                        id: self.next_body_field,
                        kind,
                        fmt,
                    });
                    self.next_body_field += 1;
                } else {
                    self.unmodelled_inline_items += 1;
                }
            } else {
                self.unmodelled_inline_items += 1;
            }
            f.kind = 0;
        }
        if f.kind == 3 {
            f.target = fld_ref_of(&f.instr);
            if !f
                .target
                .as_ref()
                .is_some_and(|n| self.bookmark_names.contains(n.as_ref()))
            {
                // Missing target (or non-body story) cannot be evaluated safely.
                // Preserve cached result; do not silently turn it into empty text.
                self.unmodelled_inline_items += 1;
                f.kind = 0;
            } else {
                f.fmt = fld_pageref_fmt_of(&f.instr);
            }
        }
        // REF resolves general bookmarks, but this implementation preserves
        // cached results only. In the missing-target case Word displays an error.
        if f.instr
            .split_whitespace()
            .next()
            .is_some_and(|v| v.eq_ignore_ascii_case("REF"))
            && !fld_ref_of(&f.instr).is_some_and(|n| self.bookmark_names.contains(n.as_ref()))
        {
            self.unmodelled_inline_items += 1;
        }
    }

    fn finish_field(&mut self, simple: bool) {
        if self.field_overflow > 0 {
            self.field_overflow -= 1;
            return;
        }
        if let Some(f) = self.fields.pop() {
            if let Some(body) = f.body {
                if f.simple != simple || !f.result || !f.cached {
                    self.invalidate_body_field(body.id);
                }
            }
            let cmd = f
                .instr
                .split_whitespace()
                .next()
                .unwrap_or("")
                .to_ascii_uppercase();
            // A nonprinting index/TOC entry or assignment can legitimately have
            // no result. For other unknown fields, an absent cache must remain
            // incomplete since we cannot regenerate it.
            let no_cache = f.result
                && !f.cached
                && f.kind == 0
                && !cmd.is_empty()
                && !matches!(cmd.as_str(), "XE" | "TC" | "SET" | "ASK");
            if f.simple != simple || !f.result || (f.kind != 0 && !f.emitted) || no_cache {
                self.unmodelled_inline_items += 1;
            }
        } else {
            self.unmodelled_inline_items += 1;
        }
    }

    fn push_text(&mut self, s: &str) {
        if self.in_instr {
            if let Some(f) = self.fields.last_mut() {
                if self.field_overflow == 0 {
                    if f.instr.len().saturating_add(s.len()) <= 65536 {
                        f.instr.push_str(s);
                    } else {
                        self.unmodelled_inline_items += 1;
                    }
                }
            } else {
                self.unmodelled_inline_items += 1;
            }
            return;
        }
        // An inner field in an outer instruction is an operand, not printed
        // content. An inner field in an outer result can print its cache.
        if self.fields.iter().any(|f| !f.result) {
            return;
        }
        if let Some(body) = self.fields.last().and_then(|f| f.body) {
            if s.is_empty() {
                return;
            }
            let first = self.fields.last().is_some_and(|f| !f.cached);
            let can = self.run.as_ref().is_some_and(|rb| {
                (rb.body_page_field == Some(body) || (first && rb.text.is_empty()))
                    && !rb.fmt.caps.unwrap_or(false)
                    && rb.fmt.legacy_symbol.is_none()
            }) && !self.invalid_body_fields.contains(&body.id)
                && s.chars().all(|c| c.is_ascii_alphanumeric());
            if !can {
                self.invalidate_body_field(body.id);
            }
            if let Some(rb) = self.run.as_mut() {
                if can {
                    rb.body_page_field = Some(body);
                }
                rb.text.push_str(s);
            }
            for f in &mut self.fields {
                f.cached = true;
            }
            return;
        }
        // Normal text after a field in the same physical run cannot share
        // that field's dynamic identity. Keep the full source cache instead.
        if let Some(body) = self.run.as_ref().and_then(|rb| rb.body_page_field) {
            self.invalidate_body_field(body.id);
            if let Some(rb) = self.run.as_mut() {
                rb.body_page_field = None;
            }
        }
        for f in &mut self.fields {
            f.cached |= !s.is_empty();
        }
        if let Some(f) = self.fields.iter_mut().find(|f| f.kind > 0) {
            if !f.emitted {
                if let Some(rb) = self.run.as_mut() {
                    let ph = match f.kind {
                        2 => '\u{3}',
                        4 => '\u{4}',
                        _ => '\u{2}',
                    };
                    // One formatting/target descriptor per result run. Do
                    // not overwrite a previous field sharing an unusual run.
                    if rb.text.contains(['\u{2}', '\u{3}', '\u{4}']) {
                        self.unmodelled_inline_items += 1;
                        f.kind = 0;
                        rb.text.push_str(s);
                        return;
                    }
                    if self.in_separator
                        && !f
                            .instr
                            .split_whitespace()
                            .any(|w| w.eq_ignore_ascii_case("MERGEFORMAT"))
                    {
                        // Regenerated fields inherit the story's formatting. The
                        // cached result's direct shading is discarded by Word.
                        if let Some(pb) = &self.para {
                            rb.fmt.shade = pb.run_base_fmt.shade;
                            rb.fmt.highlight = pb.run_base_fmt.highlight;
                            rb.run_rpr.shade = None;
                            rb.run_rpr.highlight = None;
                        }
                    }
                    rb.text.push(ph);
                    rb.page_ref_fmt = f.fmt;
                    if f.kind == 3 {
                        rb.page_ref = f.target.clone();
                    }
                }
                f.emitted = true;
            }
            return;
        }
        if let Some(rb) = self.run.as_mut() {
            rb.text.push_str(s);
        }
    }

    fn close(&mut self, name: &[u8], styles: &StyleTable) {
        if name == b"tcMar" || name == b"tblCellMar" {
            self.in_cell_mar = false;
            self.in_tbl_cell_mar = false;
            return;
        }
        if name == b"instrText" {
            // The instruction may span many w:instrText runs; only the
            // separator commits the accumulated command.
            self.in_instr = false;
            return;
        }
        match name {
            b"drawing" => {
                let Some(i) = self.img.take() else { return };
                // Missing relationship or unsupported format: empty `a:blip`, EMF/WMF, or a floating image carried by VML.
                let Some(&id) = self.media.get(&i.rid) else {
                    self.dropped += 1;
                    return;
                };
                if !i.w.is_finite() || !i.h.is_finite() || i.w <= 0.0 || i.h <= 0.0 {
                    self.dropped += 1;
                    return;
                }
                // Inline images use the normal paragraph flow inside a cell.
                // Floating cell drawings need anchor-aware layout, not inline fallback.
                if !self.tbls.is_empty() && (i.anchored || self.para.is_none()) {
                    self.dropped += 1;
                    return;
                }
                // Split mixed w:r content in source order. Keep the run open after the image.
                if let (Some(rb), Some(pb)) = (self.run.as_mut(), self.para.as_mut()) {
                    if !rb.text.is_empty() {
                        let mut text = std::mem::take(&mut rb.text);
                        if rb.fmt.caps.unwrap_or(false) {
                            text = text.to_uppercase();
                        }
                        pb.runs.push(Run {
                            body_page_field: None,
                            position_tab: None,
                            math: None,
                            text,
                            format: rb.fmt.clone(),
                            run_rpr: rb.run_rpr.clone(),
                            image: None,
                            link: rb.link.clone(),
                            page_ref: rb.page_ref.take(),
                            page_ref_fmt: rb.page_ref_fmt.take(),
                            note: rb.note.take(),
                        });
                    }
                }
                let fmt = self.run.as_ref().map(|r| r.fmt.clone()).unwrap_or_default();
                match self.para.as_mut() {
                    // In-paragraph images lay out inline, sharing the baseline with surrounding text.
                    Some(pb) => pb.runs.push(Run {
                        body_page_field: None,
                        position_tab: None,
                        math: None,
                        text: String::new(),
                        format: fmt,
                        run_rpr: self
                            .run
                            .as_ref()
                            .map(|r| r.run_rpr.clone())
                            .unwrap_or_default(),
                        link: None,
                        page_ref: None,
                        page_ref_fmt: None,
                        note: None,
                        image: Some(Image {
                            id,
                            w: i.w,
                            h: i.h,
                            align: Align::Left,
                        }),
                    }),
                    None => {
                        let align = Align::Left;
                        self.blocks.push(Block::Image(Image {
                            id,
                            w: i.w,
                            h: i.h,
                            align,
                        }));
                    }
                }
            }
            b"t" => self.in_t = false,
            b"numPr" => self.in_numpr = false,
            b"tcPr" => self.in_tc_pr = false,
            b"rPr" => self.rpr_para = false,
            b"pBdr" => self.in_pbdr = false,
            b"pPr" => {
                self.in_pbdr = false;
                self.in_ppr = false;
                self.rpr_para = false;
                self.in_numpr = false;
            }
            b"r" => {
                if let (Some(mut rb), Some(pb)) = (self.run.take(), self.para.as_mut()) {
                    if rb.fmt.caps.unwrap_or(false) {
                        rb.text = rb.text.to_uppercase();
                    }
                    if !rb.text.is_empty() {
                        pb.runs.push(Run {
                            body_page_field: rb.body_page_field,
                            position_tab: None,
                            math: None,
                            text: rb.text,
                            format: rb.fmt,
                            run_rpr: rb.run_rpr,
                            image: None,
                            link: rb.link,
                            page_ref: rb.page_ref,
                            page_ref_fmt: rb.page_ref_fmt,
                            note: rb.note,
                        });
                    }
                }
            }
            b"hyperlink" => self.cur_link = None,
            b"fldSimple" => self.finish_field(true),
            b"sectPr" => {
                // `sectPr` inside `pPr` ends this section and later content belongs to the next; the `body`-level one only closes the last section.
                let break_type = match self.sec_type.as_str() {
                    "continuous" => SectBreak::Continuous,
                    "nextColumn" => SectBreak::NextColumn,
                    "oddPage" => SectBreak::OddPage,
                    "evenPage" => SectBreak::EvenPage,
                    _ => SectBreak::NextPage,
                };
                self.sec_type.clear();
                let sec = Section {
                    page: self.page,
                    columns: std::mem::take(&mut self.sec_cols),
                    header_refs: std::mem::take(&mut self.headers),
                    footer_refs: std::mem::take(&mut self.footers),
                    header_slot: [None; 3],
                    footer_slot: [None; 3],
                    title_pg: std::mem::take(&mut self.title_pg),
                    break_type,
                    end_break_empty: false,
                    end_break_after: 0.0,
                    pg_num_start: self.sec_pg_start.take(),
                    pg_num_fmt: self.sec_pg_fmt,
                    endnote_pr: std::mem::take(&mut self.sec_end_pr),
                };
                self.sec_list.push(sec);
                // A `sectPr` inside a paragraph ends the section and later content belongs to the next; the `body`-level one does not break the page.
                self.pending_section = if self.in_ppr {
                    Some(self.sec_list.len())
                } else {
                    None
                };
                self.in_sect = false;
                self.in_sect_end_pr = false;
            }
            b"endnotePr" => self.in_sect_end_pr = false,
            b"footnotePr" => self.in_sect_fn_pr = false,
            b"p" => {
                if let Some(pb) = self.para.take() {
                    let blocks_len_before = self.blocks.len();
                    // An empty paragraph carrying only a section break takes no line; Word leaves no height either.
                    let only_break = self.pending_section.is_some()
                        && pb.runs.iter().all(|r| {
                            r.image.is_none()
                                && r.text.chars().all(|c| c == '\u{000c}' || c.is_whitespace())
                        });
                    // A table style's `pPr` overrides `docDefaults` inside its cells unless the
                    // paragraph or its `pStyle` declares the same property.
                    // Body space-before is suppressed after an explicit page break; table cell
                    // paragraphs keep theirs at the top of a fresh page.
                    let mut before = if self.after_page_break && !pb.in_table {
                        0.0
                    } else {
                        pb.before
                    };
                    let mut after = pb.after;
                    let mut line_rule = pb.line_rule;
                    if pb.in_table {
                        if let Some(tb) = self.tbls.iter().rev().find(|t| t.cell.is_some()) {
                            let tsid = tb
                                .tbl_style
                                .clone()
                                .or_else(|| styles.default_table.clone());
                            if let Some(tsid) = tsid {
                                let tp = styles.style_only_para(&tsid);
                                if let Some(lr) = tp.line_rule.filter(|_| !pb.line_explicit) {
                                    line_rule = lr;
                                }
                                if let Some(v) = tp.before.filter(|_| !pb.before_explicit) {
                                    before = v;
                                }
                                if let Some(v) = tp.after.filter(|_| !pb.after_explicit) {
                                    after = v;
                                }
                            }
                        }
                    }
                    let (num_id, num_ilvl, left_set, first_set) =
                        (pb.num_id, pb.num_ilvl, pb.left_set, pb.first_set);
                    let mut para_rpr = pb
                        .style_id
                        .as_deref()
                        .map(|id| styles.resolve_over(id, &Format::default()))
                        .unwrap_or_default();
                    // A paragraph without a usable `pStyle` has the default style, whose run
                    // shading wins over a table style like that of an explicit reference.
                    if pb.style_id.as_deref().and_then(|id| styles.kind_of(id))
                        != Some(StyleKind::Paragraph)
                    {
                        para_rpr.shade = styles
                            .default_para
                            .as_deref()
                            .and_then(|id| styles.resolve_over(id, &Format::default()).shade);
                    }
                    let mut p = Paragraph {
                        shade: pb.shade,
                        borders: pb.borders,
                        style_id: pb.style_id,
                        align: pb.align,
                        before,
                        after,
                        line_rule,
                        first_indent: pb.first_indent,
                        left_indent: pb.left_indent,
                        right_indent: pb.right_indent,
                        runs: pb.runs,
                        in_table: pb.in_table,
                        contextual: pb.contextual,
                        widow: pb.widow,
                        keep_next: pb.keep_next,
                        page_break_before: pb.page_break_before,
                        keep_lines: pb.keep_lines,
                        snap_to_grid: pb.snap_to_grid,
                        overflow_punct: pb.overflow_punct,
                        auto_space: pb.auto_space,
                        tabs: {
                            let mut t = pb.tabs;
                            t.sort_by(|a, b| a.pos.total_cmp(&b.pos));
                            t
                        },
                        bookmarks: pb.bookmarks,
                        mark: pb.fmt,
                        para_rpr,
                    };
                    if !only_break {
                        if let Some(ns) = self.num_state.as_mut() {
                            ns.apply(&mut p, num_id, num_ilvl, left_set, first_set);
                        }
                    }
                    let in_cell = self.tbls.last().and_then(|t| t.cell.as_ref()).is_some();
                    if !in_cell {
                        if let Some(ParagraphShade::Solid(rgb)) = p.shade {
                            for run in &mut p.runs {
                                run.format.resolve_background_ink(rgb);
                            }
                        }
                    }
                    if in_cell {
                        // Inside table cells treat a forced page break as a line break within the cell.
                        for r in &mut p.runs {
                            if r.text.contains(['\u{000c}', '\u{000b}']) {
                                r.text = r.text.replace(['\u{000c}', '\u{000b}'], "\n");
                            }
                        }
                    }
                    // Split runs at forced page breaks so text after a leading or mid-paragraph break
                    // starts on the new page rather than before it.
                    let mut segs: Vec<Vec<Run>> = vec![Vec::new()];
                    let mut breaks = Vec::new();
                    for run in std::mem::take(&mut p.runs) {
                        let mut start = 0;
                        for (end, ch) in run
                            .text
                            .char_indices()
                            .filter(|(_, ch)| matches!(ch, '\u{000c}' | '\u{000b}'))
                            .chain(std::iter::once((run.text.len(), '\0')))
                        {
                            let part = &run.text[start..end];
                            if !part.is_empty() {
                                let mut r = run.clone();
                                r.text = part.to_string();
                                segs.last_mut().unwrap().push(r);
                            }
                            if ch != '\0' {
                                breaks.push(ch);
                                segs.push(Vec::new());
                                start = end + ch.len_utf8();
                            }
                        }
                        if run.text.is_empty() && run.image.is_some() {
                            segs.last_mut().unwrap().push(run);
                        }
                    }
                    let seg_nonempty = |s: &[Run]| {
                        s.iter().any(|r| {
                            r.image.is_some() || r.text.chars().any(|c| !c.is_whitespace())
                        })
                    };
                    if segs.len() == 1 || in_cell {
                        let runs = segs.pop().unwrap_or_default();
                        let mut p = p;
                        p.runs = runs;
                        match self.tbls.last_mut().and_then(|t| t.cell.as_mut()) {
                            Some(c) => c.paras.push(p),
                            None if !only_break => self.blocks.push(Block::Para(p)),
                            None => {}
                        }
                    } else {
                        let nseg = segs.len();
                        // A standalone single page-break paragraph is an invisible
                        // line box, not just a control character. In contrast, Word
                        // directly executes a leading/trailing inline break or a
                        // sequence of multiple breaks without allocating this box.
                        let standalone =
                            nseg == 2 && !only_break && !segs.iter().any(|s| seg_nonempty(s));
                        let first_content = segs.iter().position(|s| seg_nonempty(s)).unwrap_or(0);
                        for (si, runs) in segs.into_iter().enumerate() {
                            let is_last = si + 1 == nseg;
                            let content = seg_nonempty(&runs);
                            if content || (!is_last && runs.iter().any(|r| r.image.is_some())) {
                                let first_line = si == 0 || si == first_content;
                                let mut sp = p.clone();
                                if si > 0 {
                                    // Only the first fragment carries the paragraph's pageBreakBefore;
                                    // later fragments already follow an explicit page break.
                                    sp.page_break_before = false;
                                }
                                sp.runs = runs;
                                if !first_line {
                                    // Continuation lines after a mid-paragraph page break drop first-line
                                    // indent and space-before, matching Word.
                                    sp.before = 0.0;
                                    sp.first_indent = 0.0;
                                }
                                if !is_last {
                                    sp.keep_next = false;
                                    sp.after = 0.0;
                                }
                                if si > 0 {
                                    sp.bookmarks = Vec::new();
                                }
                                self.blocks.push(Block::Para(sp));
                            }
                            if !is_last {
                                if breaks[si] == '\u{000b}' {
                                    self.blocks.push(Block::ColumnBreak);
                                } else if standalone {
                                    self.blocks.push(Block::PageBreakLine(p.clone()));
                                } else {
                                    self.blocks.push(Block::PageBreak);
                                }
                            }
                        }
                    }
                    if let Some(k) = self.pending_section.take() {
                        if let Some(section) = self.sec_list.get_mut(k.saturating_sub(1)) {
                            section.end_break_empty = only_break;
                            section.end_break_after = after.max(0.0);
                        }
                        self.blocks.push(Block::SectionBreak(k));
                    }
                    self.after_page_break = self.blocks.len() > blocks_len_before
                        && matches!(
                            self.blocks.last(),
                            Some(Block::PageBreak | Block::PageBreakLine(_) | Block::ColumnBreak)
                        );
                }
            }
            b"tblGrid" => {
                if let Some(t) = self.tbls.last_mut() {
                    t.in_grid = false;
                }
            }
            b"tblPrEx" => {
                if let Some(t) = self.tbls.last_mut() {
                    t.in_tbl_pr_ex = false;
                }
            }
            b"tblBorders" => {
                if let Some(t) = self.tbls.last_mut() {
                    t.in_tbl_borders = false;
                }
            }
            b"tcBorders" => {
                if let Some(t) = self.tbls.last_mut() {
                    t.in_tc_borders = false;
                }
            }
            b"tc" => {
                if let Some(t) = self.tbls.last_mut() {
                    if let (Some(c), Some(r)) = (t.cell.take(), t.row.as_mut()) {
                        r.cells.push(c);
                    }
                }
            }
            b"tr" => {
                if let Some(t) = self.tbls.last_mut() {
                    if let Some(r) = t.row.take() {
                        t.table.row_items.push(r);
                    }
                }
            }
            b"tbl" => {
                if let Some(mut t) = self.tbls.pop() {
                    let mut props = styles.resolve_table(t.tbl_style.as_deref());
                    props.overlay(&t.direct);
                    props.apply(&mut t.table);
                    apply_table_cond(&mut t.table, t.tbl_style.as_deref(), t.look, styles);
                    // Word applies tcPr (direct and table-style cell geometry) over
                    // the default table margins of this row, then inherited tblPr.
                    for r in &mut t.table.row_items {
                        for c in &mut r.cells {
                            c.pad_l = c.pad_l.or(r.exception_margins[1]);
                            c.pad_r = c.pad_r.or(r.exception_margins[3]);
                            c.pad_top = c.pad_top.or(r.exception_margins[0]);
                            c.pad_bottom = c.pad_bottom.or(r.exception_margins[2]);
                            // The enclosing paint is known only after table styles
                            // and direct cell properties have been resolved.
                            for p in &mut c.paras {
                                p.shade = p.shade.or(styles.para_defaults.shade);
                                let backdrop = match p.shade {
                                    Some(ParagraphShade::Solid(rgb)) => Some(rgb),
                                    Some(ParagraphShade::Pattern(_)) => None,
                                    _ => c.shade,
                                };
                                if let Some(rgb) = backdrop {
                                    for run in &mut p.runs {
                                        run.format.resolve_background_ink(rgb);
                                    }
                                }
                            }
                        }
                    }
                    if let Some(parent) = self.tbls.last_mut().and_then(|x| x.cell.as_mut()) {
                        parent.push_table(t.table);
                    } else {
                        self.blocks.push(Block::Table(t.table));
                    }
                }
            }
            _ => {}
        }
    }
}

pub fn parse_document(
    xml: &str,
    styles: &StyleTable,
    theme: &Theme,
    media: &HashMap<String, usize>,
) -> Doc {
    parse_document_full(xml, styles, theme, media, &HashMap::new(), None)
}

/// Same parse, with `w:hyperlink` targets resolved through `document.xml.rels`.
pub fn parse_document_with_links(
    xml: &str,
    styles: &StyleTable,
    theme: &Theme,
    media: &HashMap<String, usize>,
    links: &HashMap<String, String>,
) -> Doc {
    parse_document_full(xml, styles, theme, media, links, None)
}

/// Read each section's `w:endnotePr` numbering properties and the endnote ids referenced in it,
/// in `sectPr` order. A paragraph `sectPr` closes its section at the paragraph mark (`</w:p>`),
/// matching `Block::SectionBreak` emission, so runs after `</w:pPr>` still belong to that section.
fn scan_endnote_sections(xml: &str) -> (Vec<EndnoteSecPr>, Vec<Vec<u32>>) {
    struct Scan {
        prs: Vec<EndnoteSecPr>,
        ids: Vec<Vec<u32>>,
        cur_pr: EndnoteSecPr,
        cur_ids: Vec<u32>,
        ppr_depth: Option<usize>,
        p_depth: Option<usize>,
        sect_depth: Option<usize>,
        sect_in_ppr: bool,
        break_in_p: bool,
        in_ep: bool,
    }
    impl Scan {
        fn push_ref(&mut self, e: &BytesStart<'_>) {
            if let Some(id) = attr(e, b"id").and_then(|v| v.parse::<u32>().ok()) {
                if id > 0 && !self.cur_ids.contains(&id) {
                    self.cur_ids.push(id);
                }
            }
        }
        fn read_pr(&mut self, local: &[u8], e: &BytesStart<'_>) {
            match local {
                b"numFmt" => {
                    if let Some(v) = attr(e, b"val") {
                        self.cur_pr.fmt = v;
                    }
                }
                b"numStart" => {
                    if let Some(v) = attr(e, b"val").and_then(|v| v.parse::<u32>().ok()) {
                        self.cur_pr.start = v;
                    }
                }
                b"numRestart" => {
                    self.cur_pr.each_sect = attr(e, b"val").as_deref() == Some("eachSect");
                }
                _ => {}
            }
        }
        fn start_sect(&mut self) {
            self.cur_pr = EndnoteSecPr::default();
            self.in_ep = false;
            self.sect_in_ppr = self.ppr_depth.is_some();
        }
        fn end_sect(&mut self) {
            self.sect_depth = None;
            self.in_ep = false;
            self.prs.push(std::mem::take(&mut self.cur_pr));
            if self.sect_in_ppr {
                self.break_in_p = true;
            } else {
                self.ids.push(std::mem::take(&mut self.cur_ids));
            }
            self.sect_in_ppr = false;
        }
    }

    let mut s = Scan {
        prs: Vec::new(),
        ids: Vec::new(),
        cur_pr: EndnoteSecPr::default(),
        cur_ids: Vec::new(),
        ppr_depth: None,
        p_depth: None,
        sect_depth: None,
        sect_in_ppr: false,
        break_in_p: false,
        in_ep: false,
    };
    let mut depth = 0usize;
    let mut r = reader(xml);
    while let Ok(ev) = r.read_event() {
        match ev {
            Event::Start(e) => {
                let local = e.local_name();
                let name = local.as_ref();
                match name {
                    b"p" => {
                        if s.p_depth.is_none() {
                            s.p_depth = Some(depth);
                        }
                    }
                    b"pPr" => {
                        if s.ppr_depth.is_none() {
                            s.ppr_depth = Some(depth);
                        }
                    }
                    b"sectPr" => {
                        s.sect_depth = Some(depth);
                        s.start_sect();
                    }
                    b"endnotePr" if s.sect_depth.is_some() => s.in_ep = true,
                    b"endnoteReference" => s.push_ref(&e),
                    _ if s.in_ep => s.read_pr(name, &e),
                    _ => {}
                }
                depth += 1;
            }
            Event::Empty(e) => {
                let local = e.local_name();
                let name = local.as_ref();
                match name {
                    b"sectPr" => {
                        s.start_sect();
                        s.end_sect();
                    }
                    b"endnoteReference" => s.push_ref(&e),
                    _ if s.in_ep => s.read_pr(name, &e),
                    _ => {}
                }
            }
            Event::End(e) => {
                depth = depth.saturating_sub(1);
                let ln = local_end(e.name().as_ref());
                match ln.as_slice() {
                    b"sectPr" if s.sect_depth == Some(depth) => s.end_sect(),
                    b"endnotePr" => s.in_ep = false,
                    b"pPr" if s.ppr_depth == Some(depth) => s.ppr_depth = None,
                    b"p" if s.p_depth == Some(depth) => {
                        s.p_depth = None;
                        if s.break_in_p {
                            s.ids.push(std::mem::take(&mut s.cur_ids));
                            s.break_in_p = false;
                        }
                    }
                    _ => {}
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    if s.break_in_p || !s.cur_ids.is_empty() {
        s.ids.push(s.cur_ids);
    }
    (s.prs, s.ids)
}

/// Endnote marks come from each section's `sectPr/w:endnotePr` (`numFmt`, `numStart`, `numRestart`),
/// not `settings.xml`. A running counter resets to 0 at an `eachSect` section and otherwise continues;
/// each new note adds 1 to that counter and displays `(counter - 1) + numStart` in the section's format.
fn endnote_plan(xml: &str) -> (Vec<u32>, HashMap<u32, String>, Vec<Vec<u32>>) {
    let (prs, raw_ids) = scan_endnote_sections(xml);
    let mut seen = HashSet::new();
    let mut order = Vec::new();
    let mut sec_ids: Vec<Vec<u32>> = Vec::with_capacity(raw_ids.len());
    for ids in &raw_ids {
        let mut row = Vec::new();
        for &id in ids {
            if seen.insert(id) {
                row.push(id);
                order.push(id);
            }
        }
        sec_ids.push(row);
    }
    let mut marks = HashMap::new();
    let mut c: u32 = 0;
    for (i, ids) in sec_ids.iter().enumerate() {
        let pr = prs.get(i).cloned().unwrap_or_default();
        if pr.each_sect {
            c = 0;
        }
        for &id in ids {
            c = c.saturating_add(1);
            let val = c.saturating_sub(1).saturating_add(pr.start).max(1);
            marks.insert(id, format_num(val as i32, &pr.fmt));
        }
    }
    (order, marks, sec_ids)
}

/// Extract VML text watermarks (`v:shape` carrying `v:textpath/@string`) from a header or footer part.
/// Shape geometry comes from inline CSS; anchor-relative flags decide page vs margin centering.
pub fn parse_text_watermarks(xml: &str) -> Vec<TextWatermark> {
    #[derive(Default)]
    struct Pending {
        style: String,
        fillcolor: Option<String>,
        fill_color: Option<String>,
        opacity: Option<f32>,
        text: Option<String>,
        tp_style: Option<String>,
        bold: bool,
        italic: bool,
        fit_path: bool,
    }
    fn vml_true(v: Option<String>) -> bool {
        matches!(v.as_deref(), Some("t" | "true" | "1" | "on"))
    }
    fn decl<'a>(style: &'a str, key: &str) -> Option<&'a str> {
        style.split(';').find_map(|part| {
            let (k, v) = part.split_once(':')?;
            (k.trim().eq_ignore_ascii_case(key)).then(|| v.trim())
        })
    }
    fn length_pt(v: &str) -> Option<f32> {
        let v = v.trim();
        let (num, unit) = if let Some(s) = v.strip_suffix("pt") {
            (s, 1.0)
        } else if let Some(s) = v.strip_suffix("in") {
            (s, 72.0)
        } else if let Some(s) = v.strip_suffix("cm") {
            (s, 72.0 / 2.54)
        } else if let Some(s) = v.strip_suffix("mm") {
            (s, 72.0 / 25.4)
        } else if let Some(s) = v.strip_suffix("px") {
            (s, 0.75)
        } else {
            (v, 1.0)
        };
        num.trim().parse::<f32>().ok().map(|n| n * unit)
    }
    fn opacity(v: &str) -> Option<f32> {
        let v = v.trim();
        let n = if let Some(p) = v.strip_suffix('%') {
            p.trim().parse::<f32>().ok()? / 100.0
        } else {
            v.parse::<f32>().ok()?
        };
        Some(n.clamp(0.0, 1.0))
    }
    fn named_color(v: &str) -> Option<u32> {
        let s = v.trim().trim_matches('"').trim_matches('\'');
        if let Some(c) = parse_color(s) {
            return Some(c);
        }
        match s.to_ascii_lowercase().as_str() {
            "black" => Some(0x000000),
            "white" => Some(0xFFFFFF),
            "silver" => Some(0xC0C0C0),
            "gray" | "grey" => Some(0x808080),
            "red" => Some(0xFF0000),
            "maroon" => Some(0x800000),
            "blue" => Some(0x0000FF),
            "navy" => Some(0x000080),
            "green" => Some(0x008000),
            "lime" => Some(0x00FF00),
            "yellow" => Some(0xFFFF00),
            "orange" => Some(0xFFA500),
            "purple" => Some(0x800080),
            "fuchsia" | "magenta" => Some(0xFF00FF),
            "aqua" | "cyan" => Some(0x00FFFF),
            "teal" => Some(0x008080),
            "olive" => Some(0x808000),
            _ => None,
        }
    }
    fn clean_font(v: &str) -> String {
        let first = v.split(',').next().unwrap_or(v).trim();
        first.trim_matches('"').trim_matches('\'').to_string()
    }

    let mut out = Vec::new();
    let mut pending: Option<Pending> = None;
    let mut r = reader(xml);
    let on_open = |e: &BytesStart<'_>, is_start: bool, pending: &mut Option<Pending>| {
        let name = e.local_name();
        if name.as_ref() == b"shape" {
            if is_start {
                *pending = Some(Pending {
                    style: attr(e, b"style").unwrap_or_default(),
                    fillcolor: attr(e, b"fillcolor"),
                    ..Pending::default()
                });
            }
        } else if let Some(p) = pending.as_mut() {
            if name.as_ref() == b"fill" {
                p.fill_color = attr(e, b"color").or_else(|| attr(e, b"fillcolor"));
                if let Some(v) = attr(e, b"opacity").or_else(|| attr(e, b"fill-opacity")) {
                    p.opacity = opacity(&v);
                }
            } else if name.as_ref() == b"textpath" {
                if let Some(s) = attr(e, b"string") {
                    p.text = Some(s);
                }
                if let Some(s) = attr(e, b"style") {
                    p.tp_style = Some(s);
                }
                if vml_true(attr(e, b"fitpath")) || vml_true(attr(e, b"trim")) {
                    p.fit_path = true;
                }
                if vml_true(attr(e, b"bold")) {
                    p.bold = true;
                }
                if vml_true(attr(e, b"italic")) {
                    p.italic = true;
                }
            }
        }
    };
    while let Ok(ev) = r.read_event() {
        match ev {
            Event::Start(e) => on_open(&e, true, &mut pending),
            Event::Empty(e) => on_open(&e, false, &mut pending),
            Event::End(e) => {
                if e.local_name().as_ref() == b"shape" {
                    if let Some(p) = pending.take() {
                        let width = decl(&p.style, "width").and_then(length_pt);
                        let height = decl(&p.style, "height").and_then(length_pt);
                        let text = p.text.unwrap_or_default();
                        if !text.is_empty() {
                            if let (Some(width), Some(height)) = (width, height) {
                                if width > 0.0 && height > 0.0 {
                                    let font = p
                                        .tp_style
                                        .as_deref()
                                        .and_then(|s| decl(s, "font-family"))
                                        .map(clean_font)
                                        .filter(|s| !s.is_empty());
                                    let weight_bold = p
                                        .tp_style
                                        .as_deref()
                                        .and_then(|s| decl(s, "font-weight"))
                                        .is_some_and(|v| {
                                            v.eq_ignore_ascii_case("bold") || v == "700"
                                        });
                                    let style_italic = p
                                        .tp_style
                                        .as_deref()
                                        .and_then(|s| decl(s, "font-style"))
                                        .is_some_and(|v| v.eq_ignore_ascii_case("italic"));
                                    let color = p
                                        .fillcolor
                                        .as_deref()
                                        .or(p.fill_color.as_deref())
                                        .and_then(named_color)
                                        .unwrap_or(0xC0C0C0);
                                    let rotation = decl(&p.style, "rotation")
                                        .and_then(|v| {
                                            v.trim_end_matches("deg").trim().parse::<f32>().ok()
                                        })
                                        .unwrap_or(0.0);
                                    let page_x = decl(&p.style, "mso-position-horizontal-relative")
                                        .is_some_and(|v| v.eq_ignore_ascii_case("page"));
                                    let page_y = decl(&p.style, "mso-position-vertical-relative")
                                        .is_some_and(|v| v.eq_ignore_ascii_case("page"));
                                    out.push(TextWatermark {
                                        text,
                                        font,
                                        color,
                                        alpha: p.opacity.unwrap_or(1.0),
                                        width,
                                        height,
                                        rotation,
                                        page_x,
                                        page_y,
                                        fit_path: p.fit_path,
                                        bold: p.bold || weight_bold,
                                        italic: p.italic || style_italic,
                                    });
                                }
                            }
                        }
                    }
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    out
}

/// Parse floating drawings (`wp:anchor`) from a header or footer part: pictures, rectangles,
/// straight connectors, and text boxes. Their `mc:AlternateContent` VML fallbacks and
/// `w:txbxContent` paragraphs are skipped by the regular part parser so text is not duplicated.
fn srgb_to_linear(v: f32) -> f32 {
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

fn linear_to_srgb(v: f32) -> f32 {
    if v <= 0.0031308 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    }
}

fn rgb_channels(rgb: u32) -> [f32; 3] {
    [
        ((rgb >> 16) & 0xff) as f32 / 255.0,
        ((rgb >> 8) & 0xff) as f32 / 255.0,
        (rgb & 0xff) as f32 / 255.0,
    ]
}

pub(crate) fn pack_rgb_channels(c: [f32; 3]) -> u32 {
    let ch = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
    (ch(c[0]) << 16) | (ch(c[1]) << 8) | ch(c[2])
}

/// DrawingML colour transforms are evaluated in linear RGB for tint/shade.
fn apply_tint(rgb: u32, val: f32) -> u32 {
    let f = (val / 100000.0).clamp(0.0, 1.0);
    let c = rgb_channels(rgb);
    pack_rgb_channels([
        linear_to_srgb(srgb_to_linear(c[0]) * f + (1.0 - f)),
        linear_to_srgb(srgb_to_linear(c[1]) * f + (1.0 - f)),
        linear_to_srgb(srgb_to_linear(c[2]) * f + (1.0 - f)),
    ])
}

fn apply_shade(rgb: u32, val: f32) -> u32 {
    let f = (val / 100000.0).clamp(0.0, 1.0);
    let c = rgb_channels(rgb);
    pack_rgb_channels([
        linear_to_srgb(srgb_to_linear(c[0]) * f),
        linear_to_srgb(srgb_to_linear(c[1]) * f),
        linear_to_srgb(srgb_to_linear(c[2]) * f),
    ])
}

pub(crate) fn rgb_to_hsl(rgb: u32) -> (f32, f32, f32) {
    let [r, g, b] = rgb_channels(rgb);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) * 0.5;
    if (max - min).abs() < 1e-6 {
        return (0.0, 0.0, l);
    }
    let d = max - min;
    let s = if l > 0.5 {
        d / (2.0 - max - min)
    } else {
        d / (max + min)
    };
    let mut h = if max == r {
        (g - b) / d + if g < b { 6.0 } else { 0.0 }
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    h /= 6.0;
    (h, s, l)
}

fn hue_to_rgb(p: f32, q: f32, mut t: f32) -> f32 {
    if t < 0.0 {
        t += 1.0;
    }
    if t > 1.0 {
        t -= 1.0;
    }
    if t < 1.0 / 6.0 {
        p + (q - p) * 6.0 * t
    } else if t < 0.5 {
        q
    } else if t < 2.0 / 3.0 {
        p + (q - p) * (2.0 / 3.0 - t) * 6.0
    } else {
        p
    }
}

pub(crate) fn hsl_to_rgb(h: f32, s: f32, l: f32) -> [f32; 3] {
    if s <= 1e-6 {
        return [l, l, l];
    }
    let q = if l < 0.5 {
        l * (1.0 + s)
    } else {
        l + s - l * s
    };
    let p = 2.0 * l - q;
    [
        hue_to_rgb(p, q, h + 1.0 / 3.0),
        hue_to_rgb(p, q, h),
        hue_to_rgb(p, q, h - 1.0 / 3.0),
    ]
}

fn apply_hsl_mod(rgb: u32, name: &[u8], val: f32) -> u32 {
    let (mut h, mut s, mut l) = rgb_to_hsl(rgb);
    match name {
        b"lumMod" => l *= val / 100000.0,
        b"lumOff" => l += val / 100000.0,
        b"satMod" => s *= val / 100000.0,
        b"satOff" => s += val / 100000.0,
        _ => {}
    }
    s = s.clamp(0.0, 1.0);
    l = l.clamp(0.0, 1.0);
    h = h.rem_euclid(1.0);
    pack_rgb_channels(hsl_to_rgb(h, s, l))
}

pub fn parse_header_shapes(
    xml: &str,
    styles: &StyleTable,
    theme: &Theme,
    media: &HashMap<String, usize>,
    links: &HashMap<String, String>,
) -> Vec<HeaderShape> {
    parse_drawing_shapes(xml, styles, theme, media, links, false)
}

fn parse_line_end(e: &BytesStart<'_>) -> LineEnd {
    let kind = match attr(e, b"type").as_deref() {
        None | Some("none") => LineEndKind::None,
        Some("triangle") => LineEndKind::Triangle,
        Some("stealth") => LineEndKind::Stealth,
        Some("diamond") => LineEndKind::Diamond,
        Some("oval") => LineEndKind::Oval,
        Some("arrow") => LineEndKind::Arrow,
        _ => LineEndKind::Unknown,
    };
    let size = |key: &[u8]| match attr(e, key).as_deref() {
        Some("sm") => Some(2.),
        None | Some("med") => Some(3.),
        Some("lg") => Some(5.),
        _ => None,
    };
    match (size(b"w"), size(b"len")) {
        (Some(width), Some(length)) => LineEnd {
            kind,
            width,
            length,
        },
        _ => LineEnd {
            kind: LineEndKind::Unknown,
            ..Default::default()
        },
    }
}

fn parse_drawing_shapes(
    xml: &str,
    styles: &StyleTable,
    theme: &Theme,
    media: &HashMap<String, usize>,
    links: &HashMap<String, String>,
    allow_inline: bool,
) -> Vec<HeaderShape> {
    #[derive(Default)]
    struct Build {
        shape: HeaderShape,
        prst: String,
        rid: String,
        has_txbx: bool,
        ln_w: Option<f32>,
        color_slot: u8,
        color_rgb: Option<u32>,
        color_alpha: f32,
        pos: u8,
    }
    fn from_name(s: Option<String>) -> AnchorFrom {
        match s.as_deref().map(str::trim) {
            Some("page") => AnchorFrom::Page,
            Some("margin") => AnchorFrom::Margin,
            Some("column") => AnchorFrom::Column,
            Some("paragraph") => AnchorFrom::Paragraph,
            Some("line") => AnchorFrom::Line,
            Some("character") => AnchorFrom::Character,
            Some("leftMargin") => AnchorFrom::LeftMargin,
            Some("rightMargin") => AnchorFrom::RightMargin,
            Some("topMargin") => AnchorFrom::TopMargin,
            Some("bottomMargin") => AnchorFrom::BottomMargin,
            Some("insideMargin") => AnchorFrom::InsideMargin,
            Some("outsideMargin") => AnchorFrom::OutsideMargin,
            Some("") | None => AnchorFrom::Margin,
            Some(_) => AnchorFrom::Other,
        }
    }
    fn align_name(v: &str) -> Option<AnchorAlign> {
        match v.trim() {
            "left" => Some(AnchorAlign::Left),
            "center" => Some(AnchorAlign::Center),
            "right" => Some(AnchorAlign::Right),
            "top" => Some(AnchorAlign::Top),
            "bottom" => Some(AnchorAlign::Bottom),
            "inside" => Some(AnchorAlign::Inside),
            "outside" => Some(AnchorAlign::Outside),
            _ => None,
        }
    }
    fn emu(v: Option<String>) -> Option<f32> {
        v.and_then(|s| s.trim().parse::<f32>().ok())
            .map(|n| n / 12700.0)
    }
    fn truthy(v: Option<String>) -> bool {
        matches!(v.as_deref(), Some("1" | "true" | "on"))
    }
    let apply_color = |b: &mut Build, name: &[u8], e: &BytesStart| match name {
        b"srgbClr" => {
            if b.color_slot != 0 {
                b.color_rgb = attr(e, b"val").and_then(|v| parse_color(&v));
                b.color_alpha = 1.0;
            }
        }
        b"schemeClr" => {
            if b.color_slot != 0 {
                b.color_rgb = attr(e, b"val").and_then(|v| theme.scheme_color(&v));
                b.color_alpha = 1.0;
            }
        }
        b"sysClr" => {
            if b.color_slot != 0 {
                b.color_rgb = attr(e, b"lastClr").and_then(|v| parse_color(&v));
                b.color_alpha = 1.0;
            }
        }
        b"tint" if b.color_slot != 0 => {
            if let (Some(rgb), Some(v)) = (
                b.color_rgb,
                attr(e, b"val").and_then(|s| s.parse::<f32>().ok()),
            ) {
                b.color_rgb = Some(apply_tint(rgb, v));
            }
        }
        b"shade" if b.color_slot != 0 => {
            if let (Some(rgb), Some(v)) = (
                b.color_rgb,
                attr(e, b"val").and_then(|s| s.parse::<f32>().ok()),
            ) {
                b.color_rgb = Some(apply_shade(rgb, v));
            }
        }
        b"lumMod" | b"lumOff" | b"satMod" | b"satOff" if b.color_slot != 0 => {
            if let (Some(rgb), Some(v)) = (
                b.color_rgb,
                attr(e, b"val").and_then(|s| s.parse::<f32>().ok()),
            ) {
                b.color_rgb = Some(apply_hsl_mod(rgb, name, v));
            }
        }
        b"alpha" if b.color_slot != 0 => {
            if let Some(a) = attr(e, b"val").and_then(|s| s.parse::<f32>().ok()) {
                b.color_alpha = (a / 100000.0).clamp(0.0, 1.0);
            }
        }
        _ => {}
    };
    let apply_src_rect = |b: &mut Build, e: &BytesStart| {
        let frac = |k: &[u8]| {
            attr(e, k)
                .and_then(|v| v.trim().parse::<f32>().ok())
                .map(|v| (v / 100000.0).max(0.0))
                .unwrap_or(0.0)
        };
        b.shape.crop = [frac(b"l"), frac(b"t"), frac(b"r"), frac(b"b")];
    };
    let mut out = Vec::new();
    let mut cur: Option<Build> = None;
    let mut path: Vec<Vec<u8>> = Vec::new();
    // Shapes are anchored to the paragraph that contains their run. Keep the same
    // top-level paragraph numbering as the header/footer block parser; paragraphs in
    // tables and text-box contents are not standalone region blocks.
    let mut para_count = 0usize;
    let mut current_para = 0usize;
    let mut table_depth = 0u32;
    let mut r = reader(xml);
    while let Ok(ev) = r.read_event() {
        match ev {
            Event::Start(e) => {
                let name = e.local_name().as_ref().to_vec();
                if cur.is_none() {
                    match name.as_slice() {
                        b"tbl" => table_depth = table_depth.saturating_add(1),
                        b"p" if table_depth == 0 => {
                            current_para = para_count;
                            para_count += 1;
                        }
                        _ => {}
                    }
                    if name == b"anchor" || (allow_inline && name == b"inline") {
                        let mut b = Build::default();
                        b.shape.anchor_para = current_para;
                        b.shape.insets = [7.2, 3.6, 7.2, 3.6];
                        b.color_alpha = 1.0;
                        b.shape.behind = truthy(attr(&e, b"behindDoc"));
                        b.shape.z_order = attr(&e, b"relativeHeight")
                            .and_then(|v| v.parse().ok())
                            .unwrap_or(0);
                        cur = Some(b);
                        path.push(name);
                    }
                    continue;
                }
                if name == b"txbxContent" {
                    if let Some(b) = cur.as_mut() {
                        let raw = r
                            .read_text(e.name())
                            .map(|c| c.into_owned())
                            .unwrap_or_default();
                        let wrapped = format!("<w:hdr>{raw}</w:hdr>");
                        let d = parse_document_with_links(&wrapped, styles, theme, media, links);
                        b.shape.text = d.blocks;
                        b.has_txbx = true;
                    }
                    continue;
                }
                let parent = path.last().map(Vec::as_slice).unwrap_or(b"");
                let b = cur.as_mut().unwrap();
                apply_color(b, &name, &e);
                if name == b"srcRect" {
                    apply_src_rect(b, &e);
                }
                match name.as_slice() {
                    b"positionH" => {
                        b.pos = 1;
                        b.shape.from_h = from_name(attr(&e, b"relativeFrom"));
                        b.shape.align_h = None;
                        b.shape.off_h = 0.0;
                    }
                    b"positionV" => {
                        b.pos = 2;
                        b.shape.from_v = from_name(attr(&e, b"relativeFrom"));
                        b.shape.align_v = None;
                        b.shape.off_v = 0.0;
                    }
                    b"posOffset" => {
                        let t = next_text(&mut r).unwrap_or_default();
                        if let Ok(n) = t.trim().parse::<f32>() {
                            let v = n / 12700.0;
                            if b.pos == 1 {
                                b.shape.off_h = v;
                            } else if b.pos == 2 {
                                b.shape.off_v = v;
                            }
                        }
                    }
                    b"align" => {
                        let t = next_text(&mut r).unwrap_or_default();
                        if let Some(a) = align_name(&t) {
                            if b.pos == 1 {
                                b.shape.align_h = Some(a);
                            } else if b.pos == 2 {
                                b.shape.align_v = Some(a);
                            }
                        }
                    }
                    b"extent" => {
                        let cx = emu(attr(&e, b"cx"));
                        let cy = emu(attr(&e, b"cy"));
                        if let (Some(cx), Some(cy)) = (cx, cy) {
                            b.shape.w = cx;
                            b.shape.h = cy;
                        }
                    }
                    b"effectExtent" => {
                        b.shape.effect = [
                            emu(attr(&e, b"l")).unwrap_or(0.0),
                            emu(attr(&e, b"t")).unwrap_or(0.0),
                            emu(attr(&e, b"r")).unwrap_or(0.0),
                            emu(attr(&e, b"b")).unwrap_or(0.0),
                        ];
                    }
                    b"xfrm" => {
                        if let Some(rot) = attr(&e, b"rot").and_then(|v| v.parse::<f32>().ok()) {
                            b.shape.rotation = rot / 60000.0;
                        }
                        if truthy(attr(&e, b"flipH")) {
                            b.shape.flip_h = true;
                        }
                        if truthy(attr(&e, b"flipV")) {
                            b.shape.flip_v = true;
                        }
                    }
                    b"blip" => {
                        if let Some(v) = attr(&e, b"embed") {
                            b.rid = v;
                        }
                    }
                    b"svgBlip" => {
                        if let Some(v) = attr(&e, b"embed") {
                            if media.contains_key(&v) {
                                b.rid = v;
                            }
                        }
                    }
                    b"prstGeom" => {
                        if let Some(v) = attr(&e, b"prst") {
                            b.prst = v;
                        }
                    }
                    b"bodyPr" => {
                        for (k, i) in [(b"lIns", 0), (b"tIns", 1), (b"rIns", 2), (b"bIns", 3)] {
                            if let Some(v) = emu(attr(&e, k)) {
                                b.shape.insets[i] = v;
                            }
                        }
                        b.shape.vert_anchor = match attr(&e, b"anchor").as_deref() {
                            Some("ctr" | "center" | "middle") => 1,
                            Some("b" | "bottom") => 2,
                            _ => 0,
                        };
                    }
                    b"headEnd" if parent == b"ln" => b.shape.head_end = parse_line_end(&e),
                    b"tailEnd" if parent == b"ln" => b.shape.tail_end = parse_line_end(&e),
                    b"ln" => {
                        if let Some(w) = emu(attr(&e, b"w")) {
                            b.ln_w = Some(w);
                            b.shape.stroke_w = w;
                        }
                    }
                    b"solidFill" => {
                        if parent == b"ln" {
                            b.color_slot = 2;
                        } else if parent == b"spPr" {
                            b.color_slot = 1;
                        } else {
                            b.color_slot = 0;
                        }
                        b.color_rgb = None;
                        b.color_alpha = 1.0;
                    }
                    b"noFill" => {
                        if parent == b"ln" {
                            b.shape.stroke = None;
                        } else if parent == b"spPr" {
                            b.shape.fill = None;
                        }
                    }
                    _ => {}
                }
                path.push(name);
            }
            Event::Empty(e) => {
                let name = e.local_name().as_ref().to_vec();
                if cur.is_none() {
                    if name == b"p" && table_depth == 0 {
                        current_para = para_count;
                        para_count += 1;
                    }
                    continue;
                }
                let Some(b) = cur.as_mut() else { continue };
                let parent = path.last().map(Vec::as_slice).unwrap_or(b"");
                apply_color(b, &name, &e);
                if name == b"srcRect" {
                    apply_src_rect(b, &e);
                }
                match name.as_slice() {
                    b"extent" => {
                        let cx = emu(attr(&e, b"cx"));
                        let cy = emu(attr(&e, b"cy"));
                        if let (Some(cx), Some(cy)) = (cx, cy) {
                            b.shape.w = cx;
                            b.shape.h = cy;
                        }
                    }
                    b"effectExtent" => {
                        b.shape.effect = [
                            emu(attr(&e, b"l")).unwrap_or(0.0),
                            emu(attr(&e, b"t")).unwrap_or(0.0),
                            emu(attr(&e, b"r")).unwrap_or(0.0),
                            emu(attr(&e, b"b")).unwrap_or(0.0),
                        ];
                    }
                    b"xfrm" => {
                        if let Some(rot) = attr(&e, b"rot").and_then(|v| v.parse::<f32>().ok()) {
                            b.shape.rotation = rot / 60000.0;
                        }
                        if truthy(attr(&e, b"flipH")) {
                            b.shape.flip_h = true;
                        }
                        if truthy(attr(&e, b"flipV")) {
                            b.shape.flip_v = true;
                        }
                    }
                    b"blip" => {
                        if let Some(v) = attr(&e, b"embed") {
                            b.rid = v;
                        }
                    }
                    b"svgBlip" => {
                        if let Some(v) = attr(&e, b"embed") {
                            if media.contains_key(&v) {
                                b.rid = v;
                            }
                        }
                    }
                    b"prstGeom" => {
                        if let Some(v) = attr(&e, b"prst") {
                            b.prst = v;
                        }
                    }
                    b"bodyPr" => {
                        for (k, i) in [(b"lIns", 0), (b"tIns", 1), (b"rIns", 2), (b"bIns", 3)] {
                            if let Some(v) = emu(attr(&e, k)) {
                                b.shape.insets[i] = v;
                            }
                        }
                        b.shape.vert_anchor = match attr(&e, b"anchor").as_deref() {
                            Some("ctr" | "center" | "middle") => 1,
                            Some("b" | "bottom") => 2,
                            _ => 0,
                        };
                    }
                    b"headEnd" if parent == b"ln" => b.shape.head_end = parse_line_end(&e),
                    b"tailEnd" if parent == b"ln" => b.shape.tail_end = parse_line_end(&e),
                    b"ln" => {
                        if let Some(w) = emu(attr(&e, b"w")) {
                            b.ln_w = Some(w);
                            b.shape.stroke_w = w;
                        }
                    }
                    b"noFill" => {
                        if parent == b"ln" {
                            b.shape.stroke = None;
                        } else if parent == b"spPr" {
                            b.shape.fill = None;
                        }
                    }
                    _ => {}
                }
            }
            Event::Text(_) | Event::CData(_) => {}
            Event::End(e) => {
                if cur.is_none() {
                    if local_end(e.name().as_ref()) == b"tbl" {
                        table_depth = table_depth.saturating_sub(1);
                    }
                    continue;
                }
                let name = local_end(e.name().as_ref());
                if name == b"anchor" || (allow_inline && name == b"inline") {
                    path.pop();
                    if let Some(b) = cur.take() {
                        let mut sh = b.shape;
                        if !b.rid.is_empty() {
                            if let Some(&id) = media.get(&b.rid) {
                                if sh.w > 0.0 && sh.h > 0.0 {
                                    sh.kind = HeaderShapeKind::Picture;
                                    sh.image = Some(id);
                                    out.push(sh);
                                }
                            }
                        } else if matches!(b.prst.as_str(), "line" | "straightConnector1") {
                            // Horizontal and vertical lines legitimately have one zero extent.
                            if sh.w.is_finite()
                                && sh.h.is_finite()
                                && sh.w >= 0.0
                                && sh.h >= 0.0
                                && (sh.w > 0.0 || sh.h > 0.0)
                            {
                                sh.kind = HeaderShapeKind::Line;
                                out.push(sh);
                            }
                        } else if sh.w <= 0.0 || sh.h <= 0.0 {
                            // Degenerate non-line shape; ignore.
                        } else if matches!(b.prst.as_str(), "triangle" | "rightArrow" | "star5") {
                            sh.kind = match b.prst.as_str() {
                                "rightArrow" => HeaderShapeKind::RightArrow,
                                "star5" => HeaderShapeKind::Star5,
                                _ => HeaderShapeKind::Triangle,
                            };
                            out.push(sh);
                        } else if b.has_txbx || !sh.text.is_empty() {
                            sh.kind = HeaderShapeKind::TextBox;
                            out.push(sh);
                        } else if b.prst.is_empty() || b.prst == "rect" {
                            sh.kind = HeaderShapeKind::Rect;
                            out.push(sh);
                        } else if b.prst == "ellipse" {
                            sh.kind = HeaderShapeKind::Ellipse;
                            out.push(sh);
                        } else if b.prst == "roundRect" {
                            sh.kind = HeaderShapeKind::RoundRect;
                            out.push(sh);
                        }
                    }
                    continue;
                }
                if name == b"solidFill" && path.last().is_some_and(|p| p == b"solidFill") {
                    path.pop();
                    let b = cur.as_mut().unwrap();
                    if b.color_slot != 0 {
                        if let Some(rgb) = b.color_rgb.take() {
                            let c = ShapeColor {
                                rgb,
                                alpha: b.color_alpha,
                            };
                            if b.color_slot == 1 {
                                b.shape.fill = Some(c);
                            } else if b.color_slot == 2 {
                                b.shape.stroke = Some(c);
                            }
                        }
                        b.color_slot = 0;
                    }
                    continue;
                }
                if name == b"ln" && path.last().is_some_and(|p| p == b"ln") {
                    path.pop();
                    let b = cur.as_mut().unwrap();
                    if let Some(w) = b.ln_w.take() {
                        b.shape.stroke_w = w;
                    }
                    continue;
                }
                if path.last().is_some_and(|p| *p == name) {
                    path.pop();
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    out
}

#[derive(Default)]
struct VmlAlternate {
    has_drawing: bool,
    shapes: Vec<HeaderShape>,
}

fn vml_style<'a>(style: &'a str, key: &str) -> Option<&'a str> {
    for part in style.split(';') {
        if let Some((k, v)) = part.split_once(':') {
            if k.trim().eq_ignore_ascii_case(key) {
                return Some(v.trim());
            }
        }
    }
    None
}

fn vml_len(v: &str) -> Option<f32> {
    let s = v.trim();
    let lower = s.to_ascii_lowercase();
    let (number, unit) = ["pt", "px", "in", "cm", "mm", "pc"]
        .iter()
        .find_map(|u| lower.strip_suffix(u).map(|n| (n, *u)))
        .unwrap_or((lower.as_str(), "pt"));
    let n = number.trim().parse::<f32>().ok()?;
    Some(match unit {
        "px" => n * 72.0 / 96.0,
        "in" => n * 72.0,
        "cm" => n * 72.0 / 2.54,
        "mm" => n * 72.0 / 25.4,
        "pc" => n * 12.0,
        _ => n,
    })
}

fn vml_color(v: &str) -> Option<u32> {
    if let Some(rgb) = parse_color(v) {
        return Some(rgb);
    }
    match v.trim().to_ascii_lowercase().as_str() {
        "black" => Some(0x000000),
        "white" => Some(0xffffff),
        "red" => Some(0xff0000),
        "green" => Some(0x008000),
        "lime" => Some(0x00ff00),
        "blue" => Some(0x0000ff),
        "yellow" => Some(0xffff00),
        "cyan" | "aqua" => Some(0x00ffff),
        "magenta" | "fuchsia" => Some(0xff00ff),
        "gray" | "grey" => Some(0x808080),
        "silver" => Some(0xc0c0c0),
        "maroon" => Some(0x800000),
        "navy" => Some(0x000080),
        "purple" => Some(0x800080),
        "teal" => Some(0x008080),
        "orange" => Some(0xffa500),
        _ => None,
    }
}

fn vml_alpha(v: Option<String>) -> f32 {
    let Some(v) = v else { return 1.0 };
    let s = v.trim();
    let percent = s.ends_with('%');
    let n = s.trim_end_matches('%').trim().parse::<f32>().ok();
    n.map(|n| {
        let n = if percent { n / 100.0 } else { n };
        n.clamp(0.0, 1.0)
    })
    .unwrap_or(1.0)
}

fn vml_pair(v: Option<String>) -> Option<(f32, f32)> {
    let v = v?;
    let (x, y) = v.split_once(',')?;
    Some((vml_len(x)?, vml_len(y)?))
}

fn vml_round_radius(e: &BytesStart<'_>, style: &str, w: f32, h: f32) -> f32 {
    let short = w.min(h).max(0.0);
    let raw = attr(e, b"arcsize").or_else(|| vml_style(style, "arcsize").map(str::to_owned));
    let Some(raw) = raw else { return short * 0.2 };
    let s = raw.trim();
    let radius = if let Some(percent) = s.strip_suffix('%') {
        percent
            .trim()
            .parse::<f32>()
            .ok()
            .map(|n| short * n / 100.0)
    } else if let Ok(n) = s.parse::<f32>() {
        Some(if n <= 1.0 { short * n } else { n })
    } else {
        vml_len(s)
    };
    radius.unwrap_or(short * 0.2).clamp(0.0, short * 0.5)
}

fn vml_shape(e: &BytesStart<'_>, kind: HeaderShapeKind, anchor_para: usize) -> Option<HeaderShape> {
    let style = attr(e, b"style").unwrap_or_default();
    let mut x = vml_style(&style, "left")
        .or_else(|| vml_style(&style, "margin-left"))
        .and_then(vml_len)
        .unwrap_or(0.0);
    let mut y = vml_style(&style, "top")
        .or_else(|| vml_style(&style, "margin-top"))
        .and_then(vml_len)
        .unwrap_or(0.0);
    let mut w = vml_style(&style, "width").and_then(vml_len).unwrap_or(0.0);
    let mut h = vml_style(&style, "height").and_then(vml_len).unwrap_or(0.0);
    let mut flip_h = vml_style(&style, "flip").is_some_and(|v| v.contains('x'));
    let mut flip_v = vml_style(&style, "flip").is_some_and(|v| v.contains('y'));
    if kind == HeaderShapeKind::Line {
        if let (Some((x1, y1)), Some((x2, y2))) =
            (vml_pair(attr(e, b"from")), vml_pair(attr(e, b"to")))
        {
            x = x1.min(x2);
            y = y1.min(y2);
            w = (x2 - x1).abs();
            h = (y2 - y1).abs();
            flip_h = x2 < x1;
            flip_v = y2 < y1;
        }
        if w <= 0.0 && h <= 0.0 {
            return None;
        }
    } else if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let from_h = match vml_style(&style, "mso-position-horizontal-relative") {
        Some("page") => AnchorFrom::Page,
        Some("margin") => AnchorFrom::Margin,
        Some("column") | Some("text") => AnchorFrom::Column,
        Some("char") => AnchorFrom::Character,
        _ => AnchorFrom::Page,
    };
    let from_v = match vml_style(&style, "mso-position-vertical-relative") {
        Some("page") => AnchorFrom::Page,
        Some("margin") => AnchorFrom::Margin,
        Some("text") | Some("paragraph") => AnchorFrom::Paragraph,
        Some("line") => AnchorFrom::Line,
        _ => AnchorFrom::Page,
    };
    let filled = attr(e, b"filled")
        .map(|v| {
            !matches!(
                v.trim().to_ascii_lowercase().as_str(),
                "f" | "false" | "0" | "off"
            )
        })
        .unwrap_or(true)
        && attr(e, b"fillcolor")
            .as_deref()
            .map(|v| !v.eq_ignore_ascii_case("none"))
            .unwrap_or(true);
    let stroked = attr(e, b"stroked")
        .map(|v| {
            !matches!(
                v.trim().to_ascii_lowercase().as_str(),
                "f" | "false" | "0" | "off"
            )
        })
        .unwrap_or(true);
    let fill = if kind != HeaderShapeKind::Line && filled {
        Some(ShapeColor {
            rgb: attr(e, b"fillcolor")
                .as_deref()
                .and_then(vml_color)
                .unwrap_or(0xffffff),
            alpha: vml_alpha(attr(e, b"fillopacity")),
        })
    } else {
        None
    };
    let stroke = if stroked {
        Some(ShapeColor {
            rgb: attr(e, b"strokecolor")
                .as_deref()
                .and_then(vml_color)
                .unwrap_or(0x000000),
            alpha: vml_alpha(attr(e, b"strokeopacity")),
        })
    } else {
        None
    };
    let stroke_w = if stroke.is_some() {
        attr(e, b"strokeweight")
            .as_deref()
            .and_then(vml_len)
            .unwrap_or(0.75)
    } else {
        0.0
    };
    let round_radius = if kind == HeaderShapeKind::RoundRect {
        vml_round_radius(e, &style, w, h)
    } else {
        0.0
    };
    Some(HeaderShape {
        kind,
        from_h,
        from_v,
        anchor_para,
        off_h: x,
        off_v: y,
        align_h: match vml_style(&style, "mso-position-horizontal") {
            Some("center") => Some(AnchorAlign::Center),
            Some("right") => Some(AnchorAlign::Right),
            Some("left") => Some(AnchorAlign::Left),
            _ => None,
        },
        align_v: match vml_style(&style, "mso-position-vertical") {
            Some("center") => Some(AnchorAlign::Center),
            Some("bottom") => Some(AnchorAlign::Bottom),
            Some("top") => Some(AnchorAlign::Top),
            _ => None,
        },
        w,
        h,
        rotation: vml_style(&style, "rotation")
            .and_then(|v| v.trim().parse::<f32>().ok())
            .unwrap_or(0.0),
        flip_h,
        flip_v,
        fill,
        stroke,
        stroke_w,
        round_radius,
        ..Default::default()
    })
}

/// VML textboxes are not covered by the legacy rectangle/line painter.
/// Count only selected textboxes (DrawingML choices win, as in parse_vml_shapes).
pub(crate) fn unsupported_hf_vml_textboxes(xml: &str) -> usize {
    let mut r = reader(xml);
    let mut alts: Vec<(bool, usize)> = Vec::new();
    let mut pict = 0usize;
    let mut count = 0usize;
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) => match local_end(e.name().as_ref()).as_slice() {
                b"AlternateContent" => alts.push((false, 0)),
                b"drawing" => {
                    if let Some(a) = alts.last_mut() {
                        a.0 = true;
                    }
                }
                b"pict" => pict += 1,
                b"txbxContent" if pict > 0 => {
                    if let Some(a) = alts.last_mut() {
                        a.1 += 1;
                    } else {
                        count += 1;
                    }
                }
                _ => {}
            },
            Ok(Event::End(e)) => match local_end(e.name().as_ref()).as_slice() {
                b"pict" => pict = pict.saturating_sub(1),
                b"AlternateContent" => {
                    if let Some((false, n)) = alts.pop() {
                        if let Some(a) = alts.last_mut() {
                            a.1 += n;
                        } else {
                            count += n;
                        }
                    }
                }
                _ => {}
            },
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    count
}

/// Parse legacy VML rectangles, ovals, rounded rectangles, and lines in a header/footer.
/// DrawingML choices win over VML fallbacks in `mc:AlternateContent`.
pub fn parse_vml_shapes(xml: &str) -> Vec<HeaderShape> {
    let mut r = reader(xml);
    let mut out = Vec::new();
    let mut alts: Vec<VmlAlternate> = Vec::new();
    let mut para_count = 0usize;
    let mut current_para = 0usize;
    let mut table_depth = 0u32;
    let mut txbx_depth = 0u32;
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) => {
                let name = local_end(e.name().as_ref());
                match name.as_slice() {
                    b"AlternateContent" => alts.push(VmlAlternate::default()),
                    b"drawing" => {
                        if let Some(a) = alts.last_mut() {
                            a.has_drawing = true;
                        }
                    }
                    b"tbl" => table_depth += 1,
                    b"txbxContent" => txbx_depth += 1,
                    b"p" if alts.is_empty() && table_depth == 0 && txbx_depth == 0 => {
                        current_para = para_count;
                        para_count += 1;
                    }
                    b"rect" | b"roundrect" | b"oval" | b"line" if txbx_depth == 0 => {
                        let kind = match name.as_slice() {
                            b"roundrect" => HeaderShapeKind::RoundRect,
                            b"oval" => HeaderShapeKind::Ellipse,
                            b"line" => HeaderShapeKind::Line,
                            _ => HeaderShapeKind::Rect,
                        };
                        if let Some(sh) = vml_shape(&e, kind, current_para) {
                            if let Some(a) = alts.last_mut() {
                                a.shapes.push(sh);
                            } else {
                                out.push(sh);
                            }
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Empty(e)) => {
                let name = local_end(e.name().as_ref());
                match name.as_slice() {
                    b"drawing" => {
                        if let Some(a) = alts.last_mut() {
                            a.has_drawing = true;
                        }
                    }
                    b"p" if alts.is_empty() && table_depth == 0 && txbx_depth == 0 => {
                        current_para = para_count;
                        para_count += 1;
                    }
                    b"rect" | b"roundrect" | b"oval" | b"line" if txbx_depth == 0 => {
                        let kind = match name.as_slice() {
                            b"roundrect" => HeaderShapeKind::RoundRect,
                            b"oval" => HeaderShapeKind::Ellipse,
                            b"line" => HeaderShapeKind::Line,
                            _ => HeaderShapeKind::Rect,
                        };
                        if let Some(sh) = vml_shape(&e, kind, current_para) {
                            if let Some(a) = alts.last_mut() {
                                a.shapes.push(sh);
                            } else {
                                out.push(sh);
                            }
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::End(e)) => match local_end(e.name().as_ref()).as_slice() {
                b"AlternateContent" => {
                    if let Some(a) = alts.pop() {
                        if !a.has_drawing {
                            for sh in a.shapes {
                                if let Some(parent) = alts.last_mut() {
                                    parent.shapes.push(sh);
                                } else {
                                    out.push(sh);
                                }
                            }
                        }
                    }
                }
                b"tbl" => table_depth = table_depth.saturating_sub(1),
                b"txbxContent" => txbx_depth = txbx_depth.saturating_sub(1),
                _ => {}
            },
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    out
}

/// Parse with optional list numbering applied once as runs and indents.
pub fn parse_document_full(
    xml: &str,
    styles: &StyleTable,
    theme: &Theme,
    media: &HashMap<String, usize>,
    links: &HashMap<String, String>,
    numbering: Option<Numbering>,
) -> Doc {
    parse_document_inner(
        xml,
        styles,
        theme,
        media,
        links,
        numbering,
        StoryParseKind::Fragment,
    )
}

pub(crate) fn parse_main_document_full(
    xml: &str,
    styles: &StyleTable,
    theme: &Theme,
    media: &HashMap<String, usize>,
    links: &HashMap<String, String>,
    numbering: Option<Numbering>,
) -> Doc {
    parse_document_inner(
        xml,
        styles,
        theme,
        media,
        links,
        numbering,
        StoryParseKind::MainBody,
    )
}

/// Header/footer part parse: floating drawings and their fallbacks are left out of the text flow;
/// `parse_header_shapes` handles them separately.
pub fn parse_hf_part_with_links(
    xml: &str,
    styles: &StyleTable,
    theme: &Theme,
    media: &HashMap<String, usize>,
    links: &HashMap<String, String>,
) -> Doc {
    parse_document_inner(
        xml,
        styles,
        theme,
        media,
        links,
        None,
        StoryParseKind::HeaderFooter,
    )
}

#[derive(Clone, Copy)]
enum StoryParseKind {
    Fragment,
    MainBody,
    HeaderFooter,
    FootnoteSeparator,
}

fn parse_document_inner(
    xml: &str,
    styles: &StyleTable,
    theme: &Theme,
    media: &HashMap<String, usize>,
    links: &HashMap<String, String>,
    numbering: Option<Numbering>,
    story: StoryParseKind,
) -> Doc {
    let separator = matches!(story, StoryParseKind::FootnoteSeparator);
    let hf = separator || matches!(story, StoryParseKind::HeaderFooter);
    let main_body_fields = matches!(story, StoryParseKind::MainBody);
    // The section-id rows are sized against the parsed sections below. Without
    // any endnote reference, the scan can only produce empty rows and no marks.
    // A substring match is deliberately conservative, including arbitrary prefixes.
    let (endnote_order, endnote_marks, endnote_sec_ids) = if xml.contains("endnoteReference") {
        endnote_plan(xml)
    } else {
        Default::default()
    };
    let mut st = State::new(theme, media, links);
    st.update_page_fields = hf;
    st.in_separator = separator;
    st.main_body_fields = main_body_fields;
    if xml.contains("bookmarkStart") {
        let mut scan = reader(xml);
        while let Ok(ev) = scan.read_event() {
            match ev {
                Event::Start(e) | Event::Empty(e)
                    if e.local_name().as_ref() == b"bookmarkStart" =>
                {
                    if let Some(name) = attr(&e, b"name") {
                        st.bookmark_names.insert(name);
                    }
                }
                Event::Eof => break,
                _ => {}
            }
        }
    }
    st.num_state = numbering.map(NumState::new);
    st.endnote_marks = endnote_marks.clone();
    let mut body_open = false;
    let mut skip_alt = 0u32;
    let mut skip_anchor = 0u32;
    let mut skip_txbx = 0u32;
    let mut opaque = 0usize;
    let mut r = reader(xml);
    while let Ok(ev) = r.read_event() {
        match ev {
            Event::Start(e) => {
                let name = e.local_name().into_inner();
                if hf && (skip_alt > 0 || skip_anchor > 0 || skip_txbx > 0) {
                    match name {
                        b"AlternateContent" if skip_alt > 0 => skip_alt += 1,
                        b"anchor" if skip_anchor > 0 => skip_anchor += 1,
                        b"txbxContent" if skip_txbx > 0 => skip_txbx += 1,
                        _ => {}
                    }
                    continue;
                }
                if hf {
                    match name {
                        b"AlternateContent" => {
                            skip_alt = 1;
                            continue;
                        }
                        b"anchor" => {
                            skip_anchor = 1;
                            st.img = None;
                            continue;
                        }
                        b"txbxContent" => {
                            skip_txbx = 1;
                            continue;
                        }
                        _ => {}
                    }
                }
                // Header and footer parts root at hdr/ftr, with no body wrapper.
                if name == b"body" || name == b"hdr" || name == b"ftr" {
                    body_open = true;
                    continue;
                }
                if body_open && matches!(name, b"object" | b"pict" | b"altChunk") {
                    opaque += 1;
                }
                if body_open && matches!(name, b"oMath" | b"oMathPara") {
                    let (math, partial, align) = crate::math::read(&mut r, &e, &st.theme);
                    if let Some(pb) = st.para.as_mut() {
                        let mut text = String::new();
                        math.chars(&mut text);
                        let mut format = pb.run_base_fmt.clone();
                        format.font_ascii = Some("__ream_native_math__".into());
                        format.font_ea = Some("__ream_native_math__".into());
                        if let Some(a) = align {
                            if pb.runs.is_empty() {
                                pb.align = a;
                            } else {
                                st.dropped += 1;
                            }
                        }
                        pb.runs.push(Run {
                            math: Some(Box::new(math)),
                            text,
                            format,
                            ..Run::default()
                        });
                        if !partial && opaque == 0 && st.run.is_none() {
                            st.native_math += 1;
                        } else if hf {
                            st.dropped += 1;
                        }
                    }
                    continue;
                }
                if body_open {
                    st.open(name, &e, styles);
                }
            }
            Event::Empty(e) => {
                let name = e.local_name().into_inner();
                if hf
                    && (skip_alt > 0
                        || skip_anchor > 0
                        || skip_txbx > 0
                        || name == b"AlternateContent"
                        || name == b"anchor"
                        || name == b"txbxContent")
                {
                    continue;
                }
                if body_open {
                    st.open(name, &e, styles);
                    st.close(name, styles);
                }
            }
            Event::Text(t) => {
                if skip_alt > 0 || skip_anchor > 0 || skip_txbx > 0 {
                    continue;
                }
                if st.in_t || st.in_instr {
                    let s = unescape(&String::from_utf8_lossy(t.as_ref()));
                    st.push_text(&s);
                }
            }
            Event::CData(t) => {
                if skip_alt > 0 || skip_anchor > 0 || skip_txbx > 0 {
                    continue;
                }
                if st.in_t || st.in_instr {
                    let s = String::from_utf8_lossy(t.as_ref()).into_owned();
                    st.push_text(&s);
                }
            }
            Event::End(e) => {
                let name = local_end_slice(e.name().into_inner());
                if hf && (skip_alt > 0 || skip_anchor > 0 || skip_txbx > 0) {
                    match name {
                        b"AlternateContent" if skip_alt > 0 => skip_alt -= 1,
                        b"anchor" if skip_anchor > 0 => skip_anchor -= 1,
                        b"txbxContent" if skip_txbx > 0 => skip_txbx -= 1,
                        _ => {}
                    }
                    continue;
                }
                if name == b"body" || name == b"hdr" || name == b"ftr" {
                    break;
                }
                if body_open && matches!(name, b"object" | b"pict" | b"altChunk") {
                    opaque = opaque.saturating_sub(1);
                }
                if body_open {
                    st.close(name, styles);
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    let secs = if st.sec_list.is_empty() {
        vec![Section {
            page: st.page,
            columns: st.sec_cols,
            header_refs: st.headers,
            footer_refs: st.footers,
            header_slot: [None; 3],
            footer_slot: [None; 3],
            title_pg: st.title_pg,
            break_type: SectBreak::NextPage,
            end_break_empty: false,
            end_break_after: 0.0,
            pg_num_start: None,
            pg_num_fmt: PageNumFmt::Decimal,
            endnote_pr: EndnoteSecPr::default(),
        }]
    } else {
        st.sec_list
    };
    let mut sec_ids = endnote_sec_ids;
    sec_ids.resize_with(secs.len(), Vec::new);
    sec_ids.truncate(secs.len());
    // Any field cache split across runs, malformed controls, or missing result
    // must be preserved untouched. Remove its tentative IDs and count partial.
    let mut present = HashSet::new();
    let mut duplicate = Vec::new();
    for b in &st.blocks {
        if let Block::Para(p) | Block::PageBreakLine(p) = b {
            for r in &p.runs {
                if let Some(f) = r.body_page_field {
                    if !present.insert(f.id) {
                        duplicate.push(f.id);
                    }
                }
            }
        }
    }
    let unclosed: Vec<_> = st
        .fields
        .iter()
        .filter_map(|f| f.body.map(|b| b.id))
        .collect();
    duplicate.extend(unclosed);
    if st.unknown_page_fmt {
        duplicate.extend(present.iter().copied());
    }
    for id in duplicate {
        if st.invalid_body_fields.insert(id) {
            st.unmodelled_inline_items += 1;
        }
    }
    for b in &mut st.blocks {
        if let Block::Para(p) | Block::PageBreakLine(p) = b {
            for r in &mut p.runs {
                if r.body_page_field
                    .is_some_and(|f| st.invalid_body_fields.contains(&f.id))
                {
                    r.body_page_field = None;
                }
            }
        }
    }
    let valid_fields = present
        .iter()
        .filter(|id| !st.invalid_body_fields.contains(*id))
        .count();
    st.unmodelled_inline_items += (st.next_body_field as usize - 1)
        .saturating_sub(valid_fields + st.invalid_body_fields.len());
    let page = secs[0].page;
    Doc {
        native_math: st.native_math,
        unmodelled_inline_items: st.unmodelled_inline_items + st.fields.len() + st.field_overflow,
        body_page_field_count: valid_fields,
        blocks: st.blocks,
        page,
        sections: secs,
        headers: Vec::new(),
        footers: Vec::new(),
        watermarks: Vec::new(),
        shapes: Vec::new(),
        inline_shapes: HashMap::new(),
        even_odd: false,
        dropped_images: st.dropped,
        default_tab: 36.0,
        compat_mode: 14,
        footnotes: HashMap::new(),
        footnote_separators: Default::default(),
        footnote_layout_unmodelled: st.footnote_layout_unmodelled,
        note_order: st.note_order,
        note_sep_size: 0.0,
        note_sep_after: 0.0,
        note_sep_rule: LineRule::Auto,
        note_sep_font: None,
        endnote_order,
        endnote_marks,
        endnote_sec_ids: sec_ids,
        endnote_pos_sect: false,
        endnotes: HashMap::new(),
        endnote_sep: Vec::new(),
        endnote_cont_sep: Vec::new(),
        endnote_cont_has_mark: false,
    }
}

/// Footnote text keyed by printed number; the two typed separator stories have no printed number.
pub fn parse_footnotes(
    xml: &str,
    styles: &StyleTable,
    theme: &Theme,
    media: &HashMap<String, usize>,
    links: &HashMap<String, String>,
    numbers: &HashMap<u32, u32>,
) -> HashMap<u32, Vec<Block>> {
    parse_footnotes_with_separator(xml, styles, theme, media, links, numbers).notes
}

#[derive(Default)]
pub(crate) struct ParsedFootnotes {
    pub notes: HashMap<u32, Vec<Block>>,
    pub separators: [FootnoteSeparator; 2],
    pub unmodelled: bool,
}

// Keep the existing Word-calibrated geometry for plain rule-only separators.
// An explicit empty paragraph is a deliberate replacement for the rule.
fn plain_separator(blocks: &[Block], continuation: bool) -> bool {
    let [Block::Para(p)] = blocks else {
        return false;
    };
    let [run] = p.runs.as_slice() else {
        return false;
    };
    let marker = if continuation {
        CONTINUATION_RULE
    } else {
        FOOTNOTE_RULE
    };
    run.text.chars().eq([marker])
        && run.format.hidden != Some(true)
        && run.format.color.is_none()
        && run.format.highlight.is_none()
        && run.format.shade.is_none()
        && p.shade.is_none()
        && !p.borders.active()
        && p.align == Align::Left
        && p.first_indent == 0.0
        && p.left_indent == 0.0
        && p.right_indent == 0.0
}

// A separator is a separate block story. Reusing the header parser keeps
// floating drawing content out of the enclosing run and isolates field state
// from both the next separator and the regular footnotes.
fn parse_separator(
    xml: &str,
    continuation: bool,
    styles: &StyleTable,
    theme: &Theme,
    media: &HashMap<String, usize>,
    links: &HashMap<String, String>,
) -> FootnoteSeparator {
    let doc = parse_document_inner(
        &format!("<w:hdr>{xml}</w:hdr>"),
        styles,
        theme,
        media,
        links,
        None,
        StoryParseKind::FootnoteSeparator,
    );
    let mut blocks = doc.blocks;
    let mut partial =
        doc.dropped_images > 0 || doc.unmodelled_inline_items > 0 || blocks.is_empty();
    let mut custom = false;
    let mut dynamic = false;
    let mut anchors = 0;
    let mut in_table = 0usize;
    let mut in_anchor = false;
    let mut scan = reader(xml);
    while let Ok(ev) = scan.read_event() {
        let empty = matches!(ev, Event::Empty(_));
        match ev {
            Event::Start(e) | Event::Empty(e) => match e.local_name().as_ref() {
                b"p"
                | b"r"
                | b"pPr"
                | b"rPr"
                | b"lang"
                | b"noProof"
                | b"separator"
                | b"continuationSeparator" => {}
                b"spacing" => {
                    custom |= [b"before".as_slice(), b"after"]
                        .iter()
                        .any(|k| attr(&e, k).is_some_and(|v| v != "0"))
                        || attr(&e, b"line").is_some_and(|v| v != "240")
                        || attr(&e, b"lineRule").is_some_and(|v| v != "auto")
                        || attr(&e, b"beforeAutospacing").is_some()
                        || attr(&e, b"afterAutospacing").is_some();
                }
                b"tbl" => in_table += usize::from(!empty),
                b"anchor" => {
                    anchors += 1;
                    partial |= in_table > 0 || in_anchor;
                    in_anchor = !empty;
                }
                b"fldChar" | b"fldSimple" => {
                    dynamic = true;
                    partial |= in_anchor;
                }
                b"hyperlink" | b"object" | b"altChunk" | b"numPr" | b"footnoteReference"
                | b"ruby" | b"endnoteReference" | b"footnoteRef" | b"endnoteRef"
                | b"wrapThrough" | b"wrapTight" => partial = true,
                _ => custom = true,
            },
            Event::End(e) => match e.local_name().as_ref() {
                b"anchor" => in_anchor = false,
                b"tbl" => in_table = in_table.saturating_sub(1),
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
    }
    let mut shapes = Vec::new();
    if anchors > 0 {
        shapes = parse_header_shapes(xml, styles, theme, media, links);
        partial |= anchors != shapes.len();
    }
    if xml.contains("pict") {
        let vml = parse_vml_shapes(xml);
        partial |= unsupported_hf_vml_textboxes(xml) > 0 || (vml.is_empty() && anchors == 0);
        shapes.extend(vml);
    }
    for shape in &mut shapes {
        partial |= shape.wrap_square.is_some()
            || shape.wrap_top_bottom.is_some()
            || matches!(shape.from_h, AnchorFrom::Other | AnchorFrom::Character)
            || shape.from_v == AnchorFrom::Other;
        // Word positions even a page-relative vertical offset at the
        // containing separator paragraph, including on continuation pages.
        shape.from_v = AnchorFrom::Paragraph;
        // A trailing paragraph gap below the visible text can extend beyond
        // the box without clipping any ink in a top-aligned text box.
        if shape.vert_anchor == 0 {
            if let Some(Block::Para(p)) = shape.text.last_mut() {
                p.after = 0.0;
            }
        }
    }
    let continuation_gap =
        continuation && matches!(blocks.last(), Some(Block::Para(p)) if p.after > 0.0);
    if !custom
        && !partial
        && !continuation_gap
        && !dynamic
        && shapes.is_empty()
        && plain_separator(&blocks, continuation)
    {
        return FootnoteSeparator::default();
    }
    // Forced breaks cannot split the reserved slot. Tables and pictures use
    // the same non-paginating region layout as other repeating stories.
    blocks.retain_mut(|b| match b {
        Block::Para(p) => {
            partial |= p.page_break_before;
            p.page_break_before = false;
            p.snap_to_grid = false;
            true
        }
        Block::Table(_) | Block::Image(_) => true,
        _ => {
            partial = true;
            false
        }
    });
    // Word supplies a single-spaced paragraph mark after a terminal table.
    if matches!(blocks.last(), Some(Block::Table(_))) {
        blocks.push(Block::Para(Paragraph {
            mark: styles.base_format(),
            ..Paragraph::default()
        }));
    }
    FootnoteSeparator {
        blocks,
        shapes,
        dynamic,
        partial,
    }
}

pub(crate) fn parse_footnotes_with_separator(
    xml: &str,
    styles: &StyleTable,
    theme: &Theme,
    media: &HashMap<String, usize>,
    links: &HashMap<String, String>,
    numbers: &HashMap<u32, u32>,
) -> ParsedFootnotes {
    let mut st = State::new(theme, media, links);
    let mut out = ParsedFootnotes::default();
    let mut defined = [false; 2];
    let mut r = reader(xml);
    while let Ok(ev) = r.read_event() {
        let empty = matches!(ev, Event::Empty(_));
        match ev {
            Event::Start(e) | Event::Empty(e) => {
                let name = e.local_name();
                let name = name.as_ref();
                if name == b"footnote" {
                    st.blocks.clear();
                    st.cur_note = None;
                    st.dropped = 0;
                    st.unmodelled_inline_items = 0;
                    match attr(&e, b"type").as_deref() {
                        Some(kind @ ("separator" | "continuationSeparator")) => {
                            let continuation = kind == "continuationSeparator";
                            let index = usize::from(continuation);
                            defined[index] = true;
                            if empty {
                                out.separators[index].partial = true;
                            } else if let Ok(raw) = r.read_text(e.name()) {
                                out.separators[index] = parse_separator(
                                    &raw,
                                    continuation,
                                    styles,
                                    theme,
                                    media,
                                    links,
                                );
                            } else {
                                out.separators[index].partial = true;
                            }
                        }
                        None | Some("" | "normal") if !empty => {
                            st.cur_note = attr(&e, b"id")
                                .and_then(|v| v.parse::<u32>().ok())
                                .and_then(|id| numbers.get(&id).copied());
                        }
                        None | Some("" | "normal") => {}
                        _ => out.unmodelled = true,
                    }
                    continue;
                }
                st.open(name, &e, styles);
                if empty {
                    st.close(name, styles);
                }
            }
            Event::Text(t) if st.in_t || st.in_instr => {
                st.push_text(&unescape(&String::from_utf8_lossy(t.as_ref())));
            }
            Event::CData(t) if st.in_t || st.in_instr => {
                st.push_text(&String::from_utf8_lossy(t.as_ref()));
            }
            Event::End(e) => {
                let name = local_end(e.name().as_ref());
                if name == b"footnote" {
                    if let Some(n) = st.cur_note.take() {
                        out.notes.insert(n, std::mem::take(&mut st.blocks));
                    }
                    continue;
                }
                st.close(&name, styles);
            }
            Event::Eof => break,
            _ => {}
        }
    }
    // An omitted story has a built-in single-spaced rule with no paragraph
    // gap. An authored empty paragraph deliberately suppresses that rule.
    for (i, marker) in [FOOTNOTE_RULE, CONTINUATION_RULE].into_iter().enumerate() {
        if !defined[i] {
            let base = styles.base_format();
            let run = Run {
                text: marker.to_string(),
                format: Format {
                    font_ascii: base.font_ascii,
                    size_hp: base.size_hp,
                    ..Format::default()
                },
                ..Run::default()
            };
            out.separators[i].blocks.push(Block::Para(Paragraph {
                runs: vec![run],
                ..Paragraph::default()
            }));
        }
    }
    out
}

/// Endnote text blocks of `word/endnotes.xml` keyed by `w:id` (only ids in `marks`, so unreferenced
/// endnotes are omitted), plus separator and continuation-separator paragraph blocks.
/// Returns `(endnote_sep, endnote_cont_sep, notes_by_id)`.
pub fn parse_endnotes(
    xml: &str,
    styles: &StyleTable,
    theme: &Theme,
    media: &HashMap<String, usize>,
    links: &HashMap<String, String>,
    marks: &HashMap<u32, String>,
) -> (Vec<Block>, Vec<Block>, HashMap<u32, Vec<Block>>) {
    let mut st = State::new(theme, media, links);
    let mut by_id: HashMap<u32, Vec<Block>> = HashMap::new();
    let mut sep_blocks: Vec<Block> = Vec::new();
    let mut cont_blocks: Vec<Block> = Vec::new();
    let mut cur: Option<u32> = None;
    let mut is_sep = false;
    let mut is_cont = false;
    let mut r = reader(xml);
    while let Ok(ev) = r.read_event() {
        match ev {
            Event::Start(e) => {
                let name = e.local_name().as_ref().to_vec();
                if name == b"endnote" {
                    let id = attr(&e, b"id").and_then(|v| v.parse::<u32>().ok());
                    let type_name = attr(&e, b"type");
                    is_sep = type_name.as_deref() == Some("separator");
                    is_cont = type_name.as_deref() == Some("continuationSeparator");
                    let skip = type_name.is_some_and(|v| !v.is_empty() && v != "normal");
                    cur = if is_sep || is_cont || skip {
                        None
                    } else {
                        id.filter(|id| marks.contains_key(id))
                    };
                    st.blocks.clear();
                    st.cur_endnote_mark = id.and_then(|id| marks.get(&id)).cloned();
                }
                st.open(&name, &e, styles);
            }
            Event::Empty(e) => {
                let name = e.local_name().as_ref().to_vec();
                st.open(&name, &e, styles);
                st.close(&name, styles);
            }
            Event::Text(t) => {
                if st.in_t || st.in_instr {
                    let s = unescape(&String::from_utf8_lossy(t.as_ref()));
                    st.push_text(&s);
                }
            }
            Event::CData(t) => {
                if st.in_t || st.in_instr {
                    let s = String::from_utf8_lossy(t.as_ref()).into_owned();
                    st.push_text(&s);
                }
            }
            Event::End(e) => {
                let name = local_end(e.name().as_ref());
                if name == b"endnote" {
                    if is_sep {
                        sep_blocks = std::mem::take(&mut st.blocks);
                    } else if is_cont {
                        cont_blocks = std::mem::take(&mut st.blocks);
                    } else if let Some(id) = cur.take() {
                        by_id.insert(id, std::mem::take(&mut st.blocks));
                    } else {
                        st.blocks.clear();
                    }
                    st.cur_endnote_mark = None;
                    is_sep = false;
                    is_cont = false;
                    continue;
                }
                st.close(&name, styles);
            }
            Event::Eof => break,
            _ => {}
        }
    }
    if by_id.is_empty() {
        return (Vec::new(), Vec::new(), HashMap::new());
    }
    let sep = if sep_blocks.is_empty() {
        let hp = styles.defaults.size_hp.unwrap_or(22);
        parse_document(
            &format!(
                r#"<w:body xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="auto"/><w:rPr><w:sz w:val="{hp}"/></w:rPr></w:pPr></w:p></w:body>"#
            ),
            styles,
            theme,
            media,
        )
        .blocks
    } else {
        sep_blocks
    };
    let cont = if cont_blocks.is_empty() {
        parse_document(
            r#"<w:body xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="auto"/></w:pPr></w:p></w:body>"#,
            styles,
            theme,
            media,
        )
        .blocks
    } else {
        cont_blocks
    };
    (sep, cont, by_id)
}
