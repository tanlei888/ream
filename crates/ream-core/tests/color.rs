//! Text color cascade, `auto` reset, TOC hyperlink ink, `tblStylePr` cascade, and PDF color operators.

mod common;

use std::collections::{BTreeMap, BTreeSet, HashMap};

use ream_core::doc::parse_document;
use ream_core::font::FontSet;
use ream_core::layout::{layout, Line, DEC_UNDERLINE};
use ream_core::model::Doc;
use ream_core::styles::{parse_styles, StyleTable};
use ream_core::theme::Theme;

fn doc_xml(inner: &str) -> String {
    format!(
        r#"<?xml version="1.0"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{inner}<w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/></w:sectPr></w:body></w:document>"#
    )
}

fn parse_both(body_inner: &str, styles_xml: &str) -> Doc {
    let styles_xml_full = format!(
        r#"<?xml version="1.0"?><w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">{styles_xml}</w:styles>"#
    );
    let styles: StyleTable = parse_styles(&styles_xml_full, &Theme::default());
    parse_document(
        &doc_xml(body_inner),
        &styles,
        &Theme::default(),
        &HashMap::<String, usize>::new(),
    )
}

fn lay(doc: &Doc) -> Option<(ream_core::layout::Layout, FontSet)> {
    let path = common::font_path()?;
    let set = FontSet::new(&path)?;
    let (lo, _) = layout(doc, &set, &HashMap::new(), 10.5, &HashMap::new());
    Some((lo, set))
}

fn line_text(l: &Line) -> String {
    l.glyphs.iter().map(|g| g.ch).collect()
}

fn line_of<'a>(lo: &'a ream_core::layout::Layout, needle: &str) -> &'a Line {
    lo.pages
        .iter()
        .flat_map(|p| &p.lines)
        .find(|l| line_text(l).contains(needle))
        .unwrap_or_else(|| panic!("line {needle:?} not found"))
}

fn assert_color(line: &Line, expected: u32) {
    assert!(
        line.glyphs.iter().all(|g| g.color == Some(expected)),
        "expected color {expected:06x} on {:?}",
        line_text(line)
    );
}

fn subsets_for(lo: &ream_core::layout::Layout, set: &FontSet) -> Vec<ream_core::pdf::Subset> {
    let mut used: Vec<BTreeSet<u16>> = vec![BTreeSet::new(); set.len()];
    for page in &lo.pages {
        for line in &page.lines {
            for g in &line.glyphs {
                if let Some(u) = used.get_mut(g.slot as usize) {
                    u.insert(g.gid);
                }
            }
        }
    }
    used.iter()
        .enumerate()
        .map(|(k, gids)| match set.face(k) {
            Some(face) => ream_core::subset::subset(&face, face.units_per_em(), gids)
                .expect("test face permits subset outline embedding"),
            None => (Vec::new(), BTreeMap::new()),
        })
        .collect()
}

#[path = "common/pdf_ops.rs"]
mod pdf_ops;
use pdf_ops::page_streams;

#[test]
fn direct_character_and_paragraph_style_colors_reach_pdf() {
    let doc = parse_both(
        r#"<w:p><w:r><w:t>PlainBlack</w:t></w:r></w:p>
        <w:p><w:pPr><w:pStyle w:val="PBlue"/></w:pPr><w:r><w:t>ParaBlue</w:t></w:r></w:p>
        <w:p><w:pPr><w:pStyle w:val="PBlue"/></w:pPr>
          <w:r><w:rPr><w:rStyle w:val="CharRed"/></w:rPr><w:t>CharRed</w:t></w:r>
          <w:r><w:rPr><w:color w:val="00AA55"/></w:rPr><w:t>DirectGreen</w:t></w:r>
          <w:r><w:t>StillBlue</w:t></w:r>
        </w:p>"#,
        r#"<w:style w:type="paragraph" w:styleId="PBlue"><w:rPr><w:color w:val="1F4E79"/></w:rPr></w:style>
           <w:style w:type="character" w:styleId="CharRed"><w:rPr><w:color w:val="C00000"/></w:rPr></w:style>"#,
    );
    let Some((lo, set)) = lay(&doc) else {
        return;
    };
    assert!(line_of(&lo, "PlainBlack")
        .glyphs
        .iter()
        .all(|g| g.color.unwrap_or(0) == 0));
    assert_color(line_of(&lo, "ParaBlue"), 0x1F4E79);
    let mixed = line_of(&lo, "CharRed");
    let color_of = |c: char| mixed.glyphs.iter().find(|g| g.ch == c).unwrap().color;
    assert_eq!(color_of('C'), Some(0xC00000));
    assert_eq!(color_of('D'), Some(0x00AA55));
    assert_eq!(color_of('S'), Some(0x1F4E79));

    let dir = std::env::temp_dir().join("ream-color-pdf");
    std::fs::create_dir_all(&dir).expect("temp dir");
    let pdf_path = dir.join("colors.pdf");
    let subsets = subsets_for(&lo, &set);
    ream_core::pdf::write_pdf(&lo, &set, &subsets, &[], &pdf_path).expect("write pdf");
    let streams = page_streams(&std::fs::read(&pdf_path).expect("read pdf"));
    let _ = std::fs::remove_file(&pdf_path);
    assert!(
        streams.contains("0.122 0.306 0.475 rg"),
        "pStyle color emitted:\n{streams}"
    );
    assert!(
        streams.contains("0.753 0.000 0.000 rg 0.753 0.000 0.000 RG"),
        "rStyle color emitted"
    );
    assert!(
        streams.contains("0.000 0.667 0.333 rg"),
        "direct w:color emitted"
    );
}

