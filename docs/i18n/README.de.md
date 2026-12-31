<div align="center">

<img src="../assets/logo.svg" width="112" alt="Ream logo">

# Ream

**Deterministische `.docx` → `.pdf`-Konvertierung in einer einzigen nativen Binärdatei.**

Reines Rust-Layout-Modul, TrueType/CFF-Subsetting und PDF-1.7-Ausgabe — ohne Office, LibreOffice oder Browser-Laufzeit.

[![CI](https://github.com/tanlei888/ream/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/tanlei888/ream/actions/workflows/ci.yml) [![Platform](https://img.shields.io/badge/platform-Windows%20%7C%20Linux%20%7C%20macOS-lightgrey)](#schnellstart) [![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue)](../../LICENSE-MIT) [![Rust](https://img.shields.io/badge/rust-stable%20%C2%B7%20edition%202021-orange?logo=rust)](https://www.rust-lang.org/) [![Unsafe code](https://img.shields.io/badge/unsafe-forbidden-success)](../../Cargo.toml)

[English](../../README.md) | [简体中文](README.zh-CN.md) | [繁體中文](README.zh-TW.md) | [日本語](README.ja.md) | [한국어](README.ko.md)<br>
[Español](README.es.md) | [Français](README.fr.md) | **Deutsch** | [Русский](README.ru.md) | [Português (BR)](README.pt-BR.md)

[Funktionsumfang](#funktionsumfang) · [Architektur](#architektur) · [Schnellstart](#schnellstart) · [Messwerte](#messwerte) · [Seitenmodell](#seitenmodell) · [Bekannte Abweichungen](#bekannte-abweichungen)

</div>

---

Ream wandelt `.docx` mit einer einzigen gestrippten nativen Binärdatei in PDF 1.7 um. Container-Lesen, Stilkaskade, Schriftauflösung, Layout, Subsetting und PDF-Ausgabe liegen in `ream-core` und binden **4 direkte Crates** ein (`zip` nur mit `deflate`, `quick-xml`, `ttf-parser` und `miniz_oxide`; 16 externe Crates im normalen Abhängigkeitsbaum). `unsafe_code = "forbid"` im gesamten Workspace und geordnete Iteration (`BTreeSet`/`BTreeMap`) sorgen dafür, dass wiederholte Konvertierungen derselben Eingabe mit denselben Schriften byteweise identische PDFs ergeben. Aktuelle, plattformspezifische Messwerte stehen in der [englischen README](../../README.md#benchmarks).

Ream prüft vor dem Schreiben die Einbettungsrechte der tatsächlich verwendeten Schriftschnitte. Unzulässige oder nicht überprüfbare Kontur- bzw. Teilmengeneinbettung führt zu einem Fehler, nicht zu einem stillen Schriftwechsel. Siehe [Schrifteinbettung und Einschränkungen älterer Schriften](../font-embedding.md).

![Word vs Ream on page 1 of zh-10p](../assets/preview-word-vs-ream.png)

Links: von Word per `ExportAsFixedFormat` exportiertes Referenz-PDF. Rechts: Ream-Release-Binärdatei mit Standard-Schriftauflösung (ohne `--font`). Beide Seiten tragen dieselben Nicht-Leerraum-Zeichen; die Seitenzahl stimmt über alle 14 Seiten von `zh-10p` überein.

## Funktionsumfang

Die folgenden Details schließen frühere Entwicklungstests ein; den aktuellen, verifizierten Umfang dokumentieren die [englische README](../../README.md#capabilities) und das [Änderungsprotokoll](../../CHANGELOG.md).

| Bereich | Unterstützung |
|---|---|
| Dokumentstruktur | Mehrere Abschnitte mit eigenem Seitenmaß, eigenen Rändern und Ausrichtung (`sectPr`); `docDefaults` sowie Vererbung von Absatz-, Zeichen- und Tabellenformaten entlang `basedOn`. `keepNext`-Ketten wechseln von einem noch nicht begonnenen Kettenanfang nur dann auf die nächste Seite, wenn die Kette nicht auf die aktuelle Seite passt, und bleiben über Tabellen mit `keepNext` in der letzten Zeile verbunden. Erzwungene Seitenumbrüche innerhalb eines Absatzes (`w:br` vom Typ page) trennen den Text exakt an der Umbruchposition, und `w:contextualSpacing` gilt auch zwischen Absätzen im Standardformatvorlagenstil. `w:type` unterstützt für den Abschnittsbeginn `nextPage`, `continuous`, `oddPage` und `evenPage`: `oddPage` und `evenPage` beginnen stets auf einer neuen Seite und fügen bei nicht passender Parität der nächsten Seitennummer eine vollständig leere Übergangsseite ohne Kopf- und Fußzeile (mit dem Seitenlayout des neuen Abschnitts) ein. `evenAndOddHeaders` wählt Kopf- und Fußzeilen nach der Parität der gedruckten Seitennummer; beginnt der erste Abschnitt mit `evenPage`, wird seine gedruckte Seitenzahl auf 2 verschoben, ohne eine PDF-Seite hinzuzufügen; und ein nicht kontinuierlicher Abschnittswechsel am Dokumentende mit einem leeren letzten Abschnitt ohne Textblöcke gibt weiterhin die eigene Seite dieses Abschnitts mit Kopf- und Fußzeile aus. In 36 ohne Seitenzahlen-Neustart mit Word exportierten Proben (ungerade/gerade Abschnittswechsel, ungerade/gerade Kopfzeilen, Verschiebung des ersten Abschnitts, Ketten leerer Abschnitte und leerer Endabschnitt) stimmen 36/36 in Seitenzahl und Seitengeometrie mit Word überein und alle 95/95 Seiten erreichen 100.00% Zeichen-Dice (Nicht-Leerraum). Bei `w:pgNumType` setzt `w:start` die gedruckte `PAGE`-Nummer zurück (einschließlich `start="0"` mit Ausgabe `0`) und passt sie zur `oddPage`/`evenPage`-Parität nach oben an, ohne eine physische Leerseite einzufügen; `w:fmt` unterstützt `decimal`, `lowerRoman`, `upperRoman`, `lowerLetter` (z. B. `z`, `aa`, `bb`), `upperLetter` und `decimalZero` und fällt in Abschnitten ohne Angabe auf `decimal` zurück. `continuous`-Abschnitte, die eine Seite teilen, ignorieren `pgNumType`. In Kopf- und Fußzeilen ist `NUMPAGES` die dezimale physische Gesamtseitenzahl und `SECTIONPAGES` die dezimale Seitenzahl des aktuellen Abschnitts; `titlePg` wählt den ersten Seitenslot auf der eigenen Startseite jedes Abschnitts (ein `continuous`-Abschnitt, der eine Seite teilt, behält Kopf- und Fußzeile des vorherigen Abschnitts), und `PAGEREF` folgt standardmäßig dem Seitenzahlenformat der Zielseite oder den Schaltern `\* arabic`/`roman`/`ROMAN`/`alphabetic`/`ALPHABETIC`. Gegenüber Word `ExportAsFixedFormat` stimmen alle 4 `pgNumType start`-Paritätsneustart-Proben (10/10 Seiten) und alle 26 speziellen `pgNumType`-/`titlePg`-/`SECTIONPAGES`-/`PAGEREF`-Proben (76/76 Seiten) in der Seitenzahl mit Word überein und erreichen 100.00% Zeichen-Dice (Nicht-Leerraum) pro Seite, ebenso alle 8 Proben mit leerem Endabschnitt (16/16 Seiten). |
| Zeichenformatierung | Schriftgröße, `w:color` (`auto` unterbricht die Farbvererbung aus Stilen), Fett, Kursiv, `w:caps`, Unterstreichen und Durchstreichen für lateinische, CJK- und mehrschriftige Runs. Farbe wird auf Glyphenfüllung, synthetische Fettkonturen und Dekorationslinien ausgegeben; vorhandene echte Fett-/Kursivschnitte werden genutzt, sonst PDF-Konturierung und Schrägstellung. `w:vertAlign`-Hoch- und Tiefstellungen folgen dem Schriftplatz der Zeichenzeichnung: Latin-Plätze nutzen 65 % gerundet auf halbe Punkte mit Anhebung `base - size`, CJK-Plätze (Han-abdeckende Schriften wie DengXian oder SimSun) nutzen die Hälfte der ganzzahl gerundeten Schriftgröße (Mindestwert 2 pt) mit Anhebung gleich der Skriptgröße und Absenkung `(round(base / 8) × 0.5).max(0.5)` und vergrößern den Zeilenkasten nicht durch `vertAlign` allein. `w:position` (halbe Punkte, positiv nach oben) verschiebt Basislinien um `val/2` pt ohne Größenänderung (additiv zur `vertAlign`-Anhebung, gelesen aus direktem `rPr`, Absatzmarken-`rPr` und Zeichenformaten mit `0`-Überschreibung). Zeilen mit positionierten Runs im Fließtext und in Tabellenzellen bilden eine gemeinsame Hülle aus den Halbzeilenabstands-Kästen normaler Glyphen und den verschobenen Kästen positionierter Glyphen: rasterfreies `auto` wächst um `(up + down - font_lh).max(0)`, `atLeast` nimmt `max(spaced_min, up + down)`, `multiple` addiert den Hüllenüberschuss einmal zur multiplizierten Höhe, rastergebundene Zeilen runden `up + down` auf ganze Raster-Pitches auf, und die Seitenpassung prüft den tatsächlichen Textfuß. `lineRule="exact"` hält die feste Kastenhöhe `H` ohne `docGrid`-Ausrichtung (unabhängig von `w:snapToGrid`), setzt normale Basislinien in Fließtext, Kopfzeilen, Fußzeilen und Zellen auf `0.8 × H` unter der Oberkante des Zeilenkastens und verschiebt positionierte Glyphen von dort um `rise`. |
| Typografie und Schriften | Zeichenweises CJK/Latein-Fontslot-Mapping, `rFonts` und `fontScheme` aus `theme1.xml` mit `themeFontLang`-Skriptschriften, ostasiatische Umbruchverbote (Kinsoku) und 1/4-em-Abstand über `autoSpaceDE`/`autoSpaceDN`. Paarkerning nutzt horizontale TrueType-`kern`-Untertabellen des Formats 0, wenn `<w:kern w:val="..."/>` gesetzt ist und die Laufgröße in halben Punkten mindestens `w:val` beträgt (ohne `w:kern` oder mit `w:val` 0 ist Kerning deaktiviert). Blocksatzzeilen im Fließtext komprimieren Wortzwischenräume innerhalb einer relativen Zeilenbreitenüberschreitung von 2,0 % auf mindestens 75 % ihrer natürlichen Breite (Tabellenzellen behalten 1,8 %). |
| Tabellen | `pPr`-Abstandskaskade des Tabellenstils, bedingte Zeichenformatierung und Zellenschattierung aus `tblStylePr` nach `tblLook` (`wholeTable`, Zeilen-/Spaltenbänder, erste/letzte Zeile und Spalte, Eckzellen), `gridSpan`, `vMerge`, kantenweise `tcBorders` einschließlich `nil`, `tcMar`/`tblCellMar`, `trHeight` (`atLeast`/`exact`), `cantSplit` und `tblHeader`-Kopfzeilenwiederholung. Die `tblInd`-Position von Tabellen folgt `compatibilityMode` aus `settings.xml` (Rahmenversatz ab Version 15, Versatz des Zellentexts bis Version 14), mit horizontaler `w:tblPr/w:jc`-Ausrichtung (`left`, `center`, `right`). Die Spaltenbreiten folgen `w:tblLayout`: `fixed` nutzt die Geometrie von `tcW` und `tblGrid`, während `auto` minimale und bevorzugte Inhaltsbreiten der Zellen mit `tcW`, `tblW`, `tblGrid` und verbundenen Zellen ausbalanciert. Zelltext bricht innerhalb der Zellbreite abzüglich `max(linker Rand, halber linker Rahmen)` und `max(rechter Rand, halber rechter Rahmen)` sowie Absatzeinzügen um, und Blocksatzzeilen in Zellen halten Leerzeichen auf mindestens 75 % ihrer natürlichen Breite. |
| Listen und Nummerierung | `abstractNum`/`num`-Ebenen aus `word/numbering.xml`, `lvlOverride`-Zusammenführung, `w:numPr`-Beschriftungsvorlagen, Einzüge und `suff`-Trenner; Formate `decimal`, `decimalZero`, Groß-/Klein-`Letter`, Groß-/Klein-`Roman` und `ordinal`. |
| Abstände und Umbrüche | `w:spacing` `auto`/`atLeast`/`exact`, `docGrid`-Rasterung (`type="lines"`) mit absatzweiser `w:snapToGrid`-Steuerung, Schusterjungen-/Hurenkinderkontrolle, `w:keepNext`- und `w:keepLines`-Umbruch, `max(after, before)` zwischen benachbarten Absätzen, links-/mittig-/rechts-/Blocksatz, Tabulatoren und Führungspunkte. Fehlende `w:after`- und `w:line`-Werte werden bei vorhandenem `pPrDefault` aus `docDefaults/pPrDefault` (0 pt nach Absatz, einfacher Zeilenabstand) belegt, sonst mit 8 pt nach Absatz und automatischem Zeilenabstand `line="278"`; ein nicht definierter oder nicht absatzbezogener `w:pStyle` greift auf den Standardabsatzstil zurück. Fehlen `w:sz` oder `w:rFonts` nach der Kaskadierung, hängen die Standardwerte von `w:rPrDefault` ab: mit `w:rPrDefault` gelten 10 pt und Times New Roman für Lateinisch; ohne `w:rPrDefault` gelten 11 pt und die Minor-Lateinschrift des Themas (oder DengXian ohne Thema), während ostasiatischer Text auf das Thema-Mapping oder DengXian zurückfällt. Blocksatzzeilen mit leichtem Überlauf eines ganzen Wortes verkleinern die Wortabstände in begrenztem Umfang, statt das Wort vorzeitig umzubrechen, und seitenübergreifende Tabellenzeilenscheiben wenden Schusterjungen-/Hurenkinderregelung innerhalb der Absätze einer Zelle an. |
| Kopf-/Fußzeilen und Felder | Standard-, Erstseiten- und gerade/ungerade Kopf- und Fußzeilen (`titlePg`, `evenAndOddHeaders`), im Text oder in Tabellenzellen referenzierte Fußnoten am unteren Seitenrand der Referenzseite, Endnoten aus `endnotes.xml` am Dokument- oder Abschnittsende (`docEnd`/`sectEnd`) mit abschnittsbezogenen `endnotePr`-Werten `numFmt`/`numStart`/`numRestart` und Fortsetzungstrennabsätzen, Felder `PAGE`, `NUMPAGES` und `PAGEREF`. Fußnoten- und Endnotenzeichen (`footnoteReference`, `footnoteRef`, `endnoteReference`, `endnoteRef`) erhalten `w:vertAlign` aus der Kaskade von Run und Zeichenvorlage statt fest auf Hochstellung gesetzt zu werden, sodass Zeichen ohne Hochstellung über `rStyle` (wie `FootnoteReference`/`EndnoteReference`) oder direktes `vertAlign` auf derselben Basislinie und mit der Schriftgröße ihres Runs erscheinen. Aufeinanderfolgende Fußnoten werden durch den größeren Wert aus `after` des letzten Absatzes der vorigen und `before` des ersten Absatzes der nächsten Fußnote getrennt, und das abschließende `after` der letzten Fußnote fließt in die Höhe des an den unteren Seitenrand ausgerichteten Fußnotenblocks ein. Wenn `endnotes.xml` keinen Trennabsatz enthält, wird der Zeilenkasten des synthetisierten Standardtrennabsatzes aus der kaskadierten Standard-Schriftgröße (`defaults.size_hp`: 10 pt mit `rPrDefault`, 11 pt ohne) bestimmt und nicht aus der Absatzgröße des Fließtexts. Das `PAGE` in Kopf-/Fußzeile folgt Neustart und Format von `pgNumType`, `NUMPAGES` ist die dezimale physische Gesamtzahl, `SECTIONPAGES` die dezimale Abschnittsseitenzahl, `titlePg` gilt auf der Startseite jedes Abschnitts und `PAGEREF` unterstützt `\* arabic`/`roman`/`ROMAN`/`alphabetic`/`ALPHABETIC`. VML-Textwasserzeichen (`v:shape` und `v:textpath`, klassische Vorschubanpassung und `fitpath`-Tintenanpassung) werden auf jeder ausgewählten Kopf-/Fußzeile als gedrehter, gefüllter und halbtransparenter Text in der Textbereichs- oder Seitenmitte gezeichnet. Schwebende DrawingML-Formen (`wp:anchor`) in Kopf-/Fußzeilen zeichnen Bilder, gefüllte und umrandete Rechtecke, gerade Verbinder sowie Textfelder mit Absatzlayout und vertikaler Verankerung, positioniert an Seiten-, Rand-, Spalten- oder Absatzboxen. Jede schwebende Form speichert ihren übergeordneten Kopf-/Fußzeilenabsatz; mehrere Absatzanker verwenden dadurch dessen Zeilenbox, und der Abstand nach dem letzten Kopfzeilenabsatz fließt in den Textabstand ein. Die Vorgaben ellipse und roundRect werden als kubische Bézierpfade gezeichnet (roundRect verwendet standardmäßig ein Sechstel der kürzeren Seite als Radius); außerdem werden VML-rect/line, oval und roundrect gelesen, wobei DrawingML gegenüber dem VML-Fallback Vorrang hat. |
| Bilder und Vektormedien | JPEG wird direkt eingebettet; PNG-Varianten mit Graustufen, Alpha, niedriger/hoher Bittiefe und Interlacing werden unterstützt. Erstes GIF-Einzelbild; native PDF-Form-XObjects für unterstützte statische SVG-Pfade, begrenzte EMF- und placeable-WMF-Varianten. GDI-Pfade, Clipping und Strichelung sind bewusst auf verifizierte Teilmengen beschränkt. |
| Native Zeichnungen und Diagramme | Unterstützte Diagrammtypen, WPS-Formen, Textfelder, Verbinder, Inline-Objekte und seitenrelativer rechteckiger Textumfluss bzw. Textumfluss oben und unten; unterstützte Objekte bleiben Vektoren und extrahierbarer Text. |
| Abschnittsspalten | Gleiche und unterschiedliche Breiten, explizite Spalten-/Seitenumbrüche, unterstützter Spaltenausgleich in fortlaufenden Abschnitten sowie Fußnoten in gleich breiten Spalten mit Fortsetzung. |
| OMML-Formeln | Brüche, Hoch-/Tiefstellungen, Wurzeln, Matrizen, n-stellige Operatoren, gängige Akzente, Funktionen, Grenzwerte und vorangestellte Indizes; echte OpenType-MATH-Varianten/-Zusammensetzungen, sofern verfügbar. |
| PDF-Ausgabe | PDF 1.7 mit FlateDecode-Streams, einer Type0-CID-Teilmenge je zeichnendem Schriftschnitt (`glyf`-Konturen und CFF zu TrueType-Quadraten umgewandelt) mit PostScript-`BaseFont`-Name und 6-stelligem Teilmengenpräfix sowie URI- und Anker-Link-Annotationen. |

**Bekannte Einschränkungen:** VBA-Ausführung und verschlüsselte Pakete liegen außerhalb des Umfangs. Die Darstellung nachverfolgter Änderungen, beliebige Diagramm-/DrawingML-/GDI-Funktionen, komplexe Umfluss-/Abschnitts-/Tabellenkombinationen, manche OMML-Konstrukte sowie bidirektionale und kontextabhängige Formung mehrerer Schriftsysteme sind unvollständig. `--strict` meldet bekannte Auslassungen bzw. nicht unterstütztes Layout mit einem von null verschiedenen Exit-Code und erhält das teilweise PDF; Exit-Code null bescheinigt keine vollständige Word-Treue. Details und verifizierte Teilmengen: [Änderungsprotokoll](../../CHANGELOG.md).

Die [DOCX-Kompatibilitätsübersicht (Englisch)](../compatibility.md) beschreibt die getesteten Teilmengen, bekannten Grenzen und die Bedeutung von `--strict`.

`w:hyperlink` erzeugt URI-Linkanmerkungen über dem Textrechteck; interne Verknüpfungen (`w:anchor` und Lesezeichen des Inhaltsverzeichnisses) verweisen auf die Seite mit dem Lesezeichen.

## Architektur

Die Umwandlung folgt einer linearen Pipeline in `ream-core/src`; `lib.rs` orchestriert das Laden der Schriften, und das Layout ruft keine Grafik-API des Betriebssystems auf.

![Ream conversion pipeline](../assets/architecture.svg)

| Modul | Aufgabe |
|---|---|
| `container.rs` · `xml.rs` | ZIP-Eintragszugriff über `zip` (nur deflate-Feature) und XML-Hilfsfunktionen auf Basis von `quick-xml`. |
| `doc.rs` | Parst Haupttext, Tabellen, Kopf-/Fußzeilen und Fußnoten in Runs, Absätze, Zeilen und Abschnitte. |
| `styles.rs` · `theme.rs` | Stilkaskade (`basedOn`-Ketten, `docDefaults`, `pPr`/`rPr` von `tblStyle` und `tblStylePr`-Bedingungsebenen) und schriftabhängige Auflösung des `theme1.xml`-Schriftschemas. |
| `model.rs` | Gemeinsame Dokumentstrukturen im Speicher für Parser, Layout-Engine und PDF-Writer. |
| `numbering.rs` | Listennummerierung aus `word/numbering.xml`: Ebenensuche, `lvlOverride`-Zusammenführung, Zählerstände, Beschriftungsvorlagen, Zahlenformate und Absatzeinzüge. |
| `font.rs` | Alias-Tabelle, prozessweit geteilter Schriftarten-Bytecache und memoisiertes Namensverzeichnis, `rFonts`-Fallback, `themeFontLang`-Skriptsuche und Metriken je Schriftdatei (`em_height`, `ascent`, `descender`, `line_gap`). |
| `layout.rs` | Zeilenumbruch, Kinsoku, Rastereinrastung, Zeilenabstand und Blocksatz, Seitenumbruch, Tabellen, Fußnoten, Tabstopps, Leader und Baseline-Platzierung. |
| `subset.rs` | TrueType-`glyf`-Subsetting und Umwandlung kubischer CFF-Kurven in quadratische mit 1/500-em-Toleranz unter Ausgabe von TrueType-Konturen. |
| `image.rs` · `pdf.rs` | Rasterbilddekodierung, begrenzte native Vektormedien, PDF-1.7-Ressourcen-/Inhaltsstreams, Type0-CID-Einbettung und Linkanmerkungen. |
| `chart.rs` · `math.rs` · `layout/math.rs` | Native Diagrammmodelle, OMML-Parsing und Formellayout mit Schriftmetriken, Varianten und Zusammensetzungen. |

### Design-Invarianten

- **Bedingter Zwei-Pass-Lauf**: Der erste Layoutlauf sammelt die Seitennummern der Lesezeichen, ein zweiter läuft nur bei vorhandenen `PAGEREF`-Verweisen.
- **Deterministische Reihenfolge**: Schriftnamen, Zeichenmengen und benutzte Glyph-IDs laufen über `BTreeSet`/`BTreeMap`; 18/18 manuelle Beispiele ergaben in zwei aufeinanderfolgenden Läufen denselben SHA-256-Hash.
- **Kleine, prüfbare Abhängigkeitsfläche**: 4 direkte Crates, `zip` mit `default-features = false` und nur `deflate`, `unsafe_code` im gesamten Workspace verboten.

## Schnellstart

### Bauen

Für reproduzierbare CI- und Release-Builds wird Rust **1.100.1** (Edition 2021) verwendet. Im Repository-Stammverzeichnis:

```sh
cargo build --release --locked
# target/release/ream (.exe on Windows)
```

Das Release-Profil nutzt `opt-level="z"`, LTO, `codegen-units=1`, `strip` und `panic="abort"`. Wenn ein lokaler Windows-GNU/lld-Build bei Nicht-ASCII-Pfaden fehlschlägt, kann `target-dir` in der nicht eingecheckten `.cargo/config.toml` auf einen ASCII-Pfad gesetzt werden; das ist keine allgemeine MSVC-Einschränkung.

Ein zur Workspace-Version passendes `v*`-Tag veröffentlicht nach erfolgreicher Prüfung aller vier nativen Builds die Archive; ein manueller Workflow-Lauf baut nur. Linux x64 musl, Windows x64 MSVC sowie macOS ARM64 und Intel: aktuelle Messwerte, Systemanforderungen und Schriftauflösung siehe [englische Schnellstart-Anleitung](../../README.md#quick-start) und [Plattformprüfung](../release-readiness.md).

### CLI

```sh
ream convert input.docx output.pdf
ream convert a.docx b.docx c.docx --out-dir out --jobs 4
ream convert docs/ --out-dir out
ream parse input.docx
ream --help
ream --version
```

| Option | Bedeutung |
|---|---|
| `--font <path>` | Basisschriftdatei (`.ttf`, `.ttc`, `.otf`). Rangfolge: `--font` > Umgebungsvariable `REAM_FONT` > Plattform-Kandidatenliste. |
| `--size <pt>` | Schriftgrad, wenn das Dokument keinen angibt; Standard ist `10.5` pt. |
| `--default-tab <pt>` | Ersatz-Tabulatorabstand, wenn das Dokument keinen vorgibt (Standard 36 pt; `21` entspricht Word-Installationen mit 420 Twips). Dokumenteinstellungen haben Vorrang. |
| `--single` | Erzwingt eine einzige Schrift für alle Zeichen, für den Glyphen-für-Glyphe-Vergleich mit Word. |
| `--strict` | Gibt bei bekannten Auslassungen oder nicht unterstütztem Textlayout einen von null verschiedenen Exit-Code zurück; das teilweise PDF bleibt zur Prüfung erhalten. |
| `--out-dir <dir>` | Zielverzeichnis für die Stapelkonvertierung. Erforderlich bei mehreren Eingabedateien oder Ordnern; Ordner werden in ihre direkten `.docx`-Dateien erweitert (nicht rekursiv, pfadsortiert). Gleiche Stems werden zu `name-2.pdf`, `name-3.pdf`. |
| `--jobs <n>` | Arbeits-Threads im Stapelmodus (`n >= 1`). Standard ist die verfügbare CPU-Parallelität, begrenzt durch die Anzahl der Aufgaben. Die Einzeldateikonvertierung `convert <input> <output>` bleibt single-threaded. |

Plattform-Kandidatendateien werden in dieser Reihenfolge geprüft: DengXian / Microsoft YaHei / SimSun / SimHei unter Windows, PingFang / Hiragino Sans GB / Arial Unicode unter macOS, Noto Sans CJK / WenQuanYi Micro Hei / WenQuanYi Zen Hei unter Linux. `parse` gibt Strukturzählungen (Absätze, Tabellen, Runs, Zeichen, Schriftnamen, Größen, Farben) aus, ohne eine PDF zu schreiben.

Der Stapelmodus teilt geladene Schriftartenbytes und Stem-Suchergebnisse innerhalb eines Prozesses über Dateien hinweg. Ergebniszeilen werden unabhängig von der Fertigstellungsreihenfolge in Eingabereihenfolge ausgegeben. Ein fehlgeschlagener Input stoppt die übrigen Dateien nicht; seine Zeile meldet `ERR` und erfolgreiche PDFs bleiben erhalten. Exit-Codes: `0` alles erfolgreich, `1` mindestens ein Fehler, `2` ungültige Argumente oder keine `.docx`-Dateien gefunden. Mit `--strict` zählt auch ein bekanntes Teilergebnis als Fehler (Exit-Code `1`); ohne diese Option kann ein teilweise konvertiertes Dokument einen Exit-Code `0` haben. Nicht zulässige Schrifteinbettung führt unabhängig davon zu einem Fehler vor dem Schreiben.

Historische Beispielausgabe eines einzelnen Laufs (jeder Befehl gibt eine Zeile mit Zählern und Phasenzeiten in ms aus; hier umbrochen, Einzellaufzeiten schwanken und Mediane stehen unter Messwerte):

```text
$ ream convert samples/manual/zh-10p.docx out.pdf
pages=14 lines=392 glyphs=12572 tables=0 skippedTables=0 images=0 skippedImages=0 fonts=10
  font=91444 bytes pdf=92223 bytes  load=171.5ms(scan=9.2,read=105.4) parse=9.5ms layout=10.3ms
  subset=4.2ms write=23.3ms total=219.6ms
```

### Als Rust-Bibliothek

`ream-core` stellt `convert` und `parse_file` direkt bereit. `font_path` akzeptiert einen beliebigen gültigen Pfad zu einer `.ttf`-, `.ttc`- oder `.otf`-Datei; weitere Schriften werden aus dem Dokument und den Systemverzeichnissen aufgelöst.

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

`ream_core::convert` hält Dokument-, Fontslot- und Layoutzustand lokal zum jeweiligen Aufruf und verwendet keinen `unsafe`-Code. Mehrere Threads können die Funktion parallel aufrufen; bei gleichem Input und denselben Schriften entstehen PDFs, die byteweise mit einem seriellen Lauf übereinstimmen:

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

Schriftartenbytes (`Arc<[u8]>`, nur Dateien bis 256 MiB werden vorgehalten), Stem-zu-Pfad-Zuordnungen (einschließlich Fehltreffern) und der Schriftartenverzeichnis-Index werden pro Prozess einmal gecacht und aufrufübergreifend geteilt; gleichzeitige erste Fehlzugriffe auf dieselbe Datei teilen sich einen einzigen Lesevorgang. Der Cache setzt voraus, dass Schriftdateien und -verzeichnisse während der Laufzeit des Prozesses unverändert bleiben; nach dem Installieren oder Ersetzen von Schriften den Prozess neu starten.

## Messwerte

**Historische Windows-Messwerte einer älteren Entwicklungsfassung.** Diese Ergebnisse sind weder aktuelle Messungen noch plattformübergreifend vergleichbar. Den aktuellen Regressionsvergleich und dessen Grenzen finden Sie im [englischen README](../../README.md#benchmarks).

### Binärdatei, Speicher und Ausgabegröße

| Kennzahl | Gemessen | Messgrundlage |
|---|---|---|
| Gestrippte Release-Binärdatei | [Aktueller Messwert](../../README.md#benchmarks) | Plattform- und buildabhängig |
| Direkte / externe normale Crates | 4 / 16 | `cargo tree -p ream-core --edges normal` (ohne `ream-core` selbst) |
| Maximaler physischer Speicher (`zh-10p`) | 143.5 MB | Maximaler `PeakWorkingSetSize` über 4 Aufwärm- und 10 Messläufe bei `zh-10p` mit Standardschriften; inklusive vorgeladener Fett/Kursiv-Schnitte |
| Wanduhrzeit je Prozess (18 manuelle Beispiele) | 180.8–285.8 ms | Median der Prozess-Laufzeit je Beispiel über 10 Läufe nach 4 Aufwärmläufen, inklusive Prozessstart und -ende |
| Byte-Verhältnis `pdf` / `docx` (Median / gesamt) | 0.47 / 0.63 | Byteverhältnis `pdf/docx` über die 115 gültigen Konvertierungen (Median und Gesamtverhältnis); maximales Einzelverhältnis 4.80 |
| Prozess-interner Durchsatz (12 Threads) | 76.9 docs/s | 136-Task-Pool (34 Dokumente × 4), 12 Threads auf Ryzen 5 5500U: 513 MB maximaler privater Speicher, PDFs byteweise identisch zu 1 Thread |

### Zeiten nach Phase

| Beispiel | Seiten / Glyphen | Laden (Lesen), ms | Parsen, ms | Layout, ms | Subset, ms | Schreib., ms | Gesamt, ms |
|---|---|---|---|---|---|---|---|
| `zh-10p` | 14 / 12,572 | 174.0 (109.9) | 9.4 | 9.45 | 2.95 | 21.9 | **219.9** |
| `zh-toc` | 7 / 5,600 | 154.5 (20.1) | 3.1 | 3.55 | 0.7 | 5.2 | **167.2** |
| `zh-sections` | 5 / 2,349 | 176.3 (108.5) | 9.7 | 1 | 0.5 | 2.8 | **194.2** |
| `zh-table` | 2 / 1,067 | 174.2 (108.5) | 9.1 | 1.1 | 0.8 | 3.8 | **189.2** |
| `zh-sample` | 1 / 898 | 157.8 (16.8) | 0.5 | 0.6 | 3.15 | 9.6 | **172.3** |

Median aus 10 Messläufen nach 4 Aufwärmläufen unter Windows mit Standardschriftauflösung (ohne `--font`). Das Laden der Schriften dominiert: `load` umfasst das Lesen des Schriftverzeichnisses und der Schnittdateien; in Klammern steht allein die reine Festplattenlesezeit. Das reine Layout der 14-seitigen `zh-10p` dauert 9.45 ms. `total` ist die Gesamtzeit der Engine und umfasst auch Schriftabdeckung und Zeichen-Slot-Auflösung ohne eigene Spalte.

### Stapel- und Parallelverarbeitung

Arbeitslast: 136 Konvertierungen von 34 viermal wiederholten Dokumenten (19 chinesische Layout-Samples und 15 Korpusdokumente, darunter eine 177-seitige Datei) unter Windows x86_64, AMD Ryzen 5 5500U (6 Kerne, 12 Threads, 16 GB RAM). Die Bibliothekszeilen rufen `ream_core::convert` aus einem Thread-Pool auf (Basisschrift `Deng.ttf`, vollständiges Font-Fallback aktiv). Die CLI-Zeilen führen `ream convert <dir> --out-dir <dir> --jobs N` pro Stufe in einem neuen Prozess auf 136 unterschiedlich benannten `.docx`-Dateien aus, mit Standard-Schriftauflösung (ohne `--font`). Werte sind Mediane der Läufe 2 bis 4 nach einem Warmlauf; Speedup ist das Verhältnis der Gesamtdauern gegenüber 1 Worker:

Prozess-interner Bibliotheksaufruf (`ream_core::convert`):

| Threads | Gesamtdauer | Durchsatz (Dok./s) | Max. privater Speicher | Speedup |
|---|---|---|---|---|
| 1 | 4.78 s | 28.4 | 295 MB | 1.00× |
| 2 | 3.49 s | 38.9 | 365 MB | 1.37× |
| 4 | 2.98 s | 45.6 | 487 MB | 1.60× |
| 8 | 1.82 s | 74.6 | 514 MB | 2.63× |
| 12 | 1.77 s | 76.9 | 513 MB | 2.70× |

CLI-Ordnerstapel (`ream convert <dir> --out-dir <dir>`):

| `--jobs` | Gesamtdauer | Durchsatz (Dateien/s) | Max. privater Speicher | Speedup |
|---|---|---|---|---|
| 1 | 4.86 s | 28.0 | 295 MB | 1.00× |
| 2 | 3.00 s | 45.3 | 361 MB | 1.62× |
| 4 | 2.13 s | 64.0 | 482 MB | 2.28× |
| 8 | 1.91 s | 71.3 | 513 MB | 2.54× |
| 12 | 1.89 s | 71.9 | 513 MB | 2.57× |

Alle oben genannten Thread-Zahlen erzeugten byteweise identische PDFs (0 Byte-Unterschiede). Bei 1 Thread beträgt die durchschnittliche Engine-Zeit pro Task Schriften 2.7 ms, Parsen 11.9 ms, Layout 7.2 ms, Subsetting 1.0 ms und PDF-Schreiben 10.6 ms (gesamt 33.4 ms). Schriftartenbytes werden pro Datei und Prozess nur einmal gelesen, daher nutzen 12 Threads nur das 1.74-Fache des maximalen privaten Speichers von 1 Thread. Auf 6 physischen Kernen flacht der Durchsatz jenseits von 4–8 Workern ab, weil XML-Parsen, Layout-Heap-Allokation und der gemeinsame L3-Cache um Ressourcen konkurrieren und die Paginierung innerhalb eines Dokuments sequenziell ist; eine einzelne `.docx`-Datei wird intern nicht parallelisiert. Jeder neue CLI-Prozess liest Schriftarten beim Befüllen des Caches zunächst einmal ein, weshalb viele Dateien in einem Prozess schneller verarbeitet werden als über einen Prozess je Datei.

### Word-Übereinstimmung und Korpus

| Testsuite | Ergebnis |
|---|---|
| Manuelle Regressionssuite (18 Beispiele mit Word-Referenz-PDF) | 18/18 Seitenzahlen stimmen mit Word überein; mittlere zeilenweise Zeichenüberlappung ohne Leerraum **100.00%** (18/18 Dokumente auf jeder Seite bei 100.00 %) |
| Öffentlicher Korpus (128 Dateien aus Apache POI / ClusterFuzz) | **115** zu gültigen PDFs konvertiert (`pdf-fail=0`, null Panics); **13** fehlerhafte ClusterFuzz-Archive beim ZIP-EOCD/CDFH-Lesen abgelehnt; **156.1 ms** mittlere Engine-Zeit je konvertierter Datei |
| Korpus-Teilmenge mit Word-Referenz-PDFs (15 Dokumente) | **15/15** Seitenzahlen stimmen mit Word überein; durchschnittliche Zeichenüberlappung (ohne Leerraum) pro Dokument **100.00%** (15/15 Dokumente auf jeder Seite bei 100.00% Dice, einschließlich `55966`, dessen `w:showingPlcHdr`-Platzhalter-Inhaltssteuerelemente den Inhalt des Seed-Steuerelements übernehmen) |
| `bug65649` (15 `sectPr`, 21 Tabellen) | **177/177** Seiten; alle sechs Abschnittstitel (`ЛОКАЛЬНАЯ СМЕТА № 1–6`) beginnen auf den exakten Word-Seiten (22, 35, 53, 70, 78, 88); durchschnittliche Zeichenüberlappung pro Seite **100.00%** (177/177 Seiten bei 100 %); alle sechs Fußnoten (eine in einer Tabellenzelle) liegen auf den Word-Seiten |
| Deterministische Ausgabe (SHA-256 der PDF) | **18/18** mit identischem SHA-256 bei zwei aufeinanderfolgenden Läufen mit Standardschriften |

![Detail crops](../assets/detail-crops.png)

### Werte reproduzieren

```sh
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test --release --all
cargo build --release
target/release/ream convert samples/manual/zh-10p.docx out.pdf
```

Mit `cargo build --release` bauen und `target/release/ream` aufrufen (`target/release/ream.exe` unter Windows). Die Zeichenüberlappung ist der Sørensen–Dice-Koeffizient zwischen den Multimengen der nichtleeren Zeichen aus einer Ream-PDF-Seite und der zugehörigen Seite der eingecheckten Word-Referenz-PDFs in `samples/word-ref/manual/`. Die Seitenzahlparität verlangt gleiche Seitenzahlen bei allen 18 Beispielen mit Referenz (`zh-scripts.docx` besitzt keine Referenz-PDF, da komplexes Arabisch-/Indisch-Shaping in dieser älteren Fassung nicht abgedeckt war). Zeiten sind Mediane von 10 Läufen nach 4 Aufwärmläufen der Release-Binärdatei. Die nicht eingecheckte offene Korpora-Liste steht in `samples/corpus.txt` (Dateinamen aus `apache/poi` `test-data/document`, Branch `trunk`, nach `samples/corpus/` ladbar); die 15 lokalen Word-Referenz-PDFs in `samples/word-ref/corpus/` sind optional. Details je Beispiel stehen in `samples/README.md`.

## Schriften

Schriften werden je Zeichen aufgelöst, nicht pauschal für das Dokument oder den Run.

1. **Angabe im Dokument**: `w:rFonts` am Run, vererbt über die `rStyle`/`pStyle`-Kette und `docDefaults`, danach das `fontScheme` aus `theme1.xml` (`latin`, `ea` und `<a:font script="Hans|Hant|Jpan|Hang">`).
2. **Skriptsprache des Themes**: Ist `a:ea` leer, wird `<a:font script="...">` über `w:themeFontLang` `w:eastAsia` gewählt (`ja` → `Jpan`, `ko` → `Hang`, `zh-TW`/`zh-HK`/`zh-MO` → `Hant`, `zh` → `Hans`); `Hans` ist nur der Fallback für Chinesisch.
3. **Vom Namen zur Datei und zu Varianten**: Chinesische und lateinische Aliase (`宋体`, `微软雅黑`, `ＭＳ 明朝`, Times, Arial, Calibri …) werden zuerst Dateistämmen zugeordnet, danach durchsucht ein lazy aufgebauter Verzeichnisindex die Systemschriftordner. Fett-, Kursiv- und Fettkursiv-Dateien (Dateistämme `bd`/`b`/`bold`, `i`/`it`/`italic`, `bi`/`z`/`bolditalic`, geprüft anhand der OS/2- und head-Flags) werden zusammen mit den Basisschnitten vorgeladen.
4. **Glyphenabdeckung und Schriftsystem-Fallback**: Fehlende Zeichen fallen auf die Sekundärschrift, dann auf die plattformspezifischen Han-Schriften (unter Windows Microsoft YaHei und SimSun) und anschließend auf bedarfsgeladene Schriftsystem-Fonts (Hangul, Thai, Devanagari, Hebräisch, Arabisch, Symbole) zurück. Ohne `msmincho.ttc` dient MS Gothic bei `MS Mincho` nur als Abdeckungsprüfer: Abgedeckte Kanji werden mit Serifen-Konturen von SimSun gezeichnet, vereinfachte Han außerhalb des MS-Gothic-Repertoires direkt mit Microsoft YaHei.

- Han-Zeichen und lateinische Buchstaben/Ziffern im selben Run können verschiedene Schriften nutzen und bringen jeweils eigene Metriken ein; ein Run mit Han-Zeichen, das nur eine lateinische Schrift nennt, wird mit der Han-Schrift der Plattform gezeichnet und übernimmt deren Zeilenhöhenmetrik.
- Gemäß `autoSpaceDE` und `autoSpaceDN` wird zwischen Han und lateinischen Buchstaben/Ziffern links und rechts ein Viertel-Geviert eingefügt; lässt sich pro Absatz abschalten.
- Das von der Schrift deklarierte `lineGap` bleibt bei CJK-Schriften außen vor (`base_lh = em_height × 1.298`); lateinische Schriften nutzen `em_height + line_gap` (bei Times etwa `1.15` em).
- CFF-Konturschriften (Noto CJK unter Linux, PingFang unter macOS) besitzen keine `glyf`-Tabelle; beim Subsetting werden kubische Kurven mit 1/500-em-Toleranz in quadratische umgewandelt, sodass die eingebettete Untermenge reines, beim Vergrößern glattes TrueType bleibt.
- Echte Fett-, Kursiv- und Fettkursivkonturen laufen mit ihren eigenen Laufweiten und ohne synthetische Flags. Ein Schnitt ohne echte Variante nutzt für Fett PDF-Füllung plus Kontur (`2 Tr`, Linienbreite `size/35` pt) und für Kursiv eine Textmatrix-Scherung von 0.21. Schriftwörterbücher entstehen nur für Schnitte, die tatsächlich Glyphen zeichnen, mit PostScript-`BaseFont`-Name und deterministischem 6-Buchstaben-Präfix.

## Seitenmodell

Die Zeilenhöhe hängt nur von Schriftmetriken und `w:spacing` ab, unabhängig von einer Zeichenfläche.

| Regel | Formel |
|---|---|
| Einfach (`auto` mit 1.0) | `base_lh` je Schrift: CJK-Schriften `1.298 × (ascender − descender) / upem`, lateinische `(ascender − descender + lineGap) / upem` |
| Mehrfach (`auto` Faktor `m`) | `min(snap(f) × m, snap(f × m))` mit `f = base_lh × size` (ohne `docGrid` ist `snap` die Identität, also `f × m`) |
| Mindestens (`atLeast`) | `max(Punktwert, einfacher Abstand)` in pt; hat Vorrang vor `docGrid` |
| Exakt (`exact`) | `Punktwert` in pt; hat Vorrang vor `docGrid` |

- **Höchste Schrift der Zeile**: Die natürliche Höhe einer Zeile ist das größte `size × base_lh` ihrer Glyphen, weshalb rein lateinische Zeilen in einem CJK-Absatz niedriger sind. Leere Absätze übernehmen ihren Grad aus der Absatzmarke (`w:pPr/w:rPr`).
- **`docGrid` (`type="lines"`)**: `snap` rundet auf das nächste ganze Vielfache von `linePitch` auf. Bei 18-pt-Raster und 11-pt-SimSun rücken einfach, 1.5-fach und doppelt um 18, 27 bzw. 36 pt vor; 10.5-pt-Microsoft YaHei in einem 15.55-pt-Raster nimmt bei allen drei Faktoren zwei Raster (31.1 pt). Ein `docGrid` mit `linePitch`, aber ohne `w:type`, rastet nicht ein.
- **Seitenumbrüche**: Die Schusterjungen-/Hurenkinderkontrolle hält mindestens zwei Zeilen auf beiden Seiten eines Umbruchs. `w:keepLines` verschiebt einen auf eine Seite passenden Absatz vollständig auf die nächste Seite; `w:keepNext` bindet die letzte Zeile an die erste Zeile des Folgeblocks, mit Kettenbruch-Vorhersage, wenn der Folgeabsatz durch eigene `keepNext`- oder Witwenregeln auf der aktuellen Seite keine Zeile platzieren würde (paarweise Prüfung verhindert, dass Dokumente mit fast durchgehendem `keepNext` sich kaskadenartig leerspielen). Auf derselben Seite trennt `max(prev.after, next.before)` benachbarte Absätze. `w:pageBreakBefore` beginnt einen Absatz auf einer neuen Seite, sofern er nicht bereits oben auf einer Seite steht, behält `max(0, w:before - w:after des vorherigen Absatzes)` oberhalb der ersten Zeile bei und wird in Tabellenzellen ignoriert.
- **Tabellenfluss**: Ohne `cantSplit` oder `exact` `trHeight` werden Zeilen am Seitenende entlang ganzer Zeilengrenzen innerhalb des Restraums nach Abzug des Zellinnenabstands oben/unten geteilt (die ganze Zeile wandert auf die nächste Seite, sofern sie nicht höher als eine Seite ist). Kann das erste Teilstück einer Zeile auf einer Seite nicht für jede Zelle mit verbleibenden Zeilen mindestens eine Zeile fassen, wandert das Teilstück vollständig auf die nächste Seite statt die erste Zeilenbandbreite zu schneiden; ist eine einzelne Zeile höher als die gesamte Textfläche, werden pro Durchlauf trotzdem eine Zeile je Zelle vorangetrieben, damit der Umbruch stets endet. Führende `tblHeader`-Zeilen wiederholen sich auf jeder Seite. `before`/`after` und Zeilenabstand aus `pPr` des Tabellenstils überschreiben `docDefaults`, sofern der Absatz oder sein `pStyle` dieselbe Eigenschaft nicht deklariert; das `after` des letzten Absatzes einer Zelle geht in die Zeilenhöhe ein.
- **Tabulatoren und Grundlinien**: `w:leader="dot"` setzt Punkte auf einem am Seitenursprung `x=0` verankerten Raster mit Schrittweite `round(advance × 20) / 20` pt und übernimmt jeden Punkt, der vor dem Ziel endet. Außerhalb von `docGrid` liegt die Grundlinie bei `auto`-Abstand `ascent + (font_lh − ascent − descent) / 2` unter der Oberkante des Zeilenkastens, sodass der zusätzliche Abstand bei Mehrfachzeilenabstand unter der Grundlinie hängt; unter `docGrid` (`type="lines"`) zentriert sich die EM-Box in der eingerasteten Zeilenhöhe. Tabellenzellen-Grundlinien liegen `max((font_lh + ascent − descent) / 2, ascent)` unter der Oberkante des Zeilenkastens.

## Bekannte Abweichungen

| Bereich | Stand |
|---|---|
| Endnoten | Sowohl Platzierung am Dokumentende (`docEnd`) als auch am Abschnittsende (`sectEnd`) sind modelliert (Position aus `endnotePr/pos` in `settings.xml`; für `sectEnd` stammen `numFmt`/`numStart`/`numRestart` aus dem `sectPr/endnotePr` des jeweiligen Abschnitts), mit Trennabsatz, `continuationSeparator`-Fortsetzungsabsätzen auf Überlaufseiten und `widowControl` aus der Formatvorlagenkette des Endnotenabsatzes statt einer fremden Standardabsatzvorlage. Endnotenzeichen (`endnoteReference`, `endnoteRef`) erhalten `w:vertAlign` aus der Kaskade von Run und Zeichenvorlage, und Hochstellungszeichen auf CJK-Plätzen nutzen 50 % Skalierung in halben Punkten (DengXian-Zeichen messen 5.0/5.5 pt gegenüber 5.04/5.52 pt in Word, relative Anhebung in `c8_contsep_custom` innerhalb von 0.05 pt). Auf `endnotes.docx` geben sowohl Word als auch Ream 1 Seite mit 100 % Wort-Dice aus; relativ zur letzten Textzeilen-Basislinie weicht die erste Endnotenzeile um 0.07 pt und die Linienposition um 0.00 pt ab. Über 21 gezielte Positionierungs-, Nummerierungs- und Überlauf-Proben stimmen 21/21 Seitenzahlen mit Word überein und alle 58 Seiten erreichen 100.00 % Zeichen-Multiset-Dice pro Seite. Bei einem benutzerdefinierten `continuationSeparator` rückt jedes Leerzeichen vor `<w:continuationSeparator/>` den Linienstart um eine halbe em vor statt um den Leerzeichenschritt der Schrift; 20 von Word exportierte Proben mit Größen von 8–24 pt und vier Schriften stimmen mit Words Linienstart auf 0.07 pt überein. Absatz-Trennzeichen von Endnoten (führendes und `continuationSeparator`) bleiben außerhalb des `docGrid`, und eine Endnote mit explizitem `w:snapToGrid="0"` behält ihre natürliche Zeilenhöhe auch als erste Note einer Fortsetzungsseite; in 8 von Word exportierten Rasterproben (linePitch 15–21 pt, Notiztext 10–12 pt, gerastete und ungerastete Notizen) liegt die Trennlinie innerhalb von 0.08 pt und die Basislinie der ersten Note innerhalb von 0.16 pt zu Word, bei 8/8 übereinstimmenden Seitenzahlen. |
| Inhaltssteuerelemente mit Platzhalter (`w:sdt`) | Nicht-Platzhalter-`w:sdt`-Steuerelemente geben ihre in `sdtContent` gespeicherten Runs aus. Wenn `word/glossary/document.xml` vorhanden ist, folgen Blatt-Steuerelemente mit `w:showingPlcHdr` (außer `w:val` ist `0`, `false`, `off` oder `no`), deren `w:placeholder/w:docPart`-Name unter `w:docParts/w:docPart/docPartPr/w:name` eingetragen ist, Words Platzhalter-Auflösung beim Öffnen: Das erste geeignete Blatt je `docPart` bildet den Inhaltssaatwert und behält ihn, und ein späteres geeignetes Blatt, dessen aktuelle Zeichenposition im Textfluss höchstens dem ursprünglichen Inhaltsanfang des letzten Blatts im Dokumentkörper entspricht, übernimmt eine tiefe Kopie der `sdtContent`-Kinder des Saatwerts (inklusive Run-Formatierung, Formatvorlagen und Zeilenumbrüchen, mit Anpassung von Inline-/Block-Unterschieden). Verschachtelte Container-`sdt`-Hüllen bleiben erhalten, während ihre inneren Blätter an ihren eigenen Positionen mitwirken; Steuerelemente in Tabellen und mehrabsätzige Blocksteuerelemente folgen Words Zeichenpositionsmodell. `w:showingPlcHdr`-Steuerelemente ohne passenden Glossar-`docPart` (oder in Dokumenten ohne `word/glossary/document.xml`) geben ihr gespeichertes `sdtContent` aus; `w:dataBinding`-XML-Bindungswerte und weitere `w:sdt`-Verhalten werden nicht aufgelöst. |
| Spaltenbreiten | Bei manuellen Festbreitentabellen (`zh-table`, `zh-table2`) liegen vertikale Rahmen innerhalb von 0.15 pt zu Word; kompatibles `tblInd` und `w:jc` positionieren die Rahmen auf `bug65649` Seite 100 bei 0.18–0.33 pt und die Außenrahmen zentrierter Tabellen innerhalb von 0.12 pt. Die inhaltsbasierte Auto-Anpassung (`tblLayout="auto"`) bestimmt Spaltenbreiten aus den minimalen und bevorzugten Inhaltsbreiten der Zellen zusammen mit `tcW` (`dxa`/`pct`), `tblW` und den `tblGrid`-Verhältnissen; bei übereinstimmenden Zellrändern liegen bei allen 73 Auto-Layout-Proben die Spaltenrahmen innerhalb von 1 pt von Word (maximal 0.67 pt) und bei allen 73 innerhalb von 3 pt; verbundene Zellen (`dxa`-Verbund hebt die letzte abgedeckte Spalte um den ungedeckten Rest an, automatischer Verbund skaliert die abgedeckten Spalten proportional), gemischte Prozent-/Auto-Spalten und reine Prozent-Auto-Tabellen folgen demselben Modell, und 39 zusätzliche Verbundproben stimmen mit den von Word gespeicherten `gridCol`-Breiten innerhalb von 0.1 pt überein, während 20 `tblInd`-Proben die linken Rahmen innerhalb von 0.3 pt zu Word halten. |
| Fußzeilengrundlinie | Die letzte Zeilenbox der Fußzeile sitzt mit ihrer Unterkante auf `pgMar.footer`; die verbleibende Basislinienabweichung zu Word (y von oben, Ream minus Word) beträgt für `zh-header` und `zh-header-logo` −0.19 pt, für `zh-sections` −0.13 bis −0.15 pt und für `zh-first-even` −0.09 pt. |
| Textwasserzeichen | VML-Textwasserzeichen (`v:shape` mit `v:textpath`) werden als gedrehter Text mit Füllfarbe und Deckkraft gezeichnet, in der Textbereichs- oder Seitenmitte zentriert und entweder an Formhöhe und Vorschubbreite (klassisches Textpath) oder an die Glyphen-Tintenbox (`fitpath`) angepasst. |
| Kopf- und Fußzeilenformen | Absatzrelative Anker werden pro Kopf-/Fußzeilenabsatz der obersten Ebene verfolgt, einschließlich Zeilenbox-Versätzen und Words oberer Ausrichtungssemantik; der Abstand nach dem letzten Kopfzeilenabsatz wird in den Textabstand einbezogen. Schwebende DrawingML-Formen (`wp:anchor`) in Kopf- und Fußzeilen zeichnen Bilder (Drehung im Uhrzeigersinn und `a:srcRect`-Zuschnitt), Rechtecke (`rect` mit Volltonfüllung, Kontur, Deckkraft und Drehung), gerade Verbinder (`line`) und Textfelder (Absatzlayout mit Innenabständen und oberer/mittlerer/unerer Verankerung); ihre Anker werden mit Versätzen oder Ausrichtung (einschließlich `wp:effectExtent`) gegen Seiten-, Rand-, Spalten- und Absatzboxen aufgelöst. Füll- und Konturfarben lösen `srgbClr`, Design-`schemeClr` (mit den Aliasen `tx1`/`bg1`/`tx2`/`bg2`) und `sysClr` auf und wenden `tint`, `shade`, `lumMod`/`lumOff`, `satMod`/`satOff` sowie `alpha` an. Weitere voreingestellte Geometrien und Transformationskombinationen sind nur teilweise unterstützt; VML-rect/line, oval und roundrect gehören zu den verifizierten Teilmengen. |
| Über Seiten getrennte `vMerge`-Zellen | Zeilen einer `vMerge`-Zelle unterhalb des Seitenendes laufen in der ersten Fortsetzungszeile auf der nächsten Seite weiter; vertikale Ausrichtung und Zeilenabstand über Seiten hinweg werden pro Zeilensegment und nicht über einen gemeinsamen zusammengeführten Kasten berechnet. |

Numerische Beispielnamen (`bug65649`, `55966`) bezeichnen Dateinamen aus der externen Korpusliste [samples/corpus.txt](../../samples/corpus.txt) (Apache POI `test-data/document`); Namen mit `zh-*` bezeichnen die in [samples/README.md](../../samples/README.md) aufgelisteten manuellen Fixtures.

## Mitwirken

Build-Konfiguration, Neuerzeugung von Beispielen, Codierungsregeln (Kommentare und CLI-Ausgabe auf Englisch, kein `unsafe`-Code) und CI-Prüfungen stehen in [CONTRIBUTING.md](../../CONTRIBUTING.md).

Sicherheitsmeldungen folgen [SECURITY.md](../../SECURITY.md), Verhaltensregeln folgen [CODE_OF_CONDUCT.md](../../CODE_OF_CONDUCT.md), veröffentlichte und unveröffentlichte Änderungen stehen in [CHANGELOG.md](../../CHANGELOG.md).

Das von jedem manuellen `.docx`-Beispiel isoliert geprüfte Verhalten ist in [samples/README.md](../../samples/README.md) aufgelistet.

## Lizenz

Doppellizenziert unter MIT oder Apache-2.0, nach Wahl. Volltexte: [LICENSE-MIT](../../LICENSE-MIT) · [LICENSE-APACHE](../../LICENSE-APACHE)<br>
Copyright (c) 2026 Tan Lei

## Star history

<div align="center">

[![Star history](https://api.star-history.com/svg?repos=tanlei888/ream&type=Date)](https://github.com/tanlei888/ream/stargazers)

</div>
