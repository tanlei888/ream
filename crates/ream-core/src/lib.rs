mod chart;
pub mod container;
pub mod doc;
pub mod font;
pub mod image;
pub mod layout;
pub mod math;
pub mod model;
pub mod numbering;
mod opc;
pub mod pdf;
mod plc;
pub mod styles;
pub mod subset;
pub mod theme;

/// Families that carry Han glyphs, so a document naming one needs no fallback face.
fn is_han_family(name: &str) -> bool {
    const HAN: [&str; 24] = [
        "宋体",
        "SimSun",
        "新宋体",
        "NSimSun",
        "黑体",
        "SimHei",
        "楷体",
        "KaiTi",
        "楷体_GB2312",
        "仿宋",
        "FangSong",
        "仿宋_GB2312",
        "等线",
        "DengXian",
        "微软雅黑",
        "Microsoft YaHei",
        "MS Mincho",
        "ＭＳ 明朝",
        "MS Gothic",
        "ＭＳ ゴシック",
        "Yu Mincho",
        "Yu Gothic",
        "Meiryo",
        "Malgun Gothic",
    ];
    HAN.iter().any(|h| name.eq_ignore_ascii_case(h))
}

/// A document whose East Asian language is not Chinese ignores the theme's `Hans` mapping.
fn east_asian_is_chinese(styles: &str) -> bool {
    let tag = "w:eastAsia=\"";
    match styles.find(tag) {
        Some(i) => {
            let rest = &styles[i + tag.len()..];
            match rest.find('"') {
                Some(j) => {
                    let lang = &rest[..j];
                    lang.is_empty() || lang.starts_with("zh")
                }
                None => true,
            }
        }
        None => true,
    }
}
mod revisions;
pub mod xml;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

use opc::{Kind as RelKind, Relationships};
use quick_xml::events::Event;

pub use model::*;

pub struct Parsed {
    pub doc: Doc,
    pub styles: styles::StyleTable,
    pub theme: theme::Theme,
    pub media: Vec<image::Media>,
    pub unsupported_objects: usize,
    /// Package parts containing unmodelled tracked revision/markup semantics.
    pub revision_parts: usize,
    /// Package parts containing unrefreshed data-bound or repeating content controls.
    pub dynamic_control_parts: usize,
}

// OPC infrastructure parts use the same XML safety checks, but are never
// interpreted as document stories or revision histories.
fn read_original_xml_part(
    c: &mut container::Container,
    name: &str,
) -> Result<Option<xml::ValidatedPart>, String> {
    let Some(text) = c
        .read(name)
        .transpose()
        .map_err(|e| format!("{name}: {e}"))?
    else {
        return Ok(None);
    };
    let part = xml::ValidatedPart::new(text).map_err(|e| format!("{name}: xml: {e}"))?;
    Ok(Some(part))
}

fn read_optional_xml(c: &mut container::Container, name: &str) -> Result<Option<String>, String> {
    read_original_xml_part(c, name).map(|part| part.map(xml::ValidatedPart::into_text))
}

fn read_xml_part(
    c: &mut container::Container,
    diagnostics: &mut revisions::Diagnostics,
    name: &str,
) -> Result<Option<xml::ValidatedPart>, String> {
    let Some(mut part) = read_original_xml_part(c, name)? else {
        return Ok(None);
    };
    let projection = revisions::project(part.checked())
        .map_err(|e| format!("{name}: revision projection: {e}"))?;
    diagnostics.record(name, &projection);
    if let std::borrow::Cow::Owned(text) = projection.text {
        part = part
            .replace(text)
            .map_err(|e| format!("{name}: projected revision XML: {e}"))?;
    }
    Ok(Some(part))
}

fn read_story_xml(
    c: &mut container::Container,
    diagnostics: &mut revisions::Diagnostics,
    name: &str,
) -> Result<Option<String>, String> {
    read_xml_part(c, diagnostics, name).map(|part| part.map(xml::ValidatedPart::into_text))
}

/// Resolve a singleton XML part via its type, not a conventional filename.
/// Packages without a complete relationship graph retain the older fallback.
fn related_xml(
    c: &mut container::Container,
    diagnostics: &mut revisions::Diagnostics,
    rels: &Relationships,
    kind: RelKind,
    legacy: bool,
    fallback: &str,
) -> Result<Option<(String, String)>, String> {
    if let Some(part) = rels.singleton(kind)? {
        let text = read_story_xml(c, diagnostics, part)?
            .ok_or_else(|| format!("missing related {kind:?} part: {part}"))?;
        Ok(Some((part.to_owned(), text)))
    } else if legacy && !rels.has(kind) {
        Ok(read_story_xml(c, diagnostics, fallback)?.map(|text| (fallback.to_owned(), text)))
    } else {
        Ok(None)
    }
}

/// A resolved internal package path is immutable during one conversion.
/// Cache misses/unsupported payloads as well as successful media so many aliases
/// cannot repeatedly inflate and parse the same rejected entry. Keep different
/// relationship kinds in distinct maps, not ad-hoc string-prefix keys.
#[derive(Default)]
struct MediaCache {
    images: HashMap<String, Option<usize>>,
    charts: HashMap<String, Option<usize>>,
}

/// Share package media by its internal path across document, header and footer relationships.
fn load_media(
    c: &mut container::Container,
    images: Vec<(String, String)>,
    media: &mut Vec<image::Media>,
    cache: &mut MediaCache,
) -> Result<HashMap<String, usize>, String> {
    let mut map = HashMap::new();
    for (id, path) in images {
        if let Some(&entry) = cache.images.get(&path) {
            if let Some(index) = entry {
                map.insert(id, index);
            }
            continue;
        }
        let Some(bytes) = c
            .read_bytes_checked(&path)
            .map_err(|e| format!("{path}: {e}"))?
        else {
            cache.images.insert(path, None);
            continue;
        };
        let kind = if let Some(kind) = image::Kind::detect(&bytes) {
            kind
        } else if path.to_ascii_lowercase().ends_with(".svg") && image::svg_form(&bytes).is_some() {
            // Only fully supported static SVGs enter the media map. Unsupported
            // modern SVG extensions can use their embedded raster fallback.
            image::Kind::Svg
        } else if path.to_ascii_lowercase().ends_with(".emf") && image::emf_form(&bytes).is_some() {
            image::Kind::Emf
        } else if path.to_ascii_lowercase().ends_with(".wmf") && image::wmf_form(&bytes).is_some() {
            image::Kind::Wmf
        } else {
            cache.images.insert(path, None);
            continue;
        };
        let index = media.len();
        map.insert(id, index);
        cache.images.insert(path, Some(index));
        media.push(image::Media { kind, bytes });
    }
    Ok(map)
}

/// Cache only internal classic chart XML; workbook links and external targets
/// are deliberately ignored. Separate typed caches prevent type confusion.
fn load_charts(
    c: &mut container::Container,
    charts: Vec<(String, String)>,
    media: &mut Vec<image::Media>,
    cache: &mut MediaCache,
    map: &mut HashMap<String, usize>,
) -> Result<(), String> {
    for (id, path) in charts {
        if let Some(&entry) = cache.charts.get(&path) {
            if let Some(index) = entry {
                map.insert(id, index);
            }
            continue;
        }
        let Some(text) = c
            .read(&path)
            .transpose()
            .map_err(|e| format!("{path}: {e}"))?
        else {
            cache.charts.insert(path, None);
            continue;
        };
        if text.len() > 2 * 1024 * 1024 {
            cache.charts.insert(path, None);
            continue;
        }
        let index = media.len();
        map.insert(id, index);
        cache.charts.insert(path, Some(index));
        media.push(image::Media {
            kind: image::Kind::Chart,
            bytes: text.into_bytes(),
        });
    }
    Ok(())
}

struct PartResources {
    media: HashMap<String, usize>,
    links: HashMap<String, String>,
}

/// Resolve media and hyperlink IDs in their owning part, sharing only the
/// package media registry (not the source's relationship IDs).
fn part_resources(
    c: &mut container::Container,
    part: &str,
    media: &mut Vec<image::Media>,
    cache: &mut MediaCache,
) -> Result<PartResources, String> {
    let rels = Relationships::read(c, part)?.unwrap_or_default();
    let mut map = load_media(c, rels.images(), media, cache)?;
    load_charts(c, rels.charts(), media, cache, &mut map)?;
    Ok(PartResources {
        media: map,
        links: rels.links(),
    })
}

/// Default interval in points when settings omit w:defaultTabStop (720 twips).
pub const DEFAULT_TAB_PT: f32 = 36.0;

pub fn parse_file(path: &Path) -> Result<Parsed, String> {
    parse_with_tab_stop(path, DEFAULT_TAB_PT)
}

