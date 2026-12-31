use super::*;
use crate::math::{ArrayAlign, Expr, MathStyle, MatrixGap};
pub(crate) const MATH_RULE: u8 = 16;
// Rule markers have no glyph ID. A tagged segment uses the ordinary advance
// for dx and pos_rise for dy; unlike a text glyph, dy is translation-invariant.
pub(crate) const MATH_SEGMENT_GID: u16 = 1;
pub(crate) const MATH_GLYPH: u8 = 32;
pub(crate) const MATH_EXTENT: u8 = 64;
pub(crate) const MATH_SCALED: u8 = 128;

// All coordinates are relative to the mathematical baseline; rows retain their
// own baselines rather than being converted to a single string or bitmap.
pub(super) struct MathBox {
    pub w: f32,
    pub up: f32,
    pub down: f32,
    pub glyphs: Vec<Glyph>,
    partial: bool,
}
impl MathBox {
    fn empty() -> Self {
        Self {
            w: 0.,
            up: 0.,
            down: 0.,
            glyphs: Vec::new(),
            partial: false,
        }
    }
    fn place(&mut self, mut b: Self, x: f32, y: f32) {
        self.partial |= b.partial;
        self.w = self.w.max(x + b.w);
        self.up = self.up.max(y + b.up);
        self.down = self.down.max(b.down - y);
        for g in &mut b.glyphs {
            g.x += x;
            g.rise += y;
            if !(g.dec & MATH_RULE != 0 && g.gid == MATH_SEGMENT_GID) {
                g.pos_rise = g.rise;
            }
        }
        self.glyphs.append(&mut b.glyphs);
    }
    fn append(&mut self, b: Self) {
        let x = self.w;
        self.place(b, x, 0.);
    }
    fn rule(&mut self, x: f32, y: f32, w: f32, lw: f32, color: Option<u32>) {
        self.up = self.up.max(y + lw * 0.5);
        self.down = self.down.max(-y + lw * 0.5);
        self.glyphs.push(Glyph {
            body_field_id: 0,
            gid: 0,
            ch: '\u{200b}',
            slot: 0,
            x,
            adv: w,
            size: lw,
            dec: MATH_RULE,
            link: u16::MAX,
            rise: y,
            pos_rise: 0.,
            note: NO_NOTE,
            color,
            highlight: None,
            pattern: None,
        });
    }
    /// Native PDF segment. The enclosing border box already reserved its
    /// complete stroke extents, so a segment does not expand the box again.
    fn segment(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, lw: f32, color: Option<u32>) {
        self.glyphs.push(Glyph {
            body_field_id: 0,
            gid: MATH_SEGMENT_GID,
            ch: '\u{200b}',
            slot: 0,
            x: x0,
            adv: x1 - x0,
            size: lw,
            dec: MATH_RULE,
            link: u16::MAX,
            rise: y0,
            pos_rise: y1 - y0,
            note: NO_NOTE,
            color,
            highlight: None,
            pattern: None,
        });
    }
    fn scale(&mut self, k: f32) {
        self.w *= k;
        self.up *= k;
        self.down *= k;
        for g in &mut self.glyphs {
            g.x *= k;
            g.rise *= k;
            g.pos_rise *= k;
            g.adv *= k;
            g.size *= k;
        }
    }
    pub fn fit(&mut self, width: f32) -> bool {
        if self.w > width && width > 0. {
            self.scale(width / self.w);
            true
        } else {
            self.partial
        }
    }
}
struct MathTextLayout {
    size: f32,
    factor: f32,
    inline: bool,
    operator_spacing: bool,
}
fn text(
    t: &str,
    style: MathStyle,
    fmt: &Format,
    fonts: &Fonts<'_>,
    layout: MathTextLayout,
) -> MathBox {
    let MathTextLayout {
        size,
        factor,
        inline,
        operator_spacing,
    } = layout;
    let size = style
        .sz
        .map(|s| s as f32 / 2.0 * factor)
        .unwrap_or(size)
        .clamp(2., 144.);
    let mut b = MathBox::empty();
    let mut f = fmt.clone();
    style.apply_paint(&mut f);
    f.bold = Some(style.bold);
    f.underline = None;
    f.strike = None;
    for ch in t.chars().map(|c| if c == '-' { '\u{2212}' } else { c }) {
        // Variables are italic by default; digits and operators are upright.
        f.italic = Some(style.italic.unwrap_or(ch.is_alphabetic()));
        let direct = fonts.names.get("__ream_native_math__").copied();
        let italic = f.italic.unwrap_or(false);
        let bold = f.bold.unwrap_or(false);
        let styled = if ch.is_ascii_uppercase() || ch.is_ascii_lowercase() {
            let off = if ch.is_ascii_uppercase() {
                (ch as u32) - 65
            } else {
                (ch as u32) - 97 + 26
            };
            if italic && !bold && ch == 'h' {
                Some('\u{210e}')
            } else if italic || bold {
                char::from_u32(
                    (if italic && bold {
                        0x1D468
                    } else if italic {
                        0x1D434
                    } else {
                        0x1D400
                    }) + off,
                )
            } else {
                None
            }
        } else if bold && ch.is_ascii_digit() {
            char::from_u32(0x1D7CE + (ch as u32) - 48)
        } else {
            None
        };
        let candidate = direct.and_then(|slot| {
            fonts
                .glyph_for(slot, &f, styled.unwrap_or(ch))
                .map(|g| (slot, 0, g.0))
        });
        let (slot, dec, gid) = candidate.unwrap_or_else(|| {
            let (slot, dec) = fonts.resolve_char(&f, ch, false);
            let gid = fonts.glyph_for(slot, &f, ch).map(|g| g.0).unwrap_or(0);
            (slot, dec, gid)
        });
        let adv = fonts.advance(slot, gid, size);
        let m = &fonts.metrics[slot];
        let face = fonts.faces.get(slot).and_then(|f| f.as_ref());
        let bounds = face.and_then(|f| f.glyph_bounding_box(ttf_parser::GlyphId(gid)));
        let (up, down) = bounds
            .map(|r| {
                (
                    r.y_max as f32 * size / m.upem,
                    -r.y_min as f32 * size / m.upem,
                )
            })
            .unwrap_or((size * 0.7, size * 0.2));
        b.up = b.up.max(up);
        b.down = b.down.max(down);
        // Keep the semantic space in extraction, but not as a distributable
        // paragraph justification gap.
        b.glyphs.push(Glyph {
            body_field_id: 0,
            gid,
            ch,
            slot: slot as u8,
            x: b.w,
            adv,
            size,
            dec: dec | MATH_GLYPH,
            link: u16::MAX,
            rise: 0.,
            pos_rise: 0.,
            note: NO_NOTE,
            color: f.text_ink(),
            highlight: f.text_background(),
            pattern: f.text_pattern(),
        });
        b.w += adv;
        // Mathematical binary and relation operators have visual side bearings.
        if operator_spacing
            && matches!(
                ch,
                '+' | '='
                    | '\u{2212}'
                    | '\u{00d7}'
                    | '\u{00f7}'
                    | '\u{2264}'
                    | '\u{2265}'
                    | '\u{2260}'
            )
        {
            let sep = size
                * if inline && factor < 0.92 {
                    0.05
                } else if ch == '=' {
                    0.28
                } else {
                    0.20
                };
            if let Some(g) = b.glyphs.last_mut() {
                g.x += sep;
            }
            b.w += sep * 2.;
        }
    }
    b
}

