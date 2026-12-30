//! A custom separator can contain real text even in a single-column document.
use std::io::Write;
use std::sync::atomic::{AtomicUsize, Ordering};

const NS: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#;
const REF: &str = r#"<w:r><w:footnoteReference w:id="1"/></w:r>"#;
const SHADED: &str =
    r#"<w:r><w:rPr><w:shd w:val="clear" w:fill="FFFF00"/></w:rPr><w:t>Sep</w:t></w:r>"#;

fn omissions(refs: &str, separator: &str, continuation: &str) -> usize {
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
        r#"<w:document {NS}><w:body><w:p><w:r><w:t>Body</w:t></w:r>{refs}</w:p><w:sectPr/></w:body></w:document>"#
    )
    .unwrap();
    zip.start_file("word/footnotes.xml", opts).unwrap();
    write!(
        zip,
        r#"<w:footnotes {NS}>
          <w:footnote w:type="separator" w:id="-1"><w:p>{separator}<w:r><w:separator/></w:r></w:p></w:footnote>
          <w:footnote w:type="continuationSeparator" w:id="0"><w:p>{continuation}<w:r><w:continuationSeparator/></w:r></w:p></w:footnote>
          <w:footnote w:id="1"><w:p><w:r><w:t>First</w:t></w:r></w:p></w:footnote>
          <w:footnote w:id="2"><w:p><w:r><w:t>Second</w:t></w:r></w:p></w:footnote>
        </w:footnotes>"#
    )
    .unwrap();
    zip.finish().unwrap();
    let parsed = ream_core::parse_file(&path).unwrap();
    std::fs::remove_file(path).unwrap();
    parsed.unsupported_objects
}

#[test]
fn custom_separator_text_is_reported_once_with_or_without_shading() {
    assert_eq!(omissions(REF, SHADED, ""), 1);
    let both = format!(r#"{REF}<w:r><w:footnoteReference w:id="2"/></w:r>"#);
    assert_eq!(omissions(&both, "<w:r><w:t>Sep</w:t></w:r>", ""), 1);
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