fn parse_with_tab_stop(path: &Path, fallback_tab_pt: f32) -> Result<Parsed, String> {
    let mut c = container::Container::open(path).map_err(|e| e.to_string())?;
    let mut revision_diagnostics = revisions::Diagnostics::default();
    let root = Relationships::read(&mut c, "")?;
    let main = match &root {
        Some(rels) => rels
            .singleton(RelKind::Document)?
            .ok_or_else(|| "no internal main document relationship".to_string())?,
        None => "word/document.xml",
    };
    if root.is_some() {
        opc::validate_main_type(&mut c, main)?;
    }
    let main_rels = Relationships::read(&mut c, main)?;
    let legacy = root.is_none() || main_rels.is_none();
    let rels = main_rels.unwrap_or_default();
    let mut dxml = read_xml_part(&mut c, &mut revision_diagnostics, main)?
        .ok_or_else(|| format!("missing main document part: {main}"))?;
    if dxml.checked().text().contains("sdtContent") {
        if let Some((_, gxml)) = related_xml(
            &mut c,
            &mut revision_diagnostics,
            &rels,
            RelKind::Glossary,
            legacy,
            "word/glossary/document.xml",
        )? {
            let rewritten = plc::resolve_placeholders(dxml.checked().text(), &gxml);
            dxml = dxml
                .replace(rewritten)
                .map_err(|e| format!("{main}: rewritten placeholder XML: {e}"))?;
        }
    }
    let mut theme = match related_xml(
        &mut c,
        &mut revision_diagnostics,
        &rels,
        RelKind::Theme,
        legacy,
        "word/theme/theme1.xml",
    )? {
        Some((_, s)) => theme::parse_theme(&s),
        _ => theme::Theme::default(),
    };
    let settings_xml = related_xml(
        &mut c,
        &mut revision_diagnostics,
        &rels,
        RelKind::Settings,
        legacy,
        "word/settings.xml",
    )?
    .map(|(_, text)| text);
    if let Some(x) = &settings_xml {
        let mut r = xml::reader(x);
        while let Ok(ev) = r.read_event() {
            let e = match ev {
                Event::Eof => break,
                Event::Empty(e) | Event::Start(e) => e,
                _ => continue,
            };
            if e.local_name().as_ref() == b"themeFontLang" {
                if let Some(lang) = xml::attr(&e, b"eastAsia") {
                    theme.lang_ea = Some(lang);
                }
            }
        }
    }
    let styles = match related_xml(
        &mut c,
        &mut revision_diagnostics,
        &rels,
        RelKind::Styles,
        legacy,
        "word/styles.xml",
    )? {
        Some((_, s)) => {
            theme.hans = east_asian_is_chinese(&s);
            styles::parse_styles(&s, &theme)
        }
        _ => {
            let mut s = styles::StyleTable::default();
            s.apply_word_builtin_defaults(&theme);
            s
        }
    };
    // An explicit document setting always wins over the application fallback.
    // `evenAndOddHeaders` lives in the same file, so this pass reads both.
    let (
        default_tab,
        even_odd,
        compat_mode,
        end_pos_sect,
        note_layout_unmodelled,
        margin_lane_allowed,
    ) = match &settings_xml {
        Some(x) => {
            let mut r = xml::reader(x);
            let mut v = fallback_tab_pt;
            let mut tab_done = false;
            let mut even = false;
            let mut compat = 14u32;
            let mut in_end_pr = false;
            let mut in_fn_pr = false;
            let mut note_layout_unmodelled = false;
            let mut end_pos_sect = false;
            let mut margin_lane_allowed = true;
            while let Ok(ev) = r.read_event() {
                let is_start = matches!(ev, Event::Start(_));
                let e = match ev {
                    Event::End(e) if e.local_name().as_ref() == b"endnotePr" => {
                        in_end_pr = false;
                        continue;
                    }
                    Event::End(e) if e.local_name().as_ref() == b"footnotePr" => {
                        in_fn_pr = false;
                        continue;
                    }
                    Event::Eof => break,
                    Event::Empty(e) | Event::Start(e) => e,
                    _ => continue,
                };
                match e.local_name().as_ref() {
                    b"evenAndOddHeaders" => even = true,
                    b"mirrorMargins"
                    | b"gutterAtTop"
                    | b"bookFoldPrinting"
                    | b"bookFoldRevPrinting"
                    | b"twoPagesPerSheet" => {
                        margin_lane_allowed = false;
                    }
                    b"footnotePr" => {
                        in_fn_pr = is_start;
                    }
                    b"pos" if in_fn_pr => {
                        note_layout_unmodelled |=
                            xml::attr(&e, b"val").as_deref() != Some("pageBottom");
                    }
                    b"numFmt" if in_fn_pr => {
                        note_layout_unmodelled |=
                            xml::attr(&e, b"val").as_deref() != Some("decimal");
                    }
                    b"numStart" if in_fn_pr => {
                        note_layout_unmodelled |= xml::attr(&e, b"val").as_deref() != Some("1");
                    }
                    b"numRestart" if in_fn_pr => {
                        note_layout_unmodelled |=
                            xml::attr(&e, b"val").as_deref() != Some("continuous");
                    }
                    b"footnoteColumns" => {
                        note_layout_unmodelled |= xml::attr(&e, b"val").as_deref() != Some("0");
                    }
                    b"endnotePr" => {
                        if is_start {
                            in_end_pr = true;
                        }
                    }
                    b"pos" if in_end_pr => {
                        if xml::attr(&e, b"val").as_deref() == Some("sectEnd") {
                            end_pos_sect = true;
                        }
                    }
                    b"defaultTabStop" if !tab_done => {
                        if let Some(p) = xml::attr(&e, b"val")
                            .and_then(|s| s.parse::<f32>().ok())
                            .filter(|p| p.is_finite() && *p >= 1.0)
                        {
                            v = p / 20.0;
                        }
                        tab_done = true;
                    }
                    b"compatSetting"
                        if xml::attr(&e, b"name").as_deref() == Some("compatibilityMode") =>
                    {
                        if let Some(m) = xml::attr(&e, b"val").and_then(|s| s.parse::<u32>().ok()) {
                            compat = m;
                        }
                    }
                    _ => {}
                }
            }
            (
                v,
                even,
                compat,
                end_pos_sect,
                note_layout_unmodelled,
                margin_lane_allowed,
            )
        }
        None => (fallback_tab_pt, false, 14, false, false, true),
    };

    let links = rels.links();
    let mut media = Vec::new();
    let mut media_by_path = MediaCache::default();
    let mut media_map = load_media(&mut c, rels.images(), &mut media, &mut media_by_path)?;
    load_charts(
        &mut c,
        rels.charts(),
        &mut media,
        &mut media_by_path,
        &mut media_map,
    )?;
    let numbering = related_xml(
        &mut c,
        &mut revision_diagnostics,
        &rels,
        RelKind::Numbering,
        legacy,
        "word/numbering.xml",
    )?
    .map(|(_, s)| numbering::parse_numbering(&s, &theme));
    let original = dxml.checked();
    let (chart_xml, chart_fallbacks) = chart::select_extended_alternates_validated(
        original,
        &media_map,
        &media,
        &theme,
        &styles.defaults,
    );
    let chart_checked = original
        .recheck(&chart_xml)
        .map_err(|e| format!("{main}: rewritten chart XML: {e}"))?;
    let (selected_xml, body_shapes, shape_partial, inline_slots) =
        doc::body_shapes::select_validated(
            chart_checked,
            &styles,
            &theme,
            &media_map,
            &links,
            margin_lane_allowed,
        );
    let selected_checked = chart_checked
        .recheck(&selected_xml)
        .map_err(|e| format!("{main}: rewritten body-shape XML: {e}"))?;
    // Reserve media IDs before later header/footer relationships load. The slots
    // take the existing image line flow but are painted as vector shapes by layout.
    let mut inline_shapes = HashMap::new();
    for slot in inline_slots {
        let rid = format!("{}{}", doc::body_shapes::MARKER, slot.first);
        if media_map.contains_key(&rid) {
            return Err("reserved inline shape relationship collision".into());
        }
        let id = media.len();
        media.push(image::Media {
            kind: image::Kind::Shape,
            bytes: Vec::new(),
        });
        media_map.insert(rid, id);
        inline_shapes.insert(
            id,
            model::NativeInline {
                shapes: slot.first..slot.last,
                extent: slot.extent,
                effect: slot.effect,
            },
        );
    }
    let mut doc = doc::parse_main_document_full(
        selected_checked.text(),
        &styles,
        &theme,
        &media_map,
        &links,
        numbering,
    );
    // Count the XML that is actually parsed, not discarded placeholder or
    // alternate branches. Native equations credit only equation candidates;
    // separately record omissions in the replaced chart and shape branches.
    let mut unsupported_objects =
        selected_checked.remaining_unsupported(doc.native_math) + chart_fallbacks + shape_partial;
    unsupported_objects += doc.unmodelled_inline_items;
    doc.shapes = body_shapes;
    doc.inline_shapes = inline_shapes;
    doc.endnote_pos_sect = end_pos_sect;
    doc.footnote_layout_unmodelled |= note_layout_unmodelled;
    doc.default_tab = default_tab;
    doc.note_sep_size = styles
        .base_format()
        .size_hp
        .map(|v| v as f32 / 2.0)
        .unwrap_or(10.0);
    let sep_para = styles.base_para();
    doc.note_sep_after = sep_para.after.unwrap_or(0.0).max(0.0);
    doc.note_sep_rule = sep_para.line_rule.unwrap_or(model::LineRule::Auto);
    doc.note_sep_font = styles.base_format().font_ascii;
    // Footnote text sits in its own part; numbers follow the order of first reference in the body.
    if !doc.note_order.is_empty() {
        if let Some((part, fx)) = related_xml(
            &mut c,
            &mut revision_diagnostics,
            &rels,
            RelKind::Footnotes,
            legacy,
            "word/footnotes.xml",
        )? {
            let PartResources {
                media: note_media,
                links: note_links,
            } = part_resources(&mut c, &part, &mut media, &mut media_by_path)?;
            let numbers: HashMap<u32, u32> = doc
                .note_order
                .iter()
                .enumerate()
                .map(|(i, id)| (*id, i as u32 + 1))
                .collect();
            let notes = doc::parse_footnotes_with_separator(
                &fx,
                &styles,
                &theme,
                &note_media,
                &note_links,
                &numbers,
            );
            doc.footnote_layout_unmodelled |= notes.unmodelled;
            doc.footnote_separators = notes.separators;
            doc.footnotes = notes.notes;
        }
    }
    // Endnotes flow after each section or at document end per `settings.xml` `endnotePr/pos`.
    if !doc.endnote_order.is_empty() {
        if let Some((part, ex)) = related_xml(
            &mut c,
            &mut revision_diagnostics,
            &rels,
            RelKind::Endnotes,
            legacy,
            "word/endnotes.xml",
        )? {
            let PartResources {
                media: note_media,
                links: note_links,
            } = part_resources(&mut c, &part, &mut media, &mut media_by_path)?;
            let (sep, cont, notes) = doc::parse_endnotes(
                &ex,
                &styles,
                &theme,
                &note_media,
                &note_links,
                &doc.endnote_marks,
            );
            doc.endnote_sep = sep;
            doc.endnote_cont_sep = cont;
            doc.endnote_cont_has_mark = ex.contains("<w:continuationSeparator");
            doc.endnotes = notes;
        }
    }

    // Resolve each section header/footer reference once into a part, then map slots to part indices.
    // `titlePg` and `evenAndOddHeaders` decide whether first and even apply; layout picks the slot.
    let mut part_of: HashMap<(bool, String), usize> = HashMap::new();
    for is_head in [true, false] {
        let refs: Vec<String> = doc
            .sections
            .iter()
            .flat_map(|s| {
                let r = if is_head {
                    &s.header_refs
                } else {
                    &s.footer_refs
                };
                r.iter().map(|(_, id)| id.clone()).collect::<Vec<_>>()
            })
            .collect();
        for rid in refs {
            let key = (is_head, rid);
            if part_of.contains_key(&key) {
                continue;
            }
            let kind = if is_head {
                RelKind::Header
            } else {
                RelKind::Footer
            };
            let Some(part) = rels.part(&key.1, kind) else {
                unsupported_objects += 1;
                continue;
            };
            let x = read_story_xml(&mut c, &mut revision_diagnostics, part)?
                .ok_or_else(|| format!("missing related {kind:?} part: {part}"))?;
            let PartResources {
                media: pmap,
                links: part_links,
            } = part_resources(&mut c, part, &mut media, &mut media_by_path)?;
            let mut d = Box::new(doc::parse_hf_part_with_links(
                &x,
                &styles,
                &theme,
                &pmap,
                &part_links,
            ));
            d.watermarks = doc::parse_text_watermarks(&x);
            d.shapes = doc::parse_header_shapes(&x, &styles, &theme, &pmap, &part_links);
            d.shapes.extend(doc::parse_vml_shapes(&x));
            unsupported_objects += d.unmodelled_inline_items;
            unsupported_objects += doc::unsupported_hf_vml_textboxes(&x);
            let idx = if is_head {
                doc.headers.len()
            } else {
                doc.footers.len()
            };
            if is_head {
                doc.headers.push(d);
            } else {
                doc.footers.push(d);
            }
            part_of.insert(key, idx);
        }
    }
    // A section without a reference of a particular story kind reuses that
    // kind from the preceding section (including a blank/absent prior story).
    // An explicit, unresolved reference is NOT treated as omission: its
    // missing-part diagnostic above remains visible and it must not silently
    // substitute unrelated previous content.
    let mut previous_header = [None; 3];
    let mut previous_footer = [None; 3];
    for sec in doc.sections.iter_mut() {
        let mut declared_header = [false; 3];
        let mut declared_footer = [false; 3];
        for (kind, rid) in sec.header_refs.iter() {
            let slot = match kind.as_str() {
                "first" => 1,
                "even" => 2,
                _ => 0,
            };
            declared_header[slot] = true;
            if let Some(&idx) = part_of.get(&(true, rid.clone())) {
                if sec.header_slot[slot].is_none() {
                    sec.header_slot[slot] = Some(idx);
                }
            }
        }
        for (kind, rid) in sec.footer_refs.iter() {
            let slot = match kind.as_str() {
                "first" => 1,
                "even" => 2,
                _ => 0,
            };
            declared_footer[slot] = true;
            if let Some(&idx) = part_of.get(&(false, rid.clone())) {
                if sec.footer_slot[slot].is_none() {
                    sec.footer_slot[slot] = Some(idx);
                }
            }
        }
        for slot in 0..3 {
            if !declared_header[slot] {
                sec.header_slot[slot] = previous_header[slot];
            }
            if !declared_footer[slot] {
                sec.footer_slot[slot] = previous_footer[slot];
            }
        }
        previous_header = sec.header_slot;
        previous_footer = sec.footer_slot;
    }
    doc.even_odd = even_odd;
    doc.compat_mode = compat_mode;
    // Word's PrintHiddenText is a user/application option, not a portable
    // settings.xml flag. CLI output follows default print (false).
    unsupported_objects += suppress_hidden_print_runs(&mut doc).0;

    Ok(Parsed {
        doc,
        styles,
        theme,
        media,
        unsupported_objects,
        revision_parts: revision_diagnostics.revision_parts(),
        dynamic_control_parts: revision_diagnostics.dynamic_control_parts(),
    })
}

