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
            Some(ParagraphShade::Solid(0xcccccc)),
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

fn render_run_document(name: &str, body: &str) -> (usize, String, Vec<u8>) {
    let font = common::font_path().expect("test font");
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
    (st.unsupported_objects, ops, pdf)
}

#[test]
fn paragraph_cell_and_run_share_the_same_hatch_and_reject_invalid_values() {
    let shade = r#"<w:shd w:val="thinDiagStripe" w:color="FF0000" w:fill="00FF00"/>"#;
    let body = cell(
        shade,
        &format!("<w:pPr>{shade}</w:pPr><w:r><w:rPr>{shade}</w:rPr><w:t>A</w:t></w:r>"),
    );
    let (count, ops, pdf) = render_run_document("shared", &body);
    assert_eq!(count, 0);
    assert_eq!(ops.matches("/Pattern cs /P").count(), 3);
    assert_eq!(
        String::from_utf8_lossy(&pdf)
            .matches("/PatternType 1")
            .count(),
        1
    );
    let invalid = r#"<w:shd w:val="pct21" w:fill="FF0000"/>"#;
    let body = cell(
        invalid,
        &format!("<w:pPr>{invalid}</w:pPr><w:r><w:t>A</w:t></w:r>"),
    );
    let (count, ops, _) = render_run_document("invalid-blocks", &body);
    assert_eq!(count, 2);
    assert!(!ops.contains("/Pattern cs /P"));
    assert!(!ops.contains("1.000 0.000 0.000 rg"));
}