fn constants<'a>(fonts: &Fonts<'a>) -> Option<(ttf_parser::math::Constants<'a>, f32)> {
    let slot = *fonts.names.get("__ream_native_math__")?;
    let face = fonts.faces.get(slot)?.as_ref()?;
    Some((face.tables().math?.constants?, face.units_per_em() as f32))
}

/// OpenType MATH construction parts are ordered left-to-right or bottom-to-top.
/// Repeat only font-designated extenders and stay within both connector limits.
/// The shared planner gives the minimum number of parts with overlap adjusted
/// to the requested extent. Unbounded constructions are intentionally partial.
fn assembly_plan(
    assembly: ttf_parser::math::GlyphAssembly<'_>,
    min: u16,
    q: f32,
    target: f32,
    start_repeat: usize,
) -> Option<Vec<(ttf_parser::math::GlyphPart, f32)>> {
    let parts: Vec<_> = assembly.parts.into_iter().collect();
    if parts.is_empty() || parts.len() > 32 {
        return None;
    }
    let min_overlap = min as f32 * q;
    for repeat in start_repeat..=64 {
        let mut seq = Vec::new();
        for part in &parts {
            seq.extend(std::iter::repeat_n(
                *part,
                if part.part_flags.extender() {
                    repeat
                } else {
                    1
                },
            ));
        }
        if seq.len() > 128 {
            return None;
        }
        let joins: Vec<f32> = seq
            .windows(2)
            .map(|w| w[0].end_connector_length.min(w[1].start_connector_length) as f32 * q)
            .collect();
        if joins.iter().any(|j| *j + 0.01 < min_overlap) {
            return None;
        }
        let advance = seq
            .iter()
            .map(|part| part.full_advance as f32 * q)
            .sum::<f32>()
            - min_overlap * joins.len() as f32;
        if advance < target {
            if !parts.iter().any(|part| part.part_flags.extender()) {
                return None;
            }
            continue;
        }
        let room = joins.iter().map(|x| (x - min_overlap).max(0.)).sum::<f32>();
        let adjust = if room > 0. {
            (advance - target).clamp(0., room) / room
        } else {
            0.
        };
        let mut out = Vec::new();
        let mut pos = 0.;
        for (i, part) in seq.into_iter().enumerate() {
            out.push((part, pos));
            pos += part.full_advance as f32 * q;
            if let Some(j) = joins.get(i) {
                pos -= min_overlap + (*j - min_overlap).max(0.) * adjust;
            }
        }
        return Some(out);
    }
    None
}
fn assembly_box(
    g: &Glyph,
    fonts: &Fonts<'_>,
    assembly: ttf_parser::math::GlyphAssembly<'_>,
    min: u16,
    target: f32,
    vertical: bool,
    start_repeat: usize,
) -> Option<MathBox> {
    let f = fonts.faces.get(g.slot as usize)?.as_ref()?;
    let q = g.size / f.units_per_em() as f32;
    let mut out = MathBox::empty();
    for (i, (part, pos)) in assembly_plan(assembly, min, q, target, start_repeat)?
        .into_iter()
        .enumerate()
    {
        let bb = f.glyph_bounding_box(part.glyph_id)?;
        let mut piece = g.clone();
        piece.gid = part.glyph_id.0;
        if i != 0 {
            piece.ch = '\u{200b}';
        }
        piece.adv = fonts.advance(g.slot as usize, piece.gid, g.size);
        if vertical {
            piece.x = 0.;
            piece.rise = pos;
            piece.pos_rise = pos;
            out.w = out.w.max(piece.adv).max(bb.x_max as f32 * q);
        } else {
            piece.x = pos;
            piece.adv = part.full_advance as f32 * q;
            out.w = out.w.max(pos + piece.adv);
        }
        out.up = out.up.max(piece.rise + bb.y_max as f32 * q);
        out.down = out.down.max(-piece.rise - bb.y_min as f32 * q);
        out.glyphs.push(piece);
    }
    Some(out)
}

fn stretch(mut b: MathBox, fonts: &Fonts<'_>, target: f32) -> MathBox {
    let old = b.up + b.down;
    if target <= old {
        return b;
    }
    if b.glyphs.len() == 1 {
        let g = b.glyphs[0].clone();
        let sz = g.size;
        if let Some(face) = fonts.faces.get(g.slot as usize).and_then(|f| f.as_ref()) {
            let units = face.units_per_em() as f32;
            if let Some(vs) = face.tables().math.and_then(|t| t.variants) {
                if let Some(construction) =
                    vs.vertical_constructions.get(ttf_parser::GlyphId(g.gid))
                {
                    for v in construction.variants {
                        if (v.advance_measurement as f32) * sz / units >= target {
                            if let Some(bb) = face.glyph_bounding_box(v.variant_glyph) {
                                let g = &mut b.glyphs[0];
                                g.gid = v.variant_glyph.0;
                                g.adv = fonts.advance(g.slot as usize, g.gid, sz);
                                b.w = g.adv;
                                b.up = bb.y_max as f32 * sz / units;
                                b.down = -bb.y_min as f32 * sz / units;
                                return b;
                            }
                        }
                    }
                    if let Some(a) = construction.assembly.and_then(|a| {
                        assembly_box(&g, fonts, a, vs.min_connector_overlap, target, true, 1)
                    }) {
                        return a;
                    }
                }
            }
        }
    }
    // Fallback geometry is visible, not a faithful native assembly. Under
    // strict mode the caller's extent marker reports the missing construction.
    if old > 0.01 {
        b.scale(target / old);
    }
    b.partial = true;
    b
}
fn ink(g: &Glyph, fonts: &Fonts<'_>) -> Option<(f32, f32, f32, f32)> {
    let f = fonts.faces.get(g.slot as usize)?.as_ref()?;
    let r = f.glyph_bounding_box(ttf_parser::GlyphId(g.gid))?;
    let q = g.size / f.units_per_em() as f32;
    Some((
        r.x_min as f32 * q,
        r.y_min as f32 * q,
        r.x_max as f32 * q,
        r.y_max as f32 * q,
    ))
}
fn accent_attachment(g: &Glyph, fonts: &Fonts<'_>) -> Option<f32> {
    let f = fonts.faces.get(g.slot as usize)?.as_ref()?;
    let value = f
        .tables()
        .math?
        .glyph_info?
        .top_accent_attachments?
        .get(ttf_parser::GlyphId(g.gid))?;
    Some(value.value as f32 * g.size / f.units_per_em() as f32)
}