#[derive(Debug, Default, Clone)]
pub struct ConvStats {
    pub pages: usize,
    pub lines: usize,
    pub glyphs: usize,
    pub tables: usize,
    pub skipped_tables: usize,
    pub images: usize,
    /// Native chart placements rendered (including explicitly partial charts).
    pub charts: usize,
    pub skipped_images: usize,
    /// Distinct source codepoints that none of the loaded fonts cover.
    pub uncovered_codepoints: usize,
    /// Known unsupported body objects (legacy drawings/OLE, altChunk, equations).
    pub unsupported_objects: usize,
    /// Number of parsed package parts with unmodelled tracked revision semantics.
    pub revision_parts: usize,
    /// Number of parsed package parts with unrefreshed bound or repeating controls.
    pub dynamic_control_parts: usize,
    /// Known text requiring bidi reordering or contextual OpenType shaping.
    /// This is separate from scalar glyph coverage and does not promise exhaustive detection.
    pub unsupported_complex_text: bool,
    /// Fonts actually loaded, default included.
    pub fonts: usize,
    pub pdf_bytes: usize,
    pub font_bytes: usize,
    pub font_load_ms: f64,
    pub font_scan_ms: f64,
    pub font_read_ms: f64,
    pub font_cover_ms: f64,
    pub subset_ms: f64,
    pub parse_ms: f64,
    pub layout_ms: f64,
    pub write_ms: f64,
}

impl ConvStats {
    /// A known incomplete conversion is not a full-fidelity success.
    /// False does not guarantee support for every OOXML construct.
    pub fn has_known_omissions(&self) -> bool {
        self.skipped_tables > 0
            || self.skipped_images > 0
            || self.uncovered_codepoints > 0
            || self.unsupported_objects > 0
            || self.revision_parts > 0
            || self.dynamic_control_parts > 0
            || self.unsupported_complex_text
    }
}

