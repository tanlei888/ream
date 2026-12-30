mod common;
#[path = "common/pdf_ops.rs"]
mod pdf_ops;
use pdf_ops::page_streams;
use ream_core::{
    doc::parse_document,
    model::*,
    styles::{parse_styles, StyleTable},
    theme::Theme,
};
use std::{collections::HashMap, io::Write};

const RUN_YELLOW: &str =
    r#"<w:r><w:rPr><w:shd w:val="clear" w:fill="FFFF00"/></w:rPr><w:t>A</w:t></w:r>"#;

fn styles(xml: &str) -> StyleTable {
    parse_styles(
        &format!(
            r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">{xml}</w:styles>"#
        ),
        &Theme::default(),
    )
}

fn parse(body: &str, style_xml: &str) -> Doc {
    parse_document(
        &format!(
            r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{body}<w:sectPr/></w:body></w:document>"#
        ),
        &styles(style_xml),
        &Theme::default(),
        &HashMap::new(),
    )
}

fn cell(tc_pr: &str, runs: &str) -> String {
    format!(r#"<w:tbl><w:tr><w:tc><w:tcPr>{tc_pr}</w:tcPr><w:p>{runs}</w:p></w:tc></w:tr></w:tbl>"#)
}

/// One cell in a table with the style `T`.
fn styled_table(p_pr: &str, runs: &str) -> String {
    format!(
        r#"<w:tbl><w:tblPr><w:tblStyle w:val="T"/></w:tblPr><w:tr><w:tc><w:p>{p_pr}{runs}</w:p></w:tc></w:tr></w:tbl>"#
    )
}

#[test]
fn run_shading_leaves_the_table_cell_alone() {
    let shade = |tc_pr| {
        let d = parse(&cell(tc_pr, RUN_YELLOW), "");
        let t = d.tables().next().unwrap();
        t.row_items[0].cells[0].shade
    };
    assert_eq!(shade(""), None);
    assert_eq!(
        shade(r#"<w:shd w:val="clear" w:fill="FF0000"/>"#),
        Some(0xff0000)
    );
}

#[test]
fn run_shading_follows_the_style_cascade() {
    let styles = r#"
        <w:style w:type="paragraph" w:styleId="P"><w:rPr><w:shd w:val="clear" w:fill="FF0000"/></w:rPr></w:style>
        <w:style w:type="character" w:styleId="C"><w:rPr><w:shd w:val="clear" w:fill="00FF00"/></w:rPr></w:style>"#;
    let d = parse(
        &format!(
            r#"<w:p><w:pPr><w:pStyle w:val="P"/></w:pPr><w:r><w:t>A</w:t></w:r>{RUN_YELLOW}<w:r><w:rPr><w:rStyle w:val="C"/></w:rPr><w:t>B</w:t></w:r><w:r><w:rPr><w:shd w:val="clear" w:fill="auto"/></w:rPr><w:t>C</w:t></w:r><w:r><w:rPr><w:shd w:val="pct20" w:fill="auto"/></w:rPr><w:t>D</w:t></w:r></w:p>"#
        ),
        styles,
    );
    let p = d.paragraphs().next().unwrap();
    let got: Vec<_> = p.runs.iter().map(|r| r.format.shade).collect();
    assert_eq!(
        got,
        vec![
            Some(ParagraphShade::Solid(0xff0000)),
            Some(ParagraphShade::Solid(0xffff00)),
            Some(ParagraphShade::Solid(0x00ff00)),
            Some(ParagraphShade::Clear),
            Some(ParagraphShade::Unsupported),
        ]
    );
}

#[test]
fn cell_paragraph_and_mark_shading_are_not_run_shading() {
    let styles = r#"
        <w:style w:type="table" w:styleId="T"><w:tblPr/><w:tcPr><w:shd w:val="clear" w:fill="FF0000"/></w:tcPr><w:tblStylePr w:type="firstRow"><w:tcPr><w:shd w:val="clear" w:fill="00FF00"/></w:tcPr></w:tblStylePr></w:style>"#;
    let d = parse(
        r#"<w:tbl><w:tblPr><w:tblStyle w:val="T"/><w:shd w:val="clear" w:fill="0000FF"/></w:tblPr><w:tr><w:tc><w:tcPr><w:shd w:val="clear" w:fill="FFFF00"/></w:tcPr><w:p><w:pPr><w:shd w:val="clear" w:fill="FFFF00"/><w:rPr><w:shd w:val="clear" w:fill="FFFF00"/></w:rPr></w:pPr><w:r><w:t>A</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#,
        styles,
    );
    let c = &d.tables().next().unwrap().row_items[0].cells[0];
    assert_eq!(c.shade, Some(0xffff00));
    assert_eq!(c.paras[0].shade, Some(ParagraphShade::Solid(0xffff00)));
    assert_eq!(c.paras[0].runs[0].format.shade, None);
}

#[test]
fn direct_run_shading_wins_over_the_character_style_in_either_order() {
    let shades = |style: &str, direct: &str| {
        let shd = |fill: &str| format!(r#"<w:shd w:val="clear" w:fill="{fill}"/>"#);
        let c = format!(
            r#"<w:style w:type="character" w:styleId="C"><w:rPr>{}</w:rPr></w:style>"#,
            shd(style)
        );
        let (r, d) = (r#"<w:rStyle w:val="C"/>"#, shd(direct));
        let run = |pr: String| format!("<w:r><w:rPr>{pr}</w:rPr><w:t>A</w:t></w:r>");
        let runs = run(format!("{r}{d}")) + &run(format!("{d}{r}"));
        // The same in a table whose style makes the run formatting apply again.
        let t = r#"<w:style w:type="table" w:styleId="T"><w:rPr><w:b/></w:rPr></w:style>"#;
        let d = parse(
            &format!("<w:p>{runs}</w:p>{}", styled_table("", &runs)),
            &(c + t),
        );
        let body = d.paragraphs().next().unwrap();
        let cell = &d.tables().next().unwrap().row_items[0].cells[0].paras[0];
        body.runs
            .iter()
            .chain(&cell.runs)
            .map(|r| r.format.shade)
            .collect::<Vec<_>>()
    };
    let yellow = Some(ParagraphShade::Solid(0xffff00));
    assert_eq!(shades("auto", "FFFF00"), vec![yellow; 4]);
    assert_eq!(
        shades("FFFF00", "auto"),
        vec![Some(ParagraphShade::Clear); 4]
    );
}

#[test]
fn table_style_run_shading_keeps_toc_ink_suppressed() {
    let styles = |table: &str| {
        format!(
            r#"<w:style w:type="table" w:styleId="T">{table}</w:style>
            <w:style w:type="paragraph" w:styleId="TOC1"><w:name w:val="toc 1"/></w:style>
            <w:style w:type="character" w:styleId="L"><w:name w:val="Hyperlink"/><w:rPr><w:color w:val="0563C1"/><w:u w:val="single"/></w:rPr></w:style>"#
        )
    };
    let body = styled_table(
        r#"<w:pPr><w:pStyle w:val="TOC1"/></w:pPr>"#,
        r#"<w:r><w:rPr><w:rStyle w:val="L"/></w:rPr><w:t>A</w:t></w:r>"#,
    );
    let format = |table: &str| {
        let d = parse(&body, &styles(table));
        let cell = &d.tables().next().unwrap().row_items[0].cells[0];
        cell.paras[0].runs[0].format.clone()
    };
    let plain = format("");
    let shaded = format(r#"<w:rPr><w:shd w:val="clear" w:fill="auto"/></w:rPr>"#);
    assert_eq!(plain.color, None);
    assert_eq!(plain.underline, None);
    assert_eq!(shaded.shade, Some(ParagraphShade::Clear));
    assert_eq!(
        Format {
            shade: None,
            ..shaded
        },
        plain
    );
}

#[test]
fn default_paragraph_style_shading_wins_over_the_table_style() {
    let shade = |table_rpr: &str, default_rpr: &str, p_pr: &str| {
        let styles = format!(
            r#"<w:style w:type="paragraph" w:styleId="Normal" w:default="1"><w:rPr>{default_rpr}</w:rPr></w:style>
            <w:style w:type="table" w:styleId="T"><w:rPr>{table_rpr}</w:rPr></w:style>"#
        );
        let d = parse(&styled_table(p_pr, "<w:r><w:t>A</w:t></w:r>"), &styles);
        let cell = &d.tables().next().unwrap().row_items[0].cells[0];
        cell.paras[0].runs[0].format.shade
    };
    let auto = r#"<w:shd w:val="clear" w:fill="auto"/>"#;
    let yellow = r#"<w:shd w:val="clear" w:fill="FFFF00"/>"#;
    // Implicit, explicit, and an unknown style, which falls back to the default one.
    for p_pr in [
        "",
        r#"<w:pPr><w:pStyle w:val="Normal"/></w:pPr>"#,
        r#"<w:pPr><w:pStyle w:val="Missing"/></w:pPr>"#,
    ] {
        for more in ["", "<w:b/>"] {
            assert_eq!(
                shade(&format!("{more}{auto}"), yellow, p_pr),
                Some(ParagraphShade::Solid(0xffff00)),
                "{p_pr} {more}"
            );
            assert_eq!(
                shade(&format!("{more}{yellow}"), "", p_pr),
                Some(ParagraphShade::Solid(0xffff00)),
                "{p_pr} {more}"
            );
        }
    }
}

#[test]
fn visible_run_shading_is_painted_or_reported() {
    let Some(font) = common::font_path() else {
        return;
    };
    let render = |name: &str, body: &str| {
        let base = std::env::temp_dir().join(format!("ream-run-shd-{name}-{}", std::process::id()));
        let (src, out) = (base.with_extension("docx"), base.with_extension("pdf"));
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&src).unwrap());
        zip.start_file(
            "word/document.xml",
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
        write!(zip, r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{body}</w:body></w:document>"#).unwrap();
        zip.finish().unwrap();
        let st = ream_core::convert(&src, &out, &font, 10.5, true).unwrap();
        let pdf = std::fs::read(&out).unwrap();
        let ops = page_streams(&pdf);
        assert!(ops.contains(" Tf"), "{name}: missing PDF text");
        let _ = std::fs::remove_file(src);
        let _ = std::fs::remove_file(out);
        (st.unsupported_objects, ops)
    };
    let run = |pr: &str| format!("<w:p><w:r><w:rPr>{pr}</w:rPr><w:t>A</w:t></w:r></w:p>");
    let yellow = "1.000 1.000 0.000 rg ";
    let red = "1.000 0.000 0.000 rg ";
    let shd = r#"<w:shd w:val="clear" w:fill="FFFF00"/>"#;
    let (plain_count, plain) = render("plain", &run(""));
    assert_eq!(plain_count, 0);
    assert_eq!(
        render("auto", &run(r#"<w:shd w:val="clear" w:fill="auto"/>"#)),
        (0, plain.clone())
    );
    let (count, solid) = render("solid", &run(shd));
    assert_eq!(count, 0);
    assert_ne!(plain, solid);
    assert!(solid.contains(yellow));
    assert_eq!(
        render("highlight", &run(r#"<w:highlight w:val="yellow"/>"#)),
        (0, solid)
    );
    let (count, cell_ops) = render("cell", &cell("", RUN_YELLOW));
    assert_eq!(count, 0);
    let band = cell_ops
        .split_once(yellow)
        .expect("missing yellow run in cell")
        .1;
    let width: f32 = band.split_whitespace().nth(2).unwrap().parse().unwrap();
    assert!(
        width > 0.0 && width < 30.0,
        "only the letter A should be shaded"
    );
    let (count, covered) = render(
        "covered",
        &run(&format!(r#"<w:highlight w:val="red"/>{shd}"#)),
    );
    assert_eq!(count, 0);
    assert!(covered.contains(red) && !covered.contains(yellow));
    let (count, pattern) = render(
        "pattern",
        &run(r#"<w:shd w:val="pct20" w:fill="FFFF00" w:color="0000FF"/>"#),
    );
    assert_eq!(count, 1);
    assert!(!pattern.contains(yellow));
}

#[test]
fn run_fill_resolves_foreground_and_theme_before_cached_rgb() {
    let background = |attrs: &str| {
        let d = parse(
            &format!("<w:p><w:r><w:rPr><w:shd {attrs}/></w:rPr><w:t>A</w:t></w:r></w:p>"),
            "",
        );
        let value = d.paragraphs().next().unwrap().runs[0].format.shade;
        value
    };
    use ParagraphShade::{Solid, Unsupported};
    assert_eq!(
        background(r#"w:val="solid" w:fill="00FF00" w:color="FF0000""#),
        Some(Solid(0xff0000))
    );
    assert_eq!(
        background(r#"w:val="clear" w:themeFill="accent1" w:fill="FFFF00""#),
        Some(Solid(0x4472c4))
    );
    assert_eq!(
        background(r#"w:val="clear" w:themeFill="none" w:fill="FFFF00""#),
        Some(Solid(0xffff00))
    );
    assert_eq!(
        background(r#"w:val="clear" w:themeFill="accent2" w:themeFillShade="00""#),
        Some(Solid(0))
    );
    assert_eq!(
        background(r#"w:val="clear" w:themeFill="accent2" w:themeFillTint="00""#),
        Some(Solid(0xffffff))
    );
    assert_eq!(
        background(r#"w:val="clear" w:themeFill="unknown""#),
        Some(Unsupported)
    );
}
