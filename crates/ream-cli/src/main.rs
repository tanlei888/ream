use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use ream_core::{ConvStats, Stats};

const VERSION: &str = env!("CARGO_PKG_VERSION");

const USAGE: &str = "\
usage:
  ream parse <file.docx>...
  ream convert <input.docx> <output.pdf> [options]
  ream convert <input.docx>... --out-dir <dir> [options]
  ream convert <dir>... --out-dir <out-dir> [options]
  ream --help | --version

options:
  --font <path>    Font file, ttf, ttc or otf. When omitted, platform candidates are
                   tried and REAM_FONT is honoured
  --size <pt>      Size used when the document declares none; defaults to 10.5
  --default-tab <pt>  Fallback interval for missing tab settings (36 pt; use 21 for Word with 420 twips)
  --single         Use one font for every character, for glyph-level comparison with Word
  --strict         Return nonzero for known omissions or unsupported text layout; retain partial PDF
  --out-dir <dir>  Output directory for batch conversion; required for multiple inputs or folders
  --jobs <n>       Concurrent conversions in batch mode; defaults to available CPU threads";

const DEFAULT_PT: f32 = 10.5;

/// Default font candidates in per-platform order of common East Asian fonts. Layout
/// picks fonts per character slot, so candidates only need Han and Latin coverage.
const FONT_CANDIDATES: &[&str] = &[
    r"C:\Windows\Fonts\Deng.ttf",
    r"C:\Windows\Fonts\msyh.ttc",
    r"C:\Windows\Fonts\simsun.ttc",
    r"C:\Windows\Fonts\simhei.ttf",
    "/System/Library/Fonts/PingFang.ttc",
    "/System/Library/Fonts/Hiragino Sans GB.ttc",
    "/Library/Fonts/Arial Unicode.ttf",
    "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
    "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
    "/usr/share/fonts/truetype/noto/NotoSansCJK-Regular.ttc",
    "/usr/share/fonts/truetype/wqy/wqy-microhei.ttc",
    "/usr/share/fonts/truetype/wqy/wqy-zenhei.ttc",
];

fn main() -> ExitCode {
    let code = dispatch(&std::env::args().skip(1).collect::<Vec<_>>());
    ExitCode::from(code)
}

fn dispatch(args: &[String]) -> u8 {
    match args.first().map(|s| s.as_str()) {
        Some("parse") => parse_cmd(&args[1..]),
        Some("convert") => convert_cmd(&args[1..]),
        Some("-h") | Some("--help") if args.len() == 1 => {
            println!("{USAGE}");
            0
        }
        Some("-V") | Some("--version") if args.len() == 1 => {
            println!("ream {VERSION}");
            0
        }
        _ => {
            eprintln!("{USAGE}");
            2
        }
    }
}

/// Font precedence: `--font`, then `REAM_FONT`, then platform candidates.
fn resolve_font(explicit: Option<&str>) -> Result<PathBuf, String> {
    if let Some(p) = explicit {
        let path = Path::new(p);
        return if path.is_file() {
            Ok(path.to_path_buf())
        } else {
            Err(format!("font file not found: {p}"))
        };
    }
    if let Some(v) = std::env::var_os("REAM_FONT") {
        let path = PathBuf::from(v);
        return if path.is_file() {
            Ok(path)
        } else {
            Err(format!(
                "REAM_FONT points at a missing file: {}",
                path.display()
            ))
        };
    }
    FONT_CANDIDATES
        .iter()
        .map(PathBuf::from)
        .find(|p| p.is_file())
        .ok_or_else(|| {
            "no usable font found: pass --font <ttf|ttc|otf> or set REAM_FONT".to_string()
        })
}

fn help_requested(args: &[String]) -> bool {
    args.iter().any(|a| a == "-h" || a == "--help")
}