fn collect_fonts(doc: &Doc, defaults: &Format, out: &mut BTreeSet<String>) {
    for h in doc.headers.iter().chain(doc.footers.iter()) {
        for w in &h.watermarks {
            if let Some(n) = &w.font {
                out.insert(n.clone());
            }
        }
    }
    let mut take = |f: &Format| {
        if let Some(n) = &f.font_ea {
            out.insert(n.clone());
        }
        if let Some(n) = &f.font_ascii {
            out.insert(n.clone());
        }
    };
    take(defaults);
    for p in doc.paragraphs() {
        for r in &p.runs {
            take(&r.format);
        }
    }
    for t in doc.tables() {
        visit_table_paras(t, &mut |p| {
            for r in &p.runs {
                take(&r.format);
            }
        });
    }
    for s in &doc.shapes {
        visit_block_paras(&s.text, &mut |p| {
            for r in &p.runs {
                take(&r.format);
            }
        });
    }
    for h in doc.headers.iter().chain(doc.footers.iter()) {
        visit_block_paras(&h.blocks, &mut |p| {
            for r in &p.runs {
                take(&r.format);
            }
        });
        for s in &h.shapes {
            visit_block_paras(&s.text, &mut |p| {
                for r in &p.runs {
                    take(&r.format);
                }
            });
        }
    }
    for blocks in doc
        .footnotes
        .values()
        .chain(doc.footnote_separators.iter().flat_map(|s| s.stories()))
    {
        visit_block_paras(blocks, &mut |p| {
            for r in &p.runs {
                take(&r.format);
            }
        });
    }
    visit_block_paras(&doc.endnote_sep, &mut |p| {
        for r in &p.runs {
            take(&r.format);
        }
    });
    visit_block_paras(&doc.endnote_cont_sep, &mut |p| {
        for r in &p.runs {
            take(&r.format);
        }
    });
    for blocks in doc.endnotes.values() {
        visit_block_paras(blocks, &mut |p| {
            for r in &p.runs {
                take(&r.format);
            }
        });
    }
}

fn visit_table_paras(table: &Table, f: &mut dyn FnMut(&Paragraph)) {
    for row in &table.row_items {
        for cell in &row.cells {
            for block in cell.content() {
                match block {
                    CellContent::Para(p) => f(p),
                    CellContent::Table(t) => visit_table_paras(t, f),
                }
            }
        }
    }
}

fn visit_block_paras(blocks: &[Block], f: &mut dyn FnMut(&Paragraph)) {
    for b in blocks {
        match b {
            Block::Para(p) => f(p),
            Block::Table(t) => visit_table_paras(t, f),
            _ => {}
        }
    }
}

/// Conservative preflight for text requiring layout operations the scalar glyph
/// renderer does not implement. This is a diagnostic, not a bidi/shaping
/// algorithm or complete Unicode script classifier. In particular, ASCII,
/// ordinary CJK, numeric-only Arabic text and isolated script letters are not
/// automatically failures. Check the combined paragraph, including run boundaries.
fn requires_complex_text(chars: impl Iterator<Item = char>) -> bool {
    let mut visible = false;
    let mut rtl_count = 0u8;
    let (mut rtl_mark, mut control, mut deva, mut deva_mark, mut thai, mut thai_mark) =
        (false, false, false, false, false, false);
    for c in chars {
        if matches!(
            c as u32,
            0x061C | 0x200E..=0x200F | 0x202A..=0x202E | 0x2066..=0x2069
        ) {
            control = true;
        }
        if c.is_whitespace() || is_layout_mark(c) || c == '\u{061c}' {
            continue;
        }
        visible = true;
        let cp = c as u32;
        if c.is_alphabetic()
            && matches!(
                cp,
                0x0590..=0x06FF | 0x0750..=0x077F | 0x0870..=0x08FF
                    | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFC
            )
        {
            rtl_count = rtl_count.saturating_add(1);
        }
        rtl_mark |= matches!(
            cp,
            0x0591..=0x05BD | 0x05BF | 0x05C1..=0x05C2 | 0x05C4..=0x05C5 | 0x05C7
                | 0x0610..=0x061A | 0x064B..=0x065F | 0x0670 | 0x06D6..=0x06ED
        );
        deva |= matches!(cp, 0x0904..=0x0939 | 0x0958..=0x0961 | 0x0972..=0x097F);
        deva_mark |= matches!(
            cp,
            0x0900..=0x0903 | 0x093A..=0x094F | 0x0951..=0x0957 | 0x0962..=0x0963
        );
        thai |= matches!(cp, 0x0E01..=0x0E2E);
        thai_mark |= matches!(cp, 0x0E31 | 0x0E33..=0x0E3A | 0x0E47..=0x0E4E);
    }
    rtl_count > 1
        || (rtl_count > 0 && rtl_mark)
        || (visible && control)
        || (deva && deva_mark)
        || (thai && thai_mark)
}

// Initially only solid body frames have Word geometry evidence. Preserve text
// and make other stories/complex combinations visible to strict callers.
fn count_unsupported_paragraph_borders(doc: &Doc) -> usize {
    let mut n = 0;
    for p in doc.paragraphs() {
        if !p.borders.active() {
            continue;
        }
        let double = p
            .borders
            .edges
            .iter()
            .flatten()
            .find(|e| e.stroke.width > 0. && e.stroke.kind == BorderKind::Double);
        // Uniform double frames have independent Word geometry evidence.
        // Keep mixed compound/solid or dissimilar compound joints diagnosed.
        let mixed_double = double.is_some_and(|d| {
            p.borders
                .edges
                .iter()
                .flatten()
                .any(|e| e.stroke.width > 0. && e.stroke != d.stroke)
        });
        if mixed_double
            || p.borders.edges[5].is_some_and(|e| e.stroke.width > 0.)
            || p.borders.edges.iter().flatten().any(|e| {
                e.stroke.width > 0.
                    && !matches!(
                        e.stroke.kind,
                        BorderKind::Solid | BorderKind::Thick | BorderKind::Double
                    )
            })
            || p.keep_lines
            || p.keep_next
            || p.page_break_before
            || p.shade.as_ref().is_some_and(ParagraphShade::is_paint)
            || p.runs.iter().any(|r| r.note.is_some() || r.image.is_some())
        {
            n += 1;
        }
    }
    fn count_table_frames(t: &Table, top_level: bool) -> usize {
        let eligible = top_level && t.simple_cell_frames();
        let mut n = 0;
        for r in &t.row_items {
            for c in &r.cells {
                for block in c.content() {
                    match block {
                        CellContent::Para(p)
                            if p.borders.active()
                                && (!eligible
                                    || !t.cell_frame_row_supported(r, c)
                                    || p.cell_bottom_frame().is_none()) =>
                        {
                            n += 1
                        }
                        CellContent::Table(nested) => n += count_table_frames(nested, false),
                        _ => {}
                    }
                }
            }
        }
        n
    }
    for t in doc.tables() {
        n += count_table_frames(t, true);
    }
    let mut take = |p: &Paragraph| {
        if p.borders.active() {
            n += 1;
        }
    };
    for s in &doc.shapes {
        visit_block_paras(&s.text, &mut take);
    }
    for h in doc.headers.iter().chain(doc.footers.iter()) {
        visit_block_paras(&h.blocks, &mut take);
        for s in &h.shapes {
            visit_block_paras(&s.text, &mut take);
        }
    }
    for blocks in doc.footnotes.values() {
        visit_block_paras(blocks, &mut take);
    }
    visit_block_paras(&doc.endnote_sep, &mut take);
    visit_block_paras(&doc.endnote_cont_sep, &mut take);
    for blocks in doc.endnotes.values() {
        visit_block_paras(blocks, &mut take);
    }
    n
}
/// Count only resolved properties. A valid override must suppress a malformed
/// inherited pattern. Tables inside ordinary footnotes are not laid out yet.
fn count_block_shading(blocks: &[Block], footnote: bool) -> usize {
    fn count_table(t: &Table, footnote: bool) -> usize {
        let mut count = 0;
        for c in t.row_items.iter().flat_map(|r| &r.cells) {
            count += usize::from(c.unsupported_shade || footnote && c.paint().is_some());
            for block in c.content() {
                count += match block {
                    CellContent::Para(p) => usize::from(
                        p.shade == Some(ParagraphShade::Unsupported)
                            || footnote && p.shade.as_ref().is_some_and(ParagraphShade::is_paint),
                    ),
                    CellContent::Table(nested) => count_table(nested, footnote),
                };
            }
        }
        count
    }

    blocks
        .iter()
        .map(|b| match b {
            Block::Table(t) => count_table(t, footnote),
            Block::Para(p) => usize::from(
                p.shade == Some(ParagraphShade::Unsupported)
                    || footnote
                        && p.shade.as_ref().is_some_and(ParagraphShade::is_paint)
                        && (!matches!(p.align, Align::Left | Align::Justify)
                            || p.borders.active()
                            || p.keep_next
                            || p.keep_lines
                            || p.page_break_before
                            || p.runs.iter().any(|r| r.math.is_some() || r.image.is_some())),
            ),
            _ => 0,
        })
        .sum()
}

fn count_unsupported_block_shading(doc: &Doc, usage: &layout::StoryUsage) -> usize {
    let mut n = count_block_shading(&doc.blocks, false);
    for s in &doc.shapes {
        n += count_block_shading(&s.text, false);
    }
    for (h, used) in doc
        .headers
        .iter()
        .zip(&usage.headers)
        .chain(doc.footers.iter().zip(&usage.footers))
    {
        if !used {
            continue;
        }
        n += count_block_shading(&h.blocks, false);
        for s in &h.shapes {
            n += count_block_shading(&s.text, false);
        }
    }
    for blocks in doc.footnotes.values() {
        n += count_block_shading(blocks, true);
    }
    n += count_block_shading(&doc.endnote_sep, false);
    if usage.endnote_cont {
        n += count_block_shading(&doc.endnote_cont_sep, false);
    }
    for blocks in doc.endnotes.values() {
        n += count_block_shading(blocks, false);
    }
    n
}