#[test]
fn auto_color_clears_based_on_style_color() {
    let doc = parse_both(
        r#"<w:p><w:pPr><w:pStyle w:val="BaseCol"/></w:pPr><w:r><w:t>BaseBlue</w:t></w:r></w:p>
        <w:p><w:pPr><w:pStyle w:val="ChildAuto"/></w:pPr><w:r><w:t>AutoBlack</w:t></w:r></w:p>"#,
        r#"<w:style w:type="paragraph" w:styleId="BaseCol"><w:rPr><w:color w:val="243F60"/></w:rPr></w:style>
           <w:style w:type="paragraph" w:styleId="ChildAuto"><w:basedOn w:val="BaseCol"/><w:rPr><w:color w:val="auto"/></w:rPr></w:style>"#,
    );
    let Some((lo, _)) = lay(&doc) else {
        return;
    };
    assert_color(line_of(&lo, "BaseBlue"), 0x243F60);
    assert!(
        line_of(&lo, "AutoBlack")
            .glyphs
            .iter()
            .all(|g| g.color == Some(0)),
        "auto color must reset to black instead of inheriting 243F60"
    );
}

#[test]
fn toc_hyperlink_rstyle_keeps_paragraph_ink_but_direct_color_wins() {
    let doc = parse_both(
        r#"<w:p><w:pPr><w:pStyle w:val="TOC1"/></w:pPr>
          <w:r><w:rPr><w:rStyle w:val="LinkSt"/></w:rPr><w:t>TocEntry</w:t></w:r>
          <w:r><w:rPr><w:rStyle w:val="LinkSt"/><w:color w:val="123456"/></w:rPr><w:t>ExplicitRun</w:t></w:r>
        </w:p>
        <w:p><w:pPr><w:pStyle w:val="BodyP"/></w:pPr><w:r><w:rPr><w:rStyle w:val="LinkSt"/></w:rPr><w:t>BodyLink</w:t></w:r></w:p>"#,
        r#"<w:style w:type="paragraph" w:styleId="TOC1"><w:name w:val="toc 1"/></w:style>
           <w:style w:type="paragraph" w:styleId="BodyP"><w:name w:val="Normal"/></w:style>
           <w:style w:type="character" w:styleId="LinkSt"><w:name w:val="Hyperlink"/><w:rPr><w:color w:val="0563C1"/><w:u w:val="single"/></w:rPr></w:style>"#,
    );
    let Some((lo, _)) = lay(&doc) else {
        return;
    };
    let toc = line_of(&lo, "TocEntry");
    let glyphs_text = |l: &Line, s: &str| -> Vec<(Option<u32>, u8)> {
        let lt = line_text(l);
        let byte_pos = lt.find(s).expect("substring");
        let start = lt[..byte_pos].chars().count();
        let len = s.chars().count();
        l.glyphs[start..start + len]
            .iter()
            .map(|g| (g.color, g.dec))
            .collect()
    };
    for (col, dec) in glyphs_text(toc, "TocEntry") {
        assert_eq!(col.unwrap_or(0), 0, "TOC Hyperlink rStyle color suppressed");
        assert_eq!(
            dec & DEC_UNDERLINE,
            0,
            "TOC Hyperlink rStyle underline suppressed"
        );
    }
    for (col, _) in glyphs_text(toc, "ExplicitRun") {
        assert_eq!(
            col,
            Some(0x123456),
            "direct run color still overrides inside TOC"
        );
    }
    let body_link = line_of(&lo, "BodyLink");
    for g in &body_link.glyphs {
        assert_eq!(g.color, Some(0x0563C1));
        assert!(
            g.dec & DEC_UNDERLINE != 0,
            "non-TOC hyperlink keeps Hyperlink style"
        );
    }
}