fn parse_cmd(files: &[String]) -> u8 {
    if help_requested(files) {
        println!("{USAGE}");
        return 0;
    }
    if files.is_empty() {
        eprintln!("{USAGE}");
        return 2;
    }

    let mut total = Stats::default();
    let mut failures = 0usize;
    let mut elapsed = std::time::Duration::ZERO;

    for f in files {
        let t0 = std::time::Instant::now();
        match ream_core::parse_file(Path::new(f)) {
            Ok(parsed) => {
                let st = Stats::of(&parsed.doc);
                let name = Path::new(f)
                    .file_name()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_default();
                println!(
                    "{:<40} paras={:<5} tblParas={:<4} tbl={:<3} rows={:<4} cells={:<4} runs={:<5} chars={:<6} fonts={:<2} sizes={:<2} colors={:<2} pg={:.0}x{:.0}",
                    name,
                    st.paragraphs,
                    st.table_paragraphs,
                    st.tables,
                    st.rows,
                    st.cells,
                    st.runs,
                    st.chars,
                    st.fonts.len(),
                    st.sizes.len(),
                    st.colors.len(),
                    parsed.doc.page.width,
                    parsed.doc.page.height
                );
                total.merge(&st);
            }
            Err(e) => {
                failures += 1;
                println!("{:<40} ERR {}", f, e);
            }
        }
        elapsed += t0.elapsed();
    }

    let ok = files.len() - failures;
    println!(
        "\nfiles={} ok={} fail={}  paras={} chars={} tbl={} rows={} cells={} runs={}",
        files.len(),
        ok,
        failures,
        total.paragraphs,
        total.chars,
        total.tables,
        total.rows,
        total.cells,
        total.runs
    );
    println!(
        "distinct: fonts={:?} sizes={:?} colors={} styles={}",
        total.fonts,
        total.sizes,
        total.colors.len(),
        total.styles_used.len()
    );
    println!("elapsed={:.0} ms", elapsed.as_secs_f64() * 1000.0);

    if failures > 0 {
        1
    } else {
        0
    }
}

struct ConvertArgs {
    positional: Vec<String>,
    font: Option<String>,
    size: f32,
    default_tab: f32,
    single: bool,
    strict: bool,
    out_dir: Option<String>,
    jobs: Option<usize>,
}

fn flag_value<'a>(args: &'a [String], i: &mut usize, flag: &str) -> Result<&'a str, String> {
    *i += 1;
    args.get(*i)
        .map(|s| s.as_str())
        .ok_or_else(|| format!("missing value for {flag}"))
}

fn parse_convert_args(args: &[String]) -> Result<ConvertArgs, String> {
    let mut positional = Vec::new();
    let mut font = None;
    let mut size = DEFAULT_PT;
    let mut default_tab = ream_core::DEFAULT_TAB_PT;
    let mut single = false;
    let mut strict = false;
    let mut out_dir = None;
    let mut jobs = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--font" => font = Some(flag_value(args, &mut i, "--font")?.to_string()),
            "--size" => {
                let raw = flag_value(args, &mut i, "--size")?;
                match raw.parse::<f32>() {
                    Ok(v) if v.is_finite() && v > 0.0 => size = v,
                    _ => return Err("--size must be a positive number".to_string()),
                }
            }
            "--default-tab" => {
                default_tab = flag_value(args, &mut i, "--default-tab")?
                    .parse::<f32>()
                    .ok()
                    .filter(|n| (0.05..=1584.0).contains(n))
                    .ok_or("--default-tab must be between 0.05 and 1584 points")?;
            }
            "--single" => single = true,
            "--strict" => strict = true,
            "--out-dir" => out_dir = Some(flag_value(args, &mut i, "--out-dir")?.to_string()),
            "--jobs" => {
                let raw = flag_value(args, &mut i, "--jobs")?;
                match raw.parse::<usize>() {
                    Ok(n) if n >= 1 => jobs = Some(n),
                    _ => return Err("--jobs must be a positive integer".to_string()),
                }
            }
            other if other.starts_with("--") => {
                return Err(format!("unknown option: {other}"));
            }
            other => positional.push(other.to_string()),
        }
        i += 1;
    }
    Ok(ConvertArgs {
        positional,
        font,
        size,
        default_tab,
        single,
        strict,
        out_dir,
        jobs,
    })
}