fn mark_ink(b: &MathBox, fonts: &Fonts<'_>) -> Option<(f32, f32, f32, f32)> {
    let mut out = None;
    for g in &b.glyphs {
        let Some((l, bot, r, top)) = ink(g, fonts) else {
            continue;
        };
        let q = (l + g.x, bot + g.rise, r + g.x, top + g.rise);
        out = Some(match out {
            None => q,
            Some((a, b, c, d)) => (
                f32::min(a, q.0),
                f32::min(b, q.1),
                f32::max(c, q.2),
                f32::max(d, q.3),
            ),
        });
    }
    out
}
fn horizontal_variant(
    mut b: MathBox,
    fonts: &Fonts<'_>,
    target: f32,
    start_repeat: usize,
) -> MathBox {
    if b.glyphs.len() != 1 {
        return b;
    }
    let g = b.glyphs[0].clone();
    let old = ink(&g, fonts).map(|(l, _, r, _)| r - l).unwrap_or(b.w);
    if target <= old * 1.15 {
        return b;
    }
    if let Some(f) = fonts.faces.get(g.slot as usize).and_then(|x| x.as_ref()) {
        let q = g.size / f.units_per_em() as f32;
        if let Some(vars) = f.tables().math.and_then(|t| t.variants) {
            if let Some(c) = vars
                .horizontal_constructions
                .get(ttf_parser::GlyphId(g.gid))
            {
                for v in c.variants {
                    if v.advance_measurement as f32 * q >= target {
                        if let Some(bb) = f.glyph_bounding_box(v.variant_glyph) {
                            let g = &mut b.glyphs[0];
                            g.gid = v.variant_glyph.0;
                            g.adv = fonts.advance(g.slot as usize, g.gid, g.size);
                            b.w = g.adv;
                            b.up = bb.y_max as f32 * q;
                            b.down = (-bb.y_min as f32 * q).max(0.);
                            return b;
                        }
                    }
                }

                if let Some(out) = c.assembly.and_then(|a| {
                    assembly_box(
                        &g,
                        fonts,
                        a,
                        vars.min_connector_overlap,
                        target,
                        false,
                        start_repeat,
                    )
                }) {
                    return out;
                }
            }
        }
    }
    // Preserve the genuine mark if the installed font cannot assemble it, but
    // the result is visibly partial for a substantially wide accent.
    b.partial = true;
    b
}
// OfficeMath uses context-sensitive binary/unary and relation spacing.
// See UnicodeMath Technical Note 28, §3.16, text-style spacing in 18ths em.
// OpenType MATH supplies the per-glyph italic correction, separate from the
// semantic spacing table. Keep the existing script-sized metric path until
// its Word-specific spacing (distinct from the text-style table) is modeled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
enum Atom {
    Ord,
    Unary,
    Binary,
    Relation,
    Open,
    Close,
    Punct,
}
impl Atom {
    fn classify(ch: char, prev: Option<Self>) -> Self {
        match ch {
            '+' | '\u{2212}' | '-' | '±' | '∓' => {
                if matches!(prev, Some(Self::Ord | Self::Close)) {
                    Self::Binary
                } else {
                    Self::Unary
                }
            }
            '×' | '÷' | '⋅' | '∗' | '∘' => Self::Binary,
            '=' | '≠' | '<' | '>' | '≤' | '≥' | '≈' | '≡' | '∼' | '≃' | '∝' | '∈' | '∉' | '⊂'
            | '⊃' | '⊆' | '⊇' => Self::Relation,
            '(' | '[' | '{' | '⟨' => Self::Open,
            ')' | ']' | '}' | '⟩' => Self::Close,
            ',' | ';' => Self::Punct,
            _ => Self::Ord,
        }
    }
    fn spacing(self, next: Self) -> f32 {
        const TABLE: [[u8; 7]; 7] = [
            [0, 0, 4, 5, 0, 0, 0],
            [0, 0, 4, 0, 0, 0, 0],
            [4, 4, 0, 0, 4, 0, 0],
            [5, 5, 0, 0, 5, 0, 0],
            [0, 0, 0, 0, 0, 0, 0],
            [0, 0, 4, 5, 0, 0, 0],
            [3, 3, 0, 3, 3, 3, 3],
        ];
        TABLE[self as usize][next as usize] as f32 / 18.
    }
}
fn italic_correction(g: &Glyph, fonts: &Fonts<'_>) -> f32 {
    fonts
        .faces
        .get(g.slot as usize)
        .and_then(|f| f.as_ref())
        .and_then(|f| {
            Some(
                f.tables()
                    .math?
                    .glyph_info?
                    .italic_corrections?
                    .get(ttf_parser::GlyphId(g.gid))?
                    .value as f32
                    * g.size
                    / f.units_per_em() as f32,
            )
        })
        .unwrap_or(0.)
}
#[derive(Default)]
struct MathSequence {
    last: Option<Atom>,
    last_size: f32,
    last_ic: f32,
    // Alignment markers are not mathematical atoms. Keep their preceding
    // space in the left segment so the next glyph is the common anchor.
    at_boundary: bool,
    boundary_gap: f32,
}
impl MathSequence {
    fn gap(&mut self, next: Atom, next_size: f32, next_ic: f32, straight: bool) -> f32 {
        let mut gap = 0.;
        if let Some(last) = self.last {
            let em = if matches!(next, Atom::Binary | Atom::Relation) {
                next_size
            } else if matches!(last, Atom::Binary | Atom::Relation) {
                self.last_size
            } else {
                self.last_size.min(next_size)
            };
            gap = last.spacing(next) * em;
            if straight {
                gap += self.last_ic;
            }
        }
        self.last = Some(next);
        self.last_size = next_size;
        self.last_ic = next_ic;
        if self.at_boundary {
            self.at_boundary = false;
            self.boundary_gap = gap;
            0.
        } else {
            gap
        }
    }
}
#[derive(Clone, Copy)]
struct SequenceLayout {
    size: f32,
    scale: f32,
    inline: bool,
}
fn sequence_add(
    x: &Expr,
    b: &mut MathBox,
    state: &mut MathSequence,
    fmt: &Format,
    fonts: &Fonts<'_>,
    layout: SequenceLayout,
) {
    let SequenceLayout {
        size,
        scale,
        inline,
    } = layout;
    let s = size * scale;
    match x {
        Expr::Seq(xs) => {
            for x in xs {
                sequence_add(x, b, state, fmt, fonts, layout);
            }
        }
        Expr::Text(t, style) if !style.normal_text => {
            let mut raw = text(
                t,
                *style,
                fmt,
                fonts,
                MathTextLayout {
                    size: s,
                    factor: scale,
                    inline,
                    operator_spacing: false,
                },
            );
            let mut shift = 0.;
            for g in &mut raw.glyphs {
                let class = Atom::classify(g.ch, state.last);
                let ic = italic_correction(g, fonts);
                // MATH correction belongs after an italic run before a
                // straight operator or delimiter, not between variables or
                // between a variable and its ordinary digit.
                let straight = class != Atom::Ord || g.ch.is_whitespace();
                shift += state.gap(class, g.size, ic, straight);
                g.x += shift;
            }
            raw.w += shift;
            b.append(raw);
        }
        _ => {
            let raw = if let Expr::Text(t, style) = x {
                // Normal-text mode has separate font/spacing semantics. Do
                // not accidentally apply math-operator rules to its glyphs.
                text(
                    t,
                    *style,
                    fmt,
                    fonts,
                    MathTextLayout {
                        size: s,
                        factor: scale,
                        inline,
                        operator_spacing: true,
                    },
                )
            } else {
                core(x, fmt, fonts, size, scale, inline)
            };
            if raw.w > 0. || !raw.glyphs.is_empty() {
                b.w += state.gap(Atom::Ord, s, 0., false);
            }
            b.append(raw);
        }
    }
}
// The delimiter's separators are mathematical fence glyphs, not
// standalone text operators. A fraction following a separator receives the
// ordinary-to-inner thin space; a fraction before a separator receives
// the corresponding inner-to-ordinary gap. Comma/colon separators also
// retain their trailing punctuation thin space. Opening/closing fences
// do not introduce this gap. Keep it structural so the fraction bar and baselines are preserved.
fn delimiter_inner_start(x: &Expr) -> bool {
    match x {
        Expr::Frac(..) => true,
        Expr::Seq(xs) => xs.first().is_some_and(delimiter_inner_start),
        _ => false,
    }
}
fn delimiter_inner_end(x: &Expr) -> bool {
    match x {
        Expr::Frac(..) => true,
        Expr::Seq(xs) => xs.last().is_some_and(delimiter_inner_end),
        _ => false,
    }
}
fn delimiter_ends_text(x: &Expr) -> bool {
    match x {
        Expr::Text(t, _) => !t.is_empty(),
        Expr::Seq(xs) => xs.last().is_some_and(delimiter_ends_text),
        _ => false,
    }
}
fn core(x: &Expr, fmt: &Format, fonts: &Fonts<'_>, size: f32, scale: f32, inline: bool) -> MathBox {
    let s = size * scale;
    let simple = |t: &str, sz: f32| {
        text(
            t,
            MathStyle {
                italic: Some(false),
                ..MathStyle::default()
            },
            fmt,
            fonts,
            MathTextLayout {
                size: sz,
                factor: 1.,
                inline,
                operator_spacing: true,
            },
        )
    };
    match x {
        Expr::Text(t, style) if scale < 0.92 || style.normal_text => text(
            t,
            *style,
            fmt,
            fonts,
            MathTextLayout {
                size: s,
                factor: scale,
                inline,
                operator_spacing: true,
            },
        ),
        Expr::Text(..) => {
            let mut b = MathBox::empty();
            sequence_add(
                x,
                &mut b,
                &mut MathSequence::default(),
                fmt,
                fonts,
                SequenceLayout {
                    size,
                    scale,
                    inline,
                },
            );
            b
        }
        Expr::Display(x) => core(x, fmt, fonts, size, scale, false),
        Expr::Seq(xs) => {
            let mut b = MathBox::empty();
            if scale < 0.92 {
                for x in xs {
                    b.append(core(x, fmt, fonts, size, scale, inline));
                }
            } else {
                sequence_add(
                    x,
                    &mut b,
                    &mut MathSequence::default(),
                    fmt,
                    fonts,
                    SequenceLayout {
                        size,
                        scale,
                        inline,
                    },
                );
            }
            b
        }
        Expr::Frac(n, d) => {
            let mut b = MathBox::empty();

            let (axis, lw, num_shift, den_shift, num_gap, den_gap, script) =
                if let Some((m, u)) = constants(fonts) {
                    let q = s / u;
                    let ns = if inline {
                        m.fraction_numerator_shift_up()
                    } else {
                        m.fraction_numerator_display_style_shift_up()
                    };
                    let ds = if inline {
                        m.fraction_denominator_shift_down()
                    } else {
                        m.fraction_denominator_display_style_shift_down()
                    };
                    let ng = if inline {
                        m.fraction_numerator_gap_min()
                    } else {
                        m.fraction_num_display_style_gap_min()
                    };
                    let dg = if inline {
                        m.fraction_denominator_gap_min()
                    } else {
                        m.fraction_denom_display_style_gap_min()
                    };
                    (
                        m.axis_height().value as f32 * q,
                        (m.fraction_rule_thickness().value as f32 * q).max(0.25),
                        ns.value as f32 * q,
                        ds.value as f32 * q,
                        ng.value as f32 * q,
                        dg.value as f32 * q,
                        (m.script_percent_scale_down() as f32 / 100.).clamp(0.5, 0.9),
                    )
                } else {
                    (
                        s * 0.25,
                        (s * 0.065).max(0.3),
                        s * 0.65,
                        s * 0.65,
                        s * 0.20,
                        s * 0.20,
                        0.73,
                    )
                };
            let factor = if inline { script } else { 1. };
            let n = core(n, fmt, fonts, size, scale * factor, true);
            let d = core(d, fmt, fonts, size, scale * factor, true);
            let pad = s * 0.015;
            let w = n.w.max(d.w) + 2. * pad;
            let (nx, ny) = (
                (w - n.w) * 0.5,
                num_shift.max(axis + lw * 0.5 + num_gap + n.down),
            );
            let (dx, dy) = (
                (w - d.w) * 0.5,
                (-den_shift).min(axis - lw * 0.5 - den_gap - d.up),
            );
            b.place(n, nx, ny);
            b.rule(0., axis, w, lw, fmt.color);
            b.place(d, dx, dy);
            b.w = w;
            b
        }
        Expr::Script(base, sub, sup) => {
            let mut b = core(base, fmt, fonts, size, scale, inline);
            let x = b.w + s * 0.03;
            let up = b.up;
            let down = b.down;
            let (script, supshift, subshift) = constants(fonts)
                .map(|(m, u)| {
                    (
                        (m.script_percent_scale_down() as f32 / 100.).clamp(0.5, 0.9),
                        m.superscript_shift_up().value as f32 * s / u,
                        m.subscript_shift_down().value as f32 * s / u,
                    )
                })
                .unwrap_or((0.73, s * 0.45, s * 0.22));
            if let Some(sub) = sub {
                let z = core(sub, fmt, fonts, size, scale * script, true);
                let y = -(down + s * 0.09).max(subshift).max(z.up - s * 0.18);
                b.place(z, x, y);
            }
            if let Some(sup) = sup {
                let z = core(sup, fmt, fonts, size, scale * script, true);
                let y = (up * 0.50).max(supshift).max(z.down + s * 0.25);
                b.place(z, x, y);
            }
            b
        }
        Expr::Radical(rad, deg) => {
            let rad = core(rad, fmt, fonts, size, scale, inline);
            let (gap, lw) = constants(fonts)
                .map(|(m, u)| {
                    let q = s / u;
                    (
                        (if inline {
                            m.radical_vertical_gap()
                        } else {
                            m.radical_display_style_vertical_gap()
                        })
                        .value as f32
                            * q,
                        (m.radical_rule_thickness().value as f32 * q).max(0.25),
                    )
                })
                .unwrap_or((s * 0.09, (s * 0.065).max(0.30)));
            let mut root = simple("\u{221a}", s);
            // Scale the real radical glyph to cover the radicand; its top arm
            // joins a native horizontal rule at a shared baseline.
            let height = (rad.up + rad.down + gap + lw).max(s * 0.84);
            root = stretch(root, fonts, height);
            let root_y = root.down - rad.down;
            let over = root_y + root.up - lw * 0.5;
            let mut b = MathBox::empty();
            let mut x = 0.;
            if let Some(d) = deg {
                let d = core(d, fmt, fonts, size, scale * 0.58, true);
                x = (d.w - root.w * 0.30).max(0.);
                let y = (over - d.up - s * 0.06).max(s * 0.2);
                b.place(d, 0., y);
            }
            let rx = x + root.w - s * 0.025;
            let rw = rad.w + s * 0.06;
            b.place(root, x, root_y);
            b.place(rad, rx, 0.);
            b.rule(rx, over, rw, lw, fmt.color);
            b.w = b.w.max(rx + rw);
            b
        }
        Expr::Matrix(rows, style) => {
            let mut boxes: Vec<Vec<MathBox>> = rows
                .iter()
                .map(|r| {
                    r.iter()
                        .map(|e| core(e, fmt, fonts, size, scale, inline))
                        .collect()
                })
                .collect();
            let n = boxes.first().map_or(0, |r| r.len());
            if n == 0 {
                return MathBox::empty();
            }
            let mut widths = vec![0f32; n];
            let mut hs = Vec::new();
            for r in &boxes {
                let (mut u, mut d) = (s * 0.6, s * 0.20);
                for (i, c) in r.iter().enumerate() {
                    widths[i] = widths[i].max(if c.glyphs.is_empty() { s * 0.9 } else { c.w });
                    u = u.max(c.up);
                    d = d.max(c.down);
                }
                hs.push((u, d));
            }
            let actual_widths = widths.clone();
            for w in &mut widths {
                *w = w.max(style.min_col * scale);
            }
            // Word preserves first-column alignment within its minimum
            // width; only the unused padding after the last column is
            // omitted from the matrix's advance width.
            let extra_last = (widths[n - 1] - actual_widths[n - 1]).max(0.);
            let trim_right = match style.cols.last().copied().unwrap_or(Align::Center) {
                Align::Left => extra_last,
                Align::Right => 0.,
                _ => extra_last * 0.5,
            };
            let colgap = match style.col_gap {
                MatrixGap::Multiple(m) => s * m,
                MatrixGap::Exact(pt) => pt * scale,
            };
            let rowgap = s * 0.295;
            // Keep the established default arithmetic unchanged. Other row
            // rules specify baseline intervals, with known font-box height.
            let gaps: Vec<f32> = hs
                .windows(2)
                .map(|v| {
                    let natural = v[0].1 + v[1].0 + rowgap;
                    let target = match style.row_gap {
                        MatrixGap::Multiple(m) => natural.max(s * 1.17) * m,
                        MatrixGap::Exact(pt) => (pt * scale).max(v[0].1 + v[1].0).max(s),
                    };
                    target - v[0].1 - v[1].0
                })
                .collect();
            let total = hs.iter().map(|(u, d)| u + d).sum::<f32>()
                + if matches!(style.row_gap,MatrixGap::Multiple(m) if m==1.) {
                    rowgap * (hs.len().saturating_sub(1) as f32)
                } else {
                    gaps.iter().sum::<f32>()
                };
            let mut y = match style.base {
                ArrayAlign::Center => total / 2. + s * 0.25,
                ArrayAlign::Top => hs[0].0,
                ArrayAlign::Bottom => total - hs.last().unwrap().1,
            };
            let mut b = MathBox::empty();
            let row_count = boxes.len();
            for (ri, row) in boxes.drain(..).enumerate() {
                let (up, down) = hs[ri];
                y -= up;
                let mut x = 0.;
                for (i, c) in row.into_iter().enumerate() {
                    let cx = x + match style.cols.get(i).copied().unwrap_or(Align::Center) {
                        Align::Left => 0.,
                        Align::Right => widths[i] - c.w,
                        _ => (widths[i] - c.w) * 0.5,
                    };
                    b.place(c, cx, y);
                    x += widths[i] + colgap;
                }
                y -= down
                    + if ri + 1 < row_count {
                        if matches!(style.row_gap,MatrixGap::Multiple(m) if m==1.) {
                            rowgap
                        } else {
                            gaps[ri]
                        }
                    } else {
                        0.
                    };
            }
            b.w = widths.iter().sum::<f32>() + colgap * (n.saturating_sub(1) as f32) - trim_right;
            b
        }

        Expr::EquationArray {
            rows,
            align,
            spacing,
            display_group,
        } => {
            // A row is a sequence of alternating right/left-aligned segments.
            // No-marker rows center as a unit. Multiple anchors use the
            // inter-column spacers naturally (maxDist expansion is partial).
            let mut boxes: Vec<Vec<MathBox>> = rows
                .iter()
                .map(|r| {
                    if r.len() == 1 || scale < 0.92 {
                        return r
                            .iter()
                            .map(|e| core(e, fmt, fonts, size, scale, inline))
                            .collect();
                    }
                    let mut state = MathSequence::default();
                    let mut row: Vec<MathBox> = Vec::with_capacity(r.len());
                    for e in r {
                        state.at_boundary = !row.is_empty();
                        state.boundary_gap = 0.;
                        let mut cell = MathBox::empty();
                        sequence_add(
                            e,
                            &mut cell,
                            &mut state,
                            fmt,
                            fonts,
                            SequenceLayout {
                                size,
                                scale,
                                inline,
                            },
                        );
                        if let Some(left) = row.last_mut() {
                            left.w += state.boundary_gap;
                        }
                        row.push(cell);
                    }
                    row
                })
                .collect();
            let n = boxes.first().map_or(0, |r| r.len());
            if n == 0 || boxes.iter().any(|r| r.len() != n) {
                let mut b = MathBox::empty();
                b.partial = true;
                for row in boxes {
                    for x in row {
                        b.append(x);
                    }
                }
                return b;
            }
            let mut widths = vec![0f32; n];
            let mut heights = Vec::with_capacity(boxes.len());
            for row in &boxes {
                let (mut u, mut d) = (s * 0.65, s * 0.20);
                for (i, c) in row.iter().enumerate() {
                    widths[i] = widths[i].max(c.w);
                    u = u.max(c.up);
                    d = d.max(c.down);
                }
                heights.push((u, d));
            }
            // Word with Cambria Math uses ~1.17em baseline distance for
            // ordinary 11pt array rows, and expands for actual taller math.
            let rowgap = s * if *display_group { 0.51 } else { 0.32 };
            let multiplier = 1. + *spacing as f32 * 0.5;
            let mut baselines = vec![0f32];
            for i in 1..heights.len() {
                let delta = (heights[i - 1].1 + heights[i].0 + rowgap)
                    .max(s * if *display_group { 1.36 } else { 1.17 })
                    * multiplier;
                baselines.push(baselines[i - 1] - delta);
            }
            let last = *baselines.last().unwrap();
            let offset = match align {
                ArrayAlign::Top => 0.,
                ArrayAlign::Bottom => -last,
                ArrayAlign::Center => {
                    // Align the middle of the actual array envelope on
                    // the math axis, not on the first equation.
                    s * 0.25 - (heights[0].0 + last - heights.last().unwrap().1) * 0.5
                }
            };
            let mut b = MathBox::empty();
            for (ri, row) in boxes.drain(..).enumerate() {
                let mut x = 0.;
                for (ci, c) in row.into_iter().enumerate() {
                    let dx = if n == 1 {
                        (widths[ci] - c.w) * 0.5
                    } else if ci % 2 == 0 {
                        widths[ci] - c.w
                    } else {
                        0.
                    };
                    b.place(c, x + dx, baselines[ri] + offset);
                    x += widths[ci];
                }
            }
            b.w = widths.iter().sum();
            b
        }

        Expr::BorderBox(style, e) => {
            let inner = core(e, fmt, fonts, size, scale, inline);
            if style.hide_top
                && style.hide_bottom
                && style.hide_left
                && style.hide_right
                && !style.strike_h
                && !style.strike_v
                && !style.strike_bltr
                && !style.strike_tlbr
            {
                return inner;
            }
            let lw = constants(fonts)
                .map(|(m, u)| m.fraction_rule_thickness().value as f32 * s / u)
                .unwrap_or(s * 0.065)
                .max(0.15);
            // Cambria Math Word probes reserve roughly 0.23em for each
            // visible border. A hidden border reserves no extra padding.
            let pad = s * 0.23;
            let pl = if style.hide_left { 0. } else { pad };
            let pr = if style.hide_right { 0. } else { pad };
            let pt = if style.hide_top { 0. } else { pad };
            let pb = if style.hide_bottom { 0. } else { pad };
            let width = inner.w + pl + pr;
            let top = inner.up.max(s * 0.69) + pt;
            let bottom = -inner.down.max(s * 0.032) - pb;
            let mut b = MathBox::empty();
            b.place(inner, pl, 0.);
            b.w = width;
            b.up = top;
            b.down = -bottom;
            let color = fmt.color;
            let half = lw * 0.5;
            if !style.hide_top {
                b.segment(0., top - half, width, top - half, lw, color);
            }
            if !style.hide_bottom {
                b.segment(0., bottom + half, width, bottom + half, lw, color);
            }
            if !style.hide_left {
                b.segment(half, bottom, half, top, lw, color);
            }
            if !style.hide_right {
                b.segment(width - half, bottom, width - half, top, lw, color);
            }
            if style.strike_h {
                let axis = (top + bottom) * 0.5;
                b.segment(0., axis, width, axis, lw, color);
            }
            if style.strike_v {
                let center = width * 0.5;
                b.segment(center, bottom, center, top, lw, color);
            }
            if style.strike_bltr {
                b.segment(0., bottom, width, top, lw, color);
            }
            if style.strike_tlbr {
                b.segment(0., top, width, bottom, lw, color);
            }
            b
        }
        Expr::OperatorBox(style) => {
            let x = text(
                "==",
                *style,
                fmt,
                fonts,
                MathTextLayout {
                    size: s,
                    factor: scale,
                    inline,
                    operator_spacing: false,
                },
            );
            let mut b = MathBox::empty();
            let gap = s * 0.22;
            b.place(x, gap, 0.);
            b.w += gap;
            b
        }
        Expr::Func(n, e) => {
            let mut b = core(n, fmt, fonts, size, scale, inline);
            let delim = matches!(&**e, Expr::Delim(..) | Expr::StructuredDelim(..))
                || matches!(&**e,Expr::Seq(xs) if matches!(xs.first(),Some(Expr::Delim(..) | Expr::StructuredDelim(..))));
            b.w += s * if delim { 0.04 } else { 0.15 };
            b.append(core(e, fmt, fonts, size, scale, inline));
            b
        }
        Expr::Limit(above, base, lim) => {
            let (script, gap, shift) = constants(fonts)
                .map(|(m, u)| {
                    let q = s / u;
                    (
                        (m.script_percent_scale_down() as f32 / 100.).clamp(0.5, 0.9),
                        (if *above {
                            m.upper_limit_gap_min()
                        } else {
                            m.lower_limit_gap_min()
                        })
                        .value as f32
                            * q,
                        (if *above {
                            m.upper_limit_baseline_rise_min()
                        } else {
                            m.lower_limit_baseline_drop_min()
                        })
                        .value as f32
                            * q,
                    )
                })
                .unwrap_or((0.73, s * 0.12, s * 0.65));
            let base = core(base, fmt, fonts, size, scale, inline);
            let lim = core(lim, fmt, fonts, size, scale * script, true);
            let w = base.w.max(lim.w);
            let bx = (w - base.w) * 0.5;
            let lx = (w - lim.w) * 0.5;
            let y = if *above {
                (base.up + gap + lim.down).max(shift)
            } else {
                -(base.down + gap + lim.up).max(shift)
            };
            let mut b = MathBox::empty();
            b.place(base, bx, 0.);
            b.place(lim, lx, y);
            b.w = w;
            b
        }
        Expr::PreScript(base, sub, sup) => {
            let base = core(base, fmt, fonts, size, scale, inline);
            let (script, supshift, subshift) = constants(fonts)
                .map(|(m, u)| {
                    (
                        (m.script_percent_scale_down() as f32 / 100.).clamp(0.5, 0.9),
                        m.superscript_shift_up().value as f32 * s / u,
                        m.subscript_shift_down().value as f32 * s / u,
                    )
                })
                .unwrap_or((0.73, s * 0.45, s * 0.22));
            let lo = core(sub, fmt, fonts, size, scale * script, true);
            let hi = core(sup, fmt, fonts, size, scale * script, true);
            let w = lo.w.max(hi.w);
            let ylo = -(base.down + s * 0.09).max(subshift).max(lo.up - s * 0.18);
            let yhi = (base.up * 0.50).max(supshift).max(hi.down + s * 0.25);
            let mut b = MathBox::empty();
            let lx = w - lo.w;
            let hx = w - hi.w;
            b.place(lo, lx, ylo);
            b.place(hi, hx, yhi);
            b.place(base, w + s * 0.04, 0.);
            b
        }
        Expr::Nary {
            operator,
            body,
            lower,
            upper,
            limits,
            grow,
        } => {
            let (
                axis,
                display_min,
                script,
                upper_gap,
                upper_shift,
                lower_gap,
                lower_shift,
                supshift,
                subshift,
            ) = constants(fonts)
                .map(|(m, u)| {
                    let q = s / u;
                    (
                        m.axis_height().value as f32 * q,
                        m.display_operator_min_height() as f32 * q,
                        (m.script_percent_scale_down() as f32 / 100.).clamp(0.5, 0.9),
                        m.upper_limit_gap_min().value as f32 * q,
                        m.upper_limit_baseline_rise_min().value as f32 * q,
                        m.lower_limit_gap_min().value as f32 * q,
                        m.lower_limit_baseline_drop_min().value as f32 * q,
                        m.superscript_shift_up().value as f32 * q,
                        m.subscript_shift_down().value as f32 * q,
                    )
                })
                .unwrap_or((
                    s * 0.25,
                    s * 1.5,
                    0.73,
                    s * 0.12,
                    s * 0.65,
                    s * 0.12,
                    s * 0.65,
                    s * 0.45,
                    s * 0.22,
                ));
            let is_int = matches!(operator, '\u{222b}'..='\u{2230}');
            let stacked = limits.unwrap_or(!inline && !is_int);
            let content = core(body, fmt, fonts, size, scale, inline);
            let mut op = simple(&operator.to_string(), s);
            if !inline && *grow {
                let target = (if is_int {
                    display_min.max(s * 2.05)
                } else {
                    display_min
                })
                .max(content.up + content.down);
                op = stretch(op, fonts, target);
            }
            let op_y = axis - (op.up - op.down) * 0.5;
            let op_up = op.up + op_y;
            let op_down = op.down - op_y;
            let mut b = MathBox::empty();
            let lo = lower
                .as_ref()
                .map(|x| core(x, fmt, fonts, size, scale * script, true));
            let hi = upper
                .as_ref()
                .map(|x| core(x, fmt, fonts, size, scale * script, true));
            if stacked {
                let w =
                    op.w.max(lo.as_ref().map_or(0., |x| x.w))
                        .max(hi.as_ref().map_or(0., |x| x.w));
                let ox = (w - op.w) * 0.5;
                b.place(op, ox, op_y);
                if let Some(l) = lo {
                    let x = (w - l.w) * 0.5;
                    let y = -(op_down + lower_gap + l.up).max(lower_shift);
                    b.place(l, x, y);
                }
                if let Some(h) = hi {
                    let x = (w - h.w) * 0.5;
                    let y = (op_up + upper_gap + h.down).max(upper_shift);
                    b.place(h, x, y);
                }
                b.w = w;
            } else {
                let ow = op.w;
                let italic = op
                    .glyphs
                    .first()
                    .and_then(|g| {
                        let f = fonts.faces.get(g.slot as usize)?.as_ref()?;
                        Some(
                            f.tables()
                                .math?
                                .glyph_info?
                                .italic_corrections?
                                .get(ttf_parser::GlyphId(g.gid))?
                                .value as f32
                                * g.size
                                / f.units_per_em() as f32,
                        )
                    })
                    .unwrap_or(if is_int { s * 0.15 } else { 0. });
                b.place(op, 0., op_y);
                if let Some(l) = lo {
                    let x = (ow - italic * 0.55).max(ow * 0.65);
                    let y = -(op_down + s * 0.08).max(subshift);
                    b.place(l, x, y);
                }
                if let Some(h) = hi {
                    let x = ow + s * 0.02;
                    let y = (op_up * if is_int && !inline { 0.87 } else { 0.65 })
                        .max(supshift)
                        .max(h.down + s * 0.22);
                    b.place(h, x, y);
                }
            }
            b.w += s * 0.15;
            b.append(content);
            b
        }
        Expr::Accent(mark, e) => {
            let base = core(e, fmt, fonts, size, scale, inline);
            let m = simple(&mark.to_string(), s);
            let grow = matches!(
                mark,
                '\u{0302}' | '\u{0303}' | '\u{0304}' | '\u{20d6}' | '\u{20d7}' | '\u{20e1}'
            );
            let mut m = if grow {
                horizontal_variant(m, fonts, base.w * 0.9, 1)
            } else {
                m
            };
            let anchor = if base.glyphs.len() == 1 {
                let g = &base.glyphs[0];
                accent_attachment(g, fonts)
                    .map(|v| g.x + v)
                    .unwrap_or(base.w * 0.5)
            } else {
                base.w * 0.5
            };
            let (l, bot, r, top) = mark_ink(&m, fonts).unwrap_or((0., 0., m.w, m.up));
            let ma = if m.glyphs.len() == 1 {
                m.glyphs
                    .first()
                    .and_then(|g| accent_attachment(g, fonts))
                    .unwrap_or((l + r) * 0.5)
            } else {
                (l + r) * 0.5
            };
            let x = anchor - ma;
            let gap = s * 0.035;
            let y = base.up + gap - bot;
            let shift = (-(x + l)).max(0.);
            let mut b = MathBox::empty();
            let bw = base.w;
            b.place(base, shift, 0.);
            // These marks are deliberately not paragraph advances. Use their
            // natural ink extent, with the semantic accent glyph in ToUnicode.
            m.w = r.max(0.);
            m.up = top.max(0.);
            m.down = (-bot).max(0.);
            b.place(m, x + shift, y);
            b.w = (bw + shift).max(x + shift + r);
            b
        }
        Expr::GroupChar {
            mark,
            above,
            align_top,
            body,
        } => {
            // Normal grouping leaves the argument on the surrounding
            // baseline; reverse vertical justification treats the smaller
            // argument like an annotation to the baseline-aligned mark.
            let reverse = *above == *align_top;
            let script = constants(fonts)
                .map(|(m, _)| (m.script_percent_scale_down() as f32 / 100.).clamp(0.5, 0.9))
                .unwrap_or(0.73);
            let base = core(
                body,
                fmt,
                fonts,
                size,
                if reverse { scale * script } else { scale },
                inline,
            );
            let mut glyph = simple(&mark.to_string(), s);
            let target = if reverse { base.w * script } else { base.w };
            glyph = horizontal_variant(glyph, fonts, (target - s * 0.015).max(0.), 0);
            let Some((l, bot, r, top)) = mark_ink(&glyph, fonts) else {
                let mut b = base;
                b.partial = true;
                return b;
            };
            if glyph.glyphs.iter().any(|g| g.gid == 0) {
                glyph.partial = true;
            }
            let gw = (r - l).max(0.);
            let width = base.w.max(gw);
            let bx = (width - base.w) * 0.5;
            let gx = (width - gw) * 0.5 - l;
            let gap = s * 0.08;
            let (by, gy) = if reverse {
                // Measured Word reverse under/overbrace modes use the
                // nominal full-size mark at the main baseline and an
                // annotation-sized argument with distinct baseline shifts.
                let by = if *above {
                    -(s * 0.58).max(base.up + gap)
                } else {
                    (s * 0.79).max(base.down + gap)
                };
                (by, 0.)
            } else {
                let gy = if *above {
                    (base.up + gap - bot).max(0.)
                } else {
                    (-base.down - gap - top).min(0.)
                };
                (0., gy)
            };
            glyph.w = r.max(0.);
            glyph.up = top.max(0.);
            glyph.down = (-bot).max(0.);
            let mut b = MathBox::empty();
            b.place(base, bx, by);
            b.place(glyph, gx, gy);
            b.w = width;
            b
        }
        Expr::Bar(above, e) => {
            let mut b = core(e, fmt, fonts, size, scale, inline);
            let (gap, lw, extra) = constants(fonts)
                .map(|(m, u)| {
                    let q = s / u;
                    if *above {
                        (
                            m.overbar_vertical_gap().value as f32 * q,
                            m.overbar_rule_thickness().value as f32 * q,
                            m.overbar_extra_ascender().value as f32 * q,
                        )
                    } else {
                        (
                            m.underbar_vertical_gap().value as f32 * q,
                            m.underbar_rule_thickness().value as f32 * q,
                            m.underbar_extra_descender().value as f32 * q,
                        )
                    }
                })
                .unwrap_or((s * 0.1, s * 0.065, s * 0.04));
            let lw = lw.max(0.25);
            let y = if *above {
                b.up + gap + lw * 0.5
            } else {
                -b.down - gap - lw * 0.5
            };
            b.rule(0., y, b.w, lw, fmt.color);
            if *above {
                b.up += extra;
            } else {
                b.down += extra;
            }
            b
        }
        Expr::Delim(l, r, x) => {
            let mid = core(x, fmt, fonts, size, scale, inline);
            let axis = s * 0.25;
            let h = 2. * (mid.up - axis).max(mid.down + axis).max(s * 0.42) + s * 0.04;
            let delim = |t: &str| {
                let b = stretch(simple(t, s), fonts, h);
                let y = axis - (b.up - b.down) * 0.5;
                (b, y)
            };
            let mut b = MathBox::empty();
            if !l.is_empty() {
                let (a, y) = delim(l);
                b.place(a, 0., y);
            }
            let x = b.w;
            b.place(mid, x, 0.);
            if !r.is_empty() {
                let (a, y) = delim(r);
                let x = b.w;
                b.place(a, x, y);
            }
            b
        }
        Expr::StructuredDelim(style, items) => {
            let mut body: Vec<MathBox> = items
                .iter()
                .map(|x| core(x, fmt, fonts, size, scale, inline))
                .collect();
            // Word reserves a blank argument, with no printable glyph.
            for item in &mut body {
                if item.glyphs.is_empty() && item.w == 0. {
                    item.w = s * 0.9;
                }
            }
            let up = body.iter().fold(0f32, |a, x| a.max(x.up));
            let down = body.iter().fold(0f32, |a, x| a.max(x.down));
            let axis = constants(fonts)
                .map(|(m, u)| m.axis_height().value as f32 * s / u)
                .unwrap_or(s * 0.25);
            let h = if style.match_shape {
                up + down
            } else {
                2. * (up - axis).max(down + axis)
            };
            // Non-stretchable separator marks retain their font size even
            // when the neighboring operand is tall.
            let delimiter = |mark: &str| {
                let b = simple(mark, s);
                let can_grow = !matches!(mark, "," | ":" | "│");
                let b = if style.grow && can_grow {
                    stretch(b, fonts, h)
                } else {
                    b
                };
                let y = if style.match_shape && style.grow && can_grow {
                    // A shape matching its contents need not move from its
                    // natural baseline when it already covers the body.
                    let lo = up - b.up;
                    let hi = b.down - down;
                    if lo <= hi {
                        0f32.clamp(lo, hi)
                    } else {
                        (lo + hi) * 0.5
                    }
                } else {
                    axis - (b.up - b.down) * 0.5
                };
                (b, y)
            };
            let mut b = MathBox::empty();
            if !style.begin.is_empty() {
                let (d, y) = delimiter(&style.begin);
                b.place(d, 0., y);
            }
            for (i, item) in body.into_iter().enumerate() {
                if i > 0 && !style.separator.is_empty() {
                    if delimiter_inner_end(&items[i - 1]) {
                        b.w += s / 6.;
                    }
                    let (d, y) = delimiter(&style.separator);
                    b.place(d, b.w, y);
                    if delimiter_inner_start(&items[i])
                        || matches!(style.separator.as_str(), "," | ":")
                    {
                        b.w += s / 6.;
                    }
                }
                // Italic glyph before an upright delimiter carries the
                // font-provided correction, including an explicitly empty
                // inter-operand boundary. Compound operands already own
                // their horizontal extent and should not borrow script IC.
                let follows_mark = i + 1 < items.len() || !style.end.is_empty();
                let ic = if follows_mark && delimiter_ends_text(&items[i]) {
                    item.glyphs
                        .last()
                        .map(|g| italic_correction(g, fonts))
                        .unwrap_or(0.)
                } else {
                    0.
                };
                b.append(item);
                b.w += ic;
            }
            if !style.end.is_empty() {
                let (d, y) = delimiter(&style.end);
                b.place(d, b.w, y);
            }
            b
        }
    }
}