#[test]
fn all_hatches_use_one_reusable_tile_per_paint() {
    // Top-to-bottom rows, MSB first, from a two-color Word PDF calibration.
    let patterns = [
        ("horzStripe", 0x00000000ffffffff_u64),
        ("vertStripe", 0x0f0f0f0f0f0f0f0f),
        ("reverseDiagStripe", 0x0f87c3e1f0783c1e),
        ("diagStripe", 0xf0e1c3870f1e3c78),
        ("horzCross", 0x0f0f0f0ff0f0f0f0),
        ("diagCross", 0x0081c38100183c18),
        ("thinHorzStripe", 0x0000ffffffffffff),
        ("thinVertStripe", 0x3f3f3f3f3f3f3f3f),
        ("thinReverseDiagStripe", 0x3f9fcfe7f3f9fc7e),
        ("thinDiagStripe", 0xfcf9f3e7cf9f3f7e),
        ("thinHorzCross", 0x00003f3f3f3f3f3f),
        ("thinDiagCross", 0x278f8f2772f8f872),
    ];
    for (kind, mask) in patterns {
        let body = format!(r#"<w:p><w:r><w:rPr><w:shd w:val="{kind}" w:color="FF0000" w:fill="00FF00"/></w:rPr><w:t>A</w:t></w:r></w:p>"#).repeat(2);
        let (count, ops, pdf) = render_run_document(kind, &body);
        assert_eq!(count, 0, "{kind}");
        assert_eq!(ops.matches("/Pattern cs /P").count(), 2, "{kind}");
        let raw = String::from_utf8_lossy(&pdf);
        assert_eq!(raw.matches("/PatternType 1").count(), 1, "{kind}");
        assert!(raw.contains("/XStep 0.96 /YStep 0.96"));
        assert!(raw.contains("/Indexed /DeviceRGB 1 <FF000000FF00>"));
        let marker = b"/Length 8 >>\nstream\n";
        let offset = pdf.windows(marker.len()).position(|s| s == marker).unwrap() + marker.len();
        assert_eq!(pdf[offset..offset + 8], mask.to_be_bytes(), "{kind}");
    }
}

#[test]
fn visible_run_shading_is_painted_or_reported() {
    let render = |name: &str, body: &str| {
        let (count, ops, _) = render_run_document(name, body);
        (count, ops)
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
    assert_eq!(count, 0);
    assert!(pattern.contains("0.800 0.800 0.200 rg "));
    assert!(!pattern.contains(yellow));
    let hatch = r#"<w:shd w:val="thinDiagCross" w:fill="FFFF00" w:color="0000FF"/>"#;
    let (count, hatched) = render("hatch", &run(hatch));
    assert_eq!(count, 0);
    assert!(hatched.contains("/Pattern cs /P") && hatched.contains(" scn "));
    let (count, covered) = render(
        "covered-hatch",
        &run(&format!(r#"<w:highlight w:val="red"/>{hatch}"#)),
    );
    assert_eq!(count, 0);
    assert!(covered.contains(red) && !covered.contains("/Pattern"));
    for invalid in ["pct0", "pct12.5", "pct05", "pct99", "other"] {
        let (count, invalid_ops) = render(invalid, &run(&hatch.replace("thinDiagCross", invalid)));
        assert_eq!(count, 1, "{invalid}");
        assert_eq!(invalid_ops, plain);
    }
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
        Some(ParagraphShade::Clear)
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

#[test]
fn patterned_run_colors_and_inheritance_follow_word() {
    let styles = r#"<w:style w:type="character" w:styleId="C"><w:rPr><w:shd w:val="thinHorzStripe" w:themeFill="accent1" w:fill="FF0000" w:themeColor="accent2" w:themeShade="00" w:color="FFFFFF"/></w:rPr></w:style>"#;
    let shade = |attrs: &str| {
        let doc = parse(
            &format!(
                r#"<w:p><w:r><w:rPr><w:rStyle w:val="C"/><w:shd {attrs}/></w:rPr><w:t>x</w:t></w:r></w:p>"#
            ),
            styles,
        );
        let p = doc.paragraphs().next().unwrap();
        p.runs[0].format.shade.unwrap()
    };
    use ParagraphShade::{Clear, Pattern, Solid, Unsupported};
    assert_eq!(
        shade(r#"w:val="nil""#),
        Pattern(ShadingPattern {
            hatch: Hatch::ThinHorzStripe,
            foreground: [0; 3],
            background: [0x44, 0x72, 0xc4],
        })
    );
    assert_eq!(shade(r#"w:val="clear" w:fill="auto""#), Clear);
    assert_eq!(shade(r#"w:val="solid" w:color="auto""#), Solid(0));
    assert_eq!(
        shade(r#"w:val="diagStripe" w:color="auto""#),
        Pattern(ShadingPattern {
            hatch: Hatch::DiagStripe,
            foreground: [0; 3],
            background: [255; 3],
        })
    );
    assert_eq!(
        shade(r#"w:val="pct25" w:fill="0E939C" w:color="F7057D""#),
        Solid(0x486f94)
    );
    assert_eq!(shade(r#"w:val="pct20" w:fill="bad""#), Unsupported);
    assert_eq!(
        shade(r#"w:val="thinDiagCross" w:themeColor="unknown""#),
        Unsupported
    );
    for (name, red) in [
        (5, 13),
        (10, 26),
        (12, 32),
        (15, 38),
        (20, 51),
        (25, 64),
        (30, 77),
        (35, 89),
        (37, 96),
        (40, 102),
        (45, 115),
        (50, 128),
        (55, 140),
        (60, 153),
        (62, 159),
        (65, 166),
        (70, 179),
        (75, 191),
        (80, 204),
        (85, 217),
        (87, 223),
        (90, 230),
        (95, 242),
    ] {
        assert_eq!(
            shade(&format!(
                r#"w:val="pct{name}" w:color="FF0000" w:fill="00FF00""#
            )),
            Solid((red << 16) | ((255 - red) << 8)),
            "pct{name}"
        );
    }
}

fn math_run(text: &str, fill: &str) -> String {
    let shd = if fill.is_empty() {
        String::new()
    } else {
        format!(r#"<w:shd w:val="clear" w:fill="{fill}"/>"#)
    };
    format!("<m:r><w:rPr>{shd}</w:rPr><m:t>{text}</m:t></m:r>")
}

fn math_equation(body: &str) -> String {
    format!(
        r#"<m:oMath xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math">{body}</m:oMath>"#
    )
}

fn math_fill_bands(ops: &str, color: &str) -> Vec<[f32; 4]> {
    ops.lines()
        .filter_map(|s| s.split_once(color))
        .map(|(_, tail)| {
            let mut fields = tail.split_whitespace();
            let coords = std::array::from_fn(|_| fields.next().unwrap().parse().unwrap());
            assert_eq!(fields.next(), Some("re"));
            coords
        })
        .collect()
}

#[test]
fn linear_math_backgrounds_are_local_to_each_equation() {
    let first = math_equation(&(math_run("x", "") + &math_run("x", "FFFF00")));
    let second =
        math_equation(&(math_run("x", "") + &math_run("x", "00FF00") + &math_run("+y", "")));
    let body = format!("<w:p>{first}<w:r><w:t>-</w:t></w:r>{second}</w:p>");
    let (count, ops, _) = render_run_document("math-local-bands", &body);
    assert_eq!(count, 0);
    let yellow = math_fill_bands(&ops, "1.000 1.000 0.000 rg ");
    let green = math_fill_bands(&ops, "0.000 1.000 0.000 rg ");
    assert_eq!(yellow.len(), 1, "{yellow:?}");
    assert_eq!(green.len(), 1, "{green:?}");
    // Both shaded glyphs are x at the same size. Only the second equation
    // contains a taller operator and a descender, so its band grows vertically.
    assert!((yellow[0][2] - green[0][2]).abs() < 0.02);
    assert!(green[0][3] > yellow[0][3] + 0.5, "{yellow:?} {green:?}");
    assert!(green[0][1] < yellow[0][1], "{yellow:?} {green:?}");
}

#[test]
fn math_fraction_operands_and_superscript_keep_separate_ink_bands() {
    let fraction = math_equation(&format!(
        "<m:f><m:num>{}</m:num><m:den>{}</m:den></m:f>",
        math_run("a", "FF0000"),
        math_run("b", "00FF00"),
    ));
    let script = math_equation(&format!(
        "{}{}<m:sSup><m:e>{}</m:e><m:sup>{}</m:sup></m:sSup>",
        math_run("x", ""),
        math_run("q", "FFFF00"),
        math_run("u", ""),
        math_run("2", "FF00FF"),
    ));
    let body = format!("<w:p>{fraction}</w:p><w:p>{script}</w:p>");
    let (count, ops, _) = render_run_document("math-nested-bands", &body);
    assert_eq!(count, 0);
    let red = math_fill_bands(&ops, "1.000 0.000 0.000 rg ");
    let green = math_fill_bands(&ops, "0.000 1.000 0.000 rg ");
    let yellow = math_fill_bands(&ops, "1.000 1.000 0.000 rg ");
    let purple = math_fill_bands(&ops, "1.000 0.000 1.000 rg ");
    assert_eq!(
        (red.len(), green.len(), yellow.len(), purple.len()),
        (1, 1, 1, 1)
    );
    assert!(red[0][1] > green[0][1] + green[0][3]);
    assert!(purple[0][0] >= yellow[0][0] + yellow[0][2] - 0.02);
    assert!(purple[0][1] > yellow[0][1]);
    assert!((purple[0][1] + purple[0][3] - yellow[0][1] - yellow[0][3]).abs() < 0.04);
}

#[test]
fn explicit_none_and_clear_auto_match_word_in_all_shading_scopes() {
    use ParagraphShade::{Clear, Pattern, Solid};
    let hatch = |fg: [u8; 3], bg: [u8; 3]| {
        Pattern(ShadingPattern {
            hatch: Hatch::ThinDiagStripe,
            foreground: fg,
            background: bg,
        })
    };
    let cases = [
        (r#"w:val="clear" w:fill="FF0000""#, Solid(0xff0000)),
        (r#"w:val="clear" w:fill="FF0000" w:themeFill="none""#, Clear),
        (
            r#"w:val="clear" w:fill="FF0000" w:themeFill="none" w:color="0000FF""#,
            Solid(0xffffff),
        ),
        (
            r#"w:val="clear" w:fill="FF0000" w:themeFill="none" w:color="0000FF" w:themeColor="none""#,
            Clear,
        ),
        (
            r#"w:val="clear" w:fill="FF0000" w:themeFill="accent1""#,
            Solid(0x4472c4),
        ),
        (
            r#"w:val="clear" w:fill="FF0000" w:color="0000FF" w:themeColor="none""#,
            Solid(0xff0000),
        ),
        (r#"w:val="clear" w:fill="auto""#, Clear),
        (r#"w:val="clear" w:color="0000FF""#, Solid(0xffffff)),
        (
            r#"w:val="clear" w:fill="auto" w:themeColor="accent1""#,
            Solid(0xffffff),
        ),
        (
            r#"w:val="clear" w:themeFill="none" w:themeColor="accent1""#,
            Solid(0xffffff),
        ),
        (
            r#"w:val="solid" w:color="0000FF" w:themeFill="none""#,
            Solid(0x0000ff),
        ),
        (
            r#"w:val="solid" w:color="0000FF" w:themeColor="none""#,
            Solid(0),
        ),
        (
            r#"w:val="pct20" w:color="0000FF" w:fill="FF0000""#,
            Solid(0xcc0033),
        ),
        (
            r#"w:val="pct20" w:color="0000FF" w:fill="FF0000" w:themeFill="none""#,
            Solid(0xccccff),
        ),
        (
            r#"w:val="pct20" w:color="0000FF" w:fill="FF0000" w:themeColor="none""#,
            Solid(0xcc0000),
        ),
        (
            r#"w:val="pct20" w:color="0000FF" w:fill="FF0000" w:themeColor="none" w:themeFill="none""#,
            Solid(0xcccccc),
        ),
        (
            r#"w:val="thinDiagStripe" w:color="0000FF" w:fill="FF0000" w:themeFill="none""#,
            hatch([0, 0, 255], [255; 3]),
        ),
        (
            r#"w:val="thinDiagStripe" w:color="0000FF" w:fill="FF0000" w:themeColor="none""#,
            hatch([0; 3], [255, 0, 0]),
        ),
        (
            r#"w:val="thinDiagStripe" w:color="0000FF" w:fill="FF0000" w:themeColor="none" w:themeFill="none""#,
            hatch([0; 3], [255; 3]),
        ),
    ];
    for (attrs, expected) in cases {
        let shade = format!("<w:shd {attrs}/>");
        let body = format!(
            "<w:p><w:pPr>{shade}</w:pPr><w:r><w:t>Paragraph</w:t></w:r></w:p>\
             <w:p><w:r><w:rPr>{shade}</w:rPr><w:t>Run</w:t></w:r></w:p>{}",
            cell(&shade, "<w:r><w:t>Cell</w:t></w:r>")
        );
        let doc = parse(&body, "");
        let mut paras = doc.paragraphs();
        assert_eq!(paras.next().unwrap().shade, Some(expected), "{attrs}");
        assert_eq!(
            paras.next().unwrap().runs[0].format.shade,
            Some(expected),
            "{attrs}"
        );
        let c = &doc.tables().next().unwrap().row_items[0].cells[0];
        assert!(!c.unsupported_shade, "{attrs}");
        assert!(c.shade_explicit, "{attrs}");
        match expected {
            Clear => assert_eq!((c.shade, c.pattern), (None, None), "{attrs}"),
            Solid(rgb) => assert_eq!((c.shade, c.pattern), (Some(rgb), None), "{attrs}"),
            Pattern(pattern) => assert_eq!((c.shade, c.pattern), (None, Some(pattern)), "{attrs}"),
            _ => unreachable!(),
        }
    }
}
