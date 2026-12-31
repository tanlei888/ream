# Ream Core

The native Rust DOCX-to-PDF rendering library powering [Ream](https://github.com/tanlei888/ream). It provides OOXML parsing, style resolution, layout, font subsetting and PDF 1.7 output without requiring Office or a browser runtime.

## Use the library

```sh
cargo add ream-core
```

```rust,no_run
use std::path::Path;

fn main() -> Result<(), String> {
    let stats = ream_core::convert(
        Path::new("input.docx"),
        Path::new("output.pdf"),
        Path::new("/path/to/font.ttf"),
        10.5,
        false,
    )?;
    if stats.has_known_omissions() {
        return Err("Partial PDF: the document contains known omissions".into());
    }
    println!("{} pages", stats.pages);
    Ok(())
}
```

Use `ream_core::convert_with_tab_stop` with a final `fallback_tab_pt` argument when the source document omits its default tab setting and a Word-compatible fallback other than 36 pt is needed. Explicit document settings take precedence.

Supply a suitable locally installed font. The diagnostics identify recognized omissions rather than certifying complete Word compatibility. Do not run untrusted documents in a privileged process without OS-level sandboxing and resource limits.

The command-line application is published separately as `ream-cli`.

- [Source and documentation](https://github.com/tanlei888/ream)
- [Compatibility and limitations](https://github.com/tanlei888/ream/blob/main/docs/compatibility.md)
- [Font embedding policy](https://github.com/tanlei888/ream/blob/main/docs/font-embedding.md)
- [Security policy](https://github.com/tanlei888/ream/blob/main/SECURITY.md)

Licensed under MIT OR Apache-2.0.
