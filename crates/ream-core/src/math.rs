use crate::model::{Align, Format, Highlight, ParagraphShade};
use crate::theme::Theme;
use crate::xml::{attr, unescape, Reader};
use quick_xml::events::{BytesStart, Event};

/// The supported subset contains only actual editable text and native geometry.
/// Unknown constructs continue to preserve their textual operands, but are partial.
#[derive(Clone, Debug)]
pub enum Expr {
    Text(String, MathStyle),
    Seq(Vec<Expr>),
    Display(Box<Expr>),
    Frac(Box<Expr>, Box<Expr>),
    Script(Box<Expr>, Option<Box<Expr>>, Option<Box<Expr>>),
    Radical(Box<Expr>, Option<Box<Expr>>),
    Matrix(Vec<Vec<Expr>>, MatrixStyle),
    EquationArray {
        rows: Vec<Vec<Expr>>,
        align: ArrayAlign,
        spacing: u8,
        display_group: bool,
    },
    OperatorBox(MathStyle),
    BorderBox(BorderBoxStyle, Box<Expr>),
    Delim(String, String, Box<Expr>),
    StructuredDelim(DelimiterStyle, Vec<Expr>),
    Nary {
        operator: char,
        body: Box<Expr>,
        lower: Option<Box<Expr>>,
        upper: Option<Box<Expr>>,
        limits: Option<bool>,
        grow: bool,
    },
    Accent(char, Box<Expr>),
    Bar(bool, Box<Expr>),
    GroupChar {
        mark: char,
        above: bool,
        align_top: bool,
        body: Box<Expr>,
    },
    Func(Box<Expr>, Box<Expr>),
    Limit(bool, Box<Expr>, Box<Expr>),
    PreScript(Box<Expr>, Box<Expr>, Box<Expr>),
}

#[derive(Clone, Debug)]
pub struct DelimiterStyle {
    pub begin: String,
    pub end: String,
    pub separator: String,
    pub grow: bool,
    pub match_shape: bool,
}

#[derive(Clone, Copy, Debug)]
pub enum ArrayAlign {
    Center,
    Top,
    Bottom,
}

