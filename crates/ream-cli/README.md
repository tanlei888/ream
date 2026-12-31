# Ream CLI

A native Rust DOCX-to-PDF converter. Ream renders document layout, fonts, tables, supported charts, equations and vector media directly to PDF 1.7 without Office, LibreOffice or a browser runtime.

## Install

```sh
cargo install ream-cli --locked
ream --version
```

The installed executable is named `ream`. The [GitHub Releases](https://github.com/tanlei888/ream/releases) page provides verified Windows, Linux and macOS binaries. The release build checks a 2 MiB limit for each executable. Local Cargo installations may differ in size and runtime linkage.

## Usage

```sh
ream convert input.docx output.pdf --strict
ream convert input.docx output.pdf --default-tab 21 --strict
ream convert first.docx second.docx --out-dir out --jobs 4 --strict
ream parse input.docx
ream --help
```

The optional `--default-tab` changes only the fallback interval for documents without an explicit default tab setting (36 pt by default; 21 pt for a Word installation using 420 twips).

Fonts are not bundled. Use installed fonts or pass `--font <path>` (TTF, TTC or OTF). For untrusted inputs, use a separate OS sandbox with resource limits. Strict mode returns a nonzero exit code for recognized omissions and retains the partial PDF; it does not guarantee perfect Word compatibility.

- [Source and documentation](https://github.com/tanlei888/ream)
- [Compatibility and limitations](https://github.com/tanlei888/ream/blob/main/docs/compatibility.md)
- [Font embedding policy](https://github.com/tanlei888/ream/blob/main/docs/font-embedding.md)
- [Security policy](https://github.com/tanlei888/ream/blob/main/SECURITY.md)

Licensed under MIT OR Apache-2.0.