/// Expand folder arguments into their `.docx` entries (sorted); file paths pass through in given order.
fn expand_inputs(raw: &[String]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for item in raw {
        let p = Path::new(item);
        if p.is_dir() {
            let mut entries: Vec<PathBuf> = match std::fs::read_dir(p) {
                Ok(rd) => rd
                    .flatten()
                    .map(|e| e.path())
                    .filter(|path| {
                        path.is_file()
                            && path
                                .extension()
                                .map(|ext| ext.to_string_lossy().eq_ignore_ascii_case("docx"))
                                .unwrap_or(false)
                    })
                    .collect(),
                Err(_) => continue,
            };
            entries.sort();
            for e in entries {
                if seen.insert(e.clone()) {
                    out.push(e);
                }
            }
        } else if seen.insert(p.to_path_buf()) {
            out.push(p.to_path_buf());
        }
    }
    out
}

/// Map inputs to `out_dir/<stem>.pdf`, disambiguating repeated stems from different folders.
fn plan_outputs(inputs: &[PathBuf], out_dir: &Path) -> Vec<PathBuf> {
    let mut used: HashSet<String> = HashSet::new();
    let mut out = Vec::with_capacity(inputs.len());
    for input in inputs {
        let stem = input
            .file_stem()
            .map(|s| s.to_string_lossy())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "document".into());
        let mut candidate = out_dir.join(format!("{stem}.pdf"));
        let mut n = 2usize;
        while !used.insert(candidate.to_string_lossy().to_lowercase()) {
            candidate = out_dir.join(format!("{stem}-{n}.pdf"));
            n += 1;
        }
        out.push(candidate);
    }
    out
}

fn default_workers(len: usize) -> usize {
    std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
        .min(len)
        .max(1)
}

type BatchResult = (f64, Result<ConvStats, String>);

fn run_batch(
    items: &[(PathBuf, PathBuf)],
    font: &Path,
    size: f32,
    default_tab: f32,
    single: bool,
    workers: usize,
) -> Vec<BatchResult> {
    let next = AtomicUsize::new(0);
    let slots: Vec<Mutex<Option<BatchResult>>> =
        (0..items.len()).map(|_| Mutex::new(None)).collect();
    std::thread::scope(|s| {
        for _ in 0..workers {
            let slots = &slots;
            let next = &next;
            s.spawn(move || loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                if i >= items.len() {
                    break;
                }
                let t0 = std::time::Instant::now();
                let res = ream_core::convert_with_tab_stop(
                    &items[i].0,
                    &items[i].1,
                    font,
                    size,
                    single,
                    default_tab,
                );
                let ms = t0.elapsed().as_secs_f64() * 1000.0;
                *slots[i].lock().unwrap_or_else(|e| e.into_inner()) = Some((ms, res));
            });
        }
    });
    slots
        .into_iter()
        .map(|m| {
            m.into_inner()
                .unwrap_or_else(|e| e.into_inner())
                .unwrap_or_else(|| (0.0, Err("task did not run".to_string())))
        })
        .collect()
}