fn has_background_area(r: &model::Run) -> bool {
    r.math.is_some()
        || r.image.is_some()
        || r.page_ref.is_some()
        || r.text
            .chars()
            .any(|c| matches!(c, '\t' | '\u{2}'..='\u{6}') || !is_layout_mark(c))
}

fn unsupported_run_background(r: &model::Run) -> bool {
    if matches!(r.format.highlight, Some(model::Highlight::Rgb(_))) {
        return false;
    }
    matches!(r.format.shade, Some(ParagraphShade::Unsupported))
}

fn count_unsupported_text_backgrounds(doc: &Doc, usage: &layout::StoryUsage) -> usize {
    use model::Highlight;
    let mut count = 0;
    let mut take = |p: &Paragraph| {
        for r in &p.runs {
            if matches!(r.format.highlight, Some(Highlight::Unsupported)) {
                count += 1;
            }
            if unsupported_run_background(r) && has_background_area(r) {
                count += 1;
            }
        }
    };
    for p in doc.paragraphs() {
        take(p);
    }
    for t in doc.tables() {
        visit_table_paras(t, &mut take);
    }
    for s in &doc.shapes {
        visit_block_paras(&s.text, &mut take);
    }
    for (h, used) in doc
        .headers
        .iter()
        .zip(&usage.headers)
        .chain(doc.footers.iter().zip(&usage.footers))
    {
        if !used {
            continue;
        }
        visit_block_paras(&h.blocks, &mut take);
        for s in &h.shapes {
            visit_block_paras(&s.text, &mut take);
        }
    }
    for blocks in doc.footnotes.values() {
        visit_block_paras(blocks, &mut take);
    }
    for (s, state) in doc
        .footnote_separators
        .iter()
        .zip(usage.footnote_separators)
    {
        if state.used {
            for blocks in s.stories() {
                visit_block_paras(blocks, &mut take);
            }
        }
    }
    visit_block_paras(&doc.endnote_sep, &mut take);
    if usage.endnote_cont {
        visit_block_paras(&doc.endnote_cont_sep, &mut take);
    }
    for blocks in doc.endnotes.values() {
        visit_block_paras(blocks, &mut take);
    }
    count + usize::from(usage.partial_soft_hyphen)
}

/// Remove hidden runs before coverage/font selection/layout. Preserve paragraphs
/// themselves: a hidden paragraph mark can merge the adjacent paragraphs in Word.
/// Until that geometry is supported, report partial rather than altering anchors.
/// Returns (unmodelled cases, whether a hidden run/mark was present).
fn suppress_hidden_print_runs(doc: &mut model::Doc) -> (usize, bool) {
    fn paragraph(p: &mut model::Paragraph, partial: &mut usize, hidden: &mut bool) {
        if p.mark.hidden == Some(true) {
            *partial += 1;
            *hidden = true;
        }
        p.runs.retain(|r| {
            if r.format.hidden != Some(true) {
                return true;
            }
            *hidden = true;
            // Hidden fields/notes and native drawing anchors can affect other
            // content beyond this run. Don't claim full pagination for those.
            if r.image.is_some() || r.math.is_some() || r.note.is_some() || r.page_ref.is_some() {
                *partial += 1;
            }
            false
        });
    }
    fn table(t: &mut model::Table, partial: &mut usize, hidden: &mut bool) {
        for row in &mut t.row_items {
            for cell in &mut row.cells {
                for p in &mut cell.paras {
                    paragraph(p, partial, hidden);
                }
                for n in &mut cell.nested_tables {
                    table(&mut n.table, partial, hidden);
                }
            }
        }
    }
    fn blocks(xs: &mut [model::Block], partial: &mut usize, hidden: &mut bool) {
        for b in xs {
            match b {
                model::Block::Para(p) | model::Block::PageBreakLine(p) => {
                    paragraph(p, partial, hidden);
                }
                model::Block::Table(t) => table(t, partial, hidden),
                _ => {}
            }
        }
    }
    let mut p = 0;
    let mut h = false;
    blocks(&mut doc.blocks, &mut p, &mut h);
    for shape in &mut doc.shapes {
        blocks(&mut shape.text, &mut p, &mut h);
    }
    for xs in doc.footnotes.values_mut().chain(doc.endnotes.values_mut()) {
        blocks(xs, &mut p, &mut h);
    }
    for s in &mut doc.footnote_separators {
        // Defer diagnostics to final pagination. A continuation may never be used.
        let mut partial = 0;
        let mut hidden = false;
        blocks(&mut s.blocks, &mut partial, &mut hidden);
        s.partial |= hidden && !s.shapes.is_empty();
        for shape in &mut s.shapes {
            blocks(&mut shape.text, &mut partial, &mut hidden);
        }
        s.partial |= partial > 0;
    }
    blocks(&mut doc.endnote_sep, &mut p, &mut h);
    blocks(&mut doc.endnote_cont_sep, &mut p, &mut h);
    // Shapes and forced breaks may already be detached from their source run.
    // Until the source anchor is carried through, report mixed cases as partial.
    if h && (!doc.shapes.is_empty()
        || doc.blocks.iter().any(|b| {
            matches!(
                b,
                model::Block::Image(_)
                    | model::Block::PageBreak
                    | model::Block::ColumnBreak
                    | model::Block::PageBreakLine(_)
            )
        }))
    {
        p += 1;
    }
    for sub in doc.headers.iter_mut().chain(doc.footers.iter_mut()) {
        let (n, found) = suppress_hidden_print_runs(sub);
        p += n;
        h |= found;
    }
    (p, h)
}

fn collect_chars(
    doc: &Doc,
    out: &mut BTreeSet<char>,
    symbols: &mut BTreeSet<(String, char, char)>,
    separators: [bool; 2],
) -> bool {
    let mut complex = false;
    for h in doc.headers.iter().chain(doc.footers.iter()) {
        for w in &h.watermarks {
            complex |= requires_complex_text(w.text.chars());
            out.extend(w.text.chars().filter(|c| !is_layout_mark(*c)));
        }
    }
    let mut take = |p: &Paragraph| {
        complex |= requires_complex_text(p.runs.iter().flat_map(|r| r.text.chars()));
        for r in &p.runs {
            if let Some((semantic, code)) = r.format.legacy_symbol {
                if let Some(name) = &r.format.font_ascii {
                    symbols.insert((name.clone(), semantic, code));
                    out.extend(
                        r.text
                            .chars()
                            .filter(|c| *c != semantic && !is_layout_mark(*c)),
                    );
                    continue;
                }
            }
            out.extend(r.text.chars().filter(|c| !is_layout_mark(*c)));
        }
    };
    for p in doc.paragraphs() {
        take(p);
    }
    for t in doc.tables() {
        visit_table_paras(t, &mut take);
    }
    for s in &doc.shapes {
        visit_block_paras(&s.text, &mut take);
    }
    for h in doc.headers.iter().chain(doc.footers.iter()) {
        visit_block_paras(&h.blocks, &mut take);
        for s in &h.shapes {
            visit_block_paras(&s.text, &mut take);
        }
    }
    for blocks in doc.footnotes.values() {
        visit_block_paras(blocks, &mut take);
    }
    for (s, include) in doc.footnote_separators.iter().zip(separators) {
        if include {
            for blocks in s.stories() {
                visit_block_paras(blocks, &mut take);
            }
        }
    }
    visit_block_paras(&doc.endnote_sep, &mut take);
    visit_block_paras(&doc.endnote_cont_sep, &mut take);
    for blocks in doc.endnotes.values() {
        visit_block_paras(blocks, &mut take);
    }
    complex
}

/// Control and format characters take no glyph; asking a font for them only costs a lookup.
fn is_layout_mark(c: char) -> bool {
    matches!(c,
        '\u{ad}' | '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2069}' | '\u{FEFF}')
        || c.is_control()
}

pub fn convert(
    input: &Path,
    output: &Path,
    font_path: &Path,
    default_pt: f32,
    single_font: bool,
) -> Result<ConvStats, String> {
    convert_with_tab_stop(
        input,
        output,
        font_path,
        default_pt,
        single_font,
        DEFAULT_TAB_PT,
    )
}

