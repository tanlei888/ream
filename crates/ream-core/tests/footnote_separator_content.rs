//! A custom separator can contain real text even in a single-column document.
mod common;
#[path = "common/pdf_ops.rs"]
mod pdf_ops;

use ream_core::{font::FontSet, layout::layout, ConvStats};
use std::collections::HashMap;
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

const NS: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#;
const REF: &str = r#"<w:r><w:footnoteReference w:id="1"/></w:r>"#;
const SHADED: &str =
    r#"<w:r><w:rPr><w:shd w:val="clear" w:fill="FFFF00"/></w:rPr><w:t>Sep</w:t></w:r>"#;

const RULE: &str = "<w:r><w:separator/></w:r>";
const CONT_RULE: &str = "<w:r><w:continuationSeparator/></w:r>";
const EXACT: &str =
    r#"<w:pPr><w:spacing w:before="0" w:after="0" w:line="280" w:lineRule="exact"/></w:pPr>"#;

fn fixture(refs: &str, separator: &str, continuation: &str, lines: usize) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let path = std::env::temp_dir().join(format!(
        "ream-fn-sep-{}-{}.docx",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
    let opts = zip::write::SimpleFileOptions::default();
    zip.start_file("word/document.xml", opts).unwrap();
    write!(
        zip,
        r#"<w:document {NS}><w:body><w:p>{EXACT}<w:r><w:t>Body</w:t></w:r>{refs}</w:p><w:sectPr>
          <w:pgSz w:w="7200" w:h="4800"/><w:pgMar w:top="720" w:bottom="720" w:left="720" w:right="720"/>
        </w:sectPr></w:body></w:document>"#
    )
    .unwrap();
    zip.start_file("word/styles.xml", opts).unwrap();
    write!(
        zip,
        r#"<w:styles {NS}><w:style w:styleId="RedRule" w:type="character">
        <w:rPr><w:color w:val="FF0000"/><w:shd w:val="clear" w:fill="FFFF00"/></w:rPr>
        </w:style></w:styles>"#
    )
    .unwrap();
    zip.start_file("word/footnotes.xml", opts).unwrap();
    let note = format!("<w:p>{EXACT}<w:r><w:t>First</w:t></w:r></w:p>").repeat(lines);
    write!(
        zip,
        r#"<w:footnotes {NS}>
          <w:footnote w:type="separator" w:id="-1">{separator}</w:footnote>
          <w:footnote w:type="continuationSeparator" w:id="0">{continuation}</w:footnote>
          <w:footnote w:id="1">{note}</w:footnote>
          <w:footnote w:id="2"><w:p><w:r><w:t>Second</w:t></w:r></w:p></w:footnote>
        </w:footnotes>"#
    )
    .unwrap();
    zip.finish().unwrap();
    path
}

fn omissions(refs: &str, separator: &str, continuation: &str) -> usize {
    let path = fixture(
        refs,
        &format!("<w:p>{separator}{RULE}</w:p>"),
        &format!("<w:p>{continuation}{CONT_RULE}</w:p>"),
        1,
    );
    let parsed = ream_core::parse_file(&path).unwrap();
    std::fs::remove_file(path).unwrap();
    parsed.unsupported_objects
}

fn render(path: PathBuf) -> (ConvStats, String) {
    let font = common::font_path().expect("set REAM_TEST_FONT to a supported font");
    let pdf = path.with_extension("pdf");
    let stats = ream_core::convert(&path, &pdf, &font, 11.0, true).unwrap();
    let ops = pdf_ops::page_streams(&std::fs::read(&pdf).unwrap());
    std::fs::remove_file(path).unwrap();
    std::fs::remove_file(pdf).unwrap();
    (stats, ops)
}

#[test]
fn custom_separator_text_prints_once_with_or_without_shading() {
    assert_eq!(omissions(REF, SHADED, ""), 0);
    let both = format!(r#"{REF}<w:r><w:footnoteReference w:id="2"/></w:r>"#);
    let plain = "<w:r><w:t>Sep</w:t></w:r>";
    assert_eq!(omissions(&both, plain, ""), 0);
    for content in [plain, SHADED] {
        let sep = format!("<w:p>{content}{RULE}</w:p>");
        let (stats, ops) = render(fixture(&both, &sep, "<w:p/>", 1));
        assert!(!stats.has_known_omissions(), "{stats:?}");
        assert_eq!(stats.glyphs, "Body12SepFirstSecond".len());
        assert_eq!(ops.contains("1.000 1.000 0.000 rg"), content == SHADED);
        assert_eq!(ops.matches(" l S").count(), 1);
    }
}

#[test]
fn standard_hidden_and_unused_separator_content_add_no_omissions() {
    assert_eq!(omissions(REF, "", ""), 0);
    assert_eq!(omissions("", SHADED, ""), 0);
    assert_eq!(omissions(REF, "", SHADED), 0);
    let hidden = SHADED.replace("<w:rPr>", "<w:rPr><w:vanish/>");
    assert_eq!(omissions(REF, &hidden, ""), 0);
    let hidden_ref = REF.replace("<w:r>", "<w:r><w:rPr><w:vanish/></w:rPr>");
    // Hidden references already carry their own pagination diagnostic.
    assert_eq!(
        omissions(&hidden_ref, SHADED, ""),
        omissions(&hidden_ref, "", "")
    );
}

#[test]
fn styled_rule_preserves_advance_color_and_background_between_words() {
    let sep = format!(
        r#"<w:p>{EXACT}{SHADED}
        <w:r><w:rPr><w:rStyle w:val="RedRule"/></w:rPr><w:separator/><w:t>Tail</w:t></w:r>
        </w:p>"#
    );
    let path = fixture(REF, &sep, "<w:p/>", 1);
    let doc = ream_core::parse_file(&path).unwrap().doc;
    let fonts = FontSet::new(&common::font_path().unwrap()).unwrap();
    let (laid, _) = layout(&doc, &fonts, &HashMap::new(), 11.0, &HashMap::new());
    let line = &laid.pages[0].lines[1];
    let glyphs = &line.glyphs;
    assert_eq!(glyphs[2].ch, 'p');
    let rule = &glyphs[3];
    assert!((rule.x - glyphs[2].x - glyphs[2].adv).abs() < 0.02);
    assert!((rule.adv - 144.0).abs() < 0.02);
    assert_eq!(rule.color, Some(0xff0000));
    assert_eq!(rule.highlight, Some(0xffff00));
    assert_eq!(glyphs[4].ch, 'T');
    assert!((glyphs[4].x - rule.x - rule.adv).abs() < 0.02);
    let (stats, ops) = render(path);
    assert!(!stats.has_known_omissions(), "{stats:?}");
    assert!(ops.contains("1.000 0.000 0.000 RG"));
    assert!(ops.contains("1.000 1.000 0.000 rg"));
    assert!(ops.contains(" l S"));
}

#[test]
fn text_only_empty_and_hidden_rules_suppress_the_default_rule() {
    let hidden = r#"<w:r><w:rPr><w:vanish/></w:rPr><w:separator/><w:t>Hidden</w:t></w:r>"#;
    for content in ["", hidden, SHADED] {
        let sep = format!("<w:p>{EXACT}{content}</w:p>");
        let (stats, ops) = render(fixture(REF, &sep, "<w:p/>", 1));
        assert!(!stats.has_known_omissions(), "{stats:?}");
        assert_eq!(stats.lines, 3);
        let printed = if content == SHADED { "Sep" } else { "" };
        assert_eq!(stats.glyphs, "Body1First".len() + printed.len());
        assert!(!ops.contains(" l S") && !ops.contains("144.00 0."));
    }
}

#[test]
fn full_separator_height_and_continuation_rule_follow_note_fragments() {
    // 168 pt of body height. The first page holds a body line, three
    // separator lines and eight note lines. The next holds eleven notes.
    let sep = format!("<w:p>{EXACT}{SHADED}</w:p><w:p>{EXACT}{RULE}</w:p><w:p>{EXACT}</w:p>");
    let more = SHADED.replace("FFFF00", "00FF00").replace("Sep", "More");
    let cont = format!("<w:p>{EXACT}{more}{CONT_RULE}</w:p>");
    let path = fixture(REF, &sep, &cont, 20);
    let doc = ream_core::parse_file(&path).unwrap().doc;
    let fonts = FontSet::new(&common::font_path().unwrap()).unwrap();
    let (laid, _) = layout(&doc, &fonts, &HashMap::new(), 11.0, &HashMap::new());
    assert_eq!(laid.pages.len(), 3);
    for (i, page) in laid.pages.iter().enumerate() {
        let notes = page
            .lines
            .iter()
            .filter(|l| l.glyphs.first().is_some_and(|g| g.ch == 'F'))
            .count();
        assert_eq!(notes, [8, 11, 1][i]);
        if i > 0 {
            let line = &page.lines[0];
            let rule = line.glyphs.last().unwrap();
            assert!((rule.x + rule.adv - 288.0).abs() < 0.02);
            assert!(rule.x > 0.0);
        }
        assert!(page
            .lines
            .windows(2)
            .all(|w| w[0].baseline - w[1].baseline >= 13.99));
    }
    let (stats, ops) = render(path);
    assert!(!stats.has_known_omissions(), "{stats:?}");
    assert_eq!(ops.matches("1.000 1.000 0.000 rg").count(), 1);
    assert_eq!(ops.matches("0.000 1.000 0.000 rg").count(), 2);
    assert_eq!(ops.matches(" l S").count(), 3);
}

#[test]
fn unsupported_separator_table_link_is_reported_once_only_when_printed() {
    let table = r#"<w:tbl><w:tr><w:tc><w:p><w:hyperlink w:anchor="bookmark">
        <w:r><w:t>Table</w:t></w:r></w:hyperlink></w:p></w:tc></w:tr></w:tbl>"#;
    let sep = format!("<w:p>{EXACT}{RULE}</w:p>");
    let (unused, _) = render(fixture(REF, &sep, table, 1));
    assert!(!unused.has_known_omissions());
    let (used, _) = render(fixture(REF, &sep, table, 30));
    assert!(used.pages >= 3);
    assert_eq!(used.unsupported_objects, 1);
    let (ordinary, _) = render(fixture(REF, table, &sep, 1));
    assert_eq!(ordinary.unsupported_objects, 1);
}

fn table(content: &str) -> String {
    format!(
        r#"<w:tbl><w:tblPr><w:tblW w:type="dxa" w:w="3600"/></w:tblPr>
        <w:tblGrid><w:gridCol w:w="3600"/></w:tblGrid><w:tr><w:tc><w:tcPr>
        <w:tcW w:type="dxa" w:w="3600"/><w:shd w:val="clear" w:fill="00FF00"/>
        </w:tcPr><w:p>{EXACT}{content}</w:p></w:tc></w:tr></w:tbl>"#
    )
}

#[test]
fn table_content_and_cell_fill_follow_printed_separators() {
    let plain = "<w:tbl><w:tr><w:tc><w:p><w:r><w:t>Table</w:t></w:r></w:p></w:tc></w:tr></w:tbl>";
    let (stats, _) = render(fixture(REF, plain, "<w:p/>", 1));
    assert!(!stats.has_known_omissions(), "{stats:?}");
    assert_eq!(stats.tables, 1);
    assert_eq!(stats.glyphs, "Body1TableFirst".len());
    let t = table(SHADED);
    let (stats, ops) = render(fixture(REF, &t, &t, 35));
    assert!(!stats.has_known_omissions(), "{stats:?}");
    assert!(stats.pages > 2);
    assert_eq!(stats.tables, stats.pages);
    assert_eq!(
        stats.glyphs,
        "Body1".len() + 35 * "First".len() + stats.pages * "Sep".len()
    );
    assert_eq!(ops.matches("1.000 1.000 0.000 rg").count(), stats.pages);
    assert_eq!(ops.matches("0.000 1.000 0.000 rg").count(), stats.pages);
}

#[test]
fn page_fields_refresh_in_paragraphs_and_nested_story_cells() {
    let fields = r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r>
        <w:r><w:instrText> PAGE \* ROMAN </w:instrText></w:r>
        <w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>99</w:t></w:r>
        <w:r><w:fldChar w:fldCharType="end"/></w:r><w:r><w:t>/</w:t></w:r>
        <w:fldSimple w:instr="NUMPAGES"><w:r><w:rPr><w:shd w:val="clear" w:fill="FFFF00"/></w:rPr>
        <w:t>99</w:t></w:r></w:fldSimple><w:r><w:t>/</w:t></w:r>
        <w:fldSimple w:instr="SECTIONPAGES"><w:r><w:t>99</w:t></w:r></w:fldSimple>"#;
    let sep = format!("<w:p>{EXACT}{fields}</w:p>");
    let path = fixture(REF, &sep, &table(fields), 23);
    let doc = ream_core::parse_file(&path).unwrap().doc;
    let fonts = FontSet::new(&common::font_path().unwrap()).unwrap();
    let (laid, _) = layout(&doc, &fonts, &HashMap::new(), 11.0, &HashMap::new());
    assert_eq!(laid.pages.len(), 3);
    for (page, expected) in laid.pages.iter().zip(["I/3/1", "II/3/1", "III/3/1"]) {
        let text: String = page
            .lines
            .iter()
            .flat_map(|l| l.glyphs.iter().map(|g| g.ch))
            .collect();
        assert!(text.contains(expected), "{text:?}");
        assert!(!text.contains("99"));
    }
    let (stats, ops) = render(path);
    assert!(!stats.has_known_omissions(), "{stats:?}");
    assert!(!ops.contains("1.000 1.000 0.000 rg"));
}

#[test]
fn anchored_textbox_paints_on_each_continuation_without_leaking_into_note_text() {
    let textbox = format!(
        r#"<w:p>{EXACT}<w:r><w:drawing>
        <wp:anchor xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing"
            xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"
            xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"
            relativeHeight="1" behindDoc="0">
        <wp:positionH relativeFrom="margin"><wp:posOffset>1651000</wp:posOffset></wp:positionH>
        <wp:positionV relativeFrom="page"><wp:posOffset>0</wp:posOffset></wp:positionV>
        <wp:extent cx="1524000" cy="381000"/><wp:wrapNone/>
        <a:graphic><a:graphicData><wps:wsp><wps:spPr><a:prstGeom prst="rect"/>
        <a:solidFill><a:srgbClr val="FF0000"/></a:solidFill></wps:spPr>
        <wps:txbx><w:txbxContent><w:p>{EXACT}{SHADED}</w:p></w:txbxContent></wps:txbx>
        <wps:bodyPr/></wps:wsp></a:graphicData></a:graphic>
        </wp:anchor></w:drawing></w:r>{CONT_RULE}</w:p>"#
    );
    let path = fixture(REF, "<w:p/>", &textbox, 25);
    let doc = ream_core::parse_file(&path).unwrap().doc;
    let fonts = FontSet::new(&common::font_path().unwrap()).unwrap();
    let (laid, _) = layout(&doc, &fonts, &HashMap::new(), 11.0, &HashMap::new());
    assert!(laid.pages.len() > 2);
    assert!(laid.pages[0].shape_layers.is_empty());
    for page in laid.pages.iter().skip(1) {
        assert_eq!(page.shape_layers.len(), 1);
        let layer = &page.shape_layers[0];
        assert_eq!(layer.graphics.len(), 1);
        assert_eq!(layer.lines.len(), 1);
        let line = &layer.lines[0];
        assert!((line.glyphs[0].x - 137.2).abs() < 0.1);
        assert!(line.baseline < page.lines[0].baseline);
        assert!(line.baseline > page.lines[1].baseline);
    }
    let (stats, ops) = render(path);
    assert!(!stats.has_known_omissions(), "{stats:?}");
    assert_eq!(ops.matches("1.000 1.000 0.000 rg").count(), stats.pages - 1);
    assert_eq!(
        stats.glyphs,
        "Body1".len() + 25 * "First".len() + (stats.pages - 1) * "Sep".len()
    );
}

#[test]
fn continuation_rules_use_the_referencing_sections_measure() {
    let sep = format!("<w:p>{EXACT}{SHADED}</w:p>");
    let cont = format!("<w:p>{EXACT}{SHADED}{CONT_RULE}</w:p>");
    let path = fixture(REF, &sep, &cont, 30);
    let mut doc = ream_core::parse_file(&path).unwrap().doc;
    std::fs::remove_file(path).unwrap();
    let fonts = FontSet::new(&common::font_path().unwrap()).unwrap();
    let mut first = doc.sections[0].clone();
    first.page.width = 240.0;
    doc.sections.insert(0, first);
    doc.blocks
        .insert(0, ream_core::model::Block::SectionBreak(1));
    doc.blocks
        .insert(0, ream_core::model::Block::Para(Default::default()));
    for (columns, expected) in [(1, 288.0), (2, 126.0)] {
        doc.sections[1].columns.count = columns;
        let (laid, stats) = layout(&doc, &fonts, &HashMap::new(), 11.0, &HashMap::new());
        assert_eq!(stats.partial_columns, 0);
        let last = laid.pages.last().unwrap();
        let rule = last.lines[0].glyphs.last().unwrap();
        assert!((rule.x + rule.adv - expected).abs() < 0.02);
    }
}

#[test]
fn footnote_text_wraps_to_referring_section_and_column_width() {
    use ream_core::model::Block;
    let sep = format!("<w:p>{EXACT}{SHADED}</w:p>");
    let path = fixture(REF, &sep, "<w:p/>", 1);
    let mut doc = ream_core::parse_file(&path).unwrap().doc;
    std::fs::remove_file(path).unwrap();
    let fonts = FontSet::new(&common::font_path().unwrap()).unwrap();
    let note = doc.footnotes.get_mut(&1).unwrap();
    let Block::Para(p) = &mut note[0] else {
        panic!("expected a footnote paragraph");
    };
    let text = "WW WW WW WW WW WW WW WW";
    p.runs[0].text = text.to_string();
    p.runs[0].format.size_hp = Some(22);

    // Compare with the same note in single-section controls. Font widths vary
    // across platforms, but the narrow (54 pt), wide (288 pt), and two-column
    // (126 pt) measures must induce different wrapping as checked below.
    let wrap = |doc: &ream_core::model::Doc| {
        let (laid, stats) = layout(doc, &fonts, &HashMap::new(), 11.0, &HashMap::new());
        assert_eq!(stats.partial_columns, 0);
        let lines: Vec<String> = laid
            .pages
            .iter()
            .flat_map(|page| &page.lines)
            .filter(|line| line.glyphs.iter().any(|g| g.ch == 'W'))
            .map(|line| line.glyphs.iter().map(|g| g.ch).collect())
            .collect();
        assert_eq!(lines.concat().replace(' ', ""), text.replace(' ', ""));
        lines
    };
    let mut narrow = doc.clone();
    narrow.sections[0].page.width = 126.0;
    let narrow_lines = wrap(&narrow);
    let wide_lines = wrap(&doc);
    let mut columns = doc.clone();
    columns.sections[0].columns.count = 2;
    let column_lines = wrap(&columns);
    assert_eq!(wide_lines.len(), 1);
    assert!(column_lines.len() > wide_lines.len());
    assert!(narrow_lines.len() > column_lines.len());

    for (mut later, expected) in [(doc, wide_lines), (columns, column_lines)] {
        later.sections.insert(0, narrow.sections[0].clone());
        later.blocks.insert(0, Block::SectionBreak(1));
        later.blocks.insert(0, Block::Para(Default::default()));
        assert_eq!(wrap(&later), expected);
    }
}

#[test]
fn oversized_separator_preserves_note_and_reports_unavoidable_overlap() {
    let too_tall = format!("<w:p>{EXACT}{SHADED}</w:p>").repeat(18);
    let (used, ops) = render(fixture(REF, &too_tall, "<w:p/>", 1));
    assert_eq!(used.pages, 1);
    assert_eq!(used.unsupported_objects, 1);
    assert_eq!(used.glyphs, "Body1First".len() + 18 * "Sep".len());
    assert_eq!(ops.matches("1.000 1.000 0.000 rg").count(), 18);
    let (unused, _) = render(fixture(REF, "<w:p/>", &too_tall, 1));
    assert!(!unused.has_known_omissions(), "{unused:?}");
}

#[test]
fn unused_continuations_do_not_contribute_missing_or_complex_text() {
    let sep = format!("<w:p>{EXACT}{RULE}</w:p>");
    let cont = format!("<w:p>{EXACT}<w:r><w:t>العربية</w:t></w:r>{CONT_RULE}</w:p>");
    let (short, _) = render(fixture(REF, &sep, &cont, 1));
    assert!(!short.has_known_omissions(), "{short:?}");
    let (long, _) = render(fixture(REF, &sep, &cont, 24));
    assert!(long.pages > 1);
    assert!(long.unsupported_complex_text);
}

#[test]
fn explicit_separator_spacing_reserves_the_entire_box() {
    let y = |after| {
        let sep = format!(
            r#"<w:p><w:pPr><w:spacing w:line="420" w:lineRule="exact" w:after="{after}"/></w:pPr>{RULE}</w:p>"#
        );
        let path = fixture(REF, &sep, "<w:p/>", 1);
        let doc = ream_core::parse_file(&path).unwrap().doc;
        let fonts = FontSet::new(&common::font_path().unwrap()).unwrap();
        let (laid, _) = layout(&doc, &fonts, &HashMap::new(), 11.0, &HashMap::new());
        let (stats, _) = render(path);
        assert!(!stats.has_known_omissions());
        let line = &laid.pages[0].lines[1];
        let [top, bottom] = line.box_offsets.unwrap();
        assert!((top - bottom - 21.0).abs() < 0.01);
        line.baseline
    };
    assert!((y(180) - y(0) - 9.0).abs() < 0.01);
}
