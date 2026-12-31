<div align="center">

<img src="../assets/logo.svg" width="112" alt="Ream logo">

# Ream

**Conversion déterministe de `.docx` en `.pdf` dans un seul binaire natif.**

Moteur de mise en page en Rust pur, sous-ensembleur TrueType/CFF et générateur PDF 1.7 — sans Office, LibreOffice ni navigateur.

[![CI](https://github.com/tanlei888/ream/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/tanlei888/ream/actions/workflows/ci.yml) [![Platform](https://img.shields.io/badge/platform-Windows%20%7C%20Linux%20%7C%20macOS-lightgrey)](#démarrage-rapide) [![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue)](../../LICENSE-MIT) [![Rust](https://img.shields.io/badge/rust-stable%20%C2%B7%20edition%202021-orange?logo=rust)](https://www.rust-lang.org/) [![Unsafe code](https://img.shields.io/badge/unsafe-forbidden-success)](../../Cargo.toml)

[English](../../README.md) | [简体中文](README.zh-CN.md) | [繁體中文](README.zh-TW.md) | [日本語](README.ja.md) | [한국어](README.ko.md)<br>
[Español](README.es.md) | **Français** | [Deutsch](README.de.md) | [Русский](README.ru.md) | [Português (BR)](README.pt-BR.md)

[Fonctionnalités](#fonctionnalités) · [Architecture](#architecture) · [Démarrage rapide](#démarrage-rapide) · [Mesures](#mesures) · [Pagination](#modèle-de-pagination) · [Limites connues](#limites-connues)

</div>

---

Ream convertit `.docx` en PDF 1.7 à partir d'un unique binaire natif allégé. Lecture du conteneur, cascade de styles, résolution des polices, mise en page, sous-ensemble et écriture PDF résident dans `ream-core`, qui lie **4 crates directs** (`zip` avec `deflate` seul, `quick-xml`, `ttf-parser` et `miniz_oxide` ; 16 crates externes dans l'arbre de dépendances normales). Avec `unsafe_code = "forbid"` sur tout le workspace et des parcours ordonnés (`BTreeSet`/`BTreeMap`), des conversions répétées de la même entrée avec les mêmes polices donnent des PDF identiques octet pour octet. Les mesures actuelles par plateforme sont publiées dans le [README en anglais](../../README.md#benchmarks).

Avant d'écrire le PDF, Ream vérifie les permissions d'incorporation des polices réellement utilisées. Si l'autorisation d'incorporer les contours ou un sous-ensemble manque ou ne peut pas être vérifiée, la conversion échoue au lieu de substituer silencieusement une police. Voir les [permissions d'incorporation et les limites des anciennes polices](../font-embedding.md).

![Word vs Ream on page 1 of zh-10p](../assets/preview-word-vs-ream.png)

À gauche : PDF de référence exporté par Word (`ExportAsFixedFormat`). À droite : binaire de publication Ream avec la résolution de polices par défaut (sans `--font`). Les deux pages portent les mêmes caractères non blancs ; le nombre de pages concorde sur les 14 pages de `zh-10p`.

## Fonctionnalités

Les précisions du tableau comprennent des essais de développement antérieurs. Le périmètre vérifié à jour est décrit dans le [README en anglais](../../README.md#capabilities) et le [journal des modifications](../../CHANGELOG.md).

| Domaine | Prise en charge |
|---|---|
| Structure du document | Sections multiples avec taille de page, marges et orientation propres (`sectPr`) ; `docDefaults` et héritage des styles de paragraphe, caractère et tableau via `basedOn`. Les chaînes de `keepNext` ne sont déplacées vers la page suivante depuis leur début non entamé que si la chaîne ne tient pas sur la page courante, et restent liées à travers les tableaux dont la dernière ligne utilise `keepNext`. Les sauts de page forcés dans un paragraphe (`w:br` de type page) découpent le texte exactement à la position du saut, et `w:contextualSpacing` s'applique aussi entre les paragraphes utilisant le style par défaut. `w:type` prend en charge `nextPage`, `continuous`, `oddPage` et `evenPage` pour le début d'une section : `oddPage` et `evenPage` commencent toujours une nouvelle page et insèrent une page blanche de transition sans en-tête ni pied de page (avec la géométrie de page de la nouvelle section) lorsque la parité du numéro de page suivant ne correspond pas. `evenAndOddHeaders` choisit les emplacements d'en-tête et de pied selon la parité du numéro imprimé ; une première section commençant par `evenPage` décale son numéro imprimé à 2 sans ajouter de page PDF ; et une rupture de section non continue en fin de document suivie d'une section finale sans bloc de corps produit quand même la page de cette section avec son en-tête et son pied. Sur 36 sondes exportées par Word sans reprise de numérotation (sauts pair/impair, en-têtes pairs/impairs, décalage initial, chaînes de sections vides et section finale vide), les 36/36 correspondent à Word en nombre de pages et en géométrie, et les 95/95 pages atteignent un indice de Dice de 100.00% sur les caractères non blancs. Pour `w:pgNumType`, `w:start` réinitialise le numéro `PAGE` imprimé (y compris `start="0"` qui affiche `0`) et l'ajuste vers le haut selon la parité `oddPage`/`evenPage` sans insérer de page blanche physique ; `w:fmt` accepte `decimal`, `lowerRoman`, `upperRoman`, `lowerLetter` (par exemple `z`, `aa`, `bb`), `upperLetter` et `decimalZero`, et revient à `decimal` dans les sections qui l'omettent. Les sections `continuous` partageant une page ignorent `pgNumType`. Dans les en-têtes et pieds de page, `NUMPAGES` est le total physique en décimal et `SECTIONPAGES` le nombre de pages physiques de la section courante en décimal ; `titlePg` sélectionne l'emplacement première page sur la première page propre de chaque section (une section `continuous` partageant une page conserve l'en-tête et le pied de la section précédente), et `PAGEREF` suit par défaut le format de numérotation de la page cible ou les commutateurs `\* arabic`/`roman`/`ROMAN`/`alphabetic`/`ALPHABETIC`. Vérifié avec `ExportAsFixedFormat` de Word : les 4 sondes de reprise de parité `pgNumType start` (10/10 pages) et les 26 sondes dédiées `pgNumType`/`titlePg`/`SECTIONPAGES`/`PAGEREF` (76/76 pages) correspondent à Word en nombre de pages et atteignent 100.00% de Dice de caractères non blancs par page, de même que les 8 sondes de section finale vide (16/16 pages). |
| Style des caractères | Taille, `w:color` (`auto` interrompt l'héritage de couleur du style), gras, italique, `w:caps`, soulignement et barré sur runs latins, CJK et multialphabet. La couleur s'applique au fond des glyphes, aux contours de gras synthétique et aux filets ; les vraies fontes grasses/italiques sont utilisées quand elles existent, sinon contour PDF et cisaillement. Les exposants et indices `w:vertAlign` suivent la police de dessin de chaque glyphe : les fontes latines utilisent 65 % arrondi au demi-point avec une élévation `base - size`, les fontes CJK (couvrant les Han comme DengXian ou SimSun) utilisent la moitié du corps arrondi au point entier (plancher 2 pt), avec une élévation égale au corps de l'indice et une chute `(round(base / 8) × 0.5).max(0.5)`, sans agrandir la boîte de ligne par `vertAlign` seul. `w:position` (demi-points, positif vers le haut) déplace les lignes de base de `val/2` pt sans changer le corps (additif avec l'élévation `vertAlign`, lu depuis `rPr` direct, `rPr` de marque de paragraphe et styles de caractère avec remplacement `0`). Les lignes avec des runs positionnés dans le corps et les cellules construisent une enveloppe commune à partir des boîtes de demi-interligne des glyphes normaux et des boîtes décalées des glyphes positionnés : `auto` hors grille augmente de `(up + down - font_lh).max(0)`, `atLeast` prend `max(spaced_min, up + down)`, `multiple` ajoute l'excédent d'enveloppe une fois à la hauteur multipliée, les lignes sur grille arrondissent `up + down` au multiple supérieur du pas de grille et le test de tenue en page utilise le bas réel du texte. `lineRule="exact"` conserve la hauteur de boîte fixe `H` sans alignement sur `docGrid` (indépendant de `w:snapToGrid`), place les lignes de base ordinaires à `0.8 × H` sous le haut de la boîte de ligne dans le corps, les en-têtes, les pieds et les cellules, puis déplace de là les glyphes positionnés de `rise`. |
| Typographie et écritures | Sélection par caractère d'emplacements CJK/latin, `rFonts` et `fontScheme` de `theme1.xml` (polices de script `themeFontLang`), règles kinsoku de fin de ligne, espacement de 1/4 cadratin `autoSpaceDE`/`autoSpaceDN`. Le crénage de paires utilise les sous-tables TrueType `kern` de format 0 horizontales lorsque `<w:kern w:val="..."/>` est défini et que la taille en demi-points du run est au moins `w:val` (sans `w:kern` ou avec `w:val` à 0, le crénage est désactivé). Les lignes justifiées du corps compressent les espaces entre mots à au moins 75 % de leur largeur naturelle dans une bande de dépassement relatif de 2,0 % (les cellules de tableau conservent 1,8 %). |
| Tableaux | Cascade d'espacement `pPr` du style de tableau, mise en forme de caractères conditionnelle et trame de fond de cellule de `tblStylePr` selon `tblLook` (`wholeTable`, bandes de lignes/colonnes, première/dernière ligne et colonne, cellules d'angle), `gridSpan`, `vMerge`, `tcBorders` par bord dont `nil`, `tcMar`/`tblCellMar`, `trHeight` (`atLeast`/`exact`), `cantSplit` et répétition d'en-tête `tblHeader`. Le placement de `tblInd` suit `compatibilityMode` de `settings.xml` (décalage de la bordure dès la version 15, du texte de la première cellule jusqu'à la version 14), avec alignement horizontal `w:tblPr/w:jc` (`left`, `center`, `right`). Les largeurs de colonnes suivent `w:tblLayout` : `fixed` utilise la géométrie de `tcW` et `tblGrid`, tandis qu'`auto` équilibre les largeurs minimale et préférée du contenu des cellules avec `tcW`, `tblW`, `tblGrid` et les cellules fusionnées. Le texte des cellules s'enroule sur la largeur de cellule moins `max(marge gauche, demi-bordure gauche)` et `max(marge droite, demi-bordure droite)` plus les retraits du paragraphe, et les lignes justifiées des cellules conservent des espaces d'au moins 75 % de leur largeur naturelle. |
| Listes et numérotation | Niveaux `abstractNum`/`num` de `word/numbering.xml`, fusion `lvlOverride`, gabarits d'étiquette `w:numPr`, retraits et suffixes `suff` ; formats `decimal`, `decimalZero`, `Letter` majuscule/minuscule, `Roman` majuscule/minuscule et `ordinal`. |
| Espacement et sauts | `w:spacing` `auto`/`atLeast`/`exact`, alignement sur `docGrid` (`type="lines"`) avec réglage de `w:snapToGrid` par paragraphe, contrôle des veuves et orphelines, pagination `w:keepNext` et `w:keepLines`, `max(after, before)` entre paragraphes adjacents, alignement gauche/centre/droite/justifié, tabulations et points de conduite. Les valeurs `w:after` et `w:line` omises prennent `docDefaults/pPrDefault` (0 pt après, interligne simple) si `pPrDefault` est présent, sinon 8 pt après et l'interligne automatique `line="278"` ; un `w:pStyle` non défini ou non de type paragraphe revient au style de paragraphe par défaut. Si `w:sz` ou `w:rFonts` restent absents après la cascade, les valeurs dépendent de `w:rPrDefault` : présent, la taille est 10 pt et la police latine Times New Roman ; absent, la taille est 11 pt et la police latine est la mineure du thème (ou DengXian sans thème), le texte d'Asie de l'Est suivant le mappage du thème ou DengXian. Les lignes justifiées dont le dernier mot dépasse légèrement compriment les espaces dans une limite bornée plutôt que de renvoyer le mot à la ligne suivante, et les découpes de lignes de tableau entre pages appliquent le contrôle des veuves et orphelines au sein des paragraphes de cellule. |
| En-têtes, pieds de page et champs | En-têtes et pieds de page par défaut, première page et pair/impair (`titlePg`, `evenAndOddHeaders`), notes de bas de page référencées dans le corps ou les cellules de tableau placées en bas de la page de référence, notes de fin de `endnotes.xml` en fin de document ou de section (`docEnd`/`sectEnd`) avec `numFmt`/`numStart`/`numRestart` de `endnotePr` par section et paragraphes séparateurs de continuation, champs `PAGE`, `NUMPAGES` et `PAGEREF`. Les appels de notes de bas de page et de notes de fin (`footnoteReference`, `footnoteRef`, `endnoteReference`, `endnoteRef`) prennent `w:vertAlign` de la cascade du run et du style de caractère au lieu de forcer l'exposant : sauf exposant déclaré par `rStyle` (tel que `FootnoteReference`/`EndnoteReference`) ou `vertAlign` direct, l'appel partage la ligne de base du texte de note à la taille de son run. Des notes de bas de page adjacentes sont séparées par le maximum entre le `after` du dernier paragraphe de la note précédente et le `before` du premier paragraphe de la suivante, et le `after` final de la dernière note entre dans la hauteur du bloc aligné sur la marge inférieure. Lorsque `endnotes.xml` omet le paragraphe séparateur, la boîte de ligne du séparateur synthétisé est dimensionnée d'après le corps par défaut en cascade (`defaults.size_hp` : 10 pt avec `rPrDefault`, 11 pt sans) plutôt que le corps du style de paragraphe du corps de texte. Le `PAGE` d'en-tête/pied suit le redémarrage et le format `pgNumType`, `NUMPAGES` est le total physique décimal, `SECTIONPAGES` donne la longueur décimale de la section, `titlePg` s'applique au début de chaque section et `PAGEREF` accepte les commutateurs `\* arabic`/`roman`/`ROMAN`/`alphabetic`/`ALPHABETIC`. Les filigranes textuels VML (`v:shape` et `v:textpath`, ajustement classique à l'avance et ajustement `fitpath` à l'encre) sont tracés sur chaque page d'en-tête/pied sélectionnée comme texte pivoté, coloré et translucide, centré dans la zone de texte ou sur la page. Les formes DrawingML flottantes (`wp:anchor`) d'en-tête/pied dessinent images, rectangles remplis et bordés, connecteurs droits et zones de texte avec mise en page de paragraphes et ancrage vertical, positionnés par rapport aux boîtes de page, marge, colonne ou paragraphe. Chaque forme flottante enregistre son paragraphe d'en-tête/pied de niveau supérieur : les ancres multi-paragraphes utilisent sa boîte de ligne, et l'espacement après du dernier paragraphe d'en-tête contribue au dégagement du corps. Les préréglages ellipse et roundRect sont dessinés par courbes de Bézier cubiques (roundRect utilise par défaut un rayon égal au sixième du petit côté) ; les formes VML rect/line, oval et roundrect sont également lues, avec priorité de DrawingML sur le fallback VML. |
| Images et médias vectoriels | JPEG incorporé directement ; variantes PNG prises en charge en niveaux de gris, avec alpha, différentes profondeurs de bits et entrelacement. Première image du GIF ; Form XObjects PDF natifs pour les tracés SVG statiques pris en charge, EMF délimité et WMF avec en-tête placeable. Les tracés GDI, le découpage et les pointillés sont limités aux sous-ensembles vérifiés. |
| Dessins et graphiques natifs | Types de graphiques pris en charge, formes WPS, zones de texte, connecteurs, objets en ligne et habillage carré ou haut/bas relatif à la page. Les objets pris en charge demeurent vectoriels avec du texte extractible. |
| Colonnes de section | Largeurs égales ou inégales, sauts explicites de colonne ou de page, cas pris en charge d'équilibrage des sections continues et notes de bas de page dans les colonnes de même largeur avec continuation. |
| Équations OMML | Fractions, indices et exposants, radicaux, matrices, opérateurs n-aires, accents courants, fonctions, limites et indices à gauche ; véritables variantes et assemblages OpenType MATH lorsqu'ils sont disponibles. |
| Sortie PDF | PDF 1.7 avec flux de contenu FlateDecode, un sous-ensemble Type0 CID par fonte dessinant des glyphes (contours `glyf` et CFF convertis en quadratiques TrueType) portant le nom `BaseFont` PostScript et un préfixe de sous-ensemble de 6 lettres, ainsi qu'annotations de liens URI ou internes. |

**Limites connues :** l'exécution de VBA et les packages chiffrés sont hors périmètre. Le rendu du suivi des modifications, les fonctions arbitraires de graphiques/DrawingML/GDI, les combinaisons complexes d'habillage, de sections et de tableaux, certaines constructions OMML, le réordonnancement bidirectionnel et la composition contextuelle de plusieurs écritures restent incomplets. `--strict` renvoie un code non nul en cas d'omission connue ou de mise en page non prise en charge et conserve le PDF partiel ; un code zéro ne certifie pas une fidélité totale à Word. Voir le [journal des modifications](../../CHANGELOG.md).

Le [guide de compatibilité DOCX (en anglais)](../compatibility.md) précise les sous-ensembles testés, les limites connues et la signification de `--strict`.

Les éléments `w:hyperlink` produisent des annotations de lien URI sur le rectangle du texte ; les liens d'ancrage (`w:anchor` et signets du sommaire) pointent vers la page contenant le signet.

## Architecture

La conversion suit un pipeline linéaire dans `ream-core/src` ; `lib.rs` orchestre le chargement des polices et la mise en page n'appelle aucune API graphique du système.

![Ream conversion pipeline](../assets/architecture.svg)

| Module | Responsabilité |
|---|---|
| `container.rs` · `xml.rs` | Lecture des entrées ZIP via `zip` (fonctionnalité deflate uniquement) et fonctions utilitaires XML bâties sur `quick-xml`. |
| `doc.rs` | Analyse du corps, des tableaux, des en-têtes/pieds de page et des notes en runs, paragraphes, lignes et sections. |
| `styles.rs` · `theme.rs` | Cascade de styles (chaînes `basedOn`, `docDefaults`, `pPr`/`rPr` de `tblStyle` et couches conditionnelles `tblStylePr`) et résolution du schéma de polices `theme1.xml` par écriture. |
| `model.rs` | Structures de document en mémoire partagées par l'analyseur, le moteur de mise en page et l'écrivain PDF. |
| `numbering.rs` | Numérotation des listes depuis `word/numbering.xml` : recherche de niveau, fusion `lvlOverride`, état des compteurs, gabarits d'étiquette, formats et retraits de paragraphe. |
| `font.rs` | Table d'alias, cache partagée des octets des polices à l'échelle du processus et index des noms mémorisé, repli `rFonts`, recherche par `themeFontLang` et métriques par fonte (`em_height`, `ascent`, `descender`, `line_gap`). |
| `layout.rs` | Césure, kinsoku, accrochage à la grille, interlignage et justification, pagination, tableaux, notes, tabulations, conduites et position des lignes de base. |
| `subset.rs` | Sous-ensemble `glyf` TrueType et conversion de courbes cubiques CFF en quadratiques avec une tolérance de 1/500 em, émettant des contours TrueType. |
| `image.rs` · `pdf.rs` | Décodage des images matricielles, médias vectoriels natifs délimités, ressources et flux PDF 1.7, incorporation Type0 CID et annotations de liens. |
| `chart.rs` · `math.rs` · `layout/math.rs` | Modèles de graphiques natifs, analyse OMML et composition des équations avec métriques, variantes et assemblages de polices. |

### Invariants de conception

- **Double passe conditionnelle** : la première passe relève les pages des signets et la seconde ne s'exécute que lorsqu'il existe des références `PAGEREF`.
- **Ordre d'itération déterministe** : noms de polices, ensembles de caractères et identifiants de glyphes utilisés passent par `BTreeSet`/`BTreeMap` ; 18/18 échantillons manuels ont produit le même SHA-256 sur deux exécutions consécutives.
- **Surface de dépendances réduite et auditable** : 4 crates directs, `zip` avec `default-features = false` et `deflate` seul, `unsafe_code` interdit dans tout le workspace.

## Démarrage rapide

### Compilation

CI et les builds de publication fixent Rust **1.100.1** (édition 2021). À la racine du dépôt :

```sh
cargo build --release --locked
# target/release/ream (.exe on Windows)
```

Le profil de publication active `opt-level="z"`, LTO, `codegen-units=1`, `strip` et `panic="abort"`. Si une compilation Windows GNU/lld locale échoue avec un chemin non ASCII, configurez `target-dir` dans le fichier non suivi `.cargo/config.toml` ; ce n’est pas une limitation générale de MSVC.

Un tag `v*` correspondant à la version du workspace publie les archives après validation des quatre builds natifs ; le lancement manuel ne fait que compiler. Linux x64 musl, Windows x64 MSVC et macOS ARM64/Intel : voir [démarrage rapide en anglais](../../README.md#quick-start) et [validation des plateformes](../release-readiness.md) pour les exigences et les polices.

### CLI

```sh
ream convert input.docx output.pdf
ream convert a.docx b.docx c.docx --out-dir out --jobs 4
ream convert docs/ --out-dir out
ream parse input.docx
ream --help
ream --version
```

| Option | Rôle |
|---|---|
| `--font <path>` | Fichier de police de base (`.ttf`, `.ttc`, `.otf`). Priorité : `--font` > variable d'environnement `REAM_FONT` > liste des candidats de la plateforme. |
| `--size <pt>` | Corps utilisé lorsque le document n'en précise aucun ; par défaut `10.5` pt. |
| `--default-tab <pt>` | Intervalle de tabulation de secours si le document ne le définit pas (36 pt par défaut ; `21` pour les installations Word à 420 twips). Le réglage du document est prioritaire. |
| `--single` | Utilise une seule police pour tous les caractères, pour comparer glyphe par glyphe avec Word. |
| `--strict` | Renvoie un code non nul en cas d'omission connue ou de mise en page de texte non prise en charge ; conserve le PDF partiel pour inspection. |
| `--out-dir <dir>` | Répertoire de sortie pour la conversion par lots. Obligatoire avec plusieurs fichiers en entrée ou un dossier ; les dossiers sont étendus à leurs `.docx` directs (non récursif, triés par chemin). Les noms identiques deviennent `name-2.pdf`, `name-3.pdf`. |
| `--jobs <n>` | Threads de travail en mode par lots (`n >= 1`). Par défaut, le parallélisme CPU disponible borné par le nombre de tâches. La conversion d'un seul fichier `convert <input> <output>` reste exécutée sur un seul thread. |

Les fichiers candidats de la plateforme sont vérifiés dans cet ordre : DengXian / Microsoft YaHei / SimSun / SimHei sous Windows, PingFang / Hiragino Sans GB / Arial Unicode sous macOS, Noto Sans CJK / WenQuanYi Micro Hei / WenQuanYi Zen Hei sous Linux. `parse` affiche les compteurs structurels (paragraphes, tableaux, runs, caractères, noms de polices, tailles, couleurs) sans écrire de PDF.

Le mode par lots partage au sein d'un même processus les octets des polices chargées et les résultats de recherche par stem. Les lignes de résultat sont affichées dans l'ordre d'entrée, indépendamment de l'ordre d'achèvement. L'échec d'un fichier n'interrompt pas les autres : sa ligne affiche `ERR` et les PDF réussis sont conservés. Codes de sortie : `0` succès complet, `1` au moins un échec, `2` arguments invalides ou aucun fichier `.docx` trouvé. Avec `--strict`, un résultat partiel connu compte aussi comme un échec (code `1`) ; sans cette option, une conversion partielle peut renvoyer `0`. Une incorporation de police non autorisée entraîne toujours une erreur avant l'écriture.

Exemple historique de sortie sur une seule exécution (chaque commande affiche une ligne avec les compteurs et durées par étape en ms ; coupée ci-dessous, les durées varient d'une exécution à l'autre et les médianes sont dans Mesures) :

```text
$ ream convert samples/manual/zh-10p.docx out.pdf
pages=14 lines=392 glyphs=12572 tables=0 skippedTables=0 images=0 skippedImages=0 fonts=10
  font=91444 bytes pdf=92223 bytes  load=171.5ms(scan=9.2,read=105.4) parse=9.5ms layout=10.3ms
  subset=4.2ms write=23.3ms total=219.6ms
```

### Utilisation en bibliothèque

`ream-core` expose directement `convert` et `parse_file`. Fournissez à `font_path` le chemin d'un fichier `.ttf`, `.ttc` ou `.otf` valide ; les autres polices sont résolues depuis le document et les répertoires système.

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

`ream_core::convert` conserve l'état du document, des emplacements de polices et de la mise en page localement à chaque appel et n'utilise aucun code `unsafe`. Plusieurs threads peuvent l'appeler en parallèle et produisent des PDF identiques octet pour octet à une exécution séquentielle pour la même entrée et les mêmes polices :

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

Les octets des polices (`Arc<[u8]>`, seuls les fichiers jusqu'à 256 MiB sont conservés), les correspondances stem-vers-chemin (y compris les absences) et l'index du répertoire des polices sont mis en cache une fois par processus et partagés entre appels ; des premiers accès simultanés au même fichier partagent une seule lecture disque. Le cache suppose que les polices et leurs répertoires ne changent pas pendant la durée de vie du processus ; redémarrez le processus après installation ou remplacement de polices.

## Mesures

**Mesures historiques sous Windows réalisées avec une ancienne version de développement.** Elles ne représentent ni la version actuelle ni des résultats comparables entre plateformes. La [comparaison de régression actuelle en anglais](../../README.md#benchmarks) en précise les limites.

### Binaire, mémoire et taille de sortie

| Indicateur | Mesuré | Méthode |
|---|---|---|
| Binaire de publication dépouillé | [Mesure actuelle](../../README.md#benchmarks) | Dépend de la plateforme et de la compilation |
| Crates normales directs / externes | 4 / 16 | `cargo tree -p ream-core --edges normal` (hors `ream-core` lui-même) |
| Pic de mémoire résidente (`zh-10p`) | 143.5 MB | Maximum de `PeakWorkingSetSize` sur 4 exécutions de préchauffage et 10 mesurées sur `zh-10p`, polices par défaut ; inclut les variantes gras/italique préchargées |
| Temps horloge du processus (18 échantillons manuels) | 180.8–285.8 ms | Temps réel médian par échantillon sur 10 exécutions après 4 de préchauffage, lancement et sortie du processus compris |
| Rapport d'octets `pdf` / `docx` (médiane / total) | 0.47 / 0.63 | Ratio d'octets `pdf/docx` sur les 115 fichiers valides du corpus (médiane et total) ; ratio maximal par fichier 4.80 |
| Débit en interne (12 threads) | 76.9 docs/s | Lot de 136 tâches (34 documents × 4), 12 threads sur Ryzen 5 5500U : 513 Mo de mémoire privée maximale, PDF identiques octet pour octet à 1 thread |

### Temps par étape

| Échantillon | Pages / glyphes | Charg. (lect.), ms | Analyse, ms | Mise en p., ms | Sous-ens., ms | Écrit., ms | Total, ms |
|---|---|---|---|---|---|---|---|
| `zh-10p` | 14 / 12,572 | 174.0 (109.9) | 9.4 | 9.45 | 2.95 | 21.9 | **219.9** |
| `zh-toc` | 7 / 5,600 | 154.5 (20.1) | 3.1 | 3.55 | 0.7 | 5.2 | **167.2** |
| `zh-sections` | 5 / 2,349 | 176.3 (108.5) | 9.7 | 1 | 0.5 | 2.8 | **194.2** |
| `zh-table` | 2 / 1,067 | 174.2 (108.5) | 9.1 | 1.1 | 0.8 | 3.8 | **189.2** |
| `zh-sample` | 1 / 898 | 157.8 (16.8) | 0.5 | 0.6 | 3.15 | 9.6 | **172.3** |

Médiane de 10 exécutions mesurées après 4 exécutions de préchauffage sous Windows avec résolution par défaut des polices (sans `--font`). Le chargement des polices domine le coût : `load` inclut la lecture de l'index des polices et des fichiers de fonte, et les parenthèses indiquent le seul temps de lecture disque. La mise en page seule de `zh-10p` (14 pages) prend 9.45 ms. `total` est la durée totale du moteur et inclut aussi la couverture des polices et la résolution des emplacements de caractères non détaillés en colonnes.

### Lots et concurrence

Charge de travail : 136 conversions de 34 documents répétés quatre fois (19 échantillons de mise en page chinoise et 15 documents du corpus, dont un de 177 pages) sous Windows x86_64, AMD Ryzen 5 5500U (6 cœurs, 12 threads, 16 Go de RAM). Les lignes bibliothèque appellent `ream_core::convert` depuis un pool de threads (police de base `Deng.ttf`, repli complet de polices activé). Les lignes CLI exécutent `ream convert <dir> --out-dir <dir> --jobs N` dans un nouveau processus par palier sur 136 fichiers `.docx` aux noms distincts avec résolution de polices par défaut (sans `--font`). Les valeurs sont les médianes des exécutions 2 à 4 après un chauffage ; le gain est le rapport des durées totales par rapport à 1 thread :

Appel bibliothèque en interne (`ream_core::convert`) :

| Threads | Durée totale | Débit (docs/s) | Mémoire privée maximale | Gain |
|---|---|---|---|---|
| 1 | 4.78 s | 28.4 | 295 MB | 1.00× |
| 2 | 3.49 s | 38.9 | 365 MB | 1.37× |
| 4 | 2.98 s | 45.6 | 487 MB | 1.60× |
| 8 | 1.82 s | 74.6 | 514 MB | 2.63× |
| 12 | 1.77 s | 76.9 | 513 MB | 2.70× |

Lot de dossier en CLI (`ream convert <dir> --out-dir <dir>`) :

| `--jobs` | Durée totale | Débit (fichiers/s) | Mémoire privée maximale | Gain |
|---|---|---|---|---|
| 1 | 4.86 s | 28.0 | 295 MB | 1.00× |
| 2 | 3.00 s | 45.3 | 361 MB | 1.62× |
| 4 | 2.13 s | 64.0 | 482 MB | 2.28× |
| 8 | 1.91 s | 71.3 | 513 MB | 2.54× |
| 12 | 1.89 s | 71.9 | 513 MB | 2.57× |

Tous les nombres de threads ci-dessus ont produit des PDF identiques octet pour octet (0 écart). À 1 thread, le temps moyen moteur par tâche est polices 2.7 ms, analyse 11.9 ms, mise en page 7.2 ms, sous-ensembles 1.0 ms et écriture PDF 10.6 ms (33.4 ms au total). Les octets des polices ne sont lus qu'une fois par fichier et par processus : 12 threads n'utilisent que 1.74× la mémoire privée maximale d'un seul thread. Sur 6 cœurs physiques, le débit plafonne au-delà de 4–8 workers en raison de la contention sur l'analyse XML, l'allocation mémoire de la mise en page et le cache L3 partagé, et la pagination interne d'un document étant séquentielle ; la conversion d'un seul fichier `.docx` n'est pas parallélisée en interne. Chaque nouveau processus CLI effectue ses premières lectures de polices avant de remplir son cache : traiter de nombreux fichiers dans un seul processus est donc plus rapide qu'en lancer un par fichier.

### Fidélité à Word et corpus

| Jeu de test | Résultat |
|---|---|
| Suite manuelle (18 échantillons avec PDF de référence Word) | 18/18 nombres de pages identiques à Word ; chevauchement moyen par page des caractères non blancs **100.00%** (18/18 documents à 100.00 % sur chaque page) |
| Corpus public (128 fichiers Apache POI / ClusterFuzz) | **115** convertis en PDF valides (`pdf-fail=0`, zéro panic) ; **13** archives ClusterFuzz malformées rejetées à l'analyse EOCD/CDFH du ZIP ; **156.1 ms** de temps moteur moyen par fichier |
| Sous-ensemble du corpus avec PDF Word (15 documents) | **15/15** nombres de pages concordent avec Word ; chevauchement moyen de caractères non blancs par document **100.00%** (15/15 documents à 100.00% de Dice sur chaque page, dont `55966` dont les contrôles de contenu de texte de remplacement `w:showingPlcHdr` adoptent le contenu du contrôle source) |
| `bug65649` (15 `sectPr`, 21 tableaux) | **177/177** pages ; les six titres de section (`ЛОКАЛЬНАЯ СМЕТА № 1–6`) démarrent sur les pages exactes de Word (22, 35, 53, 70, 78, 88) ; chevauchement moyen des caractères par page **100.00%** (177/177 pages à 100 %) ; les six notes de bas de page (dont une dans un tableau) tombent sur les pages de Word |
| Déterminisme de sortie (SHA-256 du PDF) | **18/18** avec le même SHA-256 sur deux exécutions consécutives en polices par défaut |

![Detail crops](../assets/detail-crops.png)

### Reproduire les chiffres

```sh
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test --release --all
cargo build --release
target/release/ream convert samples/manual/zh-10p.docx out.pdf
```

Compilez avec `cargo build --release` puis exécutez `target/release/ream` (`target/release/ream.exe` sous Windows). Le recouvrement de caractères est l'indice de Sørensen–Dice entre les multiensembles de caractères non blancs extraits de chaque page du PDF Ream et de la page correspondante des PDF Word de référence versionnés dans `samples/word-ref/manual/`. La parité du nombre de pages exige un nombre égal sur les 18 échantillons disposant d'une référence (`zh-scripts.docx` n'a pas de PDF de référence car cette ancienne version ne couvrait pas la composition complexe de l'arabe et des écritures indiennes). Les durées sont les médianes de 10 exécutions après 4 de préchauffage du binaire de publication. Le corpus public non suivi est listé dans `samples/corpus.txt` (noms de `apache/poi` `test-data/document`, branche `trunk`, à télécharger dans `samples/corpus/`) ; les 15 PDF Word locaux de `samples/word-ref/corpus/` sont facultatifs. Le rôle de chaque échantillon est détaillé dans `samples/README.md`.

## Polices

Les polices sont résolues caractère par caractère, et non par document ou par run.

1. **Déclaration du document** : `w:rFonts` du run, hérité via la chaîne `rStyle`/`pStyle` et `docDefaults`, puis `fontScheme` de `theme1.xml` (`latin`, `ea` et `<a:font script="Hans|Hant|Jpan|Hang">`).
2. **Langue de script du thème** : quand `a:ea` est vide, `<a:font script="...">` est choisi d'après `w:themeFontLang` `w:eastAsia` (`ja` → `Jpan`, `ko` → `Hang`, `zh-TW`/`zh-HK`/`zh-MO` → `Hant`, `zh` → `Hans`) ; `Hans` ne sert de repli qu'au chinois.
3. **Du nom au fichier et aux variantes** : les alias chinois et latins (`宋体`, `微软雅黑`, `ＭＳ 明朝`, Times, Arial, Calibri…) correspondent d'abord à des racines de fichiers, puis un index de répertoire construit paresseusement parcourt les dossiers de polices système. Les fichiers gras, italique et gras-italique (noms `bd`/`b`/`bold`, `i`/`it`/`italic`, `bi`/`z`/`bolditalic`, vérifiés par les indicateurs OS/2 et head) sont préchargés avec les fontes de base.
4. **Couverture des glyphes et repli par écriture** : les caractères absents de la fonte choisie se replient sur la fonte secondaire, puis sur les fontes Han de la plateforme (Microsoft YaHei et SimSun sous Windows), puis sur des fontes par système d'écriture chargées à la demande (hangûl, thaï, devanagari, hébreu, arabe, symboles). Sans `msmincho.ttc`, `MS Mincho` utilise MS Gothic uniquement comme arbitre de couverture : les kanji couverts sont dessinés avec les contours serif de SimSun, tandis que les sinogrammes simplifiés absents du répertoire de MS Gothic passent directement à Microsoft YaHei.

- Les hanzi et les lettres/chiffres latins d'un même run peuvent utiliser des fontes différentes et apportent chacun leurs métriques ; un run de hanzi qui ne nomme qu'une fonte latine est dessiné avec la fonte han du système, dont les métriques fixent la hauteur de ligne.
- Un quart de cadratin est inséré de chaque côté entre hanzi et caractères latins selon `autoSpaceDE` et `autoSpaceDN` ; chaque paragraphe peut le désactiver.
- Le `lineGap` déclaré reste hors de l'interligne des fontes CJK (`base_lh = em_height × 1.298`) ; les fontes latines utilisent `em_height + line_gap` (environ `1.15` em pour Times).
- Les contours CFF (Noto CJK sous Linux, PingFang sous macOS) n'ont pas de table `glyf` ; le sous-ensemble convertit les cubiques en quadratiques à 1/500 em de tolérance afin que la fonte incorporée reste du TrueType pur, nette à fort grossissement.
- Les contours réels gras, italique et gras-italique avancent selon leurs propres métriques sans indicateur synthétique. Une fonte sans variante réelle retombe sur le remplissage plus contour PDF (`2 Tr`, épaisseur `size/35` pt) pour le gras et sur un cisaillement de matrice texte de 0.21 pour l'italique. Les dictionnaires de police ne sont produits que pour les fontes ayant dessiné des glyphes, avec nom `BaseFont` PostScript et préfixe de sous-ensemble déterministe de 6 lettres.

## Modèle de pagination

La hauteur de ligne dépend uniquement des métriques de police et de `w:spacing`, sans surface graphique.

| Règle | Formule |
|---|---|
| Simple (`auto` à 1.0) | `base_lh` de chaque fonte : faces CJK `1.298 × (ascender − descender) / upem`, faces latines `(ascender − descender + lineGap) / upem` |
| Multiple (`auto` facteur `m`) | `min(snap(f) × m, snap(f × m))` avec `f = base_lh × size` (se réduit à `f × m` sans `docGrid`) |
| Au moins (`atLeast`) | `max(points, interligne simple)` en pt ; l'emporte sur `docGrid` |
| Exact (`exact`) | `points` en pt ; l'emporte sur `docGrid` |

- **Fonte la plus haute de la ligne** : la hauteur naturelle d'une ligne prend le plus grand `size × base_lh` parmi ses glyphes ; une ligne uniquement latine dans un paragraphe CJK est donc plus basse. Un paragraphe vide prend sa taille de la marque de paragraphe (`w:pPr/w:rPr`).
- **`docGrid` (`type="lines"`)** : `snap` arrondit au `linePitch` entier supérieur. Avec une grille de 18 pt et SimSun 11 pt, simple, 1.5× et double font avancer de 18, 27 et 36 pt ; Microsoft YaHei 10.5 pt dans une grille de 15.55 pt prend deux pas (31.1 pt) pour les trois facteurs. Un `docGrid` avec `linePitch` mais sans `w:type` n'accroche pas.
- **Sauts de page** : le contrôle des veuves et orphelines conserve au moins deux lignes de part et d'autre d'une coupure. `w:keepLines` déplace à la page suivante le paragraphe tenant sur une page ; `w:keepNext` attache la dernière ligne du paragraphe à la première du bloc suivant, avec prédiction de rupture de chaîne lorsque le paragraphe suivant, à cause de ses propres règles `keepNext` ou de veuves, ne placerait aucune ligne sur la page courante (contrôle par paires pour éviter de vider en cascade un document où presque chaque paragraphe porte `keepNext`). Sur une même page, deux paragraphes adjacents sont espacés de `max(prev.after, next.before)`. `w:pageBreakBefore` place un paragraphe en haut d'une nouvelle page sauf s'il en occupe déjà le haut, conserve `max(0, w:before - w:after du paragraphe précédent)` au-dessus de sa première ligne et est ignoré dans les cellules de tableau.
- **Flux des tableaux** : hors `cantSplit` ou `trHeight` `exact`, les lignes se coupent en bas de page aux frontières de lignes entières dans l'espace restant après marges internes haut/bas des cellules (la ligne passe entière à la page suivante sauf si elle dépasse une page). Si le premier segment d'une ligne sur une page ne peut placer au moins une ligne dans chaque cellule ayant encore des lignes, le segment passe entier à la page suivante au lieu de couper la première bande ; si une ligne dépasse toute la zone de texte, une ligne par cellule non terminée est malgré tout avancée à chaque passe pour garantir la terminaison. Les premières lignes `tblHeader` se répètent sur chaque page. Le `before`/`after` et l'interligne du `pPr` du style de tableau remplacent `docDefaults` sauf si le paragraphe ou son `pStyle` déclare la même propriété, et l'`after` du dernier paragraphe d'une cellule s'ajoute à la hauteur de ligne.
- **Tabulations et lignes de base** : `w:leader="dot"` place des points sur une grille ancrée à l'origine de page `x=0` avec un pas de `round(advance × 20) / 20` pt, en retenant chaque point dont l'extrémité précède la cible. Hors `docGrid`, l'interlignage `auto` place la ligne de base à `ascent + (font_lh − ascent − descent) / 2` sous le haut de la boîte de ligne, l'excédent d'interlignage multiple s'ajoutant sous la ligne de base ; sous `docGrid` (`type="lines"`), la boîte em est centrée dans la hauteur de ligne alignée. Les lignes de base des cellules de tableau se situent à `max((font_lh + ascent − descent) / 2, ascent)` sous le haut de la boîte de ligne.

## Limites connues

| Domaine | État |
|---|---|
| Notes de fin de document | Le placement en fin de document (`docEnd`) comme en fin de section (`sectEnd`) est modélisé (position lue dans `endnotePr/pos` de `settings.xml` ; pour `sectEnd`, `numFmt`/`numStart`/`numRestart` proviennent du `sectPr/endnotePr` de chaque section), avec paragraphe séparateur, paragraphes de continuation `continuationSeparator` sur les pages de débordement et `widowControl` issu de la chaîne de styles du paragraphe de note plutôt que d'un style de paragraphe par défaut non relié. Les appels de note (`endnoteReference`, `endnoteRef`) prennent `w:vertAlign` de la cascade du run et du style de caractère, et les appels sur créneau CJK utilisent une échelle de 50 % au demi-point (les appels DengXian mesurent 5.0/5.5 pt contre 5.04/5.52 pt pour Word, avec une élévation relative dans `c8_contsep_custom` à 0.05 pt près). Sur `endnotes.docx`, Word et Ream produisent chacun 1 page avec un Dice lexical de 100 % ; par rapport à la dernière ligne de base du corps, le décalage de la première ligne de note diffère de 0.07 pt et la position du filet de 0.00 pt. Sur 21 sondes ciblées de position, numérotation et débordement, 21/21 correspondent à Word en nombre de pages et les 58 pages atteignent 100.00 % de Dice de multiensembles de caractères par page. Dans un `continuationSeparator` personnalisé, chaque espace de fin avant `<w:continuationSeparator/>` avance le début du filet d'un demi-em au lieu de l'avance d'espace de la police ; 20 sondes exportées par Word sur des tailles de 8–24 pt et quatre polices concordent avec le début du filet de Word à 0.07 pt près. Les paragraphes séparateurs de notes de fin (initial et `continuationSeparator`) restent hors de la grille `docGrid`, et une note avec `w:snapToGrid="0"` explicite conserve sa hauteur de ligne naturelle même comme première note d'une page de continuation ; sur 8 sondes de grille exportées par Word (linePitch de 15–21 pt, texte de note de 10–12 pt, notes alignées et non alignées) le filet séparateur concorde avec Word à 0.08 pt près et la ligne de base de la première note à 0.16 pt près, avec 8/8 nombres de pages identiques. |
| Contrôles de contenu à texte d'invite (`w:sdt`) | Les contrôles `w:sdt` hors texte de remplacement restituent les runs stockés dans `sdtContent`. Lorsque `word/glossary/document.xml` est présent, les contrôles feuilles marqués `w:showingPlcHdr` (sauf `w:val` égal à `0`, `false`, `off` ou `no`) dont le nom `w:placeholder/w:docPart` figure sous `w:docParts/w:docPart/docPartPr/w:name` appliquent la résolution des textes de remplacement à l'ouverture de Word : la première feuille éligible par `docPart` amorce le contenu et le conserve, et une feuille éligible ultérieure dont la position de caractère courante dans le flux est inférieure ou égale au début de contenu d'origine de la dernière feuille du corps adopte un clone des enfants `sdtContent` de la source (formatage des runs, styles et sauts de ligne inclus, avec adaptation des écarts en ligne / bloc). Les enveloppes `sdt` conteneurs imbriquées restent intactes tandis que leurs feuilles internes participent à leurs propres positions ; les contrôles dans les tableaux et les contrôles de bloc multi-paragraphes suivent le modèle de position de caractères de Word. Les contrôles `w:showingPlcHdr` sans correspondance `docPart` dans le glossaire (ou dans les documents sans `word/glossary/document.xml`) restituent leur `sdtContent` stocké ; les valeurs liées par `w:dataBinding` XML et les autres comportements `w:sdt` ne sont pas résolus. |
| Largeur des colonnes | Sur les tableaux manuels à largeur fixe (`zh-table`, `zh-table2`), les bordures verticales restent à moins de 0.15 pt de Word ; le placement `tblInd` selon le mode de compatibilité et `w:jc` place les bordures de `bug65649` page 100 à 0.18–0.33 pt de Word et les bordures externes des tableaux centrés à moins de 0.12 pt. L'ajustement automatique au contenu (`tblLayout="auto"`) détermine les largeurs de colonnes à partir des largeurs minimale et préférée du contenu des cellules, conjointement avec `tcW` (`dxa`/`pct`), `tblW` et les proportions de `tblGrid` ; à marges de cellules identiques, les 73 tests de disposition automatique placent les bordures de colonnes à moins de 1 pt de Word (écart maximal 0.67 pt) et les 73 à moins de 3 pt ; les cellules fusionnées (une fusion `dxa` relève la dernière colonne couverte de l'excédent non couvert, une fusion automatique met à l'échelle proportionnellement les colonnes couvertes), les colonnes mixtes pourcentage/automatique et les tableaux automatiques entièrement en pourcentage suivent le même modèle, et 39 tests supplémentaires de fusion correspondent aux largeurs `gridCol` enregistrées par Word à 0.1 pt près, tandis que 20 tests `tblInd` gardent les bordures gauches à moins de 0.3 pt de Word. |
| Ligne de base du pied | La boîte de la dernière ligne du pied de page s'aligne en bas sur `pgMar.footer` ; l'écart de ligne de base par rapport à Word (y depuis le haut de la page, Ream moins Word) est de −0.19 pt pour `zh-header` et `zh-header-logo`, de −0.13 à −0.15 pt pour `zh-sections` et de −0.09 pt pour `zh-first-even`. |
| Filigranes textuels | Les filigranes textuels VML (`v:shape` avec `v:textpath`) sont tracés comme du texte pivoté avec couleur de remplissage et opacité, centrés sur la zone de texte ou sur la page et ajustés soit à la hauteur et à la largeur d'avance de la forme (textpath classique), soit à la boîte d'encre des glyphes (`fitpath`). |
| Formes d'en-tête et de pied | Les ancres relatives au paragraphe sont suivies par paragraphe d'en-tête/pied de niveau supérieur, avec les décalages de boîte de ligne et la sémantique haute de Word pour l'alignement ; l'espacement après du dernier paragraphe d'en-tête est inclus dans le dégagement du corps. Les formes DrawingML flottantes (`wp:anchor`) des en-têtes et pieds de page dessinent images (rotation horaire et recadrage `a:srcRect`), rectangles (`rect` avec remplissage uni, contour, opacité et rotation), connecteurs droits (`line`) et zones de texte (mise en page de paragraphes avec marges internes et ancrage haut/centre/bas) ; leurs ancrages sont résolus par rapport aux boîtes de page, marge, colonne et paragraphe via des décalages ou un alignement (y compris `wp:effectExtent`). Les couleurs de remplissage et de contour résolvent `srgbClr`, `schemeClr` du thème (avec les alias `tx1`/`bg1`/`tx2`/`bg2`) et `sysClr`, en appliquant `tint`, `shade`, `lumMod`/`lumOff`, `satMod`/`satOff` et `alpha`. D'autres géométries prédéfinies et combinaisons de transformations ne sont prises en charge que partiellement ; VML rect/line, oval et roundrect font partie des sous-ensembles vérifiés. |
| `vMerge` découpé entre deux pages | Les lignes d'une cellule `vMerge` sous la marge basse se poursuivent dans la première ligne de continuation de la page suivante ; l'alignement vertical et l'espacement des bandes sont calculés par segment de ligne et non sur un bloc fusionné unique à cheval sur les pages. |

Les noms numériques (`bug65649`, `55966`) désignent des fichiers de la liste de corpus externe [samples/corpus.txt](../../samples/corpus.txt) (Apache POI `test-data/document`) ; les noms `zh-*` désignent les fixtures manuels répertoriés dans [samples/README.md](../../samples/README.md).

## Contribuer

La compilation, la régénération des échantillons, les règles de code (commentaires et sortie CLI en anglais, sans `unsafe`) et les contrôles CI sont dans [CONTRIBUTING.md](../../CONTRIBUTING.md).

Les signalements de sécurité suivent [SECURITY.md](../../SECURITY.md), les règles communautaires suivent [CODE_OF_CONDUCT.md](../../CODE_OF_CONDUCT.md) et les changements publiés ou en cours sont listés dans [CHANGELOG.md](../../CHANGELOG.md).

Le comportement isolé par chaque échantillon `.docx` manuel est répertorié dans [samples/README.md](../../samples/README.md).

## Licence

Double licence MIT ou Apache-2.0, au choix de l'utilisateur. Textes intégraux : [LICENSE-MIT](../../LICENSE-MIT) · [LICENSE-APACHE](../../LICENSE-APACHE)<br>
Copyright (c) 2026 Tan Lei

## Star history

<div align="center">

[![Star history](https://api.star-history.com/svg?repos=tanlei888/ream&type=Date)](https://github.com/tanlei888/ream/stargazers)

</div>