/// Override the fallback interval for documents with no defined default tab stop.
/// For example, use 21 points to match a Word installation configured for 420 twips.
/// The same interval applies to the body, tables, notes and header/footer stories.
pub fn convert_with_tab_stop(
    input: &Path,
    output: &Path,
    font_path: &Path,
    default_pt: f32,
    single_font: bool,
    fallback_tab_pt: f32,
) -> Result<ConvStats, String> {
    if !fallback_tab_pt.is_finite() || !(0.05..=1584.0).contains(&fallback_tab_pt) {
        return Err("default tab interval must be between 0.05 and 1584 points".into());
    }
    let mut st = ConvStats::default();

    let t0 = std::time::Instant::now();
    let parsed = parse_with_tab_stop(input, fallback_tab_pt)?;
    st.unsupported_objects =
        parsed.unsupported_objects + count_unsupported_paragraph_borders(&parsed.doc);
    st.revision_parts = parsed.revision_parts;
    st.dynamic_control_parts = parsed.dynamic_control_parts;
    st.parse_ms = t0.elapsed().as_secs_f64() * 1000.0;

    let mut names = BTreeSet::new();
    let mut chars = BTreeSet::new();
    let mut symbols = BTreeSet::new();
    st.unsupported_complex_text = collect_chars(&parsed.doc, &mut chars, &mut symbols, [true; 2]);
    let charts: HashMap<usize, chart::Chart> = parsed
        .media
        .iter()
        .enumerate()
        .filter_map(|(id, m)| {
            if m.kind != image::Kind::Chart {
                return None;
            }
            let c = chart::parse(
                std::str::from_utf8(&m.bytes).ok()?,
                &parsed.theme,
                &parsed.styles.defaults,
            )?;
            if !single_font {
                c.collect(&mut names, &mut chars);
            } else {
                c.collect(&mut BTreeSet::new(), &mut chars);
            }
            Some((id, c))
        })
        .collect();
    if !single_font {
        collect_fonts(&parsed.doc, &parsed.styles.defaults, &mut names);
        // Han text under faces that cannot draw it lands on the platform Han face, so load one
        // unless the document itself names a Han family.
        if chars.iter().any(|&c| crate::layout::is_cjk(c)) {
            if !names.iter().any(|n| is_han_family(n)) {
                names.insert("宋体".to_string());
            }
            // Preferred platform face for Han glyphs missing from a named CJK font.
            names.insert("Microsoft YaHei".to_string());
        }
    }
    let tf = std::time::Instant::now();
    let mut set = font::FontSet::new(font_path)
        .ok_or_else(|| format!("cannot load font: {}", font_path.display()))?;
    st.font_scan_ms = tf.elapsed().as_secs_f64() * 1000.0;
    let list: Vec<String> = names.iter().cloned().collect();
    let tr = std::time::Instant::now();
    set.prefetch(&list);
    st.font_read_ms = tr.elapsed().as_secs_f64() * 1000.0;

    let mut map = std::collections::HashMap::new();
    for n in &names {
        let slot = set.resolve(n);
        map.insert(n.clone(), slot);
    }
    // Count unmapped legacy codes separately: another unrelated symbol font
    // having the same private code does not constitute coverage.
    let resolve_symbols = |set: &font::FontSet,
                           symbols: BTreeSet<(String, char, char)>,
                           chars: &mut BTreeSet<char>| {
        let mut missing = 0;
        for (name, semantic, code) in symbols {
            let native = map
                .get(&name)
                .and_then(|&slot| set.face(slot))
                .and_then(|face| font::symbol_cmap_gid(&face, code))
                .is_some();
            if !native {
                if semantic == code {
                    missing += 1;
                } else {
                    chars.insert(semantic);
                }
            }
        }
        missing
    };
    let mut missing_legacy = resolve_symbols(&set, symbols, &mut chars);
    let tc = std::time::Instant::now();
    if !single_font {
        set.cover(&mut chars);
    }
    st.font_cover_ms = tc.elapsed().as_secs_f64() * 1000.0;
    if !single_font {
        set.prefetch_variants(&list);
        set.finish_font_setup();
    }
    if !chars.is_empty() {
        let faces = set.faces();
        chars.retain(|&ch| !faces.iter().flatten().any(|f| f.glyph_index(ch).is_some()));
    }
    st.fonts = set.len();
    st.font_load_ms = tf.elapsed().as_secs_f64() * 1000.0;

    let t1 = std::time::Instant::now();
    // Bodies can carry `PAGEREF` fields, whose page number follows from the finished layout:
    // lay out once to learn where bookmarks land, then repeat with the numbers in place.
    let empty = std::collections::HashMap::new();
    let (first, first_stats, first_usage) = layout::layout_with_body_fields(
        &parsed.doc,
        &set,
        &map,
        default_pt,
        &empty,
        &HashMap::new(),
    );
    let page_refs_for = |l: &layout::Layout| -> HashMap<Box<str>, layout::PageRef> {
        l.anchors
            .iter()
            .filter_map(|(n, p)| {
                l.pages.get(*p as usize).map(|pg| {
                    let fmt = parsed
                        .doc
                        .sections
                        .get(pg.sec)
                        .map(|s| s.pg_num_fmt)
                        .unwrap_or_default();
                    (
                        n.clone(),
                        layout::PageRef {
                            page_num: pg.page_num,
                            fmt,
                        },
                    )
                })
            })
            .collect()
    };
    let pages_of = page_refs_for(&first);
    let body_fields: Vec<_> = if parsed.doc.body_page_field_count == 0 {
        Vec::new()
    } else {
        parsed
            .doc
            .blocks
            .iter()
            .filter_map(|b| match b {
                model::Block::Para(p) | model::Block::PageBreakLine(p) => Some(p),
                _ => None,
            })
            .flat_map(|p| p.runs.iter().filter_map(|r| r.body_page_field))
            .collect()
    };
    // Keep a bounded, verifiably stable iteration. Only ordinary body stories
    // and distinct next-page sections are initially supported.
    let eligible = !body_fields.is_empty()
        && body_fields.len() <= 4096
        && parsed
            .doc
            .sections
            .iter()
            .all(|s| s.break_type == model::SectBreak::NextPage && s.columns.count <= 1)
        && parsed.doc.shapes.is_empty()
        && parsed.doc.footnotes.is_empty()
        && parsed.doc.endnotes.is_empty()
        && parsed
            .doc
            .blocks
            .iter()
            .all(|b| !matches!(b, model::Block::Table(_) | model::Block::Image(_)));
    let mut stabilized = None;
    if eligible {
        // Every glyph of a field must actually belong to one physical page
        // in the final pass. The first pass may have long stale cached text;
        // use its first glyph page as the initial estimate, then reflow.
        let values_for = |l: &layout::Layout| -> Option<(HashMap<u32, String>, bool)> {
            let mut placed: HashMap<u32, (usize, bool, String)> = HashMap::new();
            let mut sections: HashMap<usize, usize> = HashMap::new();
            for (pi, pg) in l.pages.iter().enumerate() {
                *sections.entry(pg.sec).or_insert(0) += 1;
                for g in pg.all_lines().flat_map(|line| &line.glyphs) {
                    if g.body_field_id == 0 {
                        continue;
                    }
                    let e = placed
                        .entry(g.body_field_id)
                        .or_insert((pi, true, String::new()));
                    e.1 &= e.0 == pi;
                    e.2.push(g.ch);
                }
            }
            let mut values = HashMap::new();
            let mut exact = true;
            use model::{BodyPageFieldKind as K, PageNumFmt};
            for f in &body_fields {
                let (pi, unique, rendered) = placed.get(&f.id)?;
                let pg = l.pages.get(*pi)?;
                let (n, fmt) = match f.kind {
                    K::Page => (
                        pg.page_num,
                        parsed
                            .doc
                            .sections
                            .get(pg.sec)
                            .map(|s| s.pg_num_fmt)
                            .unwrap_or_default(),
                    ),
                    K::NumPages => (i32::try_from(l.pages.len()).ok()?, PageNumFmt::Decimal),
                    K::SectionPages => (
                        i32::try_from(*sections.get(&pg.sec)?).ok()?,
                        PageNumFmt::Decimal,
                    ),
                };
                let value = numbering::format_num(n, f.fmt.unwrap_or(fmt).format_name());
                if value.is_empty() {
                    return None;
                }
                exact &= *unique && rendered == &value;
                values.insert(f.id, value);
            }
            Some((values, exact))
        };
        if let Some((mut values, _)) = values_for(&first) {
            let mut refs = pages_of.clone();
            let mut seen = vec![(refs.clone(), values.clone())];
            for _ in 0..5 {
                let (candidate, cs, usage) = layout::layout_with_body_fields(
                    &parsed.doc,
                    &set,
                    &map,
                    default_pt,
                    &refs,
                    &values,
                );
                let next_refs = page_refs_for(&candidate);
                let Some((next_values, exact)) = values_for(&candidate) else {
                    break;
                };
                if exact && next_values == values && next_refs == refs {
                    stabilized = Some((candidate, cs, usage));
                    break;
                }
                if seen
                    .iter()
                    .any(|(r, v)| *r == next_refs && *v == next_values)
                {
                    break;
                }
                refs = next_refs;
                values = next_values;
                seen.push((refs.clone(), values.clone()));
            }
        }
    }
    let (mut layout, lstat, usage) = if let Some(stable) = stabilized {
        stable
    } else {
        if !body_fields.is_empty() {
            // No stable, proven dynamic result: preserve authored cached
            // fields and diagnose partial, rather than publish guessed values.
            st.unsupported_objects += body_fields.len();
        }
        if pages_of.is_empty() {
            (first, first_stats, first_usage)
        } else {
            layout::layout_with_body_fields(
                &parsed.doc,
                &set,
                &map,
                default_pt,
                &pages_of,
                &HashMap::new(),
            )
        }
    };
    st.layout_ms = t1.elapsed().as_secs_f64() * 1000.0;
    // All candidate stories need fonts before the first layout. Recheck a
    // potential coverage diagnostic only if one of those stories was unused.
    let printed = usage.footnote_separators.map(|s| s.used);
    if (st.unsupported_complex_text || !chars.is_empty() || missing_legacy > 0)
        && parsed
            .doc
            .footnote_separators
            .iter()
            .zip(printed)
            .any(|(s, used)| !used && !s.blocks.is_empty())
    {
        let mut visible = BTreeSet::new();
        let mut symbols = BTreeSet::new();
        st.unsupported_complex_text =
            collect_chars(&parsed.doc, &mut visible, &mut symbols, printed);
        missing_legacy = resolve_symbols(&set, symbols, &mut visible);
        if !chars.is_empty() {
            for chart in charts.values() {
                chart.collect(&mut BTreeSet::new(), &mut visible);
            }
            chars.retain(|ch| visible.contains(ch));
        }
    }
    st.uncovered_codepoints = chars.len() + missing_legacy;
    st.unsupported_objects += count_unsupported_text_backgrounds(&parsed.doc, &usage);
    st.unsupported_objects += count_unsupported_block_shading(&parsed.doc, &usage);
    for (s, state) in parsed
        .doc
        .footnote_separators
        .iter()
        .zip(usage.footnote_separators)
    {
        if state.used {
            st.unsupported_objects += usize::from(s.partial || state.partial);
            for blocks in s.stories() {
                st.unsupported_objects += count_block_shading(blocks, false);
            }
        }
    }
    st.pages = lstat.pages;
    st.lines = lstat.lines;
    st.glyphs = lstat.glyphs;
    st.tables = lstat.tables;
    st.skipped_tables = lstat.skipped_tables;
    st.images = lstat.images;
    st.skipped_images = lstat.skipped_images;
    st.unsupported_objects += lstat.partial_shapes + lstat.partial_columns + lstat.partial_tabs;
    st.unsupported_objects += layout
        .pages
        .iter()
        .flat_map(|p| p.all_lines())
        .filter(|l| {
            l.box_offsets.is_none()
                && l.glyphs
                    .iter()
                    .any(|g| g.highlight.is_some() || g.pattern.is_some())
        })
        .count();
    st.unsupported_objects += layout
        .pages
        .iter()
        .flat_map(|p| p.all_lines())
        .flat_map(|l| l.glyphs.iter())
        .filter(|g| g.dec & layout::MATH_SCALED != 0)
        .count();
    let chart_stats = layout::paint_charts(&mut layout, &parsed.media, &charts, &set, &map);
    st.charts = chart_stats.count;
    st.skipped_images += chart_stats.skipped;
    st.unsupported_objects += chart_stats.partial;
    st.images = st
        .images
        .saturating_sub(chart_stats.count + chart_stats.skipped);
    st.lines += chart_stats.lines;
    st.glyphs += chart_stats.glyphs;
    // Native chart labels, generated field/numbering text and rotated labels
    // may not occur in the original story traversal. Inspect painted text,
    // including shape layers and watermarks, after chart placement.
    st.unsupported_complex_text |= layout.pages.iter().any(|p| {
        p.all_lines()
            .any(|l| requires_complex_text(l.glyphs.iter().map(|g| g.ch)))
            || p.marks
                .iter()
                .any(|m| requires_complex_text(m.glyphs.iter().map(|g| g.ch)))
    });
    // Known unsupported border patterns must not be reported as a complete
    // conversion merely because their text and fallback strokes survived.
    st.unsupported_objects += layout.pages.iter().map(|page| {
        page.rects.iter().filter(|r| r.border_paint.is_some_and(|(s,_)| s.is_unsupported_for_length(r.w.hypot(r.h)))).count()
        + page.all_graphics().filter(|g|matches!(g,layout::PageGraphic::TableEdge { stroke,x1,y1,x2,y2,.. } if stroke.is_unsupported_for_length((x2-x1).hypot(y2-y1)))).count()
    }).sum::<usize>();

    let t2 = std::time::Instant::now();
    let mut used: Vec<BTreeSet<u16>> = vec![BTreeSet::new(); set.len()];
    for page in &layout.pages {
        for line in page.all_lines() {
            for g in layout::without_tabs(&line.glyphs) {
                if g.dec & (layout::MATH_RULE | layout::MATH_EXTENT) != 0 {
                    continue;
                }
                if let Some(u) = used.get_mut(g.slot as usize) {
                    u.insert(g.gid);
                }
            }
        }
        for mark in &page.marks {
            for g in &mark.glyphs {
                if g.dec & (layout::MATH_RULE | layout::MATH_EXTENT) != 0 {
                    continue;
                }
                if let Some(u) = used.get_mut(g.slot as usize) {
                    u.insert(g.gid);
                }
            }
        }
    }
    let mut subsets: Vec<pdf::Subset> = Vec::with_capacity(set.len());
    for (k, gids) in used.iter().enumerate() {
        let out = match set.face(k) {
            Some(face) => match subset::subset(&face, face.units_per_em(), gids) {
                Ok(out) => out,
                Err(_) if gids.is_empty() => (Vec::new(), BTreeMap::new()),
                Err(err) => {
                    let name = face
                        .names()
                        .into_iter()
                        .find(|n| {
                            n.name_id == ttf_parser::name_id::POST_SCRIPT_NAME && n.is_unicode()
                        })
                        .and_then(|n| n.to_string())
                        .unwrap_or_else(|| format!("slot {}", k));
                    return Err(format!("font embedding rejected for {name}: {err}"));
                }
            },
            None => (Vec::new(), BTreeMap::new()),
        };
        st.font_bytes += out.0.len();
        subsets.push(out);
    }
    st.subset_ms = t2.elapsed().as_secs_f64() * 1000.0;

    let t3 = std::time::Instant::now();
    let (pdf_bytes, decode_skipped) =
        pdf::write_pdf_report(&layout, &set, &subsets, &parsed.media, output)
            .map_err(|e| e.to_string())?;
    st.pdf_bytes = pdf_bytes;
    st.skipped_images += decode_skipped;
    st.images = st.images.saturating_sub(decode_skipped);
    st.write_ms = t3.elapsed().as_secs_f64() * 1000.0;

    Ok(st)
}

