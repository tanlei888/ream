mod common;
use ream_core::{
    doc::parse_document, font::FontSet, layout::layout, model::*, styles::parse_styles,
    theme::Theme,
};
use std::collections::HashMap;
fn parse(body: &str, styles: &str) -> Doc {
    let x = format!(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{body}<w:sectPr><w:pgSz w:w="6000" w:h="10000"/><w:pgMar w:top="720" w:bottom="720" w:left="720" w:right="720"/></w:sectPr></w:body></w:document>"#
    );
    let styles = format!(
        r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">{styles}</w:styles>"#
    );
    parse_document(
        &x,
        &parse_styles(&styles, &Theme::default()),
        &Theme::default(),
        &HashMap::new(),
    )
}

#[test]
fn inherited_nil_clear_and_pattern_shading() {
    let styles = r#"<w:style w:type="paragraph" w:styleId="P"><w:pPr><w:shd w:val="clear" w:fill="FF0000"/></w:pPr></w:style>"#;
    let d = parse(
        r#"<w:p><w:pPr><w:pStyle w:val="P"/></w:pPr><w:r><w:t>A</w:t></w:r></w:p><w:p><w:pPr><w:pStyle w:val="P"/><w:shd w:val="nil"/></w:pPr><w:r><w:t>B</w:t></w:r></w:p><w:p><w:pPr><w:pStyle w:val="P"/><w:shd w:val="clear" w:fill="auto"/></w:pPr><w:r><w:t>C</w:t></w:r></w:p><w:p><w:pPr><w:shd w:val="pct20" w:fill="00FF00"/></w:pPr><w:r><w:t>D</w:t></w:r></w:p><w:p><w:pPr><w:shd w:val="pct21" w:fill="00FF00"/></w:pPr><w:r><w:t>E</w:t></w:r></w:p>"#,
        styles,
    );
    let got: Vec<_> = d.paragraphs().map(|p| p.shade).collect();
    assert_eq!(
        got,
        vec![
            Some(ParagraphShade::Solid(0xff0000)),
            Some(ParagraphShade::Solid(0xff0000)),
            Some(ParagraphShade::Clear),
            Some(ParagraphShade::Solid(0x00cc00)),
            Some(ParagraphShade::Unsupported)
        ]
    );
}
#[test]
fn shade_band_honors_indents_and_actual_line_height() {
    let d = parse(
        r#"<w:p><w:pPr><w:shd w:val="clear" w:fill="FF0000"/><w:spacing w:line="360" w:lineRule="exact" w:after="120"/><w:ind w:left="360" w:right="720" w:firstLine="240"/></w:pPr><w:r><w:t>A</w:t></w:r></w:p><w:p><w:pPr><w:shd w:val="clear" w:fill="0000FF"/><w:spacing w:line="360" w:lineRule="exact"/><w:ind w:left="360" w:right="720"/></w:pPr><w:r><w:t>B</w:t></w:r></w:p>"#,
        "",
    );
    let Some(path) = common::font_path() else {
        return;
    };
    let set = FontSet::new(&path).unwrap();
    let (l, _) = layout(&d, &set, &HashMap::new(), 10.5, &HashMap::new());
    let bands: Vec<_> = l.pages[0]
        .rects
        .iter()
        .filter(|r| r.fill.is_some())
        .collect();
    assert_eq!(bands.len(), 2);
    assert!((bands[0].x - 16.5).abs() < 0.05);
    assert!((bands[0].w - 177.0).abs() < 0.05);
    assert!((bands[0].h - 24.0).abs() < 0.05);
    assert!((bands[1].h - 18.0).abs() < 0.05);
}

