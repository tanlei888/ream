//! Exercise the PDF bands, extracted glyph stream and strict-mode diagnostics together.
mod common;
#[path = "common/pdf_ops.rs"]
mod pdf_ops;

use ream_core::ConvStats;
use std::io::Write;
use std::sync::atomic::{AtomicUsize, Ordering};

const SHADE: &str = r#"<w:shd w:val="clear" w:fill="FFFF00"/>"#;
const HIGH: &str = r#"<w:highlight w:val="red"/>"#;
const YELLOW: &str = "1.000 1.000 0.000 rg ";
const RED: &str = "1.000 0.000 0.000 rg ";
const STOPS: &str = r#"<w:pPr><w:tabs><w:tab w:val="left" w:pos="1080"/><w:tab w:val="left" w:pos="2160"/></w:tabs><w:spacing w:line="400" w:lineRule="exact"/></w:pPr>"#;

fn render(body: &str) -> (ConvStats, String, Vec<String>) {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let src = std::env::temp_dir().join(format!("ream-tabs-{}-{id}.docx", std::process::id()));
    let out = src.with_extension("pdf");
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&src).unwrap());
    zip.start_file(
        "word/document.xml",
        zip::write::SimpleFileOptions::default(),
    )
    .unwrap();
    write!(
        zip,
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
        <w:body>{body}<w:sectPr><w:pgSz w:w="6000" w:h="10000"/>
        <w:pgMar w:top="720" w:bottom="720" w:left="720" w:right="720"/>
        </w:sectPr></w:body></w:document>"#
    )
    .unwrap();
    zip.finish().unwrap();
    let font = common::font_path().expect("set REAM_TEST_FONT to a supported font");
    let stats = ream_core::convert(&src, &out, &font, 10.5, true).unwrap();
    let pdf = std::fs::read(&out).unwrap();
    std::fs::remove_file(src).unwrap();
    std::fs::remove_file(out).unwrap();
    assert!(!stats.has_known_omissions(), "{stats:?}");
    let ops = pdf_ops::page_streams(&pdf);
    assert!(ops.contains(" Tf"));
    let links = String::from_utf8_lossy(&pdf)
        .lines()
        .filter(|s| s.contains("/Subtype /Link"))
        .map(str::to_owned)
        .collect();
    (stats, ops, links)
}

fn bands(ops: &str, colour: &str) -> Vec<[f32; 4]> {
    ops.lines()
        .filter_map(|s| s.split_once(colour))
        .map(|(_, tail)| {
            let mut fields = tail.split_whitespace();
            let coords = std::array::from_fn(|_| fields.next().unwrap().parse().unwrap());
            assert_eq!(fields.next(), Some("re"));
            coords
        })
        .collect()
}

fn text_ops(ops: &str) -> &str {
    ops.split_once("BT\n").unwrap().1
}

#[test]
fn tab_advances_cover_leading_trailing_standalone_and_consecutive_stops() {
    let tab = format!("<w:r><w:rPr>{SHADE}</w:rPr><w:tab/></w:r>");
    let body = format!(
        "<w:p>{STOPS}{tab}<w:r><w:t>A</w:t></w:r></w:p>
         <w:p>{STOPS}<w:r><w:t>A</w:t></w:r>{tab}</w:p>
         <w:p>{STOPS}{tab}</w:p>
         <w:p>{STOPS}{tab}{tab}<w:r><w:t>B</w:t></w:r></w:p>"
    );
    let (st, ops, _) = render(&body);
    assert_eq!((st.lines, st.glyphs), (4, 3));
    let (control, plain, _) = render(&body.replace(SHADE, ""));
    assert_eq!((control.lines, control.glyphs), (4, 3));
    assert_eq!(text_ops(&ops), text_ops(&plain));
    let bars = bands(&ops, YELLOW);
    assert_eq!(bars.len(), 4);
    assert!(bars.iter().all(|b| b[3] == 20.0));
    assert_eq!((bars[0][0], bars[0][2]), (36.0, 54.0));
    assert!(bars[1][0] > 36.0 && (bars[1][0] + bars[1][2] - 90.0).abs() < 0.02);
    assert_eq!((bars[2][0], bars[2][2]), (36.0, 54.0));
    assert_eq!((bars[3][0], bars[3][2]), (36.0, 108.0));
}