pub(super) fn make(run: &crate::model::Run, fonts: &Fonts<'_>, default_pt: f32) -> Option<MathBox> {
    let math = run.math.as_ref()?;
    let size = run
        .format
        .size_hp
        .map(|s| s as f32 / 2.)
        .unwrap_or(default_pt);
    Some(core(
        math,
        &run.format,
        fonts,
        size.clamp(2., 144.),
        1.,
        true,
    ))
}

#[cfg(test)]
mod border_segment_tests {
    use super::*;
    #[test]
    fn segment_endpoints_survive_nested_math_translation_and_scale() {
        let mut inner = MathBox::empty();
        inner.segment(1., 2., 4., -3., 0.5, Some(0x123456));
        let mut outer = MathBox::empty();
        outer.place(inner, 10., 20.);
        outer.scale(0.5);
        let g = &outer.glyphs[0];
        assert_eq!(g.dec, MATH_RULE);
        assert_eq!(g.gid, MATH_SEGMENT_GID);
        assert_eq!(g.x, 5.5);
        assert_eq!(g.rise, 11.);
        assert_eq!(g.adv, 1.5);
        assert_eq!(g.pos_rise, -2.5);
        assert_eq!(g.size, 0.25);
        assert_eq!(g.color, Some(0x123456));
    }
}