fn convert_cmd(args: &[String]) -> u8 {
    if help_requested(args) {
        println!("{USAGE}");
        return 0;
    }
    let opts = match parse_convert_args(args) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("convert: {e}");
            return 2;
        }
    };
    let single_mode = opts.out_dir.is_none()
        && opts.positional.len() == 2
        && !Path::new(&opts.positional[0]).is_dir();
    if !single_mode && opts.positional.is_empty() {
        eprintln!("{USAGE}");
        return 2;
    }

    let font = match resolve_font(opts.font.as_deref()) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("convert: {e}");
            return 1;
        }
    };

    if single_mode {
        let t0 = std::time::Instant::now();
        match ream_core::convert_with_tab_stop(
            Path::new(&opts.positional[0]),
            Path::new(&opts.positional[1]),
            &font,
            opts.size,
            opts.single,
            opts.default_tab,
        ) {
            Ok(st) => {
                println!(
                    "pages={} lines={} glyphs={} tables={} skippedTables={} images={} charts={} skippedImages={} fonts={} font={} bytes pdf={} bytes  load={:.1}ms(scan={:.1},read={:.1}) parse={:.1}ms layout={:.1}ms subset={:.1}ms write={:.1}ms total={:.1}ms uncoveredCodepoints={} unsupportedObjects={} unsupportedComplexText={} revisionParts={} dynamicControlParts={}",
                    st.pages,
                    st.lines,
                    st.glyphs,
                    st.tables,
                    st.skipped_tables,
                    st.images,
                    st.charts,
                    st.skipped_images,
                    st.fonts,
                    st.font_bytes,
                    st.pdf_bytes,
                    st.font_load_ms,
                    st.font_scan_ms,
                    st.font_read_ms,
                    st.parse_ms,
                    st.layout_ms,
                    st.subset_ms,
                    st.write_ms,
                    t0.elapsed().as_secs_f64() * 1000.0,
                    st.uncovered_codepoints,
                    st.unsupported_objects,
                    st.unsupported_complex_text,
                    st.revision_parts,
                    st.dynamic_control_parts
                );
                if st.has_known_omissions() {
                    eprintln!("convert: PARTIAL output (skipped tables={}, skipped images={}, uncovered codepoints={}, unsupported objects={}, unsupported complex text={}, revision parts={}, dynamic control parts={})",
                        st.skipped_tables, st.skipped_images, st.uncovered_codepoints, st.unsupported_objects,
                        st.unsupported_complex_text, st.revision_parts, st.dynamic_control_parts);
                    if opts.strict {
                        return 1;
                    }
                }
                return 0;
            }
            Err(e) => {
                eprintln!("convert: {}", e);
                return 1;
            }
        }
    }

    let Some(out_dir) = opts.out_dir else {
        eprintln!("convert: multiple inputs or folder input requires --out-dir <dir>");
        return 2;
    };
    let out_dir = PathBuf::from(out_dir);
    let inputs = expand_inputs(&opts.positional);
    if inputs.is_empty() {
        eprintln!("convert: no .docx files found");
        return 2;
    }
    if let Err(e) = std::fs::create_dir_all(&out_dir) {
        eprintln!("convert: cannot create {}: {e}", out_dir.display());
        return 1;
    }
    let outputs = plan_outputs(&inputs, &out_dir);
    let items: Vec<(PathBuf, PathBuf)> = inputs.into_iter().zip(outputs).collect();
    let workers = opts.jobs.unwrap_or_else(|| default_workers(items.len()));
    let t0 = std::time::Instant::now();
    let results = run_batch(
        &items,
        &font,
        opts.size,
        opts.default_tab,
        opts.single,
        workers,
    );
    let mut ok = 0usize;
    let mut partial = 0usize;
    let mut fail = 0usize;
    for ((input, output), (ms, res)) in items.iter().zip(results) {
        let name = input
            .file_name()
            .map(|s| s.to_string_lossy())
            .unwrap_or_default();
        match res {
            Ok(st) => {
                let incomplete = st.has_known_omissions();
                if incomplete {
                    partial += 1;
                } else {
                    ok += 1;
                }
                println!(
                    "{name}: {} pages={} pdf={} skippedTables={} skippedImages={} charts={} uncoveredCodepoints={} unsupportedObjects={} unsupportedComplexText={} -> {} ({:.1}ms) revisionParts={} dynamicControlParts={}",
                    if incomplete { "PARTIAL" } else { "ok" },
                    st.pages,
                    st.pdf_bytes,
                    st.skipped_tables,
                    st.skipped_images,
                    st.charts,
                    st.uncovered_codepoints,
                    st.unsupported_objects,
                    st.unsupported_complex_text,
                    output.display(),
                    ms,
                    st.revision_parts,
                    st.dynamic_control_parts
                );
            }
            Err(e) => {
                fail += 1;
                println!("{name}: ERR {e} ({ms:.1}ms)");
            }
        }
    }
    println!(
        "batch: files={} ok={} partial={} fail={} jobs={} elapsed={:.1}ms",
        items.len(),
        ok,
        partial,
        fail,
        workers,
        t0.elapsed().as_secs_f64() * 1000.0
    );
    if fail > 0 || (opts.strict && partial > 0) {
        1
    } else {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn crc32(data: &[u8]) -> u32 {
        let mut c = 0xFFFF_FFFFu32;
        for &b in data {
            c ^= u32::from(b);
            for _ in 0..8 {
                c = if c & 1 != 0 {
                    (c >> 1) ^ 0xEDB8_8320
                } else {
                    c >> 1
                };
            }
        }
        !c
    }

    /// Write a minimal stored (method 0) ZIP without external dependencies.
    fn write_store_zip(path: &Path, files: &[(&str, &[u8])]) {
        let mut buf = Vec::new();
        let mut central = Vec::new();
        for (name, data) in files {
            let offset = buf.len() as u32;
            let crc = crc32(data);
            let name_b = name.as_bytes();
            buf.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
            buf.extend_from_slice(&20u16.to_le_bytes());
            buf.extend_from_slice(&0u16.to_le_bytes());
            buf.extend_from_slice(&0u16.to_le_bytes());
            buf.extend_from_slice(&0u16.to_le_bytes());
            buf.extend_from_slice(&0u16.to_le_bytes());
            buf.extend_from_slice(&crc.to_le_bytes());
            buf.extend_from_slice(&(data.len() as u32).to_le_bytes());
            buf.extend_from_slice(&(data.len() as u32).to_le_bytes());
            buf.extend_from_slice(&(name_b.len() as u16).to_le_bytes());
            buf.extend_from_slice(&0u16.to_le_bytes());
            buf.extend_from_slice(name_b);
            buf.extend_from_slice(data);

            central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&crc.to_le_bytes());
            central.extend_from_slice(&(data.len() as u32).to_le_bytes());
            central.extend_from_slice(&(data.len() as u32).to_le_bytes());
            central.extend_from_slice(&(name_b.len() as u16).to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u32.to_le_bytes());
            central.extend_from_slice(&offset.to_le_bytes());
            central.extend_from_slice(name_b);
        }
        let cd_offset = buf.len() as u32;
        let cd_len = central.len() as u32;
        buf.extend_from_slice(&central);
        buf.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        buf.extend_from_slice(&0u16.to_le_bytes());
        buf.extend_from_slice(&0u16.to_le_bytes());
        buf.extend_from_slice(&(files.len() as u16).to_le_bytes());
        buf.extend_from_slice(&(files.len() as u16).to_le_bytes());
        buf.extend_from_slice(&cd_len.to_le_bytes());
        buf.extend_from_slice(&cd_offset.to_le_bytes());
        buf.extend_from_slice(&0u16.to_le_bytes());
        let mut f = std::fs::File::create(path).unwrap();
        f.write_all(&buf).unwrap();
        f.sync_all().unwrap();
    }

    fn make_docx(dir: &Path, name: &str) -> PathBuf {
        std::fs::create_dir_all(dir).unwrap();
        let p = dir.join(name);
        let doc = br#"<?xml version="1.0" encoding="UTF-8"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>Hello batch conversion</w:t></w:r></w:p></w:body></w:document>"#;
        write_store_zip(
            &p,
            &[
                ("[Content_Types].xml", b"<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"xml\" ContentType=\"application/xml\"/><Override PartName=\"/word/document.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml\"/></Types>"),
                ("_rels/.rels", b"<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"word/document.xml\"/></Relationships>"),
                ("word/document.xml", doc),
            ],
        );
        p
    }

    #[test]
    fn batch_jobs_validation() {
        let ok = parse_convert_args(&[
            "a.docx".into(),
            "--out-dir".into(),
            "out".into(),
            "--jobs".into(),
            "4".into(),
        ])
        .unwrap();
        assert_eq!(ok.jobs, Some(4));
        assert_eq!(ok.out_dir.as_deref(), Some("out"));
        for bad in ["0", "-1", "abc"] {
            assert!(
                parse_convert_args(&["a.docx".into(), "--jobs".into(), bad.to_string()]).is_err()
            );
        }
        assert!(parse_convert_args(&["a.docx".into(), "--jobs".into()]).is_err());
        assert!(parse_convert_args(&["--size".into(), "0".into()]).is_err());
        assert!(parse_convert_args(&["--unknown".into()]).is_err());
    }

    #[test]
    fn tab_fallback_is_validated_in_points() {
        assert_eq!(parse_convert_args(&[]).unwrap().default_tab, 36.0);
        let parse = |v: &str| parse_convert_args(&["--default-tab".to_owned(), v.to_owned()]);
        assert_eq!(parse("21").unwrap().default_tab, 21.0);
        for v in ["-1", "0", "NaN", "inf", "20000", "words"] {
            assert!(parse(v).is_err(), "{v}");
        }
    }

    #[test]
    fn strict_mode_is_explicit() {
        let opts =
            parse_convert_args(&["a.docx".into(), "a.pdf".into(), "--strict".into()]).unwrap();
        assert!(opts.strict);
        assert!(
            !parse_convert_args(&["a.docx".into(), "a.pdf".into()])
                .unwrap()
                .strict
        );
    }

    #[test]
    fn output_paths_disambiguate_stems() {
        let inputs = vec![
            PathBuf::from("a").join("doc.docx"),
            PathBuf::from("b").join("doc.docx"),
            PathBuf::from("c").join("other.docx"),
        ];
        let out = plan_outputs(&inputs, Path::new("out"));
        assert_eq!(out[0], Path::new("out").join("doc.pdf"));
        assert_eq!(out[1], Path::new("out").join("doc-2.pdf"));
        assert_eq!(out[2], Path::new("out").join("other.pdf"));
    }

    #[test]
    fn default_worker_count_is_bounded() {
        assert_eq!(default_workers(0), 1);
        assert_eq!(default_workers(1), 1);
        assert!(default_workers(1000) >= 1);
    }

    #[test]
    fn usage_exit_codes() {
        let s = |v: &str| v.to_string();
        assert_eq!(dispatch(&[s("--version")]), 0);
        assert_eq!(dispatch(&[]), 2);
        assert_eq!(
            dispatch(&[s("convert"), s("a.docx"), s("b.docx"), s("c.docx")]),
            2
        );
        assert_eq!(dispatch(&[s("convert"), s("a.docx"), s("b.docx")]), 1);
        assert_eq!(
            dispatch(&[
                s("convert"),
                s("a.docx"),
                s("--out-dir"),
                s("out"),
                s("--jobs"),
                s("0")
            ]),
            2
        );
    }

    #[test]
    fn batch_parallel_pdfs_match_single_conversion() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let root =
            std::env::temp_dir().join(format!("ream-cli-batch-{}-{stamp}", std::process::id()));
        let f1 = make_docx(&root.join("in1"), "doc.docx");
        let _f2 = make_docx(&root.join("in2"), "doc.docx");
        let _f3 = make_docx(&root.join("in2"), "other.docx");
        let out_dir = root.join("out_par");

        let rc = convert_cmd(&[
            root.join("in1").to_string_lossy().into_owned(),
            root.join("in2").to_string_lossy().into_owned(),
            "--out-dir".into(),
            out_dir.to_string_lossy().into_owned(),
            "--jobs".into(),
            "3".into(),
        ]);
        assert_eq!(rc, 0);

        let single_pdf = root.join("single.pdf");
        let rc_single = convert_cmd(&[
            f1.to_string_lossy().into_owned(),
            single_pdf.to_string_lossy().into_owned(),
        ]);
        assert_eq!(rc_single, 0);

        let expected = std::fs::read(&single_pdf).unwrap();
        assert!(expected.starts_with(b"%PDF-"));
        for name in ["doc.pdf", "doc-2.pdf", "other.pdf"] {
            let got = std::fs::read(out_dir.join(name)).unwrap();
            assert_eq!(got, expected, "{name} differs from single-file output");
        }

        // Partial failure in a batch still converts the good file and exits with code 1.
        let mixed_dir = root.join("out_mixed");
        let rc_mixed = convert_cmd(&[
            f1.to_string_lossy().into_owned(),
            root.join("missing.docx").to_string_lossy().into_owned(),
            "--out-dir".into(),
            mixed_dir.to_string_lossy().into_owned(),
            "--jobs".into(),
            "2".into(),
        ]);
        assert_eq!(rc_mixed, 1);
        assert!(mixed_dir.join("doc.pdf").is_file());

        let _ = std::fs::remove_dir_all(&root);
    }
}