#[test]
fn plain_tab_separates_equal_backgrounds_and_highlight_wins_on_the_tab() {
    let a = format!("<w:r><w:rPr>{HIGH}</w:rPr><w:t>A</w:t></w:r>");
    let body = format!(
        "<w:p>{STOPS}{a}<w:r><w:tab/></w:r>{a}</w:p>
         <w:p>{STOPS}<w:r><w:rPr>{HIGH}{SHADE}</w:rPr><w:tab/></w:r><w:r><w:t>B</w:t></w:r></w:p>"
    );
    let (st, ops, _) = render(&body);
    assert_eq!(st.glyphs, 3);
    assert!(bands(&ops, YELLOW).is_empty());
    let bars = bands(&ops, RED);
    assert_eq!(bars.len(), 3);
    assert!(bars[0][0] + bars[0][2] < bars[1][0]);
    assert_eq!((bars[1][0], bars[1][2]), (90.0, bars[0][2]));
    assert_eq!((bars[2][0], bars[2][2]), (36.0, 54.0));
}

#[test]
fn leader_covers_the_entire_tab_once_inside_a_shaded_cell() {
    let body = format!(
        r#"<w:tbl><w:tblPr><w:tblW w:w="4000" w:type="dxa"/></w:tblPr>
        <w:tblGrid><w:gridCol w:w="4000"/></w:tblGrid><w:tr><w:tc>
        <w:tcPr><w:tcW w:w="4000" w:type="dxa"/><w:shd w:val="clear" w:fill="0000FF"/></w:tcPr>
        <w:p><w:pPr><w:tabs><w:tab w:val="left" w:pos="2160" w:leader="dot"/></w:tabs></w:pPr>
        <w:r><w:rPr>{SHADE}</w:rPr><w:tab/></w:r><w:r><w:t>B</w:t></w:r></w:p>
        </w:tc></w:tr></w:tbl>"#
    );
    let (st, ops, _) = render(&body);
    assert!(st.glyphs > 1, "dot leaders should still be printed");
    let bars = bands(&ops, YELLOW);
    assert_eq!(bars.len(), 1);
    assert_eq!(bars[0][2], 108.0);
    assert!(ops.find("0.000 0.000 1.000 rg").unwrap() < ops.find(YELLOW).unwrap());
}

#[test]
fn painted_tab_preserves_pdf_text_and_link_geometry_across_line_breaks() {
    let source = |pr: &str| {
        format!(
            r#"<w:p><w:bookmarkStart w:id="1" w:name="back"/><w:r><w:t>Start</w:t></w:r><w:bookmarkEnd w:id="1"/></w:p>
        <w:p>{STOPS}<w:hyperlink w:anchor="back"><w:r>
        <w:rPr><w:u w:val="single"/>{pr}</w:rPr><w:t>A</w:t><w:tab/><w:t>B</w:t>
        <w:br/><w:tab/><w:t>C</w:t></w:r></w:hyperlink></w:p>"#
        )
    };
    let (control, plain, expected) = render(&source(""));
    let (st, ops, actual) = render(&source(SHADE));
    assert_eq!(st.glyphs, control.glyphs);
    assert_eq!(st.font_bytes, control.font_bytes);
    assert_eq!(expected.len(), 2);
    assert_eq!(actual, expected);
    assert_eq!(text_ops(&ops), text_ops(&plain));
    let bars = bands(&ops, YELLOW);
    assert_eq!(bars.len(), 2);
    assert!(bars.iter().all(|b| b[0] == 36.0 && b[2] > 54.0));
}