#[test]
fn tbl_style_cond_first_row_and_bands_apply() {
    let styles = r#"
      <w:style w:type="table" w:styleId="GridBand">
        <w:tblPr><w:tblStyleRowBandSize w:val="1"/></w:tblPr>
        <w:tblStylePr w:type="firstRow">
          <w:rPr><w:color w:val="FFFFFF"/><w:b/></w:rPr>
          <w:tcPr><w:shd w:val="clear" w:color="auto" w:fill="000000"/></w:tcPr>
        </w:tblStylePr>
        <w:tblStylePr w:type="band1Horz">
          <w:rPr><w:b/></w:rPr>
          <w:tcPr><w:shd w:val="clear" w:color="auto" w:fill="CCCCCC"/></w:tcPr>
        </w:tblStylePr>
      </w:style>"#;
    let row = |t: &str, tc_pr: &str, rpr: &str| {
        format!(
            r#"<w:tr><w:tc><w:tcPr><w:tcW w:w="3000" w:type="dxa"/>{tc_pr}</w:tcPr><w:p><w:r><w:rPr>{rpr}</w:rPr><w:t>{t}</w:t></w:r></w:p></w:tc></w:tr>"#
        )
    };
    let rows = row("RowZero", "", "")
        + &row("RowOne", "", "")
        + &row("RowTwo", "", "")
        + &row("RowThree", "", "")
        + &row("RowFour", "", "");
    let body_on = format!(
        r#"<w:tbl><w:tblPr><w:tblStyle w:val="GridBand"/><w:tblLook w:val="04A0" w:firstRow="1" w:lastRow="0" w:firstColumn="0" w:lastColumn="0" w:noHBand="0" w:noVBand="1"/></w:tblPr><w:tblGrid><w:gridCol w:w="3000"/></w:tblGrid>{rows}</w:tbl>"#
    );
    let body_off = format!(
        r#"<w:tbl><w:tblPr><w:tblStyle w:val="GridBand"/><w:tblLook w:val="0400" w:firstRow="0" w:lastRow="0" w:firstColumn="0" w:lastColumn="0" w:noHBand="1" w:noVBand="1"/></w:tblPr><w:tblGrid><w:gridCol w:w="3000"/></w:tblGrid>{rows}</w:tbl>"#
    );
    let doc_on = parse_both(&body_on, styles);
    let doc_off = parse_both(&body_off, styles);

    let cell_fmt = |d: &Doc, r: usize| -> ream_core::model::Format {
        d.tables().next().expect("table").row_items[r].cells[0].paras[0].runs[0]
            .format
            .clone()
    };
    assert_eq!(cell_fmt(&doc_on, 0).bold, Some(true));
    assert_eq!(cell_fmt(&doc_on, 0).color, Some(0xFFFFFF));
    for r in [1, 3] {
        assert_eq!(cell_fmt(&doc_on, r).bold, Some(true), "band 1 row {r} bold");
        assert_ne!(cell_fmt(&doc_on, r).color, Some(0xFFFFFF));
    }
    for r in [2, 4] {
        assert!(
            !cell_fmt(&doc_on, r).bold.unwrap_or(false),
            "band 2 row {r} not bold"
        );
    }
    for r in 0..5 {
        let fmt = cell_fmt(&doc_off, r);
        assert!(!fmt.bold.unwrap_or(false), "tblLook off row {r} not bold");
        assert_ne!(fmt.color, Some(0xFFFFFF));
    }

    let Some((lo_on, set)) = lay(&doc_on) else {
        return;
    };
    assert_color(line_of(&lo_on, "RowZero"), 0xFFFFFF);
    for t in ["RowOne", "RowTwo", "RowThree", "RowFour"] {
        assert!(line_of(&lo_on, t)
            .glyphs
            .iter()
            .all(|g| g.color.unwrap_or(0) == 0));
    }

    let page = &lo_on.pages[0];
    let fill_under = |needle: &str| -> Vec<u32> {
        let b = line_of(&lo_on, needle).baseline;
        let mut out: Vec<u32> = page
            .rects
            .iter()
            .filter(|r| r.fill.is_some() && b >= r.y && b <= r.y + r.h)
            .map(|r| r.fill.unwrap())
            .collect();
        out.sort_unstable();
        out.dedup();
        out
    };
    assert_eq!(fill_under("RowZero"), vec![0x000000], "firstRow black fill");
    assert_eq!(fill_under("RowOne"), vec![0xCCCCCC], "band 1 shaded");
    assert!(fill_under("RowTwo").is_empty(), "row 2 (band 2) unshaded");
    assert_eq!(fill_under("RowThree"), vec![0xCCCCCC], "band 3 shaded");
    assert!(fill_under("RowFour").is_empty(), "row 4 unshaded");

    let dir = std::env::temp_dir().join("ream-cond-pdf");
    std::fs::create_dir_all(&dir).expect("temp dir");
    let pdf_path = dir.join("cond.pdf");
    let subsets = subsets_for(&lo_on, &set);
    ream_core::pdf::write_pdf(&lo_on, &set, &subsets, &[], &pdf_path).expect("write pdf");
    let streams = page_streams(&std::fs::read(&pdf_path).expect("read pdf"));
    let _ = std::fs::remove_file(&pdf_path);
    assert!(
        streams.contains("1.000 1.000 1.000 rg 1.000 1.000 1.000 RG"),
        "white header text color emitted in PDF"
    );
}

