<div align="center">

<img src="../assets/logo.svg" width="112" alt="Ream logo">

# Ream

**Conversión determinista de `.docx` a `.pdf` en un único binario nativo.**

Motor de composición en Rust puro, subconjuntador TrueType/CFF y generador PDF 1.7: sin Office, LibreOffice ni navegador.

[![CI](https://github.com/tanlei888/ream/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/tanlei888/ream/actions/workflows/ci.yml) [![Platform](https://img.shields.io/badge/platform-Windows%20%7C%20Linux%20%7C%20macOS-lightgrey)](#inicio-rápido) [![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue)](../../LICENSE-MIT) [![Rust](https://img.shields.io/badge/rust-stable%20%C2%B7%20edition%202021-orange?logo=rust)](https://www.rust-lang.org/) [![Unsafe code](https://img.shields.io/badge/unsafe-forbidden-success)](../../Cargo.toml)

[English](../../README.md) | [简体中文](README.zh-CN.md) | [繁體中文](README.zh-TW.md) | [日本語](README.ja.md) | [한국어](README.ko.md)<br>
**Español** | [Français](README.fr.md) | [Deutsch](README.de.md) | [Русский](README.ru.md) | [Português (BR)](README.pt-BR.md)

[Funciones](#alcance) · [Arquitectura](#arquitectura) · [Inicio rápido](#inicio-rápido) · [Mediciones](#mediciones) · [Paginación](#modelo-de-paginación) · [Limitaciones](#diferencias-conocidas)

</div>

---

Ream convierte `.docx` a PDF 1.7 desde un único binario nativo reducido. La lectura del contenedor, la cascada de estilos, la resolución de fuentes, la maquetación, la generación de subconjuntos y la escritura PDF residen en `ream-core`, que enlaza **4 crates directos** (`zip` solo con `deflate`, `quick-xml`, `ttf-parser` y `miniz_oxide`; 16 crates externos en el árbol de dependencias normales). Con `unsafe_code = "forbid"` en todo el workspace y recorridos ordenados (`BTreeSet`/`BTreeMap`), conversiones repetidas de la misma entrada con las mismas fuentes producen PDF idénticos byte a byte. Las mediciones actuales por plataforma se publican en el [README en inglés](../../README.md#benchmarks).

Antes de escribir la salida, Ream comprueba los permisos de incrustación de las fuentes que realmente se usan. Si no puede verificar el permiso de incrustación de contornos o de subconjuntos, o este no está permitido, devuelve un error sin sustituir la fuente en silencio. Véanse los [permisos de incrustación y las limitaciones de las fuentes antiguas](../font-embedding.md).

![Word vs Ream on page 1 of zh-10p](../assets/preview-word-vs-ream.png)

Izquierda: PDF de referencia exportado por Word (`ExportAsFixedFormat`). Derecha: binario de lanzamiento de Ream con resolución de fuentes predeterminada (sin `--font`). Ambas páginas contienen los mismos caracteres no vacíos; el número de páginas coincide en las 14 páginas de `zh-10p`.

## Alcance

Los detalles de la tabla incluyen pruebas de desarrollo anteriores. El alcance verificado vigente está en el [README en inglés](../../README.md#capabilities) y el [registro de cambios](../../CHANGELOG.md).

| Área | Soporte |
|---|---|
| Estructura | Varias secciones con tamaño, márgenes y orientación de página propios (`sectPr`); `docDefaults` y herencia de estilos de párrafo, carácter y tabla a lo largo de `basedOn`. Las cadenas de `keepNext` se mueven a la página siguiente desde el inicio solo si la cadena no cabe en la página actual, y mantienen la unión a través de tablas cuya última fila usa `keepNext`. Los saltos de página forzados dentro de un párrafo (`w:br` de tipo página) dividen el texto exactamente en la posición del salto, y `w:contextualSpacing` también se aplica entre párrafos con el estilo predeterminado. `w:type` admite `nextPage`, `continuous`, `oddPage` y `evenPage` como inicio de sección: `oddPage` y `evenPage` siempre comienzan en una página nueva e insertan una página de relleno completamente en blanco, sin encabezado ni pie (con la geometría de página de la nueva sección), cuando la paridad del siguiente número de página no coincide. `evenAndOddHeaders` elige las ranuras de encabezado y pie según la paridad del número de página impreso; si la primera sección empieza en `evenPage`, su número impreso se desplaza a 2 sin añadir una página PDF; y tras un salto de sección no continuo al final seguido de una sección final vacía sin bloques de cuerpo se emite igualmente la página de esa sección con su encabezado y pie. En 36 sondas exportadas con Word sin reinicio de numeración (saltos de sección par/impar, encabezados pares/impares, desplazamiento de la primera sección, cadenas de secciones vacías y sección final vacía), las 36/36 coinciden con Word en número de páginas y geometría, y las 95/95 páginas obtienen Dice de caracteres no blancos del 100.00%. En `w:pgNumType`, `w:start` reinicia el número impreso de `PAGE` (incluido `start="0"` que imprime `0`) y lo ajusta hacia arriba para cumplir la paridad de `oddPage`/`evenPage` sin insertar una página de relleno física; `w:fmt` admite `decimal`, `lowerRoman`, `upperRoman`, `lowerLetter` (por ejemplo `z`, `aa`, `bb`), `upperLetter` y `decimalZero`, y vuelve a `decimal` en secciones posteriores que lo omiten. Las secciones `continuous` que comparten página ignoran `pgNumType`. En encabezados y pies, `NUMPAGES` es el total físico en decimal y `SECTIONPAGES` el número de páginas físicas de la sección actual en decimal; `titlePg` activa la ranura de primera página en la primera página propia de cada sección (una sección `continuous` que comparte página conserva el encabezado y pie de la sección anterior) y `PAGEREF` usa el formato de numeración de la página de destino por defecto o las opciones `\* arabic`/`roman`/`ROMAN`/`alphabetic`/`ALPHABETIC`. Frente a `ExportAsFixedFormat` de Word, las 4 sondas de reinicio de paridad con `pgNumType start` (10/10 páginas) y las 26 sondas específicas de `pgNumType`/`titlePg`/`SECTIONPAGES`/`PAGEREF` (76/76 páginas) coinciden con Word en páginas y obtienen Dice de caracteres no blancos del 100.00% por página, al igual que las 8 sondas de sección final vacía (16/16 páginas). |
| Estilo de caracteres | Tamaño, `w:color` (`auto` corta la herencia de color del estilo), negrita, cursiva, `w:caps`, subrayado y tachado en runs latinos, CJK y multiescritura. El color se emite en el relleno de glifos, los trazos sintéticos de negrita y los adornos; usa caras reales de negrita/cursiva si están disponibles y recurre al trazo y la inclinación PDF en caso contrario. Los superíndices y subíndices de `w:vertAlign` dependen de la ranura de fuente que dibuja cada glifo: las ranuras Latin usan 65 % redondeado a medios puntos con elevación `base - size`, y las ranuras CJK (fuentes con cobertura Han como DengXian o SimSun) usan la mitad del tamaño redondeado a puntos enteros (mínimo 2 pt), con elevación igual al tamaño de script y descenso `(round(base / 8) × 0.5).max(0.5)`, sin agrandar la caja de línea por `vertAlign` solo. `w:position` (medios puntos, positivo hacia arriba) desplaza la línea base en `val/2` pt sin cambiar el tamaño (se suma a la elevación de `vertAlign`; se lee de `rPr` directo, `rPr` de marca de párrafo y estilos de carácter con anulación `0`). Las líneas con runs posicionados en cuerpo y celdas de tabla construyen una envolvente común con las cajas de medio interlineado de glifos normales y las cajas desplazadas de glifos posicionados: `auto` sin cuadrícula crece en `(up + down - font_lh).max(0)`, `atLeast` toma `max(spaced_min, up + down)`, `multiple` suma el exceso de envolvente una vez a la altura multiplicada, las líneas ajustadas a cuadrícula redondean `up + down` al alza a múltiplos del paso de cuadrícula y la comprobación de ajuste en página usa el fondo real del texto. `lineRule="exact"` conserva la altura de caja fija `H` sin ajuste a `docGrid` (independiente de `w:snapToGrid`), coloca las líneas base normales a `0.8 × H` bajo la parte superior de la caja de línea en cuerpo, encabezados, pies y celdas, y desplaza desde ahí los glifos posicionados en `rise`. |
| Tipografía y escrituras | Selección por carácter de fuente CJK/latina, `rFonts` y `fontScheme` de `theme1.xml` con fuentes de script `themeFontLang`, reglas kinsoku de salto de línea y espaciado de 1/4 em `autoSpaceDE`/`autoSpaceDN`. El kerning de pares usa subtablas TrueType `kern` de formato 0 horizontales cuando está definido `<w:kern w:val="..."/>` y el tamaño en medios puntos del run es al menos `w:val` (sin `w:kern` o con `w:val` en 0 está desactivado). Las líneas justificadas del cuerpo comprimen los espacios entre palabras a no menos del 75 % de su ancho natural dentro de una banda de exceso relativo del ancho de línea del 2,0 % (las celdas de tabla mantienen el 1,8 %). |
| Tablas | Cascada de espaciado `pPr` del estilo de tabla, formato de caracteres condicional y sombreado de celda de `tblStylePr` según `tblLook` (`wholeTable`, bandas de filas/columnas, primera/última fila y columna, celdas de esquina), `gridSpan`, `vMerge`, `tcBorders` por borde incluido `nil`, `tcMar`/`tblCellMar`, `trHeight` (`atLeast`/`exact`), `cantSplit` y repetición de encabezado `tblHeader`. La posición de `tblInd` en tablas sigue `compatibilityMode` de `settings.xml` (desplazamiento del borde en 15 o superior, del texto de la primera celda en 14 o anterior), con alineación horizontal `w:tblPr/w:jc` (`left`, `center`, `right`). Los anchos de columna siguen `w:tblLayout`: `fixed` usa la geometría de `tcW` y `tblGrid`, mientras que `auto` equilibra los anchos mínimo y preferido del contenido de las celdas con `tcW`, `tblW`, `tblGrid` y las celdas combinadas. El texto de celda se ajusta al ancho de celda menos `max(margen izquierdo, mitad del borde izquierdo)` y `max(margen derecho, mitad del borde derecho)` más las sangrías del párrafo, y las líneas justificadas de celda mantienen los espacios en al menos el 75 % de su ancho natural. |
| Listas y numeración | Niveles `abstractNum`/`num` de `word/numbering.xml`, combinación `lvlOverride`, plantillas de etiqueta `w:numPr`, sangrías y sufijos `suff`; formatos `decimal`, `decimalZero`, `Letter` mayúscula/minúscula, `Roman` mayúscula/minúscula y `ordinal`. |
| Espaciado y saltos | `w:spacing` `auto`/`atLeast`/`exact`, ajuste a `docGrid` (`type="lines"`) con control por párrafo de `w:snapToGrid`, control de viudas y huérfanas, paginación `w:keepNext` y `w:keepLines`, `max(after, before)` entre párrafos contiguos, alineación izquierda/centrada/derecha/justificada, tabulaciones y líderes de puntos. Los valores `w:after` y `w:line` omitidos se inicializan con `docDefaults/pPrDefault` (0 pt después, interlineado sencillo) cuando `pPrDefault` existe y con 8 pt después e interlineado automático `line="278"` en caso contrario; un `w:pStyle` indefinido o que no sea de párrafo recurre al estilo de párrafo predeterminado. Si `w:sz` o `w:rFonts` siguen ausentes tras la cascada, los valores dependen de `w:rPrDefault`: con `w:rPrDefault` presente, el tamaño es 10 pt y la fuente latina Times New Roman; sin `w:rPrDefault`, el tamaño es 11 pt y la fuente latina es la secundaria del tema (o DengXian sin tema), y el texto de Asia oriental recurre al mapeo del tema o a DengXian. Las líneas justificadas con un desbordamiento leve de palabra completa comprimen los espacios en un margen acotado en vez de pasar pronto la última palabra, y los fragmentos de filas de tabla entre páginas aplican control de viudas y huérfanas dentro de los párrafos de celda. |
| Encabezados, pies y campos | Encabezados y pies predeterminados, de primera página y pares/impares (`titlePg`, `evenAndOddHeaders`), notas al pie referenciadas en el cuerpo o en celdas de tabla al final de la página de referencia, notas finales de `endnotes.xml` al final del documento o de sección (`docEnd`/`sectEnd`) con `numFmt`/`numStart`/`numRestart` de `endnotePr` por sección y separadores de continuación entre páginas, y campos `PAGE`, `NUMPAGES` y `PAGEREF`. Las marcas de nota al pie y de nota final (`footnoteReference`, `footnoteRef`, `endnoteReference`, `endnoteRef`) toman `w:vertAlign` de la cascada del run y el estilo de carácter en lugar de forzar superíndice, de modo que si `rStyle` (como `FootnoteReference`/`EndnoteReference`) o `vertAlign` directo no declara superíndice, la marca comparte la línea base y el tamaño del run del texto de la nota. Las notas al pie adyacentes se separan por el máximo entre el `after` del último párrafo de la nota anterior y el `before` del primer párrafo de la siguiente, y el `after` final de la última nota se incluye en la altura del bloque alineado al margen inferior. Cuando `endnotes.xml` no incluye un párrafo separador, el párrafo separador sintetizado dimensiona su caja de línea con el tamaño predeterminado en cascada (`defaults.size_hp`: 10 pt con `rPrDefault`, 11 pt sin él) en lugar del tamaño del estilo de párrafo del cuerpo. El `PAGE` de encabezado/pie sigue el reinicio y formato de `pgNumType`, `NUMPAGES` es el total físico decimal, `SECTIONPAGES` da la longitud decimal de la sección, `titlePg` se aplica en el inicio de cada sección y `PAGEREF` admite los modificadores `\* arabic`/`roman`/`ROMAN`/`alphabetic`/`ALPHABETIC`. Las marcas de agua de texto VML (`v:shape` y `v:textpath`, ajuste clásico al avance y ajuste `fitpath` a la tinta) se dibujan en cada página de encabezado/pie seleccionada como texto girado con color de relleno y translucidez, centrado en el cuadro de márgenes o en la página. Las formas DrawingML flotantes (`wp:anchor`) de encabezado/pie dibujan imágenes, rectángulos con relleno y contorno, conectores rectos y cuadros de texto con composición de párrafos y anclaje vertical, posicionados respecto a cajas de página, margen, columna o párrafo. Cada forma flotante registra su párrafo de encabezado/pie de nivel superior, de modo que los anclajes de varios párrafos usan su caja de línea; el espacio posterior del último párrafo del encabezado también separa el cuerpo. Las predefiniciones ellipse y roundRect se dibujan con curvas Bézier cúbicas (roundRect usa por defecto un radio de un sexto del lado menor); también se leen rect/line, oval y roundrect VML heredados, dando prioridad a DrawingML sobre el fallback VML. |
| Imágenes y medios vectoriales | JPEG incrustado directamente; se admiten variantes PNG con escala de grises, alfa, distintas profundidades de bits y entrelazado. Primer fotograma de GIF; Form XObjects nativos de PDF para trazados SVG estáticos admitidos, EMF acotado y WMF con cabecera placeable. Los trazados GDI, recortes y trazos discontinuos se limitan a subconjuntos verificados. |
| Dibujos y gráficos nativos | Tipos de gráficos admitidos, formas WPS, cuadros de texto, conectores, objetos en línea y ajuste cuadrado o superior/inferior relativo a la página. Los objetos admitidos conservan vectores y texto extraíble. |
| Columnas de sección | Anchos iguales y desiguales, saltos explícitos de columna o página, casos admitidos de equilibrado en secciones continuas y notas al pie en columnas de igual ancho con continuación. |
| Fórmulas OMML | Fracciones, subíndices y superíndices, radicales, matrices, operadores n-arios, acentos habituales, funciones, límites e índices a la izquierda; variantes y ensamblajes OpenType MATH reales cuando están disponibles. |
| Salida PDF | PDF 1.7 con flujos de contenido FlateDecode, un subconjunto Type0 CID por cara que dibuja glifos (contornos `glyf` y CFF convertido a curvas cuadráticas TrueType), nombres `BaseFont` PostScript con etiqueta de subconjunto de 6 letras y anotaciones de enlace URI o de ancla. |

**Limitaciones conocidas:** la ejecución de VBA y los paquetes cifrados quedan fuera del alcance. La representación del control de cambios, las funciones arbitrarias de gráficos/DrawingML/GDI, las combinaciones complejas de ajuste de texto, secciones y tablas, ciertas construcciones OMML, el reordenamiento bidireccional y la conformación contextual de glifos de múltiples escrituras siguen incompletos. `--strict` devuelve un código distinto de cero si detecta omisiones o una maquetación no admitida y conserva el PDF parcial; el código cero no certifica fidelidad total a Word. Véase el [registro de cambios](../../CHANGELOG.md).

La [guía de compatibilidad DOCX (en inglés)](../compatibility.md) detalla los subconjuntos probados, las limitaciones conocidas y el significado de `--strict`.

Los elementos `w:hyperlink` generan anotaciones de enlace URI sobre el rectángulo del texto; los enlaces internos (`w:anchor` y marcadores del índice) apuntan a la página que contiene el marcador.

## Arquitectura

La conversión sigue una canalización lineal en `ream-core/src`; `lib.rs` coordina la carga de fuentes y la fase de composición no llama a ninguna API gráfica del sistema operativo.

![Ream conversion pipeline](../assets/architecture.svg)

| Módulo | Responsabilidad |
|---|---|
| `container.rs` · `xml.rs` | Lectura de entradas ZIP con `zip` (solo la función deflate) y auxiliares de recorrido XML sobre `quick-xml`. |
| `doc.rs` | Parseo del cuerpo, tablas, encabezados/pies y notas al pie a estructuras de runs, párrafos, filas y secciones. |
| `styles.rs` · `theme.rs` | Cascada de estilos (cadenas `basedOn`, `docDefaults`, `pPr`/`rPr` de `tblStyle` y capas condicionales `tblStylePr`) y resolución del esquema de fuentes `theme1.xml` por escritura. |
| `model.rs` | Estructuras en memoria compartidas por el parser, el motor de composición y el escritor PDF. |
| `numbering.rs` | Numeración de listas desde `word/numbering.xml`: búsqueda de nivel, combinación `lvlOverride`, estado de contadores, plantillas de etiqueta, formatos e indentación. |
| `font.rs` | Tabla de alias, caché compartida de bytes de fuentes por proceso e índice de nombres memoizado, retorno de `rFonts`, consulta por `themeFontLang` y métricas por fuente (`em_height`, `ascent`, `descender`, `line_gap`). |
| `layout.rs` | División de líneas, kinsoku, ajuste a retícula, espaciado y justificación, paginación, tablas, notas al pie, tabulaciones, líderes y líneas base. |
| `subset.rs` | Subconjuntación de `glyf` TrueType y conversión de curvas cúbicas CFF a cuadráticas con tolerancia de 1/500 em, emitiendo contornos TrueType. |
| `image.rs` · `pdf.rs` | Decodificación de imágenes ráster, medios vectoriales nativos acotados, recursos y flujos de contenido PDF 1.7, incrustación Type0 CID y anotaciones de enlace. |
| `chart.rs` · `math.rs` · `layout/math.rs` | Modelos de gráficos nativos, análisis de OMML y maquetación de fórmulas con métricas, variantes y ensamblajes de fuentes. |

### Invariantes de diseño

- **Doble pasada condicional**: la primera pasada recoge las páginas de los marcadores y la segunda solo se ejecuta si hay referencias `PAGEREF`.
- **Orden de iteración determinista**: nombres de fuentes, conjuntos de caracteres e IDs de glifos usados pasan por `BTreeSet`/`BTreeMap`; 18/18 muestras manuales dieron el mismo SHA-256 en dos ejecuciones consecutivas.
- **Superficie de dependencias pequeña y auditable**: 4 crates directos, `zip` con `default-features = false` y solo `deflate`, y `unsafe_code` prohibido en todo el workspace.

## Inicio rápido

### Compilación

CI y los binarios de lanzamiento fijan Rust **1.100.1** (edición 2021). Desde la raíz del repositorio:

```sh
cargo build --release --locked
# target/release/ream (.exe on Windows)
```

El perfil de lanzamiento activa `opt-level="z"`, LTO, `codegen-units=1`, `strip` y `panic="abort"`. Si un build local Windows GNU/lld falla con rutas no ASCII, configure `target-dir` con una ruta ASCII en `.cargo/config.toml` no versionado; no es una limitación general de MSVC.

Una etiqueta `v*` que coincide con la versión del workspace publica los archivos solo cuando las cuatro compilaciones nativas pasan las verificaciones; la ejecución manual solo compila. Linux x64 musl, Windows x64 MSVC y macOS ARM64 e Intel: consulte [inicio rápido en inglés](../../README.md#quick-start) y [validación de plataformas](../release-readiness.md) para requisitos y fuentes.

### CLI

```sh
ream convert input.docx output.pdf
ream convert a.docx b.docx c.docx --out-dir out --jobs 4
ream convert docs/ --out-dir out
ream parse input.docx
ream --help
ream --version
```

| Opción | Descripción |
|---|---|
| `--font <path>` | Archivo de fuente base (`.ttf`, `.ttc`, `.otf`). Precedencia: `--font` > variable de entorno `REAM_FONT` > lista de candidatos de la plataforma. |
| `--size <pt>` | Tamaño usado cuando el documento no declara ninguno; por defecto `10.5` pt. |
| `--default-tab <pt>` | Intervalo de tabulación si el documento lo omite (36 pt por defecto; `21` para instalaciones de Word que usan 420 twips). La configuración del documento tiene prioridad. |
| `--single` | Usa una sola fuente para todos los caracteres, para comparación glifo a glifo contra Word. |
| `--strict` | Devuelve un código distinto de cero ante omisiones conocidas o maquetación de texto no admitida; conserva el PDF parcial para su inspección. |
| `--out-dir <dir>` | Directorio de salida para conversión por lotes. Obligatorio con varios archivos de entrada o carpetas; las carpetas se expanden a sus `.docx` directos (sin recursión, ordenados por ruta). Los stems repetidos pasan a `name-2.pdf`, `name-3.pdf`. |
| `--jobs <n>` | Hilos de trabajo en modo por lotes (`n >= 1`). Por defecto toma la paralelización de CPU disponible limitada al número de tareas. `convert <input> <output>` con un solo archivo sigue ejecutándose en un hilo. |

Los archivos candidatos de plataforma se comprueban en este orden: DengXian / Microsoft YaHei / SimSun / SimHei en Windows, PingFang / Hiragino Sans GB / Arial Unicode en macOS y Noto Sans CJK / WenQuanYi Micro Hei / WenQuanYi Zen Hei en Linux. `parse` imprime recuentos estructurales (párrafos, tablas, runs, caracteres, nombres de fuente, tamaños, colores) sin escribir PDF.

El modo por lotes comparte dentro de un proceso los bytes de fuentes ya cargados y los resultados de búsqueda por stem. Las líneas de resultado se imprimen en orden de entrada, independientemente del orden de finalización. Un archivo fallido no detiene los demás: su línea muestra `ERR` y los PDF correctos se conservan. Códigos de salida: `0` todo correcto, `1` al menos un fallo, `2` argumentos inválidos o ningún archivo `.docx` encontrado. Con `--strict`, un resultado parcial conocido también se considera un fallo (código `1`); sin la opción, una conversión parcial puede devolver `0`. La incrustación de fuentes no permitida siempre da error antes de escribir.

Ejemplo histórico de salida de una sola ejecución (cada comando imprime una línea con recuentos y tiempos por fase en ms; aquí ajustada de línea, los tiempos varían entre ejecuciones y las medianas están en Mediciones):

```text
$ ream convert samples/manual/zh-10p.docx out.pdf
pages=14 lines=392 glyphs=12572 tables=0 skippedTables=0 images=0 skippedImages=0 fonts=10
  font=91444 bytes pdf=92223 bytes  load=171.5ms(scan=9.2,read=105.4) parse=9.5ms layout=10.3ms
  subset=4.2ms write=23.3ms total=219.6ms
```

### Uso como biblioteca

`ream-core` expone directamente `convert` y `parse_file`. Pase cualquier ruta válida a un `.ttf`, `.ttc` u `.otf` como `font_path`; las demás fuentes se resuelven desde el documento y los directorios del sistema.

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

`ream_core::convert` mantiene el documento, las ranuras de fuentes y el estado de maquetación de forma local a cada llamada y no usa código `unsafe`. Varios hilos pueden invocarlo en paralelo y generan PDF idénticos byte a byte a una ejecución secuencial con la misma entrada y fuentes:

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

Los bytes de fuente (`Arc<[u8]>`, solo se retienen archivos de hasta 256 MiB), la búsqueda de stem a ruta (incluidos los fallos) y el índice del directorio de fuentes se almacenan en caché una vez por proceso y se comparten entre llamadas; los primeros fallos simultáneos sobre un mismo archivo comparten una sola lectura de disco. La caché presupone que los archivos y directorios de fuentes no cambian durante la vida del proceso; reinícialo tras instalar o sustituir fuentes.

## Mediciones

**Mediciones históricas en Windows de una compilación de desarrollo anterior.** No son cifras de la versión actual ni resultados comparables entre plataformas. El [README en inglés](../../README.md#benchmarks) incluye la comparación de regresión vigente y sus limitaciones.

### Binario, memoria y tamaño de salida

| Métrica | Medido | Método |
|---|---|---|
| Binario de lanzamiento | [Medición actual](../../README.md#benchmarks) | Depende de la plataforma y la compilación |
| Crates normales directos / externos | 4 / 16 | `cargo tree -p ream-core --edges normal` (sin contar `ream-core`) |
| Pico de memoria residente (`zh-10p`) | 143.5 MB | Máximo `PeakWorkingSetSize` durante 4 ejecuciones de calentamiento y 10 medidas en `zh-10p`, fuentes predeterminadas; incluye caras en negrita/cursiva precargadas |
| Tiempo de reloj del proceso (18 muestras manuales) | 180.8–285.8 ms | Mediana del tiempo real de proceso por muestra en 10 ejecuciones tras 4 de calentamiento, incluidos creación y salida del proceso |
| Proporción de bytes `pdf` / `docx` (mediana / total) | 0.47 / 0.63 | Relación de bytes `pdf/docx` en los 115 archivos válidos del corpus (mediana y total); relación máxima por archivo 4.80 |
| Rendimiento en proceso (12 hilos) | 76.9 docs/s | Conjunto de 136 tareas (34 documentos × 4), 12 hilos en Ryzen 5 5500U: 513 MB de memoria privada máxima, PDF idénticos byte a byte a 1 hilo |

### Tiempos por etapa

| Muestra | Páginas / glifos | Carga (lect.), ms | Parseo, ms | Composic., ms | Subconj., ms | Escrit., ms | Total, ms |
|---|---|---|---|---|---|---|---|
| `zh-10p` | 14 / 12,572 | 174.0 (109.9) | 9.4 | 9.45 | 2.95 | 21.9 | **219.9** |
| `zh-toc` | 7 / 5,600 | 154.5 (20.1) | 3.1 | 3.55 | 0.7 | 5.2 | **167.2** |
| `zh-sections` | 5 / 2,349 | 176.3 (108.5) | 9.7 | 1 | 0.5 | 2.8 | **194.2** |
| `zh-table` | 2 / 1,067 | 174.2 (108.5) | 9.1 | 1.1 | 0.8 | 3.8 | **189.2** |
| `zh-sample` | 1 / 898 | 157.8 (16.8) | 0.5 | 0.6 | 3.15 | 9.6 | **172.3** |

Mediana de 10 ejecuciones medidas tras 4 de calentamiento en Windows con resolución predeterminada de fuentes (sin `--font`). La carga de fuentes domina el tiempo: `load` incluye la lectura del índice de fuentes y de los archivos de cara, y entre paréntesis figura solo la lectura de disco. La maquetación de `zh-10p` (14 páginas) toma 9.45 ms. `total` es el tiempo total del motor e incluye también la cobertura de fuentes y la asignación de ranuras de caracteres que no tienen columna propia.

### Lotes y concurrencia

Carga de trabajo: 136 conversiones de 34 documentos repetidos cuatro veces (19 muestras de maquetación china y 15 documentos del corpus, incluido uno de 177 páginas) en Windows x86_64, AMD Ryzen 5 5500U (6 núcleos, 12 hilos, 16 GB de RAM). Las filas de biblioteca llaman a `ream_core::convert` desde un grupo de hilos (fuente base `Deng.ttf`, retorno completo de fuentes activo). Las filas CLI ejecutan `ream convert <dir> --out-dir <dir> --jobs N` en un proceso nuevo por nivel sobre 136 archivos `.docx` de nombres distintos con resolución de fuentes predeterminada (sin `--font`). Los valores son medianas de las ejecuciones 2 a 4 tras un calentamiento; la aceleración es la razón de tiempos totales respecto a 1 trabajador:

Llamada a biblioteca en proceso (`ream_core::convert`):

| Hilos | Tiempo total | Rendimiento (docs/s) | Memoria privada máxima | Aceleración |
|---|---|---|---|---|
| 1 | 4.78 s | 28.4 | 295 MB | 1.00× |
| 2 | 3.49 s | 38.9 | 365 MB | 1.37× |
| 4 | 2.98 s | 45.6 | 487 MB | 1.60× |
| 8 | 1.82 s | 74.6 | 514 MB | 2.63× |
| 12 | 1.77 s | 76.9 | 513 MB | 2.70× |

Lote de carpeta por CLI (`ream convert <dir> --out-dir <dir>`):

| `--jobs` | Tiempo total | Rendimiento (archivos/s) | Memoria privada máxima | Aceleración |
|---|---|---|---|---|
| 1 | 4.86 s | 28.0 | 295 MB | 1.00× |
| 2 | 3.00 s | 45.3 | 361 MB | 1.62× |
| 4 | 2.13 s | 64.0 | 482 MB | 2.28× |
| 8 | 1.91 s | 71.3 | 513 MB | 2.54× |
| 12 | 1.89 s | 71.9 | 513 MB | 2.57× |

Todos los niveles de hilos anteriores generaron PDF idénticos byte a byte (0 diferencias). Con 1 hilo, el tiempo medio de motor por tarea es fuentes 2.7 ms, análisis 11.9 ms, maquetación 7.2 ms, subconjuntos 1.0 ms y escritura PDF 10.6 ms (33.4 ms en total). Los bytes de fuentes se leen una vez por archivo y proceso, por lo que 12 hilos usan solo 1.74× la memoria privada máxima de 1 hilo. En 6 núcleos físicos, el rendimiento se estabiliza más allá de 4–8 trabajadores por la contención en el parseo XML, la asignación de memoria de la maquetación y la caché L3 compartida, y porque la paginación interna de un documento es secuencial; la conversión de un solo archivo `.docx` no se paraleliza internamente. Cada proceso CLI nuevo realiza sus primeras lecturas de fuentes antes de llenar la caché, por lo que pasar muchos archivos a un solo proceso es más rápido que lanzar uno por archivo.

### Fidelidad respecto a Word y corpus

| Conjunto | Resultado |
|---|---|
| Conjunto manual (18 muestras con PDF de referencia de Word) | 18/18 recuentos de páginas coinciden con Word; solapamiento medio por página de caracteres no blancos **100.00%** (18/18 documentos al 100.00% en todas las páginas) |
| Corpus público (128 archivos de Apache POI / ClusterFuzz) | **115** convertidos a PDF válidos (`pdf-fail=0`, cero pánicos); **13** archivos ClusterFuzz malformados rechazados en el análisis EOCD/CDFH del ZIP; **156.1 ms** de tiempo medio de motor por archivo |
| Subconjunto del corpus con PDF de Word (15 documentos) | **15/15** recuentos de páginas coinciden con Word; superposición media de caracteres no blancos por documento **100.00%** (15/15 documentos con Dice 100.00% en cada página, incluido `55966`, cuyos controles de contenido de marcador de posición `w:showingPlcHdr` adoptan el contenido del control semilla) |
| `bug65649` (15 `sectPr`, 21 tablas) | **177/177** páginas; los seis títulos de sección (`ЛОКАЛЬНАЯ СМЕТА № 1–6`) comienzan en las páginas exactas de Word (22, 35, 53, 70, 78, 88); superposición media de caracteres por página **100.00%** (177/177 páginas al 100 %); las seis notas al pie (una dentro de una tabla) caen en las páginas de Word |
| Determinismo de salida (SHA-256 del PDF) | **18/18** con el mismo SHA-256 en dos ejecuciones consecutivas con fuentes predeterminadas |

![Detail crops](../assets/detail-crops.png)

### Cómo reproducir las cifras

```sh
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test --release --all
cargo build --release
target/release/ream convert samples/manual/zh-10p.docx out.pdf
```

Compile con `cargo build --release` y ejecute `target/release/ream` (`target/release/ream.exe` en Windows). El solapamiento de caracteres es el coeficiente de Sørensen–Dice entre los multiconjuntos de caracteres no blancos extraídos de cada página del PDF de Ream y de la página correspondiente de los PDF de referencia de Word versionados en `samples/word-ref/manual/`. La paridad de páginas exige igual recuento en las 18 muestras con referencia (`zh-scripts.docx` no tiene referencia porque esa compilación anterior no cubría la conformación compleja de textos árabes e índicos). Los tiempos son medianas de 10 ejecuciones tras 4 de calentamiento del binario de lanzamiento. El corpus público no versionado figura en `samples/corpus.txt` (nombres de `apache/poi` `test-data/document`, rama `trunk`, descargables en `samples/corpus/`); los 15 PDF locales de referencia de Word en `samples/word-ref/corpus/` son opcionales. El comportamiento por muestra está en `samples/README.md`.

## Fuentes

Las fuentes se resuelven carácter a carácter, no por documento ni por bloque de texto.

1. **Declaración del documento**: `w:rFonts` del run, heredado por su cadena `rStyle`/`pStyle` y `docDefaults`, y luego el `fontScheme` de `theme1.xml` (`latin`, `ea` y `<a:font script="Hans|Hant|Jpan|Hang">`).
2. **Idioma de script del tema**: cuando `a:ea` está vacío, se elige `<a:font script="...">` según `w:themeFontLang` `w:eastAsia` (`ja` → `Jpan`, `ko` → `Hang`, `zh-TW`/`zh-HK`/`zh-MO` → `Hant`, `zh` → `Hans`); `Hans` solo se usa como retorno para chino.
3. **De nombre a archivo y variantes**: los alias chinos y latinos (`宋体`, `微软雅黑`, `ＭＳ 明朝`, Times, Arial, Calibri…) se asignan primero a nombres base de archivo y luego un índice de directorio construido perezosamente recorre las carpetas de fuentes del sistema. Los archivos de negrita, cursiva y negrita cursiva (nombres `bd`/`b`/`bold`, `i`/`it`/`italic`, `bi`/`z`/`bolditalic`, verificados con los indicadores OS/2 y head) se precargan junto con las caras base.
4. **Cobertura de glifos y reserva por escritura**: los caracteres ausentes de la cara elegida recurren a la fuente secundaria, luego a las fuentes han de la plataforma (Microsoft YaHei y SimSun en Windows) y después a fuentes por escritura cargadas bajo demanda (hangul, tailandés, devanagari, hebreo, árabe y símbolos). Sin `msmincho.ttc`, `MS Mincho` usa MS Gothic solo como oráculo de cobertura: los kanji cubiertos se dibujan con contornos serif de SimSun y los han simplificados fuera del repertorio de MS Gothic pasan directamente a Microsoft YaHei.

- Los hanzi y las letras/dígitos latinos del mismo run pueden usar fuentes distintas y aportar sus propias métricas; un run de hanzi que solo nombra una fuente latina dibuja los hanzi con la fuente CJK de la plataforma y usa sus métricas para la altura de línea.
- Se inserta un cuarto de em a ambos lados entre hanzi y caracteres latinos según `autoSpaceDE` y `autoSpaceDN`; cada párrafo puede desactivarlo.
- El `lineGap` no entra en la altura de línea de las fuentes CJK (`base_lh = em_height × 1.298`); las fuentes latinas usan `em_height + line_gap` (~`1.15` em en Times).
- Los contornos CFF (Noto CJK en Linux, PingFang en macOS) no tienen tabla `glyf`; al subconjuntar, las curvas cúbicas se convierten en cuadráticas con tolerancia de 1/500 em para que el subconjunto siga siendo TrueType puro.
- Los contornos reales de negrita, cursiva y negrita cursiva avanzan con sus propias métricas y no llevan indicadores sintéticos. Una cara sin variante real recurre a relleno más trazo PDF (`2 Tr`, ancho de línea `size/35` pt) para negrita y a una inclinación de matriz de texto de 0.21 para cursiva. Los diccionarios de fuente solo se emiten para caras que dibujan glifos, con nombre `BaseFont` PostScript y prefijo de subconjunto determinista de 6 letras.

## Modelo de paginación

La altura de línea se calcula solo a partir de las métricas de la fuente y `w:spacing`, sin depender de una superficie gráfica.

| Regla | Fórmula |
|---|---|
| Simple (`auto` 1.0) | `base_lh` por fuente: caras CJK `1.298 × (ascender − descender) / upem`, caras latinas `(ascender − descender + lineGap) / upem` |
| Múltiple (`auto` factor `m`) | `min(snap(f) × m, snap(f × m))` donde `f = base_lh × size` (equivale a `f × m` sin `docGrid`) |
| Al menos (`atLeast`) | `max(puntos, línea simple)` en pt; ignora `docGrid` |
| Exacto (`exact`) | `puntos` en pt; ignora `docGrid` |

- **Fuente más alta de la línea**: la altura natural toma el mayor `size × base_lh` entre los glifos de la línea, por lo que las líneas solo latinas dentro de un párrafo CJK son más bajas. Los párrafos vacíos toman el tamaño de la marca de párrafo (`w:pPr/w:rPr`).
- **`docGrid` (`type="lines"`)**: `snap` redondea al siguiente `linePitch` entero. Con retícula de 18 pt y SimSun de 11 pt, interlineado simple, 1.5 y doble avanzan 18, 27 y 36 pt; Microsoft YaHei de 10.5 pt en retícula de 15.55 pt ocupa dos pasos (31.1 pt) en los tres casos. Un `docGrid` con `linePitch` pero sin `w:type` no ajusta.
- **Saltos de página**: el control de viudas y huérfanas conserva al menos dos líneas a ambos lados del salto. `w:keepLines` traslada el párrafo entero a la página siguiente si cabe en una sola página; `w:keepNext` une la última línea del párrafo con la primera del siguiente bloque, con predicción de cadena cuando el siguiente párrafo, por sus propias reglas `keepNext` o de viudas, no colocaría ninguna línea en la página actual (la comprobación par a par evita que documentos con `keepNext` en casi todos los párrafos se vacíen en cascada). En una misma página los párrafos contiguos se separan por `max(prev.after, next.before)`. `w:pageBreakBefore` inicia un párrafo al principio de una página nueva salvo que ya la inicie, conserva `max(0, w:before - w:after del párrafo anterior)` sobre su primera línea y se ignora dentro de celdas de tabla.
- **Flujo de tablas**: sin `cantSplit` ni `trHeight` `exact`, las filas se dividen al final de la página en límites de línea completos dentro del espacio que queda tras el relleno vertical de celda (una fila entera pasa a la página siguiente salvo que supere una página). Si el primer tramo de una fila en la página no puede colocar al menos una línea en cada celda con líneas pendientes, el tramo entero pasa a la página siguiente en vez de cortar la primera banda de líneas; si una línea supera toda el área de texto se fuerza una línea por celda en cada pasada para que la composición siempre termine. Las filas `tblHeader` iniciales se repiten en cada página. El `before`/`after` y el interlineado de `pPr` del estilo de tabla sustituyen a `docDefaults` salvo que el párrafo o su `pStyle` declare esa propiedad, y el `after` del último párrafo de la celda suma a la altura de fila.
- **Tabuladores y líneas base**: `w:leader="dot"` coloca puntos sobre una cuadrícula anclada al origen de página `x=0` con paso `round(advance × 20) / 20` pt, usando cada punto que termina antes del destino. Fuera de `docGrid`, el interlineado `auto` sitúa la línea base a `ascent + (font_lh − ascent − descent) / 2` bajo el borde superior del cuadro de línea, de modo que el interlineado múltiple adicional cuelga bajo la línea base; con `docGrid` (`type="lines"`) la caja em se centra en la altura de línea ajustada. Las líneas base de las celdas de tabla se sitúan a `max((font_lh + ascent − descent) / 2, ascent)` bajo el borde superior del cuadro de línea.

## Diferencias conocidas

| Área | Estado |
|---|---|
| Notas finales | Se modelan tanto la ubicación al final del documento (`docEnd`) como al final de sección (`sectEnd`) (la posición se toma de `endnotePr/pos` en `settings.xml` y, para `sectEnd`, `numFmt`/`numStart`/`numRestart` de `sectPr/endnotePr` de cada sección), con párrafo separador, separadores de continuación `continuationSeparator` en páginas de desbordamiento y `widowControl` según la cadena de estilos del párrafo de nota en lugar del estilo de párrafo predeterminado no relacionado. Las marcas de nota (`endnoteReference`, `endnoteRef`) toman `w:vertAlign` de la cascada de run y estilo de carácter, y las marcas en superíndice en ranuras CJK usan escala del 50 % en medios puntos (las marcas DengXian miden 5.0/5.5 pt frente a 5.04/5.52 pt de Word y la elevación relativa en `c8_contsep_custom` difiere como máximo 0.05 pt). En `endnotes.docx` Word y Ream generan ambos 1 página con Dice de palabras del 100 %; respecto a la última línea base del cuerpo, el desplazamiento de la primera línea de la nota difiere en 0.07 pt y la posición de la línea en 0.00 pt. En 21 sondas específicas de posición, numeración y desbordamiento, 21/21 coinciden en número de páginas con Word y las 58 páginas alcanzan 100.00 % de Dice de multiconjuntos de caracteres por página. En un `continuationSeparator` personalizado, cada espacio final antes de `<w:continuationSeparator/>` avanza el inicio de la línea medio em en lugar del avance de espacio de la fuente; 20 sondas exportadas por Word con tamaños de 8–24 pt y cuatro fuentes coinciden con el inicio de la línea de Word dentro de 0.07 pt. Los párrafos separadores de notas finales (el inicial y `continuationSeparator`) quedan fuera de la rejilla `docGrid`, y una nota con `w:snapToGrid="0"` explícito conserva su altura de línea natural incluso como primera nota de una página de continuación; en 8 sondas de rejilla exportadas por Word (linePitch de 15–21 pt, texto de nota de 10–12 pt, notas ajustadas y sin ajuste) la línea separadora coincide con Word dentro de 0.08 pt y la línea base de la primera nota dentro de 0.16 pt, con 8/8 recuentos de páginas coincidentes. |
| Controles de contenido con marcador de posición (`w:sdt`) | Los controles `w:sdt` que no son de marcador de posición renderizan las ejecuciones almacenadas en `sdtContent`. Cuando existe `word/glossary/document.xml`, los controles hoja marcados con `w:showingPlcHdr` (salvo `w:val` igual a `0`, `false`, `off` o `no`) cuyo nombre `w:placeholder/w:docPart` figure en `w:docParts/w:docPart/docPartPr/w:name` aplican la resolución de marcadores de posición al abrir de Word: la primera hoja elegible por `docPart` fija el contenido semilla y lo conserva, y una hoja elegible posterior cuya posición de carácter actual en la historia sea menor o igual al inicio original de contenido de la última hoja del cuerpo adopta un clon de los hijos de `sdtContent` de la semilla (incluidos formato de ejecución, estilos y saltos de línea, adaptando diferencias entre línea y bloque). Los contenedores anidados `sdt` conservan su envoltura mientras sus hojas internas participan en sus propias posiciones; los controles en tablas y los controles de bloque de varios párrafos siguen el modelo de posición de caracteres de Word. Los controles `w:showingPlcHdr` sin coincidencia de `docPart` en el glosario (o en documentos sin `word/glossary/document.xml`) renderizan su `sdtContent` almacenado; los valores vinculados por `w:dataBinding` XML y otros comportamientos de `w:sdt` no se resuelven. |
| Anchuras de columna | En tablas manuales de ancho fijo (`zh-table`, `zh-table2`) los bordes verticales se sitúan a menos de 0.15 pt de Word; el posicionamiento según `tblInd` compatible y `w:jc` deja los bordes de `bug65649` página 100 a 0.18–0.33 pt de Word y los bordes exteriores de tablas centradas a menos de 0.12 pt. El autoajuste por contenido (`tblLayout="auto"`) resuelve los anchos de columna a partir de los anchos mínimo y preferido del contenido de las celdas junto con `tcW` (`dxa`/`pct`), `tblW` y las proporciones de `tblGrid`; con márgenes de celda coincidentes, las 73 pruebas de diseño automático sitúan los bordes de columna a menos de 1 pt de Word (máximo 0.67 pt) y las 73 a menos de 3 pt; las celdas combinadas (una fusión `dxa` eleva la última columna cubierta por el exceso no cubierto, una fusión automática escala proporcionalmente las columnas cubiertas), las columnas mixtas porcentuales/automáticas y las tablas automáticas totalmente porcentuales siguen el mismo modelo, y 39 pruebas adicionales de celdas combinadas coinciden con los anchos `gridCol` guardados por Word dentro de 0.1 pt, mientras que 20 pruebas de `tblInd` mantienen los bordes izquierdos a menos de 0.3 pt de Word. |
| Línea base del pie | La caja de la última línea del pie se alinea por abajo en `pgMar.footer`; la diferencia de línea base respecto a Word (y desde el borde superior, Ream menos Word) es −0.19 pt en `zh-header` y `zh-header-logo`, de −0.13 a −0.15 pt en `zh-sections` y −0.09 pt en `zh-first-even`. |
| Marcas de agua de texto | Las marcas de agua de texto VML (`v:shape` con `v:textpath`) se dibujan como texto girado con color de relleno y opacidad, centradas en el cuadro de márgenes o en la página y ajustadas a la altura y el ancho de avance de la forma (textpath clásico) o a la caja de tinta de los glifos (`fitpath`). |
| Formas de encabezado y pie | Los anclajes relativos al párrafo se registran por párrafo de nivel superior del encabezado/pie, con desplazamientos de caja de línea y la semántica superior de Word para la alineación; el espacio posterior del último párrafo del encabezado se incluye en la separación del cuerpo. Las formas DrawingML flotantes (`wp:anchor`) en encabezados y pies dibujan imágenes (giro horario y recorte `a:srcRect`), rectángulos (`rect` con relleno sólido, contorno, opacidad y giro), conectores rectos (`line`) y cuadros de texto (composición de párrafos con márgenes internos y anclaje superior/central/inferior); sus anclajes se resuelven frente a cajas de página, margen, columna y párrafo con desplazamientos o alineación (incluido `wp:effectExtent`). Los colores de relleno y contorno resuelven `srgbClr`, `schemeClr` del tema (con alias `tx1`/`bg1`/`tx2`/`bg2`) y `sysClr`, aplicando `tint`, `shade`, `lumMod`/`lumOff`, `satMod`/`satOff` y `alpha`. Otras geometrías predefinidas y combinaciones de transformaciones tienen soporte parcial; rect/line, oval y roundrect de VML están entre los subconjuntos verificados. |
| `vMerge` dividido entre páginas | Las líneas de una celda `vMerge` que quedan bajo el borde inferior continúan en la primera fila de continuación de la página siguiente; la alineación vertical y el espaciado entre bandas se resuelven por fragmento de fila, no sobre un único recuadro combinado entre páginas. |

Los nombres numéricos (`bug65649`, `55966`) corresponden a nombres de archivo de la lista de corpus externo [samples/corpus.txt](../../samples/corpus.txt) (Apache POI `test-data/document`); los nombres `zh-*` corresponden a los fixtures manuales indexados en [samples/README.md](../../samples/README.md).

## Contribuir

La compilación, la regeneración de muestras, las normas de código (comentarios y salida CLI en inglés, sin código `unsafe`) y los controles de CI están en [CONTRIBUTING.md](../../CONTRIBUTING.md).

Los reportes de seguridad siguen [SECURITY.md](../../SECURITY.md), la conducta de la comunidad sigue [CODE_OF_CONDUCT.md](../../CODE_OF_CONDUCT.md) y los cambios publicados y pendientes se enumeran en [CHANGELOG.md](../../CHANGELOG.md).

El comportamiento que aísla cada muestra `.docx` manual está descrito en [samples/README.md](../../samples/README.md).

## Licencia

Distribuido bajo doble licencia MIT o Apache-2.0, a elección del usuario. Textos completos: [LICENSE-MIT](../../LICENSE-MIT) · [LICENSE-APACHE](../../LICENSE-APACHE)<br>
Copyright (c) 2026 Tan Lei

## Star history

<div align="center">

[![Star history](https://api.star-history.com/svg?repos=tanlei888/ream&type=Date)](https://github.com/tanlei888/ream/stargazers)

</div>