#[cfg(test)]
mod sequence_spacing_tests {
    use super::*;
    #[test]
    fn contextual_operator_spacing_is_pairwise() {
        assert_eq!(Atom::classify('−', None), Atom::Unary);
        assert_eq!(Atom::classify('+', Some(Atom::Relation)), Atom::Unary);
        assert_eq!(Atom::classify('+', Some(Atom::Close)), Atom::Binary);
        assert_eq!(Atom::Ord.spacing(Atom::Binary), 4. / 18.);
        assert_eq!(Atom::Binary.spacing(Atom::Unary), 4. / 18.);
        assert_eq!(Atom::Unary.spacing(Atom::Ord), 0.);
        assert_eq!(Atom::Relation.spacing(Atom::Relation), 0.);
        assert_eq!(Atom::Relation.spacing(Atom::Ord), 5. / 18.);
        let mut row = MathSequence::default();
        assert_eq!(row.gap(Atom::Ord, 18., 0.4, false), 0.);
        row.at_boundary = true;
        assert_eq!(row.gap(Atom::Relation, 18., 0., true), 0.);
        assert!((row.boundary_gap - 5.4).abs() < 0.001);
        assert!((row.gap(Atom::Ord, 18., 0.2, false) - 5.).abs() < 0.001);
    }
}