#[test]
fn pattern_on_a_tab_stays_at_its_stop_when_the_following_word_wraps() {
    let tail = "W".repeat(100);
    let pattern = r#"<w:shd w:val="diagStripe" w:fill="FFFF00" w:color="0000FF"/>"#;
    let body = format!(
        "<w:p>{STOPS}<w:r><w:t>A B</w:t></w:r>
        <w:r><w:rPr>{pattern}</w:rPr><w:tab/></w:r>
        <w:r><w:t>{tail}</w:t></w:r></w:p>"
    );
    let (st, ops, _) = render(&body);
    assert!(st.lines > 1);
    let bars = bands(&ops, " scn ");
    assert_eq!(bars.len(), 1);
    assert!(bars[0][0] > 36.0 && (bars[0][0] + bars[0][2] - 90.0).abs() < 0.02);
    let (_, plain, _) = render(&body.replace(pattern, ""));
    assert_eq!(text_ops(&ops), text_ops(&plain));
}

#[test]
fn trailing_tabs_count_towards_the_aligned_width_with_and_without_paint() {
    let tab = format!("<w:r><w:rPr>{SHADE}</w:rPr><w:tab/></w:r>");
    for (align, right) in [("center", 177.0), ("right", 264.0)] {
        let props = STOPS.replace("</w:pPr>", &format!(r#"<w:jc w:val="{align}"/></w:pPr>"#));
        let body =
            format!("<w:p>{props}<w:r><w:t>Ab</w:t></w:r>{tab}</w:p><w:p>{props}{tab}</w:p>");
        let (_, ops, _) = render(&body);
        let (_, plain, _) = render(&body.replace(SHADE, ""));
        assert_eq!(text_ops(&ops), text_ops(&plain));
        let bars = bands(&ops, YELLOW);
        assert_eq!(bars.len(), 2);
        for b in bars {
            assert!((b[0] + b[2] - right).abs() < 0.02, "{align} {b:?}");
        }
    }
}

fn tab_doc(body: &str, extra: &str) -> ream_core::model::Doc {
    let xml = format!(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
        <w:body>{body}<w:sectPr><w:pgSz w:w="12240" w:h="15840"/>
        <w:pgMar w:top="1440" w:bottom="1440" w:left="1470" w:right="1440" w:header="720"/>
        {extra}</w:sectPr></w:body></w:document>"#
    );
    ream_core::doc::parse_document(
        &xml,
        &ream_core::styles::StyleTable::default(),
        &ream_core::theme::Theme::default(),
        &Default::default(),
    )
}

fn tab_layout(
    doc: &ream_core::model::Doc,
) -> (ream_core::layout::Layout, ream_core::layout::Stats) {
    let font = common::font_path().expect("set REAM_TEST_FONT to a supported font");
    let set = ream_core::font::FontSet::new(&font).expect("font");
    ream_core::layout::layout(doc, &set, &Default::default(), 11.0, &Default::default())
}

#[test]
fn leaders_use_the_final_page_grid_in_cells_and_aligned_paragraphs() {
    let para = format!(
        r#"<w:p><w:pPr><w:tabs><w:tab w:val="left" w:pos="2160" w:leader="dot"/></w:tabs></w:pPr>
        <w:r><w:t>A</w:t></w:r><w:r><w:rPr>{SHADE}</w:rPr><w:tab/></w:r><w:r><w:t>B</w:t></w:r></w:p>"#
    );
    let cell = |body: &str, width: usize| {
        format!(
            r#"<w:tbl><w:tblPr><w:tblW w:w="{width}" w:type="dxa"/><w:tblLayout w:type="fixed"/></w:tblPr>
            <w:tblGrid><w:gridCol w:w="{width}"/></w:tblGrid><w:tr>
            <w:tc><w:tcPr><w:tcW w:w="{width}" w:type="dxa"/></w:tcPr>{body}</w:tc></w:tr></w:tbl><w:p/>"#
        )
    };
    let right = para.replace("</w:pPr>", r#"<w:jc w:val="right"/></w:pPr>"#);
    let center = right.replace("right", "center");
    let body = format!(
        "{para}{right}{center}{}{}",
        cell(&para, 4500),
        cell(&cell(&para, 3600), 7200)
    );
    let (layout, stats) = tab_layout(&tab_doc(&body, ""));
    let page = &layout.pages[0];
    let mut lines = 0;
    let mut count = 0;
    for line in page.all_lines() {
        let Some(tab) = line.glyphs.iter().find(|g| g.ch == '\t') else {
            continue;
        };
        lines += 1;
        let dots: Vec<_> = line.glyphs.iter().filter(|g| g.ch == '.').collect();
        let pitch = dots[0].adv;
        let left = page.setup.margin_left + tab.x;
        let snap = |pt: f32| (pt / 0.12).round() * 0.12;
        let first = ((snap(left) - 0.001) / pitch).ceil();
        let end = ((snap(left + tab.adv) + 0.001) / pitch).floor();
        assert_eq!(dots.len(), (end - first) as usize);
        for (i, dot) in dots.iter().enumerate() {
            let expected = (first + i as f32) * pitch;
            assert!((page.setup.margin_left + dot.x - expected).abs() < 0.001);
        }
        assert_eq!(line.glyphs.len(), dots.len() + 3);
        count += dots.len() + 2;
    }
    assert_eq!(lines, 5);
    assert_eq!(stats.glyphs, count);
}

#[test]
fn positional_tabs_accept_empty_fields_and_use_each_column_width() {
    let para = |align: &str, tail: &str| {
        format!(
            r#"<w:p><w:r><w:t>A</w:t></w:r><w:r><w:rPr>{SHADE}</w:rPr>
            <w:ptab w:alignment="{align}" w:relativeTo="margin" w:leader="dot"/></w:r>
            <w:r><w:t>{tail}</w:t></w:r></w:p>"#
        )
    };
    let group = format!("{}{}", para("right", "B"), para("center", ""));
    let body = format!(r#"{group}<w:p><w:r><w:br w:type="column"/></w:r></w:p>{group}"#);
    let (layout, stats) = tab_layout(&tab_doc(&body, r#"<w:cols w:num="2" w:space="720"/>"#));
    assert_eq!(stats.partial_tabs, 0);
    let page = &layout.pages[0];
    let width = (page.setup.body_width() - 36.0) / 2.0;
    let mut ends = Vec::new();
    for line in page.all_lines() {
        let Some(tab) = line.glyphs.iter().find(|g| g.ch == '\t') else {
            continue;
        };
        assert!(line.glyphs.iter().any(|g| g.ch == '.'));
        let end = line.glyphs.iter().find(|g| g.ch == 'B').unwrap_or(tab);
        ends.push(end.x + end.adv);
    }
    let next = width + 36.0;
    assert_eq!(ends.len(), 4);
    for (end, expected) in ends
        .iter()
        .zip([width, width / 2.0, next + width, next + width / 2.0])
    {
        assert!((end - expected).abs() < 0.05, "{ends:?}");
    }
}

#[test]
fn right_tab_measures_the_header_page_field_as_printed() {
    use ream_core::model::Block;
    let mut doc = tab_doc("<w:p><w:r><w:t>X</w:t></w:r></w:p>", "");
    let mut header = tab_doc(
        r#"<w:p><w:pPr><w:tabs><w:tab w:val="right" w:pos="2160" w:leader="dot"/></w:tabs></w:pPr>
        <w:r><w:t>Page</w:t><w:tab/></w:r><w:r><w:rPr><w:b/></w:rPr><w:t>1</w:t></w:r></w:p>"#,
        "",
    );
    let Block::Para(p) = &mut header.blocks[0] else {
        unreachable!()
    };
    p.runs.last_mut().unwrap().text = "\u{2}".into();
    doc.headers.push(Box::new(header));
    for s in &mut doc.sections {
        s.header_slot[0] = Some(0);
    }
    let (layout, stats) = tab_layout(&doc);
    let page = &layout.pages[0];
    let header = page
        .all_lines()
        .find(|l| l.glyphs.iter().any(|g| g.ch == '1'))
        .unwrap();
    let last = header.glyphs.last().unwrap();
    assert!((last.x + last.adv - 108.0).abs() < 0.01);
    assert!(header.glyphs.iter().any(|g| g.ch == '.'));
    assert_eq!(stats.glyphs, 1);
}

#[test]
fn unequal_columns_and_leading_position_tabs_respect_indents() {
    let paragraph = format!(
        r#"<w:p><w:pPr><w:ind w:left="720" w:firstLine="360"/></w:pPr>
        <w:r><w:rPr>{SHADE}</w:rPr><w:ptab w:alignment="left" w:relativeTo="margin" w:leader="dot"/></w:r>
        <w:r><w:t>A</w:t></w:r><w:r><w:rPr>{SHADE}</w:rPr>
        <w:ptab w:alignment="right" w:relativeTo="margin" w:leader="none"/></w:r>
        <w:r><w:t>B</w:t></w:r></w:p>"#
    );
    let body = format!(r#"{paragraph}<w:p><w:r><w:br w:type="column"/></w:r></w:p>{paragraph}"#);
    let cols = r#"<w:cols w:num="2" w:space="720" w:equalWidth="0"><w:col w:w="3800" w:space="720"/><w:col w:w="4810"/></w:cols>"#;
    let (layout, stats) = tab_layout(&tab_doc(&body, cols));
    assert_eq!(stats.partial_tabs, 0);
    let lines: Vec<_> = layout.pages[0]
        .all_lines()
        .filter(|l| l.glyphs.iter().any(|g| g.ch == 'A'))
        .collect();
    assert_eq!(lines.len(), 2);
    for (line, (start, end)) in lines.iter().zip([(54.0, 190.0), (280.0, 466.5)]) {
        assert_eq!(line.glyphs.iter().map(|g| g.ch).collect::<String>(), "A\tB");
        assert!((line.glyphs[0].x - start).abs() < 0.05);
        assert!((line.glyphs[2].x + line.glyphs[2].adv - end).abs() < 0.05);
    }
}

#[test]
fn leaders_follow_the_page_grid_across_font_sizes_and_decoration_kinds() {
    let mut body = String::new();
    let mut expected = Vec::new();
    for hp in [20, 22, 26] {
        for (leader, ch) in [("dot", '.'), ("hyphen", '-'), ("underscore", '_')] {
            body.push_str(&format!(
                r#"<w:p><w:pPr><w:tabs><w:tab w:val="left" w:pos="2160" w:leader="{leader}"/></w:tabs></w:pPr>
                <w:r><w:t>A</w:t></w:r><w:r><w:rPr><w:sz w:val="{hp}"/>{SHADE}</w:rPr><w:tab/></w:r></w:p>"#
            ));
            expected.push(ch);
        }
    }
    let (layout, stats) = tab_layout(&tab_doc(&body, ""));
    let page = &layout.pages[0];
    assert_eq!(page.lines.len(), expected.len());
    assert_eq!(stats.partial_tabs, 0);
    for (line, ch) in page.lines.iter().zip(expected) {
        let tab = &line.glyphs[1];
        assert_eq!(tab.ch, '\t');
        let leaders = &line.glyphs[2..];
        let step = leaders[0].adv;
        let grid = step / 0.12;
        assert!((grid - grid.round()).abs() < 0.001);
        let start = leaders[0].x;
        let end = leaders.last().unwrap().x + step;
        assert!(start >= tab.x - 0.061 && start < tab.x + step + 0.061);
        assert!(end <= tab.x + tab.adv + 0.061 && end > tab.x + tab.adv - step - 0.061);
        for leader in leaders {
            assert_eq!(leader.ch, ch);
            let index = (leader.x + page.setup.margin_left) / step;
            assert!((index - index.round()).abs() < 0.001);
        }
    }
}
