//! Verify the paint and diagnostics independently for each visible story.
mod common;
#[path = "common/pdf_ops.rs"]
mod pdf_ops;

use ream_core::ConvStats;
use std::io::Write;
use std::sync::atomic::{AtomicUsize, Ordering};

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const PATTERN: &str = r#"<w:shd w:val="pct20" w:fill="00FF00" w:color="FF0000"/>"#;
const BODY: &str = "<w:p><w:r><w:t>X</w:t></w:r></w:p>";

const UNKNOWN: &str = r#"<w:shd w:val="unknownPattern" w:fill="00FF00" w:color="FF0000"/>"#;

fn shaded(content: &str, pattern: &str) -> String {
    format!("<w:r><w:rPr>{pattern}</w:rPr>{content}</w:r>")
}

// Each extra part uses its relationship type as both the filename stem and r:id.
fn convert(body: &str, section: &str, parts: &[(&str, &str, &str)]) -> (ConvStats, usize) {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!("ream-shade-{}-{id}.docx", std::process::id()));
    let pdf = path.with_extension("pdf");
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
    let mut add = |name: &str, xml: &str| {
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(xml.as_bytes()).unwrap();
    };
    let mut types = String::from(
        r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>"#,
    );
    let rels =
        r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#;
    add(
        "_rels/.rels",
        &format!(
            r#"{rels}<Relationship Id="doc" Type="{R}/officeDocument" Target="word/document.xml"/></Relationships>"#
        ),
    );
    add(
        "word/document.xml",
        &format!(
            r#"<w:document xmlns:w="{W}" xmlns:r="{R}"><w:body>{body}<w:sectPr>{section}</w:sectPr></w:body></w:document>"#
        ),
    );
    let mut doc_rels = rels.to_owned();
    for (kind, tag, content) in parts {
        types += &format!(
            r#"<Override PartName="/word/{kind}.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.{kind}+xml"/>"#
        );
        doc_rels +=
            &format!(r#"<Relationship Id="{kind}" Type="{R}/{kind}" Target="{kind}.xml"/>"#);
        add(
            &format!("word/{kind}.xml"),
            &format!(r#"<w:{tag} xmlns:w="{W}">{content}</w:{tag}>"#),
        );
    }
    add(
        "word/_rels/document.xml.rels",
        &(doc_rels + "</Relationships>"),
    );
    add("[Content_Types].xml", &(types + "</Types>"));
    zip.finish().unwrap();
    let font = common::font_path().expect("set REAM_TEST_FONT to a supported font");
    let stats = ream_core::convert(&path, &pdf, &font, 10.5, true).unwrap();
    let ops = pdf_ops::page_streams(&std::fs::read(&pdf).unwrap());
    let painted = ops.matches("0.200 0.800 0.000 rg ").count();
    std::fs::remove_file(path).unwrap();
    std::fs::remove_file(pdf).unwrap();
    (stats, painted)
}

fn check((stats, painted): (ConvStats, usize), pattern: &str, visible: bool) -> ConvStats {
    assert_eq!(stats.has_known_omissions(), visible && pattern == UNKNOWN);
    assert_eq!(stats.unsupported_objects > 0, visible && pattern == UNKNOWN);
    assert_eq!(painted > 0, visible && pattern == PATTERN);
    stats
}

#[test]
fn first_header_and_even_footer_follow_actual_page_selection() {
    for pattern in [PATTERN, UNKNOWN] {
        let text = format!("<w:p>{}</w:p>", shaded("<w:t>Marker</w:t>", pattern));
        let header = r#"<w:headerReference w:type="first" r:id="header"/>"#;
        let parts = [("header", "hdr", text.as_str())];
        check(convert(BODY, header, &parts), pattern, false);
        let first = format!("{header}<w:titlePg/>");
        check(convert(BODY, &first, &parts), pattern, true);

        let footer = r#"<w:footerReference w:type="even" r:id="footer"/>"#;
        let two_pages = format!(r#"{BODY}<w:p><w:r><w:br w:type="page"/><w:t>Y</w:t></w:r></w:p>"#);
        let parts = [
            ("footer", "ftr", text.as_str()),
            ("settings", "settings", "<w:evenAndOddHeaders/>"),
        ];
        check(convert(&two_pages, footer, &parts[..1]), pattern, false);
        check(convert(BODY, footer, &parts), pattern, false);
        let even = check(convert(&two_pages, footer, &parts), pattern, true);
        assert_eq!(even.pages, 2);
    }
}

#[test]
fn endnote_separator_requires_an_actual_continuation() {
    for pattern in [PATTERN, UNKNOWN] {
        let notes = |count| {
            let body = r#"<w:p><w:r><w:t>X</w:t><w:endnoteReference w:id="1"/></w:r></w:p>"#;
            let cont = shaded("<w:t>Continued</w:t>", pattern);
            let lines = BODY.repeat(count);
            let xml = format!(
                r#"<w:endnote w:type="separator" w:id="-1"><w:p><w:r><w:separator/></w:r></w:p></w:endnote>
               <w:endnote w:type="continuationSeparator" w:id="0"><w:p>{cont}<w:r><w:continuationSeparator/></w:r></w:p></w:endnote>
               <w:endnote w:id="1"><w:p><w:r><w:endnoteRef/></w:r></w:p>{lines}</w:endnote>"#
            );
            convert(body, "", &[("endnotes", "endnotes", &xml)])
        };
        let short = check(notes(1), pattern, false);
        assert_eq!(short.pages, 1);
        assert!(!short.has_known_omissions());
        let long = check(notes(120), pattern, true);
        assert!(long.pages > 1);
    }
}

#[test]
fn breaks_and_unbroken_soft_hyphens_have_no_shaded_advance() {
    for pattern in [PATTERN, UNKNOWN] {
        let measure = |control, tail: &str| {
            let run = shaded(control, pattern);
            let body =
                format!("<w:p><w:r><w:t>X</w:t></w:r>{run}<w:r><w:t>{tail}</w:t></w:r></w:p>");
            convert(
                &body,
                r#"<w:pgSz w:w="4800" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/>"#,
                &[],
            )
        };
        check(measure("<w:br/>", "Y"), pattern, false);
        check(measure("<w:tab/>", "Y"), pattern, true);
        let short = check(measure("<w:softHyphen/>", "Y"), pattern, false);
        assert_eq!(short.glyphs, 2);
        assert!(!short.has_known_omissions());
        let long = check(measure("<w:softHyphen/>", &"W".repeat(50)), pattern, true);
        assert!(long.lines > 1);
        assert_eq!(long.glyphs, 52, "X, a visible hyphen, and 50 letters");
    }
}

#[test]
fn auto_fill_without_an_effective_theme_has_no_shading() {
    for extra in [
        r#"w:themeFill="none""#,
        r#"w:themeFillTint="88""#,
        r#"w:themeFillShade="88""#,
    ] {
        let body = format!(
            r#"<w:p><w:r><w:rPr><w:shd w:val="clear" w:fill="auto" {extra}/></w:rPr><w:t>X</w:t></w:r></w:p>"#
        );
        assert!(!convert(&body, "", &[]).0.has_known_omissions(), "{extra}");
    }
}
