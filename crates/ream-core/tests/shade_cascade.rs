use ream_core::{
    doc::parse_document,
    model::{Cell, Doc, ParagraphShade},
    styles::parse_styles,
    theme::Theme,
};
use std::collections::HashMap;

const YELLOW: &str = r#"<w:shd w:val="clear" w:fill="FFFF00"/>"#;
const BLUE: &str = r#"<w:shd w:val="clear" w:fill="0000FF"/>"#;
const AUTO: &str = r#"<w:shd w:val="clear" w:fill="auto"/>"#;
const NIL: &str = r#"<w:shd w:val="nil" w:fill="FF0000"/>"#;

fn parse(body: &str, styles: &str) -> Doc {
    let ns = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
    let theme = Theme::default();
    let table = parse_styles(
        &format!(r#"<w:styles xmlns:w="{ns}">{styles}</w:styles>"#),
        &theme,
    );
    parse_document(
        &format!(r#"<w:document xmlns:w="{ns}"><w:body>{body}<w:sectPr/></w:body></w:document>"#),
        &table,
        &theme,
        &HashMap::new(),
    )
}

fn cell(tc_pr: &str, content: &str, styles: &str) -> Cell {
    let body = format!(
        r#"<w:tbl><w:tblPr><w:tblStyle w:val="T"/></w:tblPr>
        <w:tr><w:tc><w:tcPr>{tc_pr}</w:tcPr>{content}</w:tc></w:tr></w:tbl>"#
    );
    let doc = parse(&body, styles);
    let table = doc.tables().next().unwrap();
    table.row_items[0].cells[0].clone()
}

#[test]
fn empty_paragraph_properties_do_not_capture_sibling_run_shading() {
    for props in ["<w:pPr/>", "<w:pPr></w:pPr>", "<w:pPr><w:pBdr/></w:pPr>"] {
        let styles = format!(
            r#"<w:style w:type="paragraph" w:styleId="P">{props}<w:rPr>{YELLOW}</w:rPr></w:style>"#
        );
        let doc = parse(
            r#"<w:p><w:pPr><w:pStyle w:val="P"/></w:pPr><w:r><w:t>A</w:t></w:r></w:p>"#,
            &styles,
        );
        let p = doc.paragraphs().next().unwrap();
        assert_eq!(p.shade, None, "{props}");
        assert_eq!(
            p.runs[0].format.shade,
            Some(ParagraphShade::Solid(0xffff00)),
            "{props}"
        );
    }
}

#[test]
fn empty_doc_defaults_do_not_leak_into_character_styles() {
    let styles = format!(
        r#"<w:docDefaults><w:rPrDefault/><w:pPrDefault/></w:docDefaults>
        <w:style w:type="character" w:styleId="C"><w:rPr>{YELLOW}</w:rPr></w:style>"#
    );
    let doc = parse(
        r#"<w:p><w:r><w:t>A</w:t></w:r><w:r><w:rPr><w:rStyle w:val="C"/></w:rPr><w:t>B</w:t></w:r></w:p>"#,
        &styles,
    );
    let p = doc.paragraphs().next().unwrap();
    assert_eq!(p.shade, None);
    assert_eq!(p.runs[0].format.shade, None);
    assert_eq!(
        p.runs[1].format.shade,
        Some(ParagraphShade::Solid(0xffff00))
    );
}

#[test]
fn content_control_properties_cannot_repaint_the_enclosing_cell() {
    for tag in ["sdtPr", "sdtEndPr"] {
        let content = format!(
            "<w:p><w:sdt><w:{tag}><w:rPr>{YELLOW}</w:rPr></w:{tag}>\
            <w:sdtContent><w:r><w:t>A</w:t></w:r></w:sdtContent></w:sdt></w:p>"
        );
        for (fill, expected) in [("", None), (BLUE, Some(0x0000ff))] {
            let c = cell(fill, &content, "");
            assert_eq!(c.shade, expected, "{tag}");
            assert_eq!(c.shade_explicit, expected.is_some());
            assert_eq!(c.paras[0].shade, None);
            assert_eq!(c.paras[0].runs[0].format.shade, None);
        }
    }
}

#[test]
fn direct_cell_nil_inherits_but_style_nil_and_clear_auto_reset() {
    for (child, direct, expected) in [
        ("", "", Some(0x0000ff)),
        ("", NIL, Some(0x0000ff)),
        (NIL, "", None),
        (NIL, NIL, None),
        (r#"<w:shd w:val="nil"/>"#, "", None),
        (YELLOW, NIL, Some(0xffff00)),
        ("", AUTO, None),
        (AUTO, NIL, None),
        (NIL, YELLOW, Some(0xffff00)),
    ] {
        let styles = format!(
            r#"<w:style w:type="table" w:styleId="Base"><w:tcPr>{BLUE}</w:tcPr></w:style>
            <w:style w:type="table" w:styleId="T"><w:basedOn w:val="Base"/><w:tcPr>{child}</w:tcPr></w:style>"#
        );
        let c = cell(direct, "<w:p/>", &styles);
        assert_eq!(c.shade, expected, "{child} / {direct}");
        assert_eq!(c.shade_explicit, direct == AUTO || direct == YELLOW);
    }
}

#[test]
fn table_replay_preserves_toc_hyperlink_suppression_and_explicit_ink() {
    let content = r#"<w:p><w:pPr><w:pStyle w:val="TOC1"/></w:pPr>
        <w:r><w:rPr><w:rStyle w:val="L"/></w:rPr><w:t>A</w:t></w:r>
        <w:r><w:rPr><w:rStyle w:val="L"/><w:color w:val="112233"/><w:u w:val="single"/></w:rPr><w:t>B</w:t></w:r>
        </w:p><w:p><w:r><w:rPr><w:rStyle w:val="L"/></w:rPr><w:t>C</w:t></w:r></w:p>"#;
    for emphasis in ["<w:b/>", "<w:i/>"] {
        let styles = format!(
            r#"<w:style w:type="table" w:styleId="T"><w:rPr>{emphasis}</w:rPr></w:style>
            <w:style w:type="paragraph" w:styleId="TOC1"><w:name w:val="toc 1"/></w:style>
            <w:style w:type="character" w:styleId="L"><w:name w:val="Hyperlink"/><w:rPr><w:color w:val="0563C1"/><w:u w:val="single"/></w:rPr></w:style>"#
        );
        let c = cell("", content, &styles);
        let toc = &c.paras[0].runs[0].format;
        assert_eq!((toc.color, toc.underline), (None, None));
        assert_eq!(toc.bold, (emphasis == "<w:b/>").then_some(true));
        assert_eq!(toc.italic, (emphasis == "<w:i/>").then_some(true));
        let direct = &c.paras[0].runs[1].format;
        assert_eq!(
            (direct.color, direct.underline),
            (Some(0x112233), Some(true))
        );
        let ordinary = &c.paras[1].runs[0].format;
        assert_eq!(
            (ordinary.color, ordinary.underline),
            (Some(0x0563c1), Some(true))
        );
    }
}