#[test]
fn tbl_style_cond_cascade_layers_respect_pstyle_and_direct_run_rpr() {
    let styles = r#"
      <w:style w:type="paragraph" w:styleId="NoBoldP"><w:rPr><w:b w:val="0"/></w:rPr></w:style>
      <w:style w:type="table" w:styleId="GridBold">
        <w:rPr><w:i/></w:rPr>
        <w:tblStylePr w:type="firstRow">
          <w:rPr><w:b/><w:color w:val="112233"/></w:rPr>
        </w:tblStylePr>
        <w:tblStylePr w:type="firstCol">
          <w:rPr><w:b/></w:rPr>
        </w:tblStylePr>
      </w:style>"#;
    let cell_xml = |ppr: &str, runs: &str| -> String {
        format!(
            "<w:tc><w:tcPr><w:tcW w:w=\"3000\" w:type=\"dxa\"/></w:tcPr><w:p>{ppr}{runs}</w:p></w:tc>"
        )
    };
    let r =
        |rpr: &str, t: &str| -> String { format!("<w:r><w:rPr>{rpr}</w:rPr><w:t>{t}</w:t></w:r>") };
    let r0c0 = cell_xml(
        "<w:pPr><w:pStyle w:val=\"NoBoldP\"/></w:pPr>",
        &(r("", "ParaOff") + &r("<w:b/>", "RunOn")),
    );
    let r0c1 = cell_xml("", &r("<w:b w:val=\"0\"/>", "DirOff"));
    let r1c0 = cell_xml("", &r("", "FirstColB"));
    let r1c1 = cell_xml("", &r("", "PlainCell"));
    let body = format!(
        "<w:tbl><w:tblPr><w:tblStyle w:val=\"GridBold\"/><w:tblLook w:val=\"04A0\" w:firstRow=\"1\" w:lastRow=\"0\" w:firstColumn=\"1\" w:lastColumn=\"0\" w:noHBand=\"1\" w:noVBand=\"1\"/></w:tblPr><w:tblGrid><w:gridCol w:w=\"3000\"/><w:gridCol w:w=\"3000\"/></w:tblGrid><w:tr>{r0c0}{r0c1}</w:tr><w:tr>{r1c0}{r1c1}</w:tr></w:tbl>"
    );
    let doc = parse_both(&body, styles);
    let t = doc.tables().next().expect("table");
    let runs: Vec<_> = t
        .row_items
        .iter()
        .flat_map(|row| row.cells.iter())
        .flat_map(|c| &c.paras[0].runs)
        .collect();
    assert_eq!(runs.len(), 5);
    assert_eq!(runs[0].text, "ParaOff");
    assert_eq!(
        runs[0].format.bold,
        Some(false),
        "pStyle b=0 beats tblStylePr b"
    );
    assert_eq!(runs[0].format.italic, Some(true), "tblStyle italic applies");
    assert_eq!(
        runs[0].format.color,
        Some(0x112233),
        "tblStylePr color applies"
    );
    assert_eq!(runs[1].text, "RunOn");
    assert_eq!(
        runs[1].format.bold,
        Some(true),
        "direct run b beats pStyle b=0 and cond"
    );
    assert_eq!(runs[2].text, "DirOff");
    assert_eq!(
        runs[2].format.bold,
        Some(false),
        "direct run b=0 beats tblStylePr b"
    );
    assert_eq!(runs[3].text, "FirstColB");
    assert_eq!(
        runs[3].format.bold,
        Some(true),
        "firstCol b applies outside firstRow"
    );
    assert_ne!(
        runs[3].format.color,
        Some(0x112233),
        "firstRow color stays in row 0"
    );
    assert_eq!(runs[4].text, "PlainCell");
    assert!(!runs[4].format.bold.unwrap_or(false));
    assert_eq!(runs[4].format.italic, Some(true));
}