#[derive(Debug, Default, Clone)]
pub struct Stats {
    pub paragraphs: usize,
    pub table_paragraphs: usize,
    pub empty_paragraphs: usize,
    pub tables: usize,
    pub rows: usize,
    pub cells: usize,
    pub runs: usize,
    pub chars: usize,
    pub fonts: BTreeSet<String>,
    pub sizes: BTreeSet<u16>,
    pub colors: BTreeSet<u32>,
    pub styles_used: BTreeSet<String>,
}

impl Stats {
    pub fn of(doc: &Doc) -> Stats {
        let mut s = Stats::default();
        for p in doc.paragraphs() {
            s.paragraphs += 1;
            if p.in_table {
                s.table_paragraphs += 1;
            }
            if p.text_len() == 0 {
                s.empty_paragraphs += 1;
            }
            s.chars += p.text_len();
            if let Some(id) = &p.style_id {
                s.styles_used.insert(id.clone());
            }
            for r in &p.runs {
                s.runs += 1;
                if let Some(f) = &r.format.font_ea {
                    s.fonts.insert(f.clone());
                }
                if let Some(f) = &r.format.font_ascii {
                    s.fonts.insert(f.clone());
                }
                if let Some(sz) = r.format.size_hp {
                    s.sizes.insert(sz);
                }
                if let Some(c) = r.format.color {
                    s.colors.insert(c);
                }
            }
        }
        let mut tables: Vec<_> = doc.tables().collect();
        while let Some(t) = tables.pop() {
            s.tables += 1;
            s.rows += t.rows;
            s.cells += t.cells;
            for row in &t.row_items {
                for cell in &row.cells {
                    tables.extend(cell.nested_tables.iter().map(|n| n.table.as_ref()));
                }
            }
        }
        s
    }

    pub fn merge(&mut self, o: &Stats) {
        self.paragraphs += o.paragraphs;
        self.table_paragraphs += o.table_paragraphs;
        self.empty_paragraphs += o.empty_paragraphs;
        self.tables += o.tables;
        self.rows += o.rows;
        self.cells += o.cells;
        self.runs += o.runs;
        self.chars += o.chars;
        self.fonts.extend(o.fonts.iter().cloned());
        self.sizes.extend(o.sizes.iter().copied());
        self.colors.extend(o.colors.iter().copied());
        self.styles_used.extend(o.styles_used.iter().cloned());
    }
}

#[cfg(test)]
mod tests {
    use super::{collect_chars, collect_fonts};
    use crate::doc::{parse_document_full, parse_endnotes};
    use crate::model::Format;
    use crate::styles::parse_styles;
    use crate::theme::Theme;
    use std::collections::{BTreeSet, HashMap};