#[test]
fn inherited_hatches_use_both_theme_colors_and_respect_direct_overrides() {
    let style = r#"<w:style w:type="paragraph" w:styleId="Base">
        <w:pPr><w:shd w:val="thinDiagStripe" w:color="010203" w:themeColor="accent2"
        w:fill="040506" w:themeFill="accent1"/></w:pPr></w:style>
        <w:style w:type="paragraph" w:styleId="P"><w:basedOn w:val="Base"/>
        <w:pPr><w:shd w:val="nil"/></w:pPr></w:style>"#;
    let hatch = ParagraphShade::Pattern(ShadingPattern {
        hatch: Hatch::ThinDiagStripe,
        foreground: [0xed, 0x7d, 0x31],
        background: [0x44, 0x72, 0xc4],
    });
    let reference = r#"<w:pStyle w:val="P"/>"#;
    for (direct, expected, ink) in [
        ("", hatch, None),
        (r#"<w:shd w:val="nil"/>"#, hatch, None),
        (
            r#"<w:shd w:val="clear" w:fill="auto"/>"#,
            ParagraphShade::Clear,
            None,
        ),
        (
            r#"<w:shd w:val="solid" w:color="auto"/>"#,
            ParagraphShade::Solid(0),
            Some(0xffffff),
        ),
        (
            r#"<w:shd w:val="pct20" w:color="FF0000" w:fill="00FF00"/>"#,
            ParagraphShade::Solid(0x33cc00),
            None,
        ),
    ] {
        for properties in [
            format!("{reference}{direct}"),
            format!("{direct}{reference}"),
        ] {
            let body = format!("<w:p><w:pPr>{properties}</w:pPr><w:r><w:t>A</w:t></w:r></w:p>");
            let doc = parse(&body, style);
            let p = doc.paragraphs().next().unwrap();
            assert_eq!(p.shade, Some(expected), "{properties}");
            assert_eq!(p.runs[0].format.color, ink, "{properties}");
        }
    }
}

#[test]
fn conditional_table_hatch_overrides_the_inherited_fill_until_reset() {
    let styles = r#"<w:style w:type="table" w:styleId="Base">
        <w:tcPr><w:shd w:val="pct20" w:color="auto" w:fill="003377"/></w:tcPr></w:style>
        <w:style w:type="table" w:styleId="T"><w:basedOn w:val="Base"/>
        <w:tblStylePr w:type="firstRow"><w:tcPr><w:shd w:val="diagCross"
        w:color="FFFFFF" w:themeColor="accent1" w:themeShade="00"
        w:fill="010203" w:themeFill="accent2" w:themeFillTint="00"/>
        </w:tcPr></w:tblStylePr></w:style>"#;
    let hatch = ShadingPattern {
        hatch: Hatch::DiagCross,
        foreground: [0; 3],
        background: [255; 3],
    };
    for (direct, pattern, rgb) in [
        ("", Some(hatch), None),
        (r#"<w:shd w:val="nil"/>"#, Some(hatch), None),
        (r#"<w:shd w:val="clear" w:fill="auto"/>"#, None, None),
        (
            r#"<w:shd w:val="solid" w:color="FF0000" w:fill="00FF00"/>"#,
            None,
            Some(0xff0000),
        ),
    ] {
        let body = format!(
            r#"<w:tbl><w:tblPr><w:tblStyle w:val="T"/>
            <w:tblLook w:val="0020" w:firstRow="1"/></w:tblPr>
            <w:tr><w:tc><w:tcPr>{direct}</w:tcPr><w:p><w:r><w:t>A</w:t></w:r></w:p></w:tc></w:tr>
            <w:tr><w:tc><w:p><w:r><w:t>B</w:t></w:r></w:p>
            <w:p><w:pPr><w:shd w:val="clear" w:fill="FFFFFF"/></w:pPr>
            <w:r><w:t>C</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#
        );
        let doc = parse(&body, styles);
        let rows = &doc.tables().next().unwrap().row_items;
        let first = &rows[0].cells[0];
        assert_eq!((first.pattern, first.shade), (pattern, rgb), "{direct}");
        assert_eq!(first.paras[0].shade, None);
        assert_eq!(first.paras[0].runs[0].format.shade, None);
        let second = &rows[1].cells[0];
        assert_eq!((second.pattern, second.shade), (None, Some(0x00295f)));
        assert_eq!(second.paras[0].runs[0].format.color, Some(0xffffff));
        assert_eq!(second.paras[1].runs[0].format.color, None);
    }
}

#[test]
fn paragraph_hatch_does_not_bleed_outside_a_zero_padding_cell() {
    let body = r#"<w:tbl><w:tblPr><w:tblW w:w="3000" w:type="dxa"/></w:tblPr>
        <w:tblGrid><w:gridCol w:w="3000"/></w:tblGrid>
        <w:tr><w:tc><w:tcPr><w:tcW w:w="3000" w:type="dxa"/>
        <w:tcMar><w:left w:w="0" w:type="dxa"/><w:right w:w="0" w:type="dxa"/></w:tcMar>
        <w:shd w:val="clear" w:fill="FF0000"/></w:tcPr>
        <w:p><w:pPr><w:shd w:val="thinVertStripe" w:fill="00FF00"/></w:pPr>
        <w:r><w:t>Text</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#;
    let doc = parse(body, "");
    let set = FontSet::new(&common::font_path().expect("test font")).unwrap();
    let (result, _) = layout(&doc, &set, &HashMap::new(), 10.5, &HashMap::new());
    let rects = &result.pages[0].rects;
    let cell = rects.iter().find(|r| r.fill == Some(0xff0000)).unwrap();
    let band = rects.iter().find(|r| r.paragraph_band).unwrap();
    assert_eq!(band.pattern.unwrap().hatch, Hatch::ThinVertStripe);
    assert!((cell.x - band.x).abs() < 0.05);
    assert!((cell.w - band.w).abs() < 0.05);
}

#[test]
fn table_paragraph_fills_are_separate_from_cell_and_run_styles() {
    let styles = r#"
        <w:docDefaults><w:pPrDefault><w:pPr><w:shd w:val="clear" w:fill="123456"/></w:pPr></w:pPrDefault></w:docDefaults>
        <w:style w:type="paragraph" w:styleId="P"><w:pPr><w:shd w:val="clear" w:fill="0000FF"/></w:pPr></w:style>
        <w:style w:type="table" w:styleId="Base">
          <w:pPr><w:shd w:val="thinDiagStripe" w:color="FF0000" w:fill="00FF00"/></w:pPr>
          <w:tcPr><w:shd w:val="clear" w:fill="00FF00"/></w:tcPr>
          <w:tblStylePr w:type="firstRow"><w:pPr><w:shd w:val="diagCross" w:color="0000FF" w:fill="FFFF00"/>
            <w:rPr><w:shd w:val="clear" w:fill="FF0000"/></w:rPr></w:pPr></w:tblStylePr>
        </w:style>
        <w:style w:type="table" w:styleId="T"><w:basedOn w:val="Base"/></w:style>"#;
    let body = r#"<w:p><w:r><w:t>Body</w:t></w:r></w:p>
        <w:tbl><w:tblPr><w:tblStyle w:val="T"/><w:tblLook w:val="0020" w:firstRow="1"/></w:tblPr>
        <w:tr><w:tc>
          <w:p><w:r><w:t>Conditional</w:t></w:r></w:p>
          <w:p><w:pPr><w:pStyle w:val="P"/></w:pPr><w:r><w:t>Styled</w:t></w:r></w:p>
          <w:p><w:pPr><w:shd w:val="clear" w:fill="auto"/></w:pPr><w:r><w:t>Clear</w:t></w:r></w:p>
        </w:tc></w:tr>
        <w:tr><w:tc><w:p><w:pPr><w:shd w:val="nil"/></w:pPr><w:r><w:t>Inherited</w:t></w:r></w:p></w:tc></w:tr>
        </w:tbl>"#;
    let doc = parse(body, styles);
    assert_eq!(
        doc.paragraphs().next().unwrap().shade,
        Some(ParagraphShade::Solid(0x123456))
    );
    let rows = &doc.tables().next().unwrap().row_items;
    let first = &rows[0].cells[0];
    assert_eq!(first.shade, Some(0x00ff00));
    assert_eq!(
        first.paras[0].shade,
        Some(ParagraphShade::Pattern(ShadingPattern {
            hatch: Hatch::DiagCross,
            foreground: [0, 0, 255],
            background: [255, 255, 0],
        }))
    );
    assert_eq!(first.paras[0].runs[0].format.shade, None);
    assert_eq!(first.paras[1].shade, Some(ParagraphShade::Solid(0x0000ff)));
    assert_eq!(first.paras[1].runs[0].format.color, Some(0xffffff));
    assert_eq!(first.paras[2].shade, Some(ParagraphShade::Clear));
    assert_eq!(
        rows[1].cells[0].paras[0].shade,
        Some(ParagraphShade::Pattern(ShadingPattern {
            hatch: Hatch::ThinDiagStripe,
            foreground: [255, 0, 0],
            background: [0, 255, 0],
        }))
    );
}