#[test]
fn direct_run_color_and_cell_shade_beat_tbl_style_cond() {
    let styles = r#"
      <w:style w:type="table" w:styleId="GridCond">
        <w:tblStylePr w:type="firstRow">
          <w:rPr><w:color w:val="FFFFFF"/></w:rPr>
          <w:tcPr><w:shd w:val="clear" w:fill="000000"/></w:tcPr>
        </w:tblStylePr>
      </w:style>"#;
    let body_xml = r#"<w:tbl><w:tblPr><w:tblStyle w:val="GridCond"/><w:tblLook w:val="04A0" w:firstRow="1" w:noHBand="1"/></w:tblPr>
      <w:tblGrid><w:gridCol w:w="3000"/></w:tblGrid>
      <w:tr><w:tc><w:tcPr><w:tcW w:w="3000" w:type="dxa"/><w:shd w:val="clear" w:fill="D9E2F3"/></w:tcPr>
        <w:p><w:r><w:rPr><w:color w:val="222222"/></w:rPr><w:t>CustomRow</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#;
    let doc = parse_both(body_xml, styles);
    let Some((lo, _)) = lay(&doc) else {
        return;
    };
    assert!(line_of(&lo, "CustomRow")
        .glyphs
        .iter()
        .all(|g| g.color == Some(0x222222)));
    let b = line_of(&lo, "CustomRow").baseline;
    let page = &lo.pages[0];
    assert!(page
        .rects
        .iter()
        .any(|r| r.fill == Some(0xD9E2F3) && b >= r.y && b <= r.y + r.h));
    assert!(!page
        .rects
        .iter()
        .any(|r| r.fill == Some(0x000000) && b >= r.y && b <= r.y + r.h));
}

#[test]
fn automatic_ink_uses_the_shade_beneath_the_highlight() {
    let body = r#"<w:p>
      <w:r><w:rPr><w:shd w:val="pct75"/></w:rPr><w:t>A</w:t></w:r>
      <w:r><w:rPr><w:shd w:val="pct80"/></w:rPr><w:t>B</w:t></w:r>
      <w:r><w:rPr><w:color w:val="auto"/><w:highlight w:val="red"/><w:shd w:val="solid" w:color="auto"/></w:rPr><w:t>C</w:t></w:r>
      <w:r><w:rPr><w:color w:val="000000"/><w:shd w:val="solid" w:color="auto"/></w:rPr><w:t>D</w:t></w:r>
    </w:p>
    <w:tbl><w:tr><w:tc><w:tcPr><w:shd w:val="clear" w:fill="0000FF"/></w:tcPr><w:p>
      <w:r><w:t>E</w:t></w:r>
      <w:r><w:rPr><w:color w:val="auto"/><w:highlight w:val="red"/></w:rPr><w:t>F</w:t></w:r>
      <w:r><w:rPr><w:color w:val="000000"/></w:rPr><w:t>G</w:t></w:r>
      <w:r><w:rPr><w:shd w:val="clear" w:fill="FFFF00"/></w:rPr><w:t>H</w:t></w:r>
    </w:p></w:tc></w:tr></w:tbl>"#;
    let (lo, _) = lay(&parse_both(body, "")).expect("test font");
    for (text, expected) in [
        ("ABCD", [0, 0xffffff, 0xffffff, 0]),
        ("EFGH", [0xffffff, 0xffffff, 0, 0]),
    ] {
        let colors: Vec<_> = line_of(&lo, text)
            .glyphs
            .iter()
            .map(|g| g.color.unwrap_or(0))
            .collect();
        assert_eq!(colors, expected, "{text}");
    }
}