    #[test]
    fn complex_text_preflight_distinguishes_context_from_glyph_coverage() {
        use super::requires_complex_text;
        for s in [
            "Start: العربية 123 (ABC) نهاية.",
            "السلام عليكم ورحمة الله وبركاته.",
            "Start: שלום עולם 123 (ABC) סוף.",
            "אני לומד עברית עכשיו.",
            "कर्म क्षेत्र प्रार्थना शक्ति क्षत्रिय त्रिशूल ज्ञानी",
            "कि की कु क्र कृ स्त्री श्रम हिन्दी 123",
            "ภาษาไทยเขียนติดกันโดยไม่มีช่องว่างระหว่างคำและต้องตัดคำอย่างถูกต้อง",
            "ข้อความภาษาไทยทดสอบการแบ่งบรรทัดและตำแหน่งเครื่องหมายกำกับเสียง",
            "abc \u{202e}123\u{202c}",
        ] {
            assert!(requires_complex_text(s.chars()), "{s}");
        }
        for s in [
            "",
            "Plain English 123 (ABC).",
            "汉字、日本語、한글 123",
            "Café español",
            "١٢٣",
            "ค",
            "א",
            "A א",
            "क",
            "\u{202e}",
        ] {
            assert!(!requires_complex_text(s.chars()), "{s}");
        }
        // The paragraph scanner retains shaping context across style/run boundaries.
        assert!(requires_complex_text("क".chars().chain("ि".chars())));
    }

    #[test]
    fn endnote_parts_contribute_fonts_and_characters() {
        let theme = Theme::default();
        let styles = parse_styles(
            r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"/>"#,
            &theme,
        );
        let doc_xml = r#"<?xml version="1.0"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:endnoteReference w:id="5"/></w:r></w:p><w:sectPr><w:pgSz w:w="11906" w:h="16838"/></w:sectPr></w:body></w:document>"#;
        let mut doc = parse_document_full(
            doc_xml,
            &styles,
            &theme,
            &HashMap::new(),
            &HashMap::new(),
            None,
        );
        assert!(doc.endnote_marks.contains_key(&5));
        let en_xml = r#"<w:endnotes xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
<w:endnote w:type="separator" w:id="-1"><w:p><w:r><w:rPr><w:rFonts w:ascii="EndSepLatin"/></w:rPr><w:t>sepmark</w:t></w:r></w:p></w:endnote>
<w:endnote w:type="continuationSeparator" w:id="0"><w:p><w:r><w:rPr><w:rFonts w:ascii="EndContLatin"/></w:rPr><w:t>contmark</w:t></w:r></w:p></w:endnote>
<w:endnote w:id="5"><w:p><w:r><w:rPr><w:rFonts w:ascii="EndMarkLatin" w:hAnsi="EndMarkLatin"/><w:sz w:val="20"/><w:vertAlign w:val="superscript"/></w:rPr><w:endnoteRef/></w:r><w:r><w:rPr><w:rFonts w:ascii="EndBodyLatin" w:eastAsia="EndHanEA"/></w:rPr><w:t xml:space="preserve"> Zebra尾注 אב</w:t></w:r></w:p></w:endnote>
</w:endnotes>"#;
        let (sep, cont, notes) = parse_endnotes(
            en_xml,
            &styles,
            &theme,
            &HashMap::new(),
            &HashMap::new(),
            &doc.endnote_marks,
        );
        doc.endnote_sep = sep;
        doc.endnote_cont_sep = cont;
        doc.endnotes = notes;

        let mut names = BTreeSet::new();
        collect_fonts(&doc, &Format::default(), &mut names);
        for expected in [
            "EndSepLatin",
            "EndContLatin",
            "EndMarkLatin",
            "EndBodyLatin",
            "EndHanEA",
        ] {
            assert!(
                names.contains(expected),
                "missing font {expected}: {names:?}"
            );
        }
        let mut chars = BTreeSet::new();
        assert!(
            collect_chars(&doc, &mut chars, &mut BTreeSet::new(), [true; 2]),
            "RTL text in an endnote must also be diagnosed"
        );
        for c in ['尾', '注', 'א', 'ב', 'Z', 's', 'm'] {
            assert!(chars.contains(&c), "missing character {c}");
        }
    }
    #[test]
    fn resolved_media_cache_retains_negative_aliases_without_type_confusion() {
        use super::{container::Container, image::Kind, load_charts, load_media, MediaCache};
        use std::io::Write;
        let src = std::env::temp_dir().join(format!("ream-media-cache-{}.zip", std::process::id()));
        let mut z = zip::ZipWriter::new(std::fs::File::create(&src).unwrap());
        for (name, data) in [
            (
                "word/media/bad.svg",
                br#"<svg><text>unsupported</text></svg>"#.as_slice(),
            ),
            (
                "word/media/good.svg",
                br#"<svg xmlns="http://www.w3.org/2000/svg"><rect width="10" height="10"/></svg>"#
                    .as_slice(),
            ),
        ] {
            z.start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            z.write_all(data).unwrap();
        }
        z.finish().unwrap();
        let mut c = Container::open(&src).unwrap();
        let mut cache = MediaCache::default();
        let mut media = Vec::new();
        let pair = |id: &str, p: &str| (id.to_owned(), p.to_owned());
        let map = load_media(
            &mut c,
            vec![
                pair("bad1", "word/media/bad.svg"),
                pair("good1", "word/media/good.svg"),
                pair("bad2", "word/media/bad.svg"),
                pair("missing", "word/media/missing.svg"),
            ],
            &mut media,
            &mut cache,
        )
        .unwrap();
        assert_eq!(map.len(), 1);
        assert_eq!(map.get("good1"), Some(&0));
        assert_eq!(media.len(), 1);
        assert_eq!(cache.images.get("word/media/bad.svg"), Some(&None));
        assert_eq!(cache.images.get("word/media/missing.svg"), Some(&None));
        let second = load_media(
            &mut c,
            vec![
                pair("bad3", "word/media/bad.svg"),
                pair("good2", "word/media/good.svg"),
            ],
            &mut media,
            &mut cache,
        )
        .unwrap();
        assert_eq!(second.len(), 1);
        assert_eq!(second.get("good2"), Some(&0));
        assert_eq!(media.len(), 1);
        // A relationship of another kind cannot reuse or suppress an image via
        // an identically spelled package path. Charts will be validated later.
        let mut charts = HashMap::new();
        load_charts(
            &mut c,
            vec![pair("chart1", "word/media/bad.svg")],
            &mut media,
            &mut cache,
            &mut charts,
        )
        .unwrap();
        assert_eq!(charts.get("chart1"), Some(&1));
        assert_eq!(media[1].kind, Kind::Chart);
        assert_eq!(cache.images.get("word/media/bad.svg"), Some(&None));
        drop(c);
        std::fs::remove_file(src).unwrap();
    }
    #[test]
    fn media_cache_does_not_turn_real_read_or_limit_errors_into_misses() {
        use super::{container::Container, load_media, MediaCache};
        use std::io::Write;
        for oversized in [false, true] {
            let path = std::env::temp_dir().join(format!(
                "ream-media-read-error-{}-{oversized}.zip",
                std::process::id()
            ));
            let mut z = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
            z.start_file("word/media/a.svg", zip::write::SimpleFileOptions::default())
                .unwrap();
            z.write_all(b"<svg><rect width='10' height='10'/></svg>")
                .unwrap();
            z.finish().unwrap();
            let mut bytes = std::fs::read(&path).unwrap();
            let central = bytes.windows(4).position(|a| a == b"PK\x01\x02").unwrap();
            if oversized {
                // Forge only the central directory uncompressed length; the
                // bounded read rejects at metadata inspection, with no giant allocation.
                bytes[central + 24..central + 28]
                    .copy_from_slice(&(128u32 * 1024 * 1024 + 1).to_le_bytes());
            } else {
                // Corrupt the checksums consistently in both headers so the
                // checked ZIP data read reports an actual CRC/IO error.
                let wrong =
                    u32::from_le_bytes(bytes[central + 16..central + 20].try_into().unwrap()) ^ 1;
                bytes[central + 16..central + 20].copy_from_slice(&wrong.to_le_bytes());
                let local = bytes.windows(4).position(|a| a == b"PK\x03\x04").unwrap();
                bytes[local + 14..local + 18].copy_from_slice(&wrong.to_le_bytes());
            }
            std::fs::write(&path, bytes).unwrap();
            let mut c = Container::open(&path).unwrap();
            let mut cache = MediaCache::default();
            let mut media = Vec::new();
            let result = load_media(
                &mut c,
                vec![("rId".to_owned(), "word/media/a.svg".to_owned())],
                &mut media,
                &mut cache,
            );
            assert!(result.is_err(), "oversized={oversized}");
            assert!(!cache.images.contains_key("word/media/a.svg"));
            assert!(media.is_empty());
            drop(c);
            std::fs::remove_file(path).unwrap();
        }
    }
}
