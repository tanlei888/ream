pub(super) fn page_streams(pdf: &[u8]) -> String {
    fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
        hay.windows(needle.len()).position(|w| w == needle)
    }
    let mut out = String::new();
    let marker = b"/Filter /FlateDecode >>\nstream\n";
    let mut pos = 0;
    while let Some(rel) = find(&pdf[pos..], marker) {
        let start = pos + rel + marker.len();
        let Some(end_rel) = find(&pdf[start..], b"\nendstream") else {
            break;
        };
        let end = start + end_rel;
        if let Ok(raw) = miniz_oxide::inflate::decompress_to_vec_zlib(&pdf[start..end]) {
            let s = String::from_utf8_lossy(&raw);
            if s.contains(" Tf") {
                out.push_str(&s);
                out.push('\n');
            }
        }
        pos = end + b"\nendstream".len();
    }
    out
}
