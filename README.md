<div align="center">

<img src="docs/assets/logo.svg" width="112" alt="Ream logo">

# Ream

**Deterministic .docx → .pdf conversion in a single native binary.**

Pure-Rust layout engine, TrueType/CFF subsetter and PDF 1.7 writer — no Office, LibreOffice or browser runtime.

[![CI](https://github.com/tanlei888/ream/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/tanlei888/ream/actions/workflows/ci.yml) [![Platform](https://img.shields.io/badge/platform-Windows%20%7C%20Linux%20%7C%20macOS-lightgrey)](#quick-start) [![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue)](LICENSE-MIT) [![Binary size](https://img.shields.io/badge/rehearsal%20binaries-%3C2%20MiB-blue)](#benchmarks) [![Rust](https://img.shields.io/badge/rust-stable%20%C2%B7%20edition%202021-orange?logo=rust)](https://www.rust-lang.org/) [![Unsafe code](https://img.shields.io/badge/unsafe-forbidden-success)](Cargo.toml)

**English** | [简体中文](docs/i18n/README.zh-CN.md) | [繁體中文](docs/i18n/README.zh-TW.md) | [日本語](docs/i18n/README.ja.md) | [한국어](docs/i18n/README.ko.md)<br>
[Español](docs/i18n/README.es.md) | [Français](docs/i18n/README.fr.md) | [Deutsch](docs/i18n/README.de.md) | [Русский](docs/i18n/README.ru.md) | [Português (BR)](docs/i18n/README.pt-BR.md)

[Capabilities](#capabilities) · [Architecture](#architecture) · [Quick start](#quick-start) · [Benchmarks](#benchmarks) · [Pagination](#pagination-model) · [Known gaps](#known-gaps)

</div>

---

Ream converts `.docx` to PDF 1.7 from a single stripped native binary. Each of the four native release targets has a **2 MiB** executable size limit. See [platform results and limits](docs/release-readiness.md). Container parsing, style cascade, font resolution, layout, subsetting and PDF writing live in `ream-core`, which links **4 direct crates** (`zip` with only `deflate` enabled, `quick-xml`, `ttf-parser`, `miniz_oxide`; 16 external crates in the normal dependency tree). Workspace-wide `unsafe_code = "forbid"` and ordered (`BTreeSet`/`BTreeMap`) iteration make repeated conversions of the same input with the same fonts byte-identical.

![Word vs Ream on page 1 of zh-10p](docs/assets/preview-word-vs-ream.png)

Left: Word `ExportAsFixedFormat` reference PDF. Right: Ream release binary with default font resolution (no `--font` flag). Both pages carry the same non-whitespace characters; page count matches across all 14 pages of `zh-10p`.


Ream checks the embedding permissions of used font faces before writing output. See [font embedding permissions](docs/font-embedding.md) for the technical policy and legacy-font limitations.

## Capabilities

| Area | Support |
|---|---|
| Documents | Multiple sections with per-section page size, margins and orientation (`sectPr`); `docDefaults` plus paragraph, run and table style inheritance along `basedOn`. `keepNext` chains move to the next page from an unstarted chain head only when the chain cannot fit on the current page, and stay bound across tables whose last row uses `keepNext`. Forced page breaks inside a paragraph (`w:br` of page type) split the text at the break position, and `w:contextualSpacing` also applies between paragraphs using the default style. `w:type` supports `nextPage`, `continuous`, `oddPage` and `evenPage` for section starts: `oddPage` and `evenPage` start a new page and insert one completely blank filler page without header or footer (using the new section's page geometry) when the next page number's parity does not match, `evenAndOddHeaders` selects header and footer slots by the printed page number, a first section starting on `evenPage` shifts its printed page number to 2 without adding a PDF page, and a trailing non-continuous break into an empty final section still emits that section's own page with its header and footer. Across 36 Word-exported probes without page-number restart, all 36 match Word's page count and page geometry and all 95 pages score 100.00% per-page non-whitespace character Dice. For `w:pgNumType`, `w:start` restarts the printed `PAGE` number (including `start="0"` printing `0`) and adjusts upward to match `oddPage`/`evenPage` parity without inserting a physical filler page, while `w:fmt` supports `decimal`, `lowerRoman`, `upperRoman`, `lowerLetter` (for example `z`, `aa`, `bb`), `upperLetter` and `decimalZero` and falls back to `decimal` in sections that omit it. `continuous` sections sharing a page ignore `pgNumType`. In headers and footers, `NUMPAGES` is the physical total in decimal, `SECTIONPAGES` reports the current section's physical page count in decimal, `titlePg` selects the first-page slot on each section's own starting page (a `continuous` section sharing a page keeps the preceding section's header and footer), and `PAGEREF` uses the target page's number format by default or `\* arabic`/`roman`/`ROMAN`/`alphabetic`/`ALPHABETIC` overrides. Verified against Word `ExportAsFixedFormat`: all 4 `pgNumType start` parity-restart probes (10/10 pages) and all 26 dedicated `pgNumType`/`titlePg`/`SECTIONPAGES`/`PAGEREF` probes (76/76 pages) match Word page counts and score 100.00% per-page non-whitespace character Dice, and all 8 trailing empty-section probes (16/16 pages) also score 100.00%. |
| Character styling | Font size, `w:color` (`auto` breaks style color inheritance), bold, italic, `w:caps`, underline and strike across Latin, CJK and multi-script runs. Color is emitted for glyph fills, synthetic bold strokes and decorations; real bold/italic faces are used when available with PDF stroke and shear fallback. `w:vertAlign` scripts follow the face slot drawing each glyph: Latin slots use 65% rounded to half-points with `base - size` superscript rise, CJK slots (Han-covering faces such as DengXian or SimSun) use half of the integer-rounded run size (floor 2 pt) with superscript rise equal to script size and subscript drop `(round(base / 8) × 0.5).max(0.5)`, without growing the line box by `vertAlign` alone. `w:position` (half-points, positive up) shifts baselines by `val/2` pt without changing size (additive with `vertAlign` rise, parsed from direct `rPr`, paragraph-mark `rPr` and character styles with `0` overrides). Body and table-cell lines containing positioned runs build a common envelope from plain glyph half-leading boxes plus shifted boxes for positioned glyphs: ungridded `auto` grows by `(up + down - font_lh).max(0)`, `atLeast` takes `max(spaced_min, up + down)`, `multiple` adds the envelope excess once to the multiplied height, grid-snapped lines round `up + down` up to whole grid pitches, and page-fit checks use the occupied text bottom. `lineRule="exact"` keeps fixed box height `H` without `docGrid` snapping (independent of `w:snapToGrid`), places plain baselines at `0.8 × H` below the line-box top in body text, headers, footers and table cells, and moves positioned glyphs by `rise` from there. |
| Typography and scripts | Per-character CJK/Latin slot selection, `rFonts` and `theme1.xml` `fontScheme` with `themeFontLang` script fonts, East Asian kinsoku line-breaking rules, 1/4 em `autoSpaceDE`/`autoSpaceDN` spacing. Pair kerning uses horizontal TrueType `kern` format 0 subtables when `<w:kern w:val="..."/>` is set and the run size in half-points is at least `w:val` (an absent `w:kern` or `w:val` of 0 turns kerning off). Justified body lines compress inter-word spaces to no less than 75% of natural width within a 2.0% relative line-width overrun band (table cells keep the 1.8% relative band). |
| Tables | Table style `pPr` spacing cascade, `tblStylePr` conditional character formatting and cell shading selected by `tblLook` (`wholeTable`, row/column bands, first/last rows and columns, corner cells), `gridSpan`, `vMerge`, per-edge `tcBorders` including `nil`, `tcMar`/`tblCellMar`, `trHeight` (`atLeast`/`exact`), `cantSplit` and `tblHeader` header repetition. Table `tblInd` positioning follows `settings.xml` `compatibilityMode` (border offset for 15 and later, first-cell text offset for 14 and earlier), with `w:tblPr/w:jc` horizontal alignment (`left`, `center`, `right`). Column widths follow `w:tblLayout`: `fixed` uses `tcW` and `tblGrid` geometry, while `auto` balances cell content minimum and preferred widths against `tcW`, `tblW`, `tblGrid` and spanning cells. Cell text wraps within cell width minus `max(left margin, half left border)` and `max(right margin, half right border)` plus paragraph indents, and justified cell lines keep spaces at or above 75% of natural width. |
| Lists and numbering | `word/numbering.xml` `abstractNum`/`num` levels, `lvlOverride` merging, `w:numPr` label templates, indents and `suff` separators; `decimal`, `decimalZero`, `upperLetter`/`lowerLetter`, `upperRoman`/`lowerRoman` and `ordinal` formats. |
| Spacing and breaks | `w:spacing` `auto`/`atLeast`/`exact`, `docGrid` (`type="lines"`) pitch snapping with per-paragraph `w:snapToGrid` override, widow/orphan control, `w:keepNext` and `w:keepLines` pagination, `max(after, before)` between adjacent paragraphs, left/center/right/justified alignment, tabs and dot leaders. Missing `w:after` and `w:line` values seed from `docDefaults/pPrDefault` (0 pt after, single spacing) when `pPrDefault` is present, and from built-in 8 pt after and `line="278"` auto spacing otherwise; an undefined or non-paragraph `w:pStyle` falls back to the default paragraph style. When `w:sz` or `w:rFonts` are missing after cascading, defaults depend on `w:rPrDefault`: with `w:rPrDefault` present, font size is 10 pt and Latin font is Times New Roman; without `w:rPrDefault`, font size is 11 pt and Latin font is the theme minor Latin face (or DengXian without a theme), while East Asian text falls back to the theme East Asian mapping or DengXian. Justified lines with a slight whole-word overrun compress spaces by a small bounded ratio instead of wrapping the last word early, and cross-page table-row slices apply widow/orphan control inside cell paragraphs. |
| Page furniture and fields | Default, first-page and even/odd headers and footers (`titlePg`, `evenAndOddHeaders`), footnotes referenced in body paragraphs or table cells at the bottom of the reference page, endnotes from `endnotes.xml` at document end or section end (`docEnd`/`sectEnd`) with `endnotePr` `numFmt`/`numStart`/`numRestart` and overflow continuation separators, `PAGE`, `NUMPAGES` and `PAGEREF` fields. Footnote and endnote marks (`footnoteReference`, `footnoteRef`, `endnoteReference`, `endnoteRef`) take `w:vertAlign` from the run and character style cascade rather than forcing superscript, so bare note-mark runs share the note text baseline and font size unless `rStyle` (such as `FootnoteReference`/`EndnoteReference`) or direct `vertAlign` sets superscript. Adjacent footnotes separate by `max(after, before)` from the previous note's last paragraph and the next note's first paragraph, and the last note's trailing `after` is included in the bottom-aligned footnote block height. When `endnotes.xml` omits a separator paragraph, the synthesized default separator line box is sized from the cascaded default run size (`defaults.size_hp`: 10 pt with `rPrDefault`, 11 pt without) rather than the body default paragraph size. Header/footer `PAGE` follows `pgNumType` restart and format, `NUMPAGES` is decimal physical total, `SECTIONPAGES` gives decimal section length, `titlePg` applies per section's starting page and `PAGEREF` honors `\* arabic`/`roman`/`ROMAN`/`alphabetic`/`ALPHABETIC`. VML text watermarks (`v:shape` and `v:textpath`, classic advance-fit and `fitpath` ink-fit) are drawn per selected header/footer page as rotated, fill-colored and translucent text centered in the margin box or page. Floating DrawingML header/footer shapes (`wp:anchor`) draw pictures, filled/outlined rectangles, straight connectors and text boxes with paragraph layout and vertical anchoring, positioned against page, margin, column or paragraph boxes. Each floating shape records its containing top-level header/footer paragraph, so multi-paragraph anchors use that paragraph's line box; the final header paragraph's space-after also participates in body clearance. Ellipse and roundRect presets now render as cubic Bézier paths (roundRect defaults to a radius of one sixth of the shorter side); legacy VML rect/line, oval and roundrect shapes are also read, with DrawingML choices taking precedence over VML fallbacks. |
| Images and vector media | Grayscale/RGB JPEG, static PNG and GIF first image; native PDF forms for bounded static SVG (including opaque gradients, local clips and primitive references), EMF and placeable WMF geometry. No arbitrary GDI playback. |
| Native drawing and charts | Supported cache-backed bar/column, line, pie/doughnut, radar, stock, box-and-whisker and sunburst charts; basic native WPS shapes, flat WPG groups, text boxes and connectors in scoped inline/anchored flows. |
| Section columns | Equal and unequal widths, explicit column/page breaks, supported continuous balancing and equal-width column footnotes with continuation. |
| OMML equations | Fractions, scripts, radicals, matrices, n-ary operators, common accents, functions, limits and prescripts; real OpenType MATH variants/assemblies where available. |
| PDF output | PDF 1.7 with FlateDecode content streams, one Type0 CID subset per drawn face (`glyf` outlines, CFF converted to TrueType quadratics) carrying PostScript `BaseFont` names and 6-letter subset tags, and URI/anchor link annotations. |

**Known limitations.** VBA execution and encrypted packages are out of scope. Revision-bearing parts render a current-content approximation: explicit deleted/move-source runs and former property snapshots are omitted, while structural paragraph/row/cell revisions, original view and markup rendering remain incomplete and are reported as `revisionParts`. Bound or repeating content controls retain cached content and are reported as `dynamicControlParts`. Arbitrary chart/DrawingML/GDI features, complex wrap/section/table combinations, some OMML constructs and multi-script bidi/contextual shaping are incomplete. The converter reports known omissions in `--strict` mode and retains the partial PDF; zero exit does not certify full Word fidelity. See [the changelog](CHANGELOG.md) for verified subsets and reproducible regression scope.

See [DOCX compatibility](docs/compatibility.md) for tested subsets, known limitations and strict-mode semantics.

`w:hyperlink` runs produce URI link annotations over the text rectangle; anchored links (`w:anchor` and TOC bookmarks) link to the page holding the bookmark.

## Architecture

Conversion is a straight pipeline through `ream-core/src`, with font loading orchestrated by `lib.rs` and rendering isolated to deterministic passes that touch no OS graphics API.

![Ream conversion pipeline](docs/assets/architecture.svg)

| Module | Responsibility |
|---|---|
| `container.rs` · `xml.rs` | ZIP entry access via `zip` (deflate feature only) and XML traversal helpers built on `quick-xml`. |
| `doc.rs` | Document body, tables, headers/footers and footnote XML parsed into runs, paragraphs, rows and sections. |
| `styles.rs` · `theme.rs` | Style cascade (`basedOn` chains, `docDefaults`, `tblStyle` `pPr`/`rPr`, `tblStylePr` conditional layers) and `theme1.xml` font scheme resolution by script. |
| `model.rs` | In-memory document structures shared between parser, layout engine and PDF writer. |
| `numbering.rs` | List numbering from `word/numbering.xml`: level lookup, `lvlOverride` merging, counter state, label templates, formats and paragraph indents. |
| `font.rs` | Alias table, process-wide shared font byte cache and memoized stem index, `rFonts` fallback, `themeFontLang` script lookup, per-face `Metrics` (`em_height`, `ascent`, `descender`, `line_gap`). |
| `layout.rs` | Line breaking, kinsoku, grid snapping, spacing and justification, pagination, tables, footnotes, tabs, leaders and baseline placement. |
| `subset.rs` | TrueType `glyf` subsetting and CFF cubic-to-quadratic curve conversion at 1/500 em tolerance, emitting TrueType outlines. |
| `image.rs` · `pdf.rs` | Raster decoding, bounded native vector media, PDF 1.7 resource/content streams, Type0 CID font embedding and link annotations. |
| `chart.rs` · `math.rs` · `layout/math.rs` | Native chart models, OMML parsing and formula layout with font metric/variant/assembly support. |

### Design invariants

- **Conditional two-pass pagination**: layout runs once to collect bookmark pages, and runs a second time only when `PAGEREF` references exist.
- **Deterministic iteration**: font names, character sets and used glyph IDs pass through `BTreeSet`/`BTreeMap`; 18/18 manual samples produced byte-identical SHA-256 hashes across repeated runs.
- **Small, auditable dependency surface**: 4 direct crates, `zip` with `default-features = false` and only `deflate` enabled, `unsafe_code` forbidden workspace-wide.

## Quick start

### Install from crates.io

```sh
cargo install ream-cli --locked
ream --version
```

The executable is named `ream`. For library integration, run `cargo add ream-core`. Download [prebuilt binaries](https://github.com/tanlei888/ream/releases/latest) for the latest GitHub release. Local Cargo builds may differ in size and linkage.

### Build

Requires Rust (edition 2021); CI and release builds pin Rust **1.100.1**. Other local toolchains require independent verification. From the repository root:

```sh
cargo build --release --locked
# target/release/ream (.exe on Windows)
```

The release profile sets `opt-level="z"`, LTO, `codegen-units=1`, `strip` and `panic="abort"`. If a non-ASCII path causes lld linking failures on a local Windows GNU build, set `target-dir` to an ASCII directory in an untracked `.cargo/config.toml`. This is not a general MSVC limitation.

A matching workspace-version `v*` tag prepares a draft [GitHub Release](https://github.com/tanlei888/ream/releases) with archives and `SHA256SUMS.txt` only after all four native test, build, unpack and output verification jobs pass. Maintainers review the draft and license provenance before publishing. Manual workflow dispatch defaults to a build-and-test rehearsal. An explicit `prepare_release` dispatch on `main` creates the matching tag and draft only after the same four-platform verification.

- `ream-linux-x86_64.tar.gz`: static x86-64 musl binary, requiring a compatible kernel, architecture and fonts, without a glibc version dependency.
- `ream-windows-x86_64.zip`: x86-64 MSVC binary; imports VCRUNTIME140 and UCRT/system DLLs. Clean-system runtime availability and minimum Windows version have not yet been independently verified.
- `ream-macos-aarch64.tar.gz` and `ream-macos-x86_64.tar.gz`: Apple Silicon and Intel builds. The examined binaries declare deployment targets macOS 11.0 (ARM64) and 10.12 (Intel); actual tests ran on macOS 15, so older OS compatibility remains unverified.

Each Unix tar.gz extracts to a top-level directory named after the asset. The Windows zip extracts `ream.exe` at its root. Rehearsal archives include project licenses, third-party crate notices, Rust standard-library notices from the installed toolchain, bilingual documentation and font embedding policy. See [release-readiness limits](docs/release-readiness.md) for other target runtime notices. Other documentation/sample links in the README refer to the source repository. The release gate limits the extracted executable to **2 MiB (2,097,152 bytes)**, not the archive size. Verify the download against `SHA256SUMS.txt`. The workflow does not code-sign or notarize the artifacts.

Fonts are not bundled. Windows and macOS use system fonts; on Linux default lookup searches `/usr/share/fonts`, `/usr/local/share/fonts` and user font directories for Noto Sans CJK or WenQuanYi (Debian/Ubuntu: `sudo apt-get install -y fonts-noto-cjk`). Pass `--font <path>` or set `REAM_FONT` on any platform. See [font embedding policy](docs/font-embedding.md).

### CLI

```sh
ream convert input.docx output.pdf
ream convert a.docx b.docx c.docx --out-dir out --jobs 4
ream convert docs/ --out-dir out
ream parse input.docx
ream --help
ream --version
```

| Option | Meaning |
|---|---|
| `--font <path>` | Base font file (`.ttf`, `.ttc`, `.otf`). Precedence: `--font` > `REAM_FONT` environment variable > platform candidate list. |
| `--size <pt>` | Font size used when a document declares none; defaults to `10.5` pt. |
| `--default-tab <pt>` | Fallback tab interval when the document omits it (36 pt by default; `21` matches Word installations that use 420 twips). Explicit document settings take precedence. |
| `--single` | Force one font for every character, for glyph-level comparison against Word. |
| `--strict` | Return nonzero for known omissions/unsupported text layout, retain the partial PDF for inspection. |
| `--out-dir <dir>` | Output directory for batch conversion. Required with multiple input files or folder inputs; folders expand to their direct `.docx` children (non-recursive, sorted). Duplicate stems become `name-2.pdf`, `name-3.pdf`. |
| `--jobs <n>` | Worker threads in batch mode (`n >= 1`). Defaults to available CPU parallelism capped at the task count. Single-file `convert <input> <output>` stays single-threaded. |

Platform candidate files are checked in order: DengXian / Microsoft YaHei / SimSun / SimHei on Windows, PingFang / Hiragino Sans GB / Arial Unicode on macOS, Noto Sans CJK / WenQuanYi Micro Hei / WenQuanYi Zen Hei on Linux. `parse` prints structure counts (paragraphs, tables, runs, characters, font names, sizes, colors) without writing a PDF.

Batch mode shares loaded font bytes and stem lookups across files inside one process. Result lines are printed in input order regardless of completion order. A failing input does not stop remaining files; its line reports `ERR` and successful PDFs are kept. Exit codes: `0` all inputs succeeded, `1` at least one input failed, `2` invalid arguments or no `.docx` files found.

Single-run example output (each command prints one statistics line with output counts and per-stage timings in ms; wrapped below for display, per-run timings fluctuate and medians are in Benchmarks):

```text
$ ream convert samples/manual/zh-10p.docx out.pdf
pages=14 lines=392 glyphs=12572 tables=0 skippedTables=0 images=0 skippedImages=0 fonts=10
  font=91444 bytes pdf=92223 bytes  load=171.5ms(scan=9.2,read=105.4) parse=9.5ms layout=10.3ms
  subset=4.2ms write=23.3ms total=219.6ms
```

### Library

`ream-core` exposes `convert` and `parse_file` directly. Pass any valid `.ttf`, `.ttc` or `.otf` path as `font_path`; additional fonts are resolved from the document and system font directories.

```toml
[dependencies]
ream-core = { path = "path/to/ream/crates/ream-core" }
```

```rust
use std::path::Path;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let stats = ream_core::convert(
        Path::new("input.docx"),
        Path::new("output.pdf"),
        Path::new("C:/Windows/Fonts/msyh.ttc"), // base font file (.ttf, .ttc or .otf)
        10.5,                                  // default font size (pt)
        false,                                 // single_font: force one face for every character
    )?;
    println!("{} pages, {} bytes", stats.pages, stats.pdf_bytes);
    Ok(())
}
```

`ream_core::convert` keeps document, font slot and layout state local to each call and uses no `unsafe` code. Multiple threads can call it concurrently and produce PDFs byte-identical to serial runs for the same input and fonts:

```rust
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

fn main() {
    let inputs = ["a.docx", "b.docx", "c.docx", "d.docx"];
    let out_dir = Path::new("out");
    let font = Path::new("C:/Windows/Fonts/msyh.ttc");
    let next = AtomicUsize::new(0);

    thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                if i >= inputs.len() {
                    break;
                }
                let stem = inputs[i].trim_end_matches(".docx");
                let output = out_dir.join(format!("{stem}.pdf"));
                match ream_core::convert(Path::new(inputs[i]), &output, font, 10.5, false) {
                    Ok(stats) => println!("{}: {} pages, {} bytes", inputs[i], stats.pages, stats.pdf_bytes),
                    Err(e) => eprintln!("{}: {e}", inputs[i]),
                }
            });
        }
    });
}
```

Font bytes (`Arc<[u8]>`, files up to 256 MiB retained), stem-to-path lookups (including misses) and the font directory index are cached once per process and shared across calls; concurrent first-time misses on the same file share one disk read. The cache assumes font files and directories are not modified while the process is running; restart the process after installing or replacing fonts.

## Benchmarks

**Native release rehearsal (candidate 10, 2026-12-26):** Windows x64 MSVC **1,521,152 B**, Linux x64 musl **1,987,536 B**, macOS ARM64 **1,351,632 B**, macOS Intel **1,608,080 B**. All four native CI and archive/smoke gates passed on their hosted environments; no public release was created. These are the uncompressed executable sizes, not ZIP sizes. [Full platform and release scope](docs/release-readiness.md).

**Same-host CLI throughput (frozen candidate 9).** On the same fixed 86 pairs, 3 randomized interleaved rounds (516 timed attempts, 4 warmups excluded): both engines produced 258/258 valid PDFs with zero timeouts; Ream median/P95 wall 136.876/201.502 ms vs 423.803/593.550 ms, ordinary valid throughput 6.908 vs 2.303 PDFs/s (~3.00×). Ream had 6 known partial attempts; office2pdf has no equivalent diagnostic. Ream main-process peak working-set median 113.717 MiB vs 43.188 MiB (2.63× higher); not process-tree/private memory. This is warm single-file CLI performance for this fixed Windows workload, not a new blind quality test or server-throughput result. [Protocol, full records and limitations](benchmarks/throughput86/README.md).

**Independent remaining-classic evaluation (2026-12-26, frozen candidate 9).** All 86 previously unevaluated generated DOCX/Word-PDF pairs selected before conversion. Ream (1,639,936 B) and office2pdf 0.12.1 (72,211,968 B), both Windows x86_64, same local fonts: strict aggregate foreground ink Dice 85.672% versus 54.570%; SSIM 0.95874 versus 0.91296; macro-averaged document word recall 97.629% versus 99.774%. Ream reported 84/86 strict successes and two recognized partial results (scored zero); office2pdf produced 86/86 PDFs. Actual page counts for both matched all 86 Word references (102 pages). This measures ordinary documents in the fixed corpus, not universal DOCX fidelity. [Protocol, exact artifact identities and results](benchmarks/heldout86/README.md). The two partial cases subsequently informed a fix; these 86 are regression material for later candidates.

**Development regression comparison (2026-12-26).** On Windows, using the same 18 SHA-pinned DOCX/Word PDF pairs, three shuffled serial runs, and the local Microsoft font set: Ream candidate 2 (1,482,240 B, Windows GNU) converted 18/18; office2pdf 0.12.1 (72,211,968 B) converted 18/18. Page counts matched for both. Ream/office2pdf foreground ink Dice were 83.51%/57.28%, median per-file wall time 157/485 ms, and word recall 97.70%/98.08%. These are selected regression cases used during development, not a clean held-out generalization estimate; metrics are not proof of universal superiority. This is a historical candidate-2 comparison, not a measurement of the current candidate.

The detailed numbers below are historical Windows measurements from the earlier, 1,029,632 B build; do not interpret them as the latest candidate or as cross-platform results.

### Binary, memory and output size

| Metric | Measured | Basis |
|---|---|---|
| Stripped release binary | 1,029,632 B (1005.5 KiB) | `cargo build --release` on Windows x86_64 (`opt-level="z"`, LTO, `strip`) |
| Direct / external normal crates | 4 / 16 | `cargo tree -p ream-core --edges normal` (excluding `ream-core` itself) |
| Peak resident memory (`zh-10p`) | 143.5 MB | Max `PeakWorkingSetSize` over 4 warm-up and 10 measured runs on `zh-10p`, default fonts; includes preloaded bold/italic variant faces |
| Process wall time (18 manual samples) | 180.8–285.8 ms | Median process wall time per sample over 10 runs after 4 warm-up runs, including process spawn and exit |
| Output `pdf` / input `docx` byte ratio (median / total) | 0.47 / 0.63 | Byte ratio `pdf/docx` over the 115 valid converted corpus files (median and total); max per-file ratio 4.80 |
| In-process throughput (12 threads) | 76.9 docs/s | 136-task pool (34 documents × 4), 12 threads on Ryzen 5 5500U: 513 MB peak private memory at 12 threads, byte-identical PDFs to 1 thread |

### Stage timings

| Sample | Pages / glyphs | Load (read), ms | Parse, ms | Layout, ms | Subset, ms | Write, ms | Total, ms |
|---|---|---|---|---|---|---|---|
| `zh-10p` | 14 / 12,572 | 174.0 (109.9) | 9.4 | 9.45 | 2.95 | 21.9 | **219.9** |
| `zh-toc` | 7 / 5,600 | 154.5 (20.1) | 3.1 | 3.55 | 0.7 | 5.2 | **167.2** |
| `zh-sections` | 5 / 2,349 | 176.3 (108.5) | 9.7 | 1 | 0.5 | 2.8 | **194.2** |
| `zh-table` | 2 / 1,067 | 174.2 (108.5) | 9.1 | 1.1 | 0.8 | 3.8 | **189.2** |
| `zh-sample` | 1 / 898 | 157.8 (16.8) | 0.5 | 0.6 | 3.15 | 9.6 | **172.3** |

Median of 10 measured runs after 4 warm-up runs on Windows with default font resolution (no `--font`). Font loading dominates the pipeline: `load` includes font index and face reads, and disk-read time alone appears in parentheses. Layout itself takes 9.45 ms on the 14-page `zh-10p`. `total` is total engine time and also includes font coverage and character-slot resolution not shown in separate columns.

### Batch and concurrency

Workload: 136 conversions of 34 documents repeated four times (19 Chinese layout samples and 15 corpus documents, including a 177-page file) on Windows x86_64, AMD Ryzen 5 5500U (6 cores, 12 threads, 16 GB RAM). Library rows call `ream_core::convert` concurrently from a thread pool (base font `Deng.ttf`, full font fallback enabled). CLI rows run `ream convert <dir> --out-dir <dir> --jobs N` in a fresh process per tier on 136 distinctly named `.docx` files with default font resolution (no `--font`). Values are medians of runs 2–4 after one warm-up run; speedup is the wall-time ratio relative to 1 worker:

In-process library (`ream_core::convert`):

| Threads | Wall time | Throughput (docs/s) | Peak private memory | Speedup |
|---|---|---|---|---|
| 1 | 4.78 s | 28.4 | 295 MB | 1.00× |
| 2 | 3.49 s | 38.9 | 365 MB | 1.37× |
| 4 | 2.98 s | 45.6 | 487 MB | 1.60× |
| 8 | 1.82 s | 74.6 | 514 MB | 2.63× |
| 12 | 1.77 s | 76.9 | 513 MB | 2.70× |

CLI folder batch (`ream convert <dir> --out-dir <dir>`):

| `--jobs` | Wall time | Throughput (files/s) | Peak private memory | Speedup |
|---|---|---|---|---|
| 1 | 4.86 s | 28.0 | 295 MB | 1.00× |
| 2 | 3.00 s | 45.3 | 361 MB | 1.62× |
| 4 | 2.13 s | 64.0 | 482 MB | 2.28× |
| 8 | 1.91 s | 71.3 | 513 MB | 2.54× |
| 12 | 1.89 s | 71.9 | 513 MB | 2.57× |

Every worker count above produced byte-identical PDFs (0 byte differences). At 1 thread, mean engine time per task is font 2.7 ms, parse 11.9 ms, layout 7.2 ms, subset 1.0 ms and PDF write 10.6 ms (33.4 ms total). Font bytes are read once per file per process, so 12 threads use only 1.74× the peak private memory of 1 thread. On 6 physical cores, throughput levels off beyond 4–8 workers because XML parsing, layout heap allocation and the shared L3 cache contend across threads and pagination inside one document is sequential; converting a single `.docx` file is not internally parallelized. Each fresh CLI process pays its initial font reads before the cache fills, so passing many files to one process is faster than launching one process per file.

### Word fidelity and corpus

| Suite | Result |
|---|---|
| Manual suite (18 samples with Word reference PDFs) | 18/18 page counts match Word; mean per-page non-whitespace character overlap **100.00%** (18/18 documents at 100.00% on every page) |
| Public corpus (128 Apache POI / ClusterFuzz files) | **115** converted to valid PDFs (`pdf-fail=0`, zero panics); **13** malformed ClusterFuzz archives rejected at ZIP EOCD/CDFH parsing; **156.1 ms** mean engine time per converted file |
| Corpus subset with Word reference PDFs (15 documents) | **15/15** page counts match Word; mean per-document non-whitespace character overlap **100.00%** (15/15 documents at 100.00% Dice on every page, including `55966` whose `w:showingPlcHdr` placeholder controls adopt the seed control's content) |
| `bug65649` (15 `sectPr`, 21 tables) | **177/177** pages; all six section titles (`ЛОКАЛЬНАЯ СМЕТА № 1–6`) start on Word's exact pages (22, 35, 53, 70, 78, 88); mean per-page character overlap **100.00%** (177/177 pages at 100.00%); all six footnotes (one inside a table cell) land on Word's pages |
| Deterministic output (`sha256` of generated PDFs) | **18/18** byte-identical SHA-256 across consecutive runs with default fonts |

![Detail crops](docs/assets/detail-crops.png)

### Reproducing the numbers

```sh
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test --release --locked --all
cargo build --release --locked
target/release/ream convert samples/manual/zh-10p.docx out.pdf
```

Build with `cargo build --release` and run `target/release/ream` (`target/release/ream.exe` on Windows). Character overlap is the Sørensen–Dice coefficient between the multisets of non-whitespace characters extracted from each page of the Ream PDF and the corresponding page of the tracked Word reference PDFs in `samples/word-ref/manual/`. Page parity checks require equal page counts on all 18 reference-backed manual fixtures (`zh-scripts.docx` has no reference PDF because Arabic/Indic shaping is out of scope). Timings are medians of 10 runs after 4 warm-up runs of the release binary. The untracked public corpus is listed in `samples/corpus.txt` (filenames in `apache/poi` `test-data/document`, branch `trunk`, downloadable into `samples/corpus/`); the 15 local Word reference PDFs in `samples/word-ref/corpus/` are optional. Per-sample behaviour notes are in `samples/README.md`.

## Fonts

Fonts are resolved per character rather than per document or per run.

1. **Document declaration**: `w:rFonts` on the run, inherited through its `rStyle`/`pStyle` chain and `docDefaults`, then `theme1.xml` `fontScheme` (`latin`, `ea`, and `<a:font script="Hans|Hant|Jpan|Hang">`).
2. **Theme script language**: when `a:ea` is empty, `<a:font script="...">` is selected from `w:themeFontLang` `w:eastAsia` (`ja` → `Jpan`, `ko` → `Hang`, `zh-TW`/`zh-HK`/`zh-MO` → `Hant`, `zh` → `Hans`); `Hans` is only the fallback for Chinese.
3. **Name to file and variants**: Chinese and Latin aliases (`宋体`, `微软雅黑`, `ＭＳ 明朝`, Times, Arial, Calibri, …) map to file stems, then a lazily built directory index scans system font directories. Bold, italic and bold-italic face files (`bd`/`b`/`bold`, `i`/`it`/`italic`, `bi`/`z`/`bolditalic` stems, verified by OS/2 and head flags) are prefetched alongside base faces.
4. **Glyph coverage and script fallback**: characters missing from the chosen face fall back to the secondary face, then platform Han faces (Microsoft YaHei and SimSun on Windows), then script faces loaded on demand (Hangul, Thai, Devanagari, Hebrew, Arabic, symbols). For `MS Mincho` without `msmincho.ttc`, MS Gothic serves only as a coverage oracle: covered kanji render in SimSun serif outlines, while characters outside MS Gothic's repertoire (simplified-only Han) go straight to Microsoft YaHei.

- Han characters and Latin letters/digits in the same run can use different faces, each taking its own metric slot; a Han run that names only a Latin face uses the platform Han face and its metrics for line height.
- A quarter em is inserted on each side between Han and Latin/digits as `autoSpaceDE` and `autoSpaceDN` direct; paragraphs can switch this off.
- The `lineGap` declared by a font is excluded for CJK faces (`base_lh = em_height × 1.298`); Latin faces use `em_height + line_gap` (Times-style `1.15` em).
- CFF outlines (Noto CJK on Linux, PingFang on macOS) lack a `glyf` table; cubic curves are converted to quadratics at a 1/500 em tolerance so embedded subsets stay pure TrueType and sharp at high zoom.
- Real bold, italic and bold-italic outlines advance by their own metrics and clear synthetic flags. Faces lacking a true variant fall back to PDF fill+stroke (`2 Tr`, line width `size/35` pt) for bold and a 0.21 text-matrix shear for italic. Font dictionaries are emitted only for faces that draw glyphs, with PostScript `BaseFont` names and deterministic 6-letter subset prefixes.

## Pagination model

Line height is computed from font metrics and `w:spacing`, independent of any rendering surface.

| Rule | Formula |
|---|---|
| Single (`auto` at 1.0) | `base_lh` of each face: CJK faces `1.298 × (ascender − descender) / upem`, Latin faces `(ascender − descender + lineGap) / upem` |
| Multiple (`auto` at factor `m`) | `min(snap(f) × m, snap(f × m))` where `f = base_lh × size` (reduces to `f × m` when `docGrid` is absent) |
| At least (`atLeast`) | `max(point, single)` in points; overrides `docGrid` |
| Exact (`exact`) | `point` in points; overrides `docGrid` |

- **Per-line tallest font**: a line's natural height takes the largest `size × base_lh` across its glyphs, so Latin-only lines inside a CJK paragraph are shorter. Empty paragraphs take their size from the paragraph mark (`w:pPr/w:rPr`).
- **`docGrid` (`type="lines"`)**: `snap` rounds up to the next whole `linePitch`. With a grid of 18 pt and 11 pt SimSun, single, 1.5× and double spacing advance 18, 27 and 36 pt; 10.5 pt Microsoft YaHei in a 15.55 pt grid advances two pitches (31.1 pt) at all three factors. A `docGrid` with `linePitch` but no `w:type` does not snap.
- **Page breaks**: widow/orphan control keeps at least two lines on each side of a break. `w:keepLines` moves a paragraph that fits on one page in full to the next page; `w:keepNext` keeps a paragraph's last line with the next block's first line, with chain-break prediction that also moves a `keepNext` paragraph when the next paragraph's own keep rules would place no line on the current page (pairwise fitting avoids pushing whole chains across every page). Adjacent paragraphs on one page separate by `max(prev.after, next.before)`. `w:pageBreakBefore` starts a paragraph on a new page unless it already begins a page, keeps `max(0, w:before - previous w:after)` above its first line and is ignored in table cells.
- **Table flow**: rows split at the page bottom at whole line boundaries inside the space remaining after cell top/bottom padding, unless `cantSplit` or `exact` `trHeight` applies (whole rows move unless taller than a page). If the first segment of a row on a page cannot take at least one line from every cell that still has lines, the segment moves to the next page instead of cutting a line band; a line taller than the full text area still advances one line per cell per pass so layout always terminates. Leading `tblHeader` rows repeat on each page. Table style `pPr` `before`/`after` and line spacing override `docDefaults` unless the paragraph or its `pStyle` declares the same property, and a cell's trailing paragraph `after` adds to row height.
- **Tabs and baselines**: `w:leader="dot"` steps on a grid anchored at page origin `x=0` with pitch `round(advance × 20) / 20` pt, placing every dot that ends before the target. Outside `docGrid`, `auto` spacing puts each baseline `ascent + (font_lh − ascent − descent) / 2` below the line-box top so extra multiple spacing hangs below the baseline; under `docGrid` (`type="lines"`) the em box centers in the snapped line height. Table cell baselines sit at `max((font_lh + ascent − descent) / 2, ascent)` below the line-box top.

## Known gaps

| Area | Status |
|---|---|
| Endnotes | Both `docEnd` and `sectEnd` placement are modelled (placement from `settings.xml` `endnotePr/pos`, `numFmt`/`numStart`/`numRestart` from each section's `sectPr/endnotePr` for `sectEnd`), with separator paragraphs, `continuationSeparator` paragraphs on overflow pages and `widowControl` taken from the endnote paragraph style chain rather than an unrelated default style. Note marks (`endnoteReference`, `endnoteRef`) take `w:vertAlign` from the run and character style cascade, and CJK-slot superscript marks use half-point 50% scaling (DengXian marks measure 5.0/5.5 pt vs Word's 5.04/5.52 pt, with relative rise on `c8_contsep_custom` within 0.05 pt). On `endnotes.docx` Word and Ream both output 1 page with 100% word Dice; relative to the last body baseline the endnote first-line offset differs by 0.07 pt and the rule position by 0.00 pt. Across 21 targeted placement, numbering and overflow probes, 21/21 page counts match Word and all 58 pages reach 100.00% per-page character-multiset Dice. In a custom `continuationSeparator`, each trailing space before `<w:continuationSeparator/>` advances the rule start by half an em rather than the face's space advance; 20 Word-exported probes across 8–24 pt sizes and four faces match Word's rule start within 0.07 pt. Endnote separator paragraphs (leading and `continuationSeparator`) stay outside the `docGrid`, and an explicitly `w:snapToGrid="0"` note keeps its natural line height even as the first note on a continuation page; across 8 Word-exported grid probes (15–21 pt pitches, 10–12 pt note text, grid-snapped and ungridded notes) the separator rule sits within 0.08 pt of Word's and the first-note baseline within 0.16 pt, with 8/8 page counts matching. |
| Placeholder content controls (`w:sdt`) | Non-placeholder `w:sdt` controls render their stored `sdtContent` runs. When `word/glossary/document.xml` is present, leaf controls marked `w:showingPlcHdr` (unless `w:val` is `0`, `false`, `off` or `no`) whose `w:placeholder/w:docPart` name is listed under `w:docParts/w:docPart/docPartPr/w:name` apply Word's load-time placeholder resolution: the first eligible leaf per `docPart` seeds the content and keeps it, and a later eligible leaf whose current story character position is at or before the last body leaf's original content start adopts a clone of the seed's `sdtContent` children (run formatting, styles and line breaks included, with inline/block mismatches adapted). Nested container `sdt` wrappers stay intact while their inner leaves participate at their own positions, and table controls and multi-paragraph block controls follow Word's character-position model. Controls marked `w:showingPlcHdr` without a glossary `docPart` match (or in documents without `word/glossary/document.xml`) render their stored `sdtContent`; `w:dataBinding` XML-bound values and other `w:sdt` behaviors are not resolved. |
| Table column widths | Manual fixed-width tables (`zh-table`, `zh-table2`) place vertical borders within 0.15 pt of Word; `tblInd` placement and `w:jc` alignment put `bug65649` page 100 borders at 0.18–0.33 pt from Word and centered-table outer borders within 0.12 pt. Content-based auto-fit (`tblLayout="auto"`) resolves column widths from cell content minimum and preferred widths together with `tcW` (`dxa`/`pct`), `tblW` and `tblGrid` proportions; with matching cell margins, all 73 auto-layout probes place column borders within 1 pt of Word (worst 0.67 pt) and all 73 within 3 pt; grid-span cells (`dxa` spans raise the last covered column by any unmet excess, auto spans scale covered columns proportionally), mixed percentage/auto columns and all-percentage auto tables follow the same model, and 39 additional spanning probes match Word's saved `gridCol` widths within 0.1 pt while 20 `tblInd` probes keep left borders within 0.3 pt of Word. |
| Footer baseline | The last footer line box bottom sits at `pgMar.footer`; remaining baseline difference from Word (page-top y difference, Ream minus Word) is `zh-header` and `zh-header-logo` −0.19 pt, `zh-sections` −0.13 to −0.15 pt, `zh-first-even` −0.09 pt. |
| Text watermarks | VML text watermarks (`v:shape` with `v:textpath`) render as rotated text with fill color and opacity, centered on the margin box or page and fitted either to the shape height and advance width (classic textpath) or to the glyph ink box (`fitpath`). |
| Header/footer shapes | Paragraph-relative anchors are tracked per top-level header/footer paragraph, including line-box offsets and Word's top semantics for paragraph alignment; the final header paragraph's space-after is included in body clearance. Floating DrawingML shapes (`wp:anchor`) in header and footer parts render pictures (clockwise rotation and `a:srcRect` cropping), rectangles (`rect` with solid fill, outline, alpha and rotation), straight connectors (`line`) and text boxes (paragraph layout with insets and top/center/bottom anchoring), with anchors resolved against page, margin, column and paragraph boxes using offsets or alignment (including `wp:effectExtent`). Fill and outline colours resolve `srgbClr`, theme `schemeClr` (including `tx1`/`bg1`/`tx2`/`bg2` aliases) and `sysClr`, applying `tint`, `shade`, `lumMod`/`lumOff`, `satMod`/`satOff` and `alpha`. Other preset geometries beyond ellipse/roundRect, picture flips and rotated text boxes are skipped; legacy VML rect/line, oval and roundrect shapes are supported. |
| Oversized merged cells across pages | Lines of a `vMerge` cell below the page bottom continue in the first continuation row on the next page; vertical alignment and band spacing across pages are resolved per row slice, not over one cross-page merged box. |

Numeric sample names (`bug65649`, `55966`) refer to filenames in the external corpus list [samples/corpus.txt](samples/corpus.txt) (Apache POI `test-data/document`); `zh-*` names refer to the manual fixtures indexed in [samples/README.md](samples/README.md).

## Contributing

Build setup, sample regeneration rules, coding conventions (English comments and CLI output, no `unsafe` code) and CI gates are in [CONTRIBUTING.md](CONTRIBUTING.md).

Security reports follow [SECURITY.md](SECURITY.md), community conduct follows [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md), and unreleased and released changes are listed in [CHANGELOG.md](CHANGELOG.md).

The behaviour isolated by each manual `.docx` fixture is indexed in [samples/README.md](samples/README.md).

## License

Dual-licensed under MIT or Apache-2.0, at your option. Full texts: [LICENSE-MIT](LICENSE-MIT) and [LICENSE-APACHE](LICENSE-APACHE). Third-party crate terms and copyright notices: [THIRD_PARTY_LICENSES.txt](THIRD_PARTY_LICENSES.txt). Fonts are not distributed with binary archives.<br>
Copyright (c) 2026 Tan Lei

## Star history

<div align="center">

[![Star history](https://api.star-history.com/svg?repos=tanlei888/ream&type=Date)](https://github.com/tanlei888/ream/stargazers)

</div>