#[derive(Clone, Copy, Debug)]
pub enum MatrixGap {
    /// Multiplier of the default column gap or row baseline interval.
    Multiple(f32),
    /// Absolute gap in points (column gap / row baseline distance).
    Exact(f32),
}
#[derive(Clone, Debug)]
pub struct MatrixStyle {
    pub base: ArrayAlign,
    pub cols: Vec<Align>,
    pub col_gap: MatrixGap,
    pub row_gap: MatrixGap,
    pub min_col: f32,
}
impl Default for MatrixStyle {
    fn default() -> Self {
        Self {
            base: ArrayAlign::Center,
            cols: Vec::new(),
            col_gap: MatrixGap::Multiple(1.),
            row_gap: MatrixGap::Multiple(1.),
            min_col: 0.,
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct BorderBoxStyle {
    pub hide_top: bool,
    pub hide_bottom: bool,
    pub hide_left: bool,
    pub hide_right: bool,
    pub strike_h: bool,
    pub strike_v: bool,
    pub strike_bltr: bool,
    pub strike_tlbr: bool,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct MathStyle {
    pub italic: Option<bool>,
    pub normal_text: bool,
    pub bold: bool,
    pub sz: Option<u16>,
    pub shade: Option<ParagraphShade>,
    pub highlight: Option<Highlight>,
    pub color: Option<u32>,
    pub auto_color: bool,
}

impl MathStyle {
    pub(crate) fn apply_paint(&self, f: &mut Format) {
        if let Some(color) = self.color {
            f.color = Some(color);
            f.auto_color = self.auto_color;
        }
        f.shade = self.shade.or(f.shade);
        f.highlight = self.highlight.or(f.highlight);
    }
}

impl Expr {
    /// Word uses the first linear run for the equation band. Descending into
    /// a fraction would incorrectly paint both operands with its numerator.
    pub(crate) fn apply_leading_style(&self, f: &mut Format) {
        match self {
            Self::Display(expr) => expr.apply_leading_style(f),
            Self::Seq(items) => {
                if let Some(first) = items.first() {
                    first.apply_leading_style(f);
                }
            }
            Self::Text(_, style) => style.apply_paint(f),
            _ => {}
        }
    }
}

#[derive(Clone, Default)]
struct Node {
    name: Vec<u8>,
    val: Option<String>,
    font: Option<String>,
    text: String,
    kids: Vec<Node>,
    paint: MathStyle,
}

impl Node {
    fn start(e: &BytesStart<'_>, theme: &Theme) -> Self {
        let name = e.local_name();
        let mut paint = MathStyle::default();
        if matches!(name.as_ref(), b"shd" | b"highlight" | b"color") {
            let mut f = Format::default();
            crate::styles::apply_rpr(&mut f, name.as_ref(), e, theme);
            paint.shade = f.shade;
            paint.highlight = f.highlight;
            paint.color = f.color;
            paint.auto_color = f.auto_color;
        }
        Node {
            paint,
            name: e.local_name().as_ref().to_vec(),
            val: attr(e, b"val"),
            font: attr(e, b"ascii").or_else(|| attr(e, b"hAnsi")),
            ..Node::default()
        }
    }
    fn child(&self, name: &[u8]) -> Option<&Node> {
        self.kids.iter().find(|k| k.name == name)
    }
    fn text(&self, out: &mut String) {
        if self.name == b"t" {
            out.push_str(&self.text);
        }
        for k in &self.kids {
            k.text(out);
        }
    }
    fn default_properties(&self, allowed: &[&[u8]], partial: &mut bool) {
        for k in &self.kids {
            if !allowed.iter().any(|a| *a == k.name) {
                *partial = true;
            }
        }
    }
}

/// Interpret optional OMML boolean properties without accepting malformed values.
fn onoff(n: &Node, key: &[u8], partial: &mut bool) -> bool {
    let Some(k) = n.child(key) else { return false };
    match k.val.as_deref() {
        None | Some("1" | "true" | "on") => true,
        Some("0" | "false" | "off") => false,
        _ => {
            *partial = true;
            false
        }
    }
}

/// Word alternates alignment anchors and spacers (MS-OE376 eqArr).
/// Each row is represented by sequential segments, with the first part
/// right-aligned to the first anchor and the next left-aligned away from it.
/// Only top-level markers are recognized here; nested marker semantics
/// remain partial rather than leaking markers into unrelated math groups.
fn array_row(row: &Node, explicit: bool, partial: &mut bool) -> Vec<Expr> {
    let mut segments = vec![Vec::<Expr>::new()];
    for (ki, k) in row.kids.iter().enumerate() {
        if k.name == b"ctrlPr" {
            continue;
        }
        let mut item = k.clone();
        if item.name == b"r" {
            // Word emits an optional final empty break run between display
            // equations. Other manual breaks need their own layout.
            if explicit && ki + 1 == row.kids.len() && item.child(b"br").is_some() {
                let mut t = String::new();
                item.text(&mut t);
                if t.is_empty()
                    && item
                        .kids
                        .iter()
                        .all(|x| matches!(x.name.as_slice(), b"rPr" | b"br"))
                {
                    continue;
                }
            }
            let aligned = item
                .kids
                .iter_mut()
                .filter(|c| c.name == b"rPr")
                .fold(false, |a, pr| {
                    let b = onoff(pr, b"aln", partial);
                    pr.kids.retain(|c| c.name != b"aln");
                    a | b
                });
            if aligned {
                if explicit {
                    segments.push(Vec::new());
                } else {
                    *partial = true;
                }
            }
            let Expr::Text(t, style) = expr(&item, partial) else {
                unreachable!()
            };
            if explicit {
                segments.last_mut().unwrap().push(Expr::Text(t, style));
            } else {
                for (i, piece) in t.split('&').enumerate() {
                    if i != 0 {
                        if segments.len() >= 33 {
                            *partial = true;
                            break;
                        }
                        segments.push(Vec::new());
                    }
                    if !piece.is_empty() {
                        segments
                            .last_mut()
                            .unwrap()
                            .push(Expr::Text(piece.to_owned(), style));
                    }
                }
            }
        } else {
            if item.name == b"box" {
                if let Some(pr) = item.kids.iter_mut().find(|c| c.name == b"boxPr") {
                    let aligned = onoff(pr, b"aln", partial);
                    if aligned {
                        if explicit && onoff(pr, b"opEmu", partial) {
                            segments.push(Vec::new());
                        } else {
                            *partial = true;
                        }
                    }
                    pr.kids.retain(|c| c.name != b"aln");
                }
            }
            let mut t = String::new();
            item.text(&mut t);
            if !explicit && t.contains('&') {
                *partial = true;
            }
            segments.last_mut().unwrap().push(expr(&item, partial));
        }
        if segments.len() > 33 {
            *partial = true;
            break;
        }
    }
    segments.into_iter().map(Expr::Seq).collect()
}

/// Word uses twips for exact gaps in both directions (MS-OI29500 §22.1.2.93),
/// even though ISO describes exact row spacing in points.
fn matrix_gap(pr: &Node, rule: &[u8], value: &[u8], row: bool, partial: &mut bool) -> MatrixGap {
    let val = pr
        .child(value)
        .and_then(|p| p.val.as_ref())
        .map(|x| x.parse::<u32>().ok().filter(|n| *n <= 12000));
    if matches!(val, Some(None)) {
        *partial = true;
    }
    let v = val.flatten().unwrap_or(0) as f32;
    match pr.child(rule).and_then(|p| p.val.as_deref()) {
        None | Some("0") => MatrixGap::Multiple(1.),
        Some("1") => MatrixGap::Multiple(1.5),
        Some("2") => MatrixGap::Multiple(2.),
        Some("3") if !row || v <= 4800. => MatrixGap::Exact(v / 20.),
        Some("4") if (2. ..=32.).contains(&v) => MatrixGap::Multiple(v * 0.5),
        _ => {
            *partial = true;
            MatrixGap::Multiple(1.)
        }
    }
}

fn expr(n: &Node, partial: &mut bool) -> Expr {
    let empty = || Expr::Text(String::new(), MathStyle::default());
    let elem = |key: &[u8], partial: &mut bool| -> Box<Expr> {
        if n.kids.iter().filter(|k| k.name == key).count() != 1 {
            *partial = true;
        }
        Box::new(n.child(key).map(|k| expr(k, partial)).unwrap_or_else(|| {
            *partial = true;
            empty()
        }))
    };
    match n.name.as_slice() {
        b"oMath" | b"oMathPara" | b"e" | b"num" | b"den" | b"sub" | b"sup" | b"deg" | b"fName"
        | b"lim" => Expr::Seq(
            n.kids
                .iter()
                .filter(|k| k.name != b"oMathParaPr" && k.name != b"ctrlPr")
                .map(|k| expr(k, partial))
                .collect(),
        ),
        b"r" => {
            n.default_properties(&[b"rPr", b"t"], partial);
            let mut style = MathStyle::default();
            for pr in n.kids.iter().filter(|x| x.name == b"rPr") {
                for k in &pr.kids {
                    match (k.name.as_slice(), k.val.as_deref()) {
                        (b"shd", _) => {
                            style.shade = k.paint.shade;
                            *partial |= matches!(style.shade, Some(ParagraphShade::Unsupported));
                        }
                        (b"highlight", _) => {
                            style.highlight = k.paint.highlight;
                            *partial |=
                                matches!(style.highlight, Some(Highlight::Unsupported) | None);
                        }
                        (b"color", _) => {
                            style.color = k.paint.color;
                            style.auto_color = k.paint.auto_color;
                            *partial |= style.color.is_none();
                        }
                        (b"sty", Some("p")) => style.italic = Some(false),
                        (b"scr", Some("roman")) => {}
                        (b"sty", Some("i")) => style.italic = Some(true),
                        (b"sty", Some("b")) => {
                            style.italic = Some(false);
                            style.bold = true;
                        }
                        (b"sty", Some("bi")) => {
                            style.italic = Some(true);
                            style.bold = true;
                        }
                        (b"nor", None | Some("1") | Some("true")) => {
                            style.italic = Some(false);
                            style.normal_text = true;
                        }
                        (b"sz", Some(s)) => {
                            style.sz = s.parse::<u16>().ok();
                            if style.sz.is_none() {
                                *partial = true;
                            }
                        }
                        // Cambria Math is the default math face; Word commonly writes it explicitly.
                        (b"rFonts", _) => {
                            if k.font.as_deref().is_some_and(|v| v != "Cambria Math") {
                                *partial = true;
                            }
                        }
                        (b"i", None | Some("1") | Some("true")) => style.italic = Some(true),
                        (b"i", Some("0" | "false")) => style.italic = Some(false),
                        (b"b", None | Some("1") | Some("true")) => style.bold = true,
                        (b"b", Some("0" | "false")) => style.bold = false,
                        _ => *partial = true,
                    }
                }
            }
            let mut t = String::new();
            n.text(&mut t);
            Expr::Text(t, style)
        }
        b"f" => {
            if let Some(pr) = n.child(b"fPr") {
                pr.default_properties(&[b"ctrlPr", b"type"], partial);
                if pr
                    .child(b"type")
                    .and_then(|k| k.val.as_deref())
                    .is_some_and(|v| v != "bar")
                {
                    *partial = true;
                }
            }
            n.default_properties(&[b"fPr", b"num", b"den"], partial);
            Expr::Frac(elem(b"num", partial), elem(b"den", partial))
        }
        b"sSup" | b"sSub" | b"sSubSup" => {
            let pr = [n.name.as_slice(), b"Pr"].concat();
            if let Some(p) = n.child(&pr) {
                p.default_properties(&[b"ctrlPr"], partial);
            }
            n.default_properties(&[&pr, b"e", b"sub", b"sup"], partial);
            let sub = n.child(b"sub").map(|k| Box::new(expr(k, partial)));
            let sup = n.child(b"sup").map(|k| Box::new(expr(k, partial)));
            if (n.name != b"sSup" && sub.is_none()) || (n.name != b"sSub" && sup.is_none()) {
                *partial = true;
            }
            Expr::Script(elem(b"e", partial), sub, sup)
        }
        b"rad" => {
            let mut hidden = false;
            if let Some(pr) = n.child(b"radPr") {
                pr.default_properties(&[b"ctrlPr", b"degHide"], partial);
                hidden = pr
                    .child(b"degHide")
                    .is_some_and(|k| !matches!(k.val.as_deref(), Some("0" | "false")));
            }
            n.default_properties(&[b"radPr", b"deg", b"e"], partial);
            let deg = if hidden {
                None
            } else {
                n.child(b"deg").and_then(|k| {
                    let mut t = String::new();
                    k.text(&mut t);
                    if t.is_empty() {
                        None
                    } else {
                        Some(Box::new(expr(k, partial)))
                    }
                })
            };
            let e = elem(b"e", partial);
            let mut content = String::new();
            e.chars(&mut content);
            if content.is_empty() {
                *partial = true;
            }
            Expr::Radical(e, deg)
        }
        b"m" => {
            let mut style = MatrixStyle::default();
            if let Some(pr) = n.child(b"mPr") {
                pr.default_properties(
                    &[
                        b"ctrlPr", b"baseJc", b"plcHide", b"mcs", b"cGp", b"cGpRule", b"cSp",
                        b"rSp", b"rSpRule",
                    ],
                    partial,
                );
                style.base = match pr.child(b"baseJc").and_then(|p| p.val.as_deref()) {
                    None | Some("center") => ArrayAlign::Center,
                    Some("top") => ArrayAlign::Top,
                    Some("bot") => ArrayAlign::Bottom,
                    _ => {
                        *partial = true;
                        ArrayAlign::Center
                    }
                };
                onoff(pr, b"plcHide", partial);
                style.col_gap = matrix_gap(pr, b"cGpRule", b"cGp", false, partial);
                style.row_gap = matrix_gap(pr, b"rSpRule", b"rSp", true, partial);
                if let Some(v) = pr.child(b"cSp").and_then(|p| p.val.as_deref()) {
                    match v.parse::<u32>().ok().filter(|n| *n <= 12000) {
                        Some(n) => style.min_col = n as f32 / 20.,
                        _ => *partial = true,
                    }
                }
                if let Some(mcs) = pr.child(b"mcs") {
                    mcs.default_properties(&[b"mc"], partial);
                    for mc in &mcs.kids {
                        mc.default_properties(&[b"mcPr"], partial);
                        let mut count = 1;
                        let mut align = Align::Center;
                        if let Some(p) = mc.child(b"mcPr") {
                            p.default_properties(&[b"count", b"mcJc"], partial);
                            if let Some(v) = p.child(b"count").and_then(|k| k.val.as_deref()) {
                                match v.parse::<usize>().ok().filter(|n| *n > 0 && *n <= 32) {
                                    Some(n) => count = n,
                                    None => *partial = true,
                                }
                            }
                            align = match p.child(b"mcJc").and_then(|k| k.val.as_deref()) {
                                None | Some("center") => Align::Center,
                                Some("left") => Align::Left,
                                Some("right") => Align::Right,
                                _ => {
                                    *partial = true;
                                    Align::Center
                                }
                            };
                        }
                        if style.cols.len() + count > 32 {
                            *partial = true;
                            break;
                        }
                        style.cols.extend(std::iter::repeat_n(align, count));
                    }
                }
            }
            n.default_properties(&[b"mPr", b"mr"], partial);
            let rows: Vec<Vec<Expr>> = n
                .kids
                .iter()
                .filter(|k| k.name == b"mr")
                .take(33)
                .map(|r| {
                    r.default_properties(&[b"e"], partial);
                    r.kids
                        .iter()
                        .take(33)
                        .map(|x| {
                            // Empty placeholders are blank in Word PDF
                            // under both plcHide settings; layout reserves
                            // their space without emitting invented glyphs.
                            expr(x, partial)
                        })
                        .collect()
                })
                .collect();
            if rows.is_empty()
                || rows.len() > 32
                || rows.first().is_none_or(|r| r.is_empty())
                || rows
                    .iter()
                    .any(|r| r.len() != rows[0].len() || r.len() > 32)
                || (!style.cols.is_empty() && style.cols.len() != rows[0].len())
            {
                *partial = true;
            }
            Expr::Matrix(rows, style)
        }

        b"eqArr" => {
            n.default_properties(&[b"eqArrPr", b"e"], partial);
            let mut align = ArrayAlign::Center;
            let mut spacing = 0;
            if let Some(pr) = n.child(b"eqArrPr") {
                pr.default_properties(
                    &[
                        b"ctrlPr", b"baseJc", b"rSp", b"rSpRule", b"objDist", b"maxDist",
                    ],
                    partial,
                );
                if onoff(pr, b"maxDist", partial) || onoff(pr, b"objDist", partial) {
                    *partial = true;
                }
                align = match pr.child(b"baseJc").and_then(|p| p.val.as_deref()) {
                    None | Some("center") => ArrayAlign::Center,
                    Some("top") => ArrayAlign::Top,
                    Some("bot") => ArrayAlign::Bottom,
                    _ => {
                        *partial = true;
                        ArrayAlign::Center
                    }
                };
                spacing = match pr.child(b"rSpRule").and_then(|p| p.val.as_deref()) {
                    None | Some("0") => 0,
                    Some("1") => 1,
                    Some("2") => 2,
                    _ => {
                        *partial = true;
                        0
                    }
                };
                if pr
                    .child(b"rSp")
                    .and_then(|p| p.val.as_deref())
                    .is_some_and(|v| v != "0")
                {
                    *partial = true;
                }
            }
            let rows: Vec<_> = n
                .kids
                .iter()
                .filter(|k| k.name == b"e")
                .take(65)
                .map(|row| array_row(row, false, partial))
                .collect();
            if rows.is_empty() || rows.len() > 64 || rows.iter().any(|r| r.len() != rows[0].len()) {
                // Ragged marker layouts have additional Word rules, not guessed here.
                *partial = true;
            }
            Expr::EquationArray {
                rows,
                align,
                spacing,
                display_group: false,
            }
        }
        b"borderBox" => {
            n.default_properties(&[b"borderBoxPr", b"e"], partial);
            let e = elem(b"e", partial);
            let mut style = BorderBoxStyle::default();
            if let Some(pr) = n.child(b"borderBoxPr") {
                pr.default_properties(
                    &[
                        b"ctrlPr",
                        b"hideTop",
                        b"hideBot",
                        b"hideLeft",
                        b"hideRight",
                        b"strikeH",
                        b"strikeV",
                        b"strikeBLTR",
                        b"strikeTLBR",
                    ],
                    partial,
                );
                style.hide_top = onoff(pr, b"hideTop", partial);
                style.hide_bottom = onoff(pr, b"hideBot", partial);
                style.hide_left = onoff(pr, b"hideLeft", partial);
                style.hide_right = onoff(pr, b"hideRight", partial);
                style.strike_h = onoff(pr, b"strikeH", partial);
                style.strike_v = onoff(pr, b"strikeV", partial);
                style.strike_bltr = onoff(pr, b"strikeBLTR", partial);
                style.strike_tlbr = onoff(pr, b"strikeTLBR", partial);
            }
            let mut t = String::new();
            e.chars(&mut t);
            if t.is_empty() {
                *partial = true;
            }
            Expr::BorderBox(style, e)
        }
        b"box" => {
            n.default_properties(&[b"boxPr", b"e"], partial);
            let e = elem(b"e", partial);
            if let Some(pr) = n.child(b"boxPr") {
                pr.default_properties(&[b"ctrlPr", b"opEmu", b"noBreak", b"aln", b"diff"], partial);
                if onoff(pr, b"aln", partial) || onoff(pr, b"diff", partial) {
                    *partial = true;
                }
                // The formula is already laid out atomically, so noBreak is a no-op.
                onoff(pr, b"noBreak", partial);
                if onoff(pr, b"opEmu", partial) {
                    // The measured Word operator-emulator case is a pair
                    // of equality signs with one exterior relation gap.
                    // Other emulated operators require their own metrics.
                    match &*e {
                        Expr::Seq(xs) if matches!(xs.as_slice(), [Expr::Text(t, _)] if t == "==") =>
                        {
                            let Expr::Text(_, style) = &xs[0] else {
                                unreachable!()
                            };
                            Expr::OperatorBox(*style)
                        }
                        _ => {
                            *partial = true;
                            *e
                        }
                    }
                } else {
                    *e
                }
            } else {
                *e
            }
        }
        b"func" => {
            if let Some(pr) = n.child(b"funcPr") {
                pr.default_properties(&[b"ctrlPr"], partial);
            }
            n.default_properties(&[b"funcPr", b"fName", b"e"], partial);
            let mut name = elem(b"fName", partial);
            name.function_upright();
            let body = elem(b"e", partial);
            let (mut a, mut b) = (String::new(), String::new());
            name.chars(&mut a);
            body.chars(&mut b);
            if a.is_empty() || b.is_empty() {
                *partial = true;
            }
            Expr::Func(name, body)
        }
        b"limLow" | b"limUpp" => {
            let prop = if n.name == b"limLow" {
                b"limLowPr".as_slice()
            } else {
                b"limUppPr".as_slice()
            };
            if let Some(pr) = n.child(prop) {
                pr.default_properties(&[b"ctrlPr"], partial);
            }
            n.default_properties(&[prop, b"e", b"lim"], partial);
            let base = elem(b"e", partial);
            let lim = elem(b"lim", partial);
            let (mut a, mut b) = (String::new(), String::new());
            base.chars(&mut a);
            lim.chars(&mut b);
            if a.is_empty() || b.is_empty() {
                *partial = true;
            }
            Expr::Limit(n.name == b"limUpp", base, lim)
        }
        b"sPre" => {
            if let Some(pr) = n.child(b"sPrePr") {
                pr.default_properties(&[b"ctrlPr"], partial);
            }
            n.default_properties(&[b"sPrePr", b"e", b"sub", b"sup"], partial);
            let base = elem(b"e", partial);
            let sub = elem(b"sub", partial);
            let sup = elem(b"sup", partial);
            let (mut a, mut b, mut c) = (String::new(), String::new(), String::new());
            base.chars(&mut a);
            sub.chars(&mut b);
            sup.chars(&mut c);
            if a.is_empty() || b.is_empty() || c.is_empty() {
                *partial = true;
            }
            Expr::PreScript(base, sub, sup)
        }
        b"nary" => {
            let mut op = '\u{222b}';
            let mut lower_hidden = false;
            let mut upper_hidden = false;
            let mut limits = None;
            let mut grow = true;
            if let Some(pr) = n.child(b"naryPr") {
                pr.default_properties(
                    &[
                        b"ctrlPr", b"chr", b"limLoc", b"grow", b"subHide", b"supHide",
                    ],
                    partial,
                );
                if let Some(v) = pr.child(b"chr").and_then(|k| k.val.as_ref()) {
                    let mut chars = v.chars();
                    if let Some(c) = chars.next() {
                        if chars.next().is_some()
                            || !matches!(
                                c,
                                '\u{222b}'
                                    | '\u{222c}'
                                    | '\u{222d}'
                                    | '\u{222e}'
                                    | '\u{222f}'
                                    | '\u{2230}'
                                    | '\u{2211}'
                                    | '\u{220f}'
                                    | '\u{2210}'
                                    | '\u{22c2}'
                                    | '\u{22c3}'
                                    | '\u{22c0}'
                                    | '\u{22c1}'
                            )
                        {
                            *partial = true;
                        }
                        op = c;
                    } else {
                        *partial = true;
                    }
                }
                if let Some(v) = pr.child(b"limLoc").and_then(|k| k.val.as_deref()) {
                    limits = match v {
                        "undOvr" => Some(true),
                        "subSup" => Some(false),
                        _ => {
                            *partial = true;
                            None
                        }
                    };
                }
                let on = |key: &[u8]| {
                    pr.child(key)
                        .is_some_and(|k| !matches!(k.val.as_deref(), Some("0" | "false")))
                };
                lower_hidden = on(b"subHide");
                upper_hidden = on(b"supHide");
                if let Some(k) = pr.child(b"grow") {
                    grow = !matches!(k.val.as_deref(), Some("0" | "false"));
                }
            }
            n.default_properties(&[b"naryPr", b"sub", b"sup", b"e"], partial);
            let lower = if lower_hidden {
                None
            } else {
                let x = elem(b"sub", partial);
                let mut t = String::new();
                x.chars(&mut t);
                if t.is_empty() {
                    *partial = true;
                    None
                } else {
                    Some(x)
                }
            };
            let upper = if upper_hidden {
                None
            } else {
                let x = elem(b"sup", partial);
                let mut t = String::new();
                x.chars(&mut t);
                if t.is_empty() {
                    *partial = true;
                    None
                } else {
                    Some(x)
                }
            };
            let body = elem(b"e", partial);
            let mut t = String::new();
            body.chars(&mut t);
            if t.is_empty() {
                *partial = true;
            }
            Expr::Nary {
                operator: op,
                body,
                lower,
                upper,
                limits,
                grow,
            }
        }
        b"acc" => {
            let mut mark = '\u{0302}';
            if let Some(pr) = n.child(b"accPr") {
                pr.default_properties(&[b"ctrlPr", b"chr"], partial);
                if let Some(v) = pr.child(b"chr").and_then(|k| k.val.as_ref()) {
                    let mut c = v.chars();
                    mark = match c.next() {
                        Some(ch) if c.next().is_none() => match ch {
                            '^' | '\u{02c6}' => '\u{0302}',
                            '~' | '\u{02dc}' => '\u{0303}',
                            '\u{00af}' => '\u{0304}',
                            '\u{0300}' | '\u{0301}' | '\u{0302}' | '\u{0303}' | '\u{0304}'
                            | '\u{0306}' | '\u{0307}' | '\u{0308}' | '\u{030c}' | '\u{20d7}'
                            | '\u{20d6}' | '\u{20e1}' => ch,
                            _ => {
                                *partial = true;
                                ch
                            }
                        },
                        _ => {
                            *partial = true;
                            mark
                        }
                    };
                }
            }
            n.default_properties(&[b"accPr", b"e"], partial);
            let e = elem(b"e", partial);
            let mut t = String::new();
            e.chars(&mut t);
            if t.is_empty() {
                *partial = true;
            }
            Expr::Accent(mark, e)
        }
        b"groupChr" => {
            n.default_properties(&[b"groupChrPr", b"e"], partial);
            let mut mark = '\u{23df}';
            let mut above = false;
            let mut align_top = true;
            if let Some(pr) = n.child(b"groupChrPr") {
                pr.default_properties(&[b"ctrlPr", b"chr", b"pos", b"vertJc"], partial);
                if let Some(v) = pr.child(b"chr").and_then(|x| x.val.as_deref()) {
                    let mut c = v.chars();
                    match c.next() {
                        Some(ch)
                            if c.next().is_none()
                                && matches!(
                                    ch,
                                    '\u{23de}'
                                        | '\u{23df}'
                                        | '\u{23dc}'
                                        | '\u{23dd}'
                                        | '\u{2190}'
                                        | '\u{2192}'
                                        | '\u{2194}'
                                ) =>
                        {
                            mark = ch
                        }
                        _ => *partial = true,
                    }
                }
                above = match pr.child(b"pos").and_then(|x| x.val.as_deref()) {
                    None | Some("bot") => false,
                    Some("top") => true,
                    _ => {
                        *partial = true;
                        false
                    }
                };
                if let Some(p) = pr.child(b"vertJc") {
                    align_top = match p.val.as_deref() {
                        None | Some("bot") => false,
                        Some("top") => true,
                        _ => {
                            *partial = true;
                            true
                        }
                    };
                }
            }
            let body = elem(b"e", partial);
            let mut text = String::new();
            body.chars(&mut text);
            if text.is_empty()
                || (above && matches!(mark, '\u{23df}' | '\u{23dd}'))
                || (!above && matches!(mark, '\u{23de}' | '\u{23dc}'))
                || (above == align_top && !matches!(mark, '\u{23de}' | '\u{23df}'))
                || mark == '\u{2194}'
            {
                *partial = true;
            }
            Expr::GroupChar {
                mark,
                above,
                align_top,
                body,
            }
        }
        b"bar" => {
            let mut above = true;
            if let Some(pr) = n.child(b"barPr") {
                pr.default_properties(&[b"ctrlPr", b"pos"], partial);
                if let Some(v) = pr.child(b"pos").and_then(|k| k.val.as_deref()) {
                    match v {
                        "top" => above = true,
                        "bot" => above = false,
                        _ => *partial = true,
                    }
                }
            }
            n.default_properties(&[b"barPr", b"e"], partial);
            let e = elem(b"e", partial);
            let mut t = String::new();
            e.chars(&mut t);
            if t.is_empty() {
                *partial = true;
            }
            Expr::Bar(above, e)
        }
        b"d" => {
            let mut style = DelimiterStyle {
                begin: "(".into(),
                end: ")".into(),
                // Word draws/extracts its default separator as the math bar.
                // Explicit U+2502 remains the distinct box-drawing character.
                separator: "|".into(),
                grow: true,
                match_shape: false,
            };
            if let Some(pr) = n.child(b"dPr") {
                pr.default_properties(
                    &[b"ctrlPr", b"begChr", b"endChr", b"sepChr", b"grow", b"shp"],
                    partial,
                );
                for (key, target) in [
                    (b"begChr".as_slice(), &mut style.begin),
                    (b"endChr".as_slice(), &mut style.end),
                    (b"sepChr".as_slice(), &mut style.separator),
                ] {
                    // Absent element has a nonempty default; an element
                    // present without m:val explicitly suppresses the mark.
                    if let Some(k) = pr.child(key) {
                        *target = k.val.clone().unwrap_or_default();
                    }
                    if target.chars().count() > 1 {
                        *partial = true;
                    }
                }
                if pr.child(b"grow").is_some() {
                    style.grow = onoff(pr, b"grow", partial);
                }
                style.match_shape = match pr.child(b"shp").and_then(|k| k.val.as_deref()) {
                    None | Some("centered") => false,
                    Some("match") => true,
                    _ => {
                        *partial = true;
                        false
                    }
                };
            }
            n.default_properties(&[b"dPr", b"e"], partial);
            let mut items: Vec<_> = n
                .kids
                .iter()
                .filter(|x| x.name == b"e")
                .map(|x| expr(x, partial))
                .collect();
            if items.is_empty() || (style.match_shape && !style.grow) {
                *partial = true;
            }
            if items.len() == 1 && style.grow && !style.match_shape {
                // Preserve geometry of previously verified single-operand
                // expressions. Extended delimiters use the richer path.
                Expr::Delim(style.begin, style.end, Box::new(items.pop().unwrap()))
            } else {
                if !matches!(style.separator.as_str(), "" | "|" | "│" | "‖" | "," | ":") {
                    *partial = true;
                }
                for mark in [&style.begin, &style.end] {
                    if !matches!(
                        mark.as_str(),
                        "" | "("
                            | ")"
                            | "["
                            | "]"
                            | "{"
                            | "}"
                            | "|"
                            | "‖"
                            | "⌊"
                            | "⌋"
                            | "⌈"
                            | "⌉"
                            | "⟨"
                            | "⟩"
                    ) {
                        *partial = true;
                    }
                }
                Expr::StructuredDelim(style, items)
            }
        }
        _ => {
            *partial = true;
            let mut t = String::new();
            n.text(&mut t);
            Expr::Text(t, MathStyle::default())
        }
    }
}

impl Expr {
    fn function_upright(&mut self) {
        match self {
            Expr::Text(_, s) => {
                if s.italic.is_none() {
                    s.italic = Some(false);
                }
            }
            Expr::Seq(xs) => {
                for x in xs {
                    x.function_upright();
                }
            }
            Expr::Script(b, ..) | Expr::Limit(_, b, _) => b.function_upright(),
            _ => {}
        }
    }
    /// Characters needed for font loading and semantic fallback checks.
    pub fn chars(&self, out: &mut String) {
        match self {
            Expr::Text(t, _) => {
                out.extend(t.chars().map(|c| if c == '-' { '\u{2212}' } else { c }))
            }
            Expr::Seq(xs) => {
                for x in xs {
                    x.chars(out);
                }
            }
            Expr::Display(x) | Expr::BorderBox(_, x) => x.chars(out),
            Expr::OperatorBox(_) => out.push_str("=="),
            Expr::Frac(a, b) => {
                a.chars(out);
                b.chars(out);
            }
            Expr::Script(b, s, t) => {
                b.chars(out);
                if let Some(s) = s {
                    s.chars(out);
                }
                if let Some(t) = t {
                    t.chars(out);
                }
            }
            Expr::Radical(b, d) => {
                out.push('\u{221a}');
                if let Some(d) = d {
                    d.chars(out);
                }
                b.chars(out);
            }
            Expr::Matrix(rows, _) | Expr::EquationArray { rows, .. } => {
                for r in rows {
                    for x in r {
                        x.chars(out);
                    }
                }
            }
            Expr::Delim(b, e, x) => {
                out.push_str(b);
                x.chars(out);
                out.push_str(e);
            }
            Expr::StructuredDelim(style, items) => {
                out.push_str(&style.begin);
                for (i, item) in items.iter().enumerate() {
                    if i != 0 {
                        out.push_str(&style.separator);
                    }
                    item.chars(out);
                }
                out.push_str(&style.end);
            }
            Expr::Nary {
                operator,
                body,
                lower,
                upper,
                ..
            } => {
                out.push(*operator);
                if let Some(a) = lower {
                    a.chars(out);
                }
                if let Some(a) = upper {
                    a.chars(out);
                }
                body.chars(out);
            }
            Expr::Accent(mark, e) => {
                e.chars(out);
                out.push(*mark);
            }
            Expr::Bar(_, e) => e.chars(out),
            Expr::GroupChar { mark, body, .. } => {
                body.chars(out);
                out.push(*mark);
            }
            Expr::Func(n, e) => {
                n.chars(out);
                e.chars(out);
            }
            Expr::Limit(_, b, l) => {
                b.chars(out);
                l.chars(out);
            }
            Expr::PreScript(b, lo, hi) => {
                lo.chars(out);
                hi.chars(out);
                b.chars(out);
            }
        }
    }
}

/// Consume exactly the outer formula. The limits cap recursive layout complexity.
pub(crate) fn read(
    r: &mut Reader<'_>,
    start: &BytesStart<'_>,
    theme: &Theme,
) -> (Expr, bool, Option<Align>) {
    let mut stack = vec![Node::start(start, theme)];
    let mut count = 1usize;
    let mut depth = 1usize;
    let mut overflow = false;
    let mut fallback = String::new();
    let mut in_t = false;
    while let Ok(ev) = r.read_event() {
        match ev {
            Event::Start(e) => {
                depth += 1;
                count += 1;
                in_t = e.local_name().as_ref() == b"t";
                if count > 8192 || depth > 48 {
                    overflow = true;
                }
                if !overflow {
                    stack.push(Node::start(&e, theme));
                }
            }
            Event::Empty(e) => {
                count += 1;
                if count > 8192 {
                    overflow = true;
                }
                if !overflow {
                    stack.last_mut().unwrap().kids.push(Node::start(&e, theme));
                }
            }
            Event::Text(t) => {
                if in_t {
                    let s = unescape(&String::from_utf8_lossy(t.as_ref()));
                    if fallback.len().saturating_add(s.len()) <= 1024 * 1024 {
                        fallback.push_str(&s);
                    } else {
                        overflow = true;
                    }
                    if !overflow {
                        stack.last_mut().unwrap().text.push_str(&s);
                    }
                }
            }
            Event::CData(t) => {
                if in_t {
                    let s = String::from_utf8_lossy(t.as_ref());
                    if fallback.len().saturating_add(s.len()) <= 1024 * 1024 {
                        fallback.push_str(&s);
                    } else {
                        overflow = true;
                    }
                    if !overflow {
                        stack.last_mut().unwrap().text.push_str(&s);
                    }
                }
            }
            Event::End(_) => {
                in_t = false;
                depth -= 1;
                if depth == 0 {
                    if overflow {
                        break;
                    }
                    let root = stack.pop().unwrap();
                    let mut partial = false;
                    let mut align = None;
                    if root.name == b"oMathPara" {
                        align = Some(Align::Center);
                        if let Some(pr) = root.child(b"oMathParaPr") {
                            pr.default_properties(&[b"jc"], &mut partial);
                            align = match pr.child(b"jc").and_then(|x| x.val.as_deref()) {
                                None | Some("center" | "centerGroup") => Some(Align::Center),
                                Some("left") => Some(Align::Left),
                                Some("right") => Some(Align::Right),
                                _ => {
                                    partial = true;
                                    Some(Align::Center)
                                }
                            };
                        }
                    }
                    let count = root.kids.iter().filter(|k| k.name == b"oMath").count();
                    if root.name == b"oMathPara" && count == 0 {
                        partial = true;
                    }
                    let mut x = if root.name == b"oMathPara" && count > 1 {
                        root.default_properties(&[b"oMathParaPr", b"oMath"], &mut partial);
                        if root
                            .child(b"oMathParaPr")
                            .and_then(|p| p.child(b"jc"))
                            .and_then(|p| p.val.as_deref())
                            .is_some_and(|v| v != "centerGroup")
                        {
                            partial = true;
                        }
                        let eqs: Vec<_> = root.kids.iter().filter(|k| k.name == b"oMath").collect();
                        if count > 64
                            || !eqs.iter().take(count - 1).all(|eq| {
                                eq.kids
                                    .last()
                                    .is_some_and(|r| r.name == b"r" && r.child(b"br").is_some())
                            })
                        {
                            partial = true;
                        }
                        let rows: Vec<_> = eqs
                            .iter()
                            .map(|eq| array_row(eq, true, &mut partial))
                            .collect();
                        if rows.iter().any(|r| r.len() != 2) {
                            partial = true;
                        }
                        Expr::EquationArray {
                            rows,
                            align: ArrayAlign::Center,
                            spacing: 0,
                            display_group: true,
                        }
                    } else {
                        expr(&root, &mut partial)
                    };
                    if align.is_some() {
                        x = Expr::Display(Box::new(x));
                    }
                    let mut visible = String::new();
                    x.chars(&mut visible);
                    if visible.is_empty() {
                        partial = true;
                    }
                    if partial {
                        return (Expr::Text(fallback, MathStyle::default()), true, align);
                    }
                    return (x, false, align);
                }
                if !overflow {
                    let n = stack.pop().unwrap();
                    stack.last_mut().unwrap().kids.push(n);
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    (Expr::Text(fallback, MathStyle::default()), true, None)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn parse(xml: &str) -> (Expr, bool, Option<Align>) {
        let mut r = crate::xml::reader(xml);
        let Event::Start(e) = r.read_event().unwrap() else {
            panic!("root")
        };
        read(&mut r, &e, &Theme::default())
    }
    #[test]
    fn recognizes_fractions_scripts_radicals_and_matrix_cells() {
        let (x,partial,align)=parse("<m:oMathPara><m:oMath><m:f><m:num><m:r><m:t>1</m:t></m:r></m:num><m:den><m:sSup><m:e><m:r><m:t>x</m:t></m:r></m:e><m:sup><m:r><m:t>2</m:t></m:r></m:sup></m:sSup></m:den></m:f><m:rad><m:deg><m:r><m:t>3</m:t></m:r></m:deg><m:e><m:r><m:t>7</m:t></m:r></m:e></m:rad><m:m><m:mr><m:e><m:r><m:t>a</m:t></m:r></m:e><m:e><m:r><m:t>b</m:t></m:r></m:e></m:mr><m:mr><m:e><m:r><m:t>c</m:t></m:r></m:e><m:e><m:r><m:t>d</m:t></m:r></m:e></m:mr></m:m></m:oMath></m:oMathPara>");
        assert!(!partial);
        assert_eq!(align, Some(Align::Center));
        let mut out = String::new();
        x.chars(&mut out);
        assert_eq!(out, "1x2\u{221a}37abcd");
    }
    #[test]
    fn multi_delimiter_preserves_recursive_operands_and_real_separator() {
        let (x, partial, _) = parse("<m:oMath><m:d><m:e><m:r><m:t>a</m:t></m:r></m:e><m:e><m:f><m:num><m:r><m:t>b</m:t></m:r></m:num><m:den><m:r><m:t>c</m:t></m:r></m:den></m:f></m:e></m:d></m:oMath>");
        assert!(!partial);
        let Expr::Seq(xs) = &x else {
            panic!("sequence")
        };
        let Expr::StructuredDelim(style, operands) = &xs[0] else {
            panic!("delimiter")
        };
        assert_eq!(style.separator, "|");
        assert!(style.grow);
        assert!(matches!(&operands[1], Expr::Seq(xs) if matches!(xs.as_slice(), [Expr::Frac(..)])));
        let mut out = String::new();
        x.chars(&mut out);
        assert_eq!(out, "(a|bc)");
    }
    #[test]
    fn delimiter_suppression_no_grow_and_unknown_separator() {
        let (x, partial, _) = parse("<m:oMath><m:d><m:dPr><m:begChr/><m:endChr m:val=''/><m:sepChr/><m:grow m:val='false'/></m:dPr><m:e><m:r><m:t>a</m:t></m:r></m:e><m:e><m:r><m:t>b</m:t></m:r></m:e></m:d></m:oMath>");
        assert!(!partial);
        let Expr::Seq(xs) = &x else {
            panic!("sequence")
        };
        let Expr::StructuredDelim(style, _) = &xs[0] else {
            panic!("delimiter")
        };
        assert!(!style.grow);
        assert_eq!(
            (&style.begin, &style.end, &style.separator),
            (&String::new(), &String::new(), &String::new())
        );
        let mut out = String::new();
        x.chars(&mut out);
        assert_eq!(out, "ab");
        let (x, partial, _) = parse("<m:oMath><m:d><m:dPr><m:sepChr m:val='?' /></m:dPr><m:e><m:r><m:t>left</m:t></m:r></m:e><m:e><m:r><m:t>right</m:t></m:r></m:e></m:d></m:oMath>");
        assert!(partial);
        let mut out = String::new();
        x.chars(&mut out);
        // The parser's global partial fallback preserves all textual operands.
        assert_eq!(out, "leftright");
    }
    #[test]
    fn unsupported_formula_keeps_operand_text() {
        let (x, partial, _) = parse(
            "<m:oMath><m:phant><m:e><m:r><m:t>preserved</m:t></m:r></m:e></m:phant></m:oMath>",
        );
        assert!(partial);
        let mut out = String::new();
        x.chars(&mut out);
        assert_eq!(out, "preserved");
    }
    #[test]
    fn real_word_control_properties_and_run_sizes() {
        let (x,partial,_)=parse("<m:oMath><m:sSup><m:sSupPr><m:ctrlPr><w:rPr><w:rFonts w:ascii='Cambria Math'/><w:sz w:val='24'/></w:rPr></m:ctrlPr></m:sSupPr><m:e><m:r><w:rPr><w:rFonts w:ascii='Cambria Math'/><w:sz w:val='24'/></w:rPr><m:t>x</m:t></m:r><m:ctrlPr><w:rPr><w:i/></w:rPr></m:ctrlPr></m:e><m:sup><m:r><m:t>2</m:t></m:r></m:sup></m:sSup></m:oMath>");
        assert!(!partial);
        let mut out = String::new();
        x.chars(&mut out);
        assert_eq!(out, "x2");
    }
    #[test]
    fn depth_is_bounded_and_fallback_keeps_text() {
        let xml = format!(
            "<m:oMath>{}<m:r><m:t>keep</m:t></m:r>{}</m:oMath>",
            "<m:e>".repeat(100),
            "</m:e>".repeat(100)
        );
        let (x, partial, _) = parse(&xml);
        assert!(partial);
        let mut out = String::new();
        x.chars(&mut out);
        assert_eq!(out, "keep");
    }

    #[test]
    fn native_nary_explicit_limits_and_markers() {
        let (x,partial,_)=parse("<m:oMath><m:nary><m:naryPr><m:chr m:val='&#x2211;'/><m:limLoc m:val='undOvr'/></m:naryPr><m:sub><m:r><m:t>i=1</m:t></m:r></m:sub><m:sup><m:r><m:t>n</m:t></m:r></m:sup><m:e><m:r><m:t>x</m:t></m:r></m:e></m:nary></m:oMath>");
        assert!(!partial);
        let mut text = String::new();
        x.chars(&mut text);
        assert_eq!(text, "\u{2211}i=1nx");
    }
    #[test]
    fn native_accent_bar_and_unknown_fallback() {
        let(x,partial,_)=parse("<m:oMath><m:acc><m:accPr><m:chr m:val='&#x0302;'/></m:accPr><m:e><m:r><m:t>x</m:t></m:r></m:e></m:acc><m:bar><m:barPr><m:pos m:val='bot'/></m:barPr><m:e><m:r><m:t>y</m:t></m:r></m:e></m:bar></m:oMath>");
        assert!(!partial);
        let mut text = String::new();
        x.chars(&mut text);
        assert_eq!(text, "x\u{302}y");
        let(x,partial,_)=parse("<m:oMath><m:acc><m:accPr><m:chr m:val='&#x2603;'/></m:accPr><m:e><m:r><m:t>keep</m:t></m:r></m:e></m:acc></m:oMath>");
        assert!(partial);
        let mut text = String::new();
        x.chars(&mut text);
        assert_eq!(text, "keep");
    }

    #[test]
    fn functions_limits_and_left_scripts() {
        let(x,partial,_)=parse("<m:oMath><m:func><m:fName><m:r><m:t>sin</m:t></m:r></m:fName><m:e><m:r><m:t>x</m:t></m:r></m:e></m:func><m:limLow><m:e><m:r><m:t>lim</m:t></m:r></m:e><m:lim><m:r><m:t>x&#x2192;0</m:t></m:r></m:lim></m:limLow><m:sPre><m:sub><m:r><m:t>6</m:t></m:r></m:sub><m:sup><m:r><m:t>14</m:t></m:r></m:sup><m:e><m:r><m:t>C</m:t></m:r></m:e></m:sPre></m:oMath>");
        assert!(!partial);
        let mut text = String::new();
        x.chars(&mut text);
        assert_eq!(text, "sinxlimx\u{2192}0614C");
    }
    #[test]
    fn equation_array_alignment_markers_are_not_printed() {
        let(x,partial,_)=parse("<m:oMath><m:eqArr><m:e><m:r><m:t>a&amp;=b&amp;c&amp;=d</m:t></m:r></m:e><m:e><m:r><m:t>e&amp;=f&amp;g&amp;=h</m:t></m:r></m:e></m:eqArr></m:oMath>");
        assert!(!partial);
        let mut text = String::new();
        x.chars(&mut text);
        assert_eq!(text, "a=bc=de=fg=h");
    }
    #[test]
    fn unsupported_array_layout_preserves_text() {
        let(x,partial,_)=parse("<m:oMath><m:eqArr><m:eqArrPr><m:maxDist/></m:eqArrPr><m:e><m:r><m:t>retain</m:t></m:r></m:e></m:eqArr></m:oMath>");
        assert!(partial);
        let mut text = String::new();
        x.chars(&mut text);
        assert_eq!(text, "retain");
        let(x,partial,_)=parse("<m:oMath><m:eqArr><m:e><m:r><m:t>a</m:t></m:r></m:e><m:e><m:r><m:rPr><m:aln/></m:rPr><m:t>b</m:t></m:r></m:e></m:eqArr></m:oMath>");
        assert!(partial);
        let mut text = String::new();
        x.chars(&mut text);
        assert_eq!(text, "ab");
    }
    #[test]
    fn plain_box_and_aligned_display_group() {
        let(x,partial,_)=parse("<m:oMathPara><m:oMath><m:r><m:t>a</m:t></m:r><m:r><m:rPr><m:aln/></m:rPr><m:t>=b</m:t></m:r><m:r><w:br/></m:r></m:oMath><m:oMath><m:r><m:t>c</m:t></m:r><m:box><m:boxPr><m:opEmu/><m:aln/></m:boxPr><m:e><m:r><m:t>==</m:t></m:r></m:e></m:box><m:box><m:e><m:r><m:t>d</m:t></m:r></m:e></m:box></m:oMath></m:oMathPara>");
        assert!(!partial);
        let mut text = String::new();
        x.chars(&mut text);
        assert_eq!(text, "a=bc==d");
    }
    #[test]
    fn border_box_flags_and_operand_preservation() {
        let(x,partial,_)=parse("<m:oMath><m:borderBox><m:borderBoxPr><m:hideTop/><m:hideBot m:val='0'/><m:strikeV m:val='true'/><m:strikeBLTR/></m:borderBoxPr><m:e><m:r><m:t>a=b</m:t></m:r></m:e></m:borderBox></m:oMath>");
        assert!(!partial);
        let Expr::Seq(xs) = &x else { panic!("seq") };
        let Expr::BorderBox(style, _) = &xs[0] else {
            panic!("border")
        };
        assert!(style.hide_top);
        assert!(!style.hide_bottom);
        assert!(style.strike_v && style.strike_bltr);
        assert!(!style.strike_h && !style.strike_tlbr);
        let mut text = String::new();
        x.chars(&mut text);
        assert_eq!(text, "a=b");

        let(x,partial,_)=parse("<m:oMath><m:borderBox><m:borderBoxPr><m:hideTop m:val='invalid'/></m:borderBoxPr><m:e><m:r><m:t>keep</m:t></m:r></m:e></m:borderBox></m:oMath>");
        assert!(partial);
        let mut text = String::new();
        x.chars(&mut text);
        assert_eq!(text, "keep");
    }
    #[test]
    fn matrix_columns_group_count_and_spacing_rules() {
        let(x,partial,_)=parse("<m:oMath><m:m><m:mPr><m:baseJc m:val='bot'/><m:cGpRule m:val='3'/><m:cGp m:val='120'/><m:rSpRule m:val='2'/><m:cSp m:val='600'/><m:mcs><m:mc><m:mcPr><m:count m:val='2'/><m:mcJc m:val='right'/></m:mcPr></m:mc><m:mc><m:mcPr><m:mcJc m:val='left'/></m:mcPr></m:mc></m:mcs></m:mPr><m:mr><m:e><m:r><m:rPr><m:scr m:val='roman'/></m:rPr><m:t>1</m:t></m:r></m:e><m:e/><m:e><m:r><m:t>3</m:t></m:r></m:e></m:mr><m:mr><m:e/><m:e><m:r><m:t>5</m:t></m:r></m:e><m:e><m:r><m:t>6</m:t></m:r></m:e></m:mr></m:m></m:oMath>");
        assert!(!partial);
        let Expr::Seq(xs) = &x else { panic!("seq") };
        let Expr::Matrix(rows, style) = &xs[0] else {
            panic!("matrix")
        };
        assert_eq!(rows.len(), 2);
        assert!(matches!(style.base, ArrayAlign::Bottom));
        assert_eq!(style.cols, vec![Align::Right, Align::Right, Align::Left]);
        assert!(matches!(style.col_gap,MatrixGap::Exact(v) if v==6.));
        assert!(matches!(style.row_gap,MatrixGap::Multiple(v) if v==2.));
        assert_eq!(style.min_col, 30.);
        let mut text = String::new();
        x.chars(&mut text);
        assert_eq!(text, "1356");
    }
    #[test]
    fn unverified_matrix_spacing_and_bad_count_are_partial() {
        for pr in [
            "<m:rSpRule m:val='3'/><m:rSp m:val='5000'/>",
            "<m:cSp m:val='99999'/>",
            "<m:mcs><m:mc><m:mcPr><m:count m:val='99'/></m:mcPr></m:mc></m:mcs>",
        ] {
            let xml=format!("<m:oMath><m:m><m:mPr>{pr}</m:mPr><m:mr><m:e><m:r><m:t>keep</m:t></m:r></m:e></m:mr></m:m></m:oMath>");
            let (x, partial, _) = parse(&xml);
            assert!(partial);
            let mut text = String::new();
            x.chars(&mut text);
            assert_eq!(text, "keep");
        }
    }
    #[test]
    fn group_character_defaults_and_explicit_placement() {
        let(x,partial,_)=parse("<m:oMath><m:groupChr><m:e><m:r><m:t>a+b</m:t></m:r></m:e></m:groupChr><m:groupChr><m:groupChrPr><m:chr m:val='&#x23DE;'/><m:pos m:val='top'/><m:vertJc m:val='bot'/></m:groupChrPr><m:e><m:r><m:t>c+d</m:t></m:r></m:e></m:groupChr></m:oMath>");
        assert!(!partial);
        let Expr::Seq(xs) = &x else { panic!("seq") };
        assert!(matches!(
            &xs[0],
            Expr::GroupChar {
                mark: '\u{23df}',
                above: false,
                align_top: true,
                ..
            }
        ));
        assert!(matches!(
            &xs[1],
            Expr::GroupChar {
                mark: '\u{23de}',
                above: true,
                align_top: false,
                ..
            }
        ));
        let mut text = String::new();
        x.chars(&mut text);
        assert_eq!(text, "a+b\u{23df}c+d\u{23de}");
    }
    #[test]
    fn group_character_unknown_preserves_operand() {
        let(x,partial,_)=parse("<m:oMath><m:groupChr><m:groupChrPr><m:chr m:val='&#x2603;'/></m:groupChrPr><m:e><m:r><m:t>retain</m:t></m:r></m:e></m:groupChr></m:oMath>");
        assert!(partial);
        let mut text = String::new();
        x.chars(&mut text);
        assert_eq!(text, "retain");
    }
}
