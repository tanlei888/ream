<div align="center">

<img src="../assets/logo.svg" width="112" alt="Ream logo">

# Ream

**Conversão determinística de `.docx` para `.pdf` em um único binário nativo.**

Motor de diagramação em Rust puro, subconjuntador TrueType/CFF e gerador PDF 1.7 — sem Office, LibreOffice ou navegador.

[![CI](https://github.com/tanlei888/ream/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/tanlei888/ream/actions/workflows/ci.yml) [![Platform](https://img.shields.io/badge/platform-Windows%20%7C%20Linux%20%7C%20macOS-lightgrey)](#início-rápido) [![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue)](../../LICENSE-MIT) [![Rust](https://img.shields.io/badge/rust-stable%20%C2%B7%20edition%202021-orange?logo=rust)](https://www.rust-lang.org/) [![Unsafe code](https://img.shields.io/badge/unsafe-forbidden-success)](../../Cargo.toml)

[English](../../README.md) | [简体中文](README.zh-CN.md) | [繁體中文](README.zh-TW.md) | [日本語](README.ja.md) | [한국어](README.ko.md)<br>
[Español](README.es.md) | [Français](README.fr.md) | [Deutsch](README.de.md) | [Русский](README.ru.md) | **Português (BR)**

[Recursos](#recursos) · [Arquitetura](#arquitetura) · [Início rápido](#início-rápido) · [Medições](#medições) · [Paginação](#modelo-de-paginação) · [Lacunas conhecidas](#lacunas-conhecidas)

</div>

---

O Ream converte `.docx` em PDF 1.7 a partir de um único binário nativo reduzido. Leitura do contêiner, cascata de estilos, resolução de fontes, layout, subsetting e gravação PDF ficam em `ream-core`, que usa **4 crates diretos** (`zip` apenas com `deflate`, `quick-xml`, `ttf-parser` e `miniz_oxide`; 16 crates externos na árvore normal de dependências). Com `unsafe_code = "forbid"` em todo o workspace e iteração ordenada (`BTreeSet`/`BTreeMap`), conversões repetidas da mesma entrada com as mesmas fontes geram PDFs byte a byte idênticos. As medições atuais por plataforma estão no [README em inglês](../../README.md#benchmarks).

Antes da gravação, o Ream verifica as permissões de incorporação das fontes efetivamente utilizadas. Quando a incorporação de contornos ou subconjuntos não é permitida ou não pode ser verificada, retorna um erro em vez de substituir a fonte silenciosamente. Consulte as [permissões de incorporação e limitações de fontes antigas](../font-embedding.md).

![Word vs Ream on page 1 of zh-10p](../assets/preview-word-vs-ream.png)

À esquerda: PDF de referência exportado pelo Word (`ExportAsFixedFormat`). À direita: binário de release do Ream com resolução de fontes padrão (sem `--font`). As duas páginas têm os mesmos caracteres não vazios, e a contagem de páginas bate nas 14 páginas de `zh-10p`.

## Recursos

Os detalhes da tabela incluem testes de desenvolvimento anteriores. Para o escopo verificado atual, consulte o [README em inglês](../../README.md#capabilities) e o [histórico de alterações](../../CHANGELOG.md).

| Área | Suporte |
|---|---|
| Estrutura | Várias seções com tamanho, margens e orientação próprios (`sectPr`); `docDefaults` e herança de estilos de parágrafo, caractere e tabela por `basedOn`. As cadeias de `keepNext` passam para a página seguinte a partir do início ainda não iniciado apenas quando a cadeia não cabe na página atual, e permanecem ligadas através de tabelas cuja última linha usa `keepNext`. As quebras de página forçadas dentro de um parágrafo (`w:br` do tipo page) dividem o texto exatamente na posição da quebra, e `w:contextualSpacing` também se aplica entre parágrafos com o estilo padrão. `w:type` aceita `nextPage`, `continuous`, `oddPage` e `evenPage` para o início de seção: `oddPage` e `evenPage` sempre iniciam uma nova página e inserem uma página de preenchimento totalmente em branco, sem cabeçalho nem rodapé (com a geometria de página da nova seção), quando a paridade do próximo número de página não corresponde. `evenAndOddHeaders` escolhe os slots de cabeçalho e rodapé pela paridade do número impresso; se a primeira seção começa em `evenPage`, seu número impresso passa a 2 sem adicionar página PDF; e uma quebra de seção não contínua no fim seguida de uma seção final vazia sem blocos de corpo ainda emite a página dessa seção com seu cabeçalho e rodapé. Em 36 sondas exportadas pelo Word sem reinício de numeração (quebras de seção ímpar/par, cabeçalhos pares/ímpares, deslocamento da primeira seção, cadeias de seções vazias e seção final vazia), 36/36 coincidem com o Word em número de páginas e geometria, e 95/95 páginas atingem Dice de 100.00% nos caracteres não brancos. Em `w:pgNumType`, `w:start` reinicia o número impresso de `PAGE` (incluindo `start="0"` imprimindo `0`) e ajusta para cima conforme a paridade `oddPage`/`evenPage` sem inserir página de preenchimento física; `w:fmt` aceita `decimal`, `lowerRoman`, `upperRoman`, `lowerLetter` (por exemplo `z`, `aa`, `bb`), `upperLetter` e `decimalZero` e volta para `decimal` nas seções que o omitem. Seções `continuous` compartilhando uma página ignoram `pgNumType`. Em cabeçalhos e rodapés, `NUMPAGES` é o total físico em decimal e `SECTIONPAGES` é o número de páginas físicas da seção atual em decimal; `titlePg` seleciona o slot de primeira página na primeira página própria de cada seção (uma seção `continuous` compartilhando página mantém o cabeçalho e rodapé da seção anterior), e `PAGEREF` usa por padrão o formato do número da página de destino ou as opções `\* arabic`/`roman`/`ROMAN`/`alphabetic`/`ALPHABETIC`. Verificado contra `ExportAsFixedFormat` do Word: todas as 4 sondas de reinício de paridade `pgNumType start` (10/10 páginas) e as 26 sondas dedicadas de `pgNumType`/`titlePg`/`SECTIONPAGES`/`PAGEREF` (76/76 páginas) coincidem com o Word em número de páginas e atingem 100.00% de Dice de caracteres não brancos por página, assim como as 8 sondas de seção final vazia (16/16 páginas). |
| Estilo de caracteres | Tamanho, `w:color` (`auto` interrompe a herança de cor do estilo), negrito, itálico, `w:caps`, sublinhado e tachado em runs latinos, CJK e multiescrita. A cor é emitida no preenchimento dos glifos, no contorno do negrito sintético e nas linhas decorativas; usa faces reais de negrito/itálico quando disponíveis e contorno e cisalhamento PDF quando ausentes. Os sobrescritos e subscritos de `w:vertAlign` seguem o slot de fonte que desenha cada glifo: slots Latin usam 65% arredondado a meios pontos com elevação `base - size`, e slots CJK (fontes com cobertura Han como DengXian ou SimSun) usam metade do corpo arredondado em pontos inteiros (mínimo de 2 pt), com elevação igual ao tamanho do índice e queda `(round(base / 8) × 0.5).max(0.5)`, sem ampliar a caixa da linha só por `vertAlign`. `w:position` (meios pontos, positivo para cima) desloca a linha de base em `val/2` pt sem mudar o tamanho (somado à elevação de `vertAlign`, lido de `rPr` direto, `rPr` de marca de parágrafo e estilos de caractere com substituição `0`). Linhas com runs posicionados no corpo e em células de tabela montam um envelope comum a partir das caixas de meio entrelinha dos glifos normais e das caixas deslocadas dos glifos posicionados: `auto` fora da grade cresce por `(up + down - font_lh).max(0)`, `atLeast` usa `max(spaced_min, up + down)`, `multiple` soma o excesso do envelope uma vez à altura multiplicada, linhas presas à grade arredondam `up + down` para cima em múltiplos do passo da grade e a verificação de cabimento na página usa o fundo real do texto. `lineRule="exact"` mantém a altura de caixa fixa `H` sem encaixe em `docGrid` (independente de `w:snapToGrid`), coloca as linhas de base normais a `0.8 × H` abaixo do topo da caixa de linha em corpo, cabeçalhos, rodapés e células, e desloca a partir daí os glifos posicionados em `rise`. |
| Tipografia e escritas | Seleção de slot CJK/latino por caractere, `rFonts` e `fontScheme` do `theme1.xml` com fontes de script `themeFontLang`, regras kinsoku de quebra, espaço de 1/4 de em via `autoSpaceDE`/`autoSpaceDN`. O kerning de pares usa subtabelas TrueType `kern` de formato 0 horizontais quando `<w:kern w:val="..."/>` está definido e o tamanho em meios pontos do run é pelo menos `w:val` (sem `w:kern` ou com `w:val` em 0, o kerning fica desativado). Linhas justificadas do corpo comprimem espaços entre palavras para pelo menos 75 % de sua largura natural dentro de uma faixa de excesso relativo de largura de linha de 2,0 % (células de tabela mantêm 1,8 %). |
| Tabelas | Cascata de espaçamento `pPr` do estilo de tabela, formatação condicional de caracteres e sombreamento de célula de `tblStylePr` conforme `tblLook` (`wholeTable`, bandas de linhas/colunas, primeira/última linha e coluna, células de canto), `gridSpan`, `vMerge`, `tcBorders` por borda incluindo `nil`, `tcMar`/`tblCellMar`, `trHeight` (`atLeast`/`exact`), `cantSplit` e repetição de cabeçalho `tblHeader`. A posição de `tblInd` da tabela segue `compatibilityMode` de `settings.xml` (deslocamento da borda no modo 15 ou superior, do texto da primeira célula até o modo 14), com alinhamento horizontal `w:tblPr/w:jc` (`left`, `center`, `right`). As larguras das colunas seguem `w:tblLayout`: `fixed` usa a geometria de `tcW` e `tblGrid`, enquanto `auto` equilibra as larguras mínima e preferida do conteúdo das células com `tcW`, `tblW`, `tblGrid` e células mescladas. O texto da célula quebra na largura da célula menos `max(margem esquerda, metade da borda esquerda)` e `max(margem direita, metade da borda direita)` mais os recuos do parágrafo, e linhas justificadas em células mantêm espaços em pelo menos 75 % da largura natural. |
| Listas e numeração | Níveis `abstractNum`/`num` de `word/numbering.xml`, mesclagem `lvlOverride`, modelos de rótulo `w:numPr`, recuos e separadores `suff`; formatos `decimal`, `decimalZero`, `Letter` maiúsc./minúsc., `Roman` maiúsc./minúsc. e `ordinal`. |
| Espaçamento e quebras | `w:spacing` `auto`/`atLeast`/`exact`, encaixe em `docGrid` (`type="lines"`) com controle de `w:snapToGrid` por parágrafo, controle de viúvas e órfãs, quebras `w:keepNext` e `w:keepLines`, `max(after, before)` entre parágrafos adjacentes na página, alinhamento à esquerda/centralizado/à direita/justificado, tabulações e líderes de pontos. Valores `w:after` e `w:line` omitidos são inicializados de `docDefaults/pPrDefault` (0 pt depois, espaçamento simples) quando `pPrDefault` existe, ou de 8 pt depois e espaçamento automático `line="278"` em caso contrário; um `w:pStyle` indefinido ou que não seja de parágrafo recorre ao estilo de parágrafo padrão. Se `w:sz` ou `w:rFonts` continuarem ausentes após a cascata, os padrões dependem de `w:rPrDefault`: com `w:rPrDefault` presente, o tamanho é 10 pt e a fonte latina Times New Roman; sem `w:rPrDefault`, o tamanho é 11 pt e a fonte latina é a menor do tema (ou DengXian sem tema), com o texto do Leste Asiático seguindo o mapeamento do tema ou DengXian. Linhas justificadas com leve excesso de largura de palavra inteira comprimem os espaços num limite pequeno em vez de quebrar a última palavra antes da hora, e fatias de linhas de tabela entre páginas aplicam controle de viúvas e órfãs dentro dos parágrafos da célula. |
| Cabeçalhos, rodapés e campos | Cabeçalhos e rodapés padrão, da primeira página e de páginas pares/ímpares (`titlePg`, `evenAndOddHeaders`), notas de rodapé referenciadas no corpo ou em células de tabela no fim da página de referência, notas de fim de `endnotes.xml` no fim do documento ou da seção (`docEnd`/`sectEnd`) com `numFmt`/`numStart`/`numRestart` de `endnotePr` por seção e parágrafos separadores de continuação em quebras de página, e campos `PAGE`, `NUMPAGES` e `PAGEREF`. As marcas de nota de rodapé e de nota final (`footnoteReference`, `footnoteRef`, `endnoteReference`, `endnoteRef`) recebem `w:vertAlign` da cascata do run e do estilo de caractere em vez de impor sobrescrito, de modo que, sem sobrescrito declarado por `rStyle` (como `FootnoteReference`/`EndnoteReference`) ou `vertAlign` direto, a marca compartilha a linha de base do texto da nota com o tamanho do próprio run. Notas de rodapé adjacentes são separadas pelo máximo entre o `after` do último parágrafo da nota anterior e o `before` do primeiro parágrafo da seguinte, e o `after` final da última nota é incluído na altura do bloco alinhado à margem inferior. Quando `endnotes.xml` omite um parágrafo separador, a caixa de linha do separador sintetizado usa o tamanho padrão em cascata (`defaults.size_hp`: 10 pt com `rPrDefault`, 11 pt sem ele) em vez do tamanho do estilo de parágrafo do corpo. O `PAGE` de cabeçalho/rodapé segue reinício e formato de `pgNumType`, `NUMPAGES` é o total físico decimal, `SECTIONPAGES` dá a extensão decimal da seção, `titlePg` se aplica no início de cada seção e `PAGEREF` aceita as opções `\* arabic`/`roman`/`ROMAN`/`alphabetic`/`ALPHABETIC`. Marcas d'água de texto VML (`v:shape` e `v:textpath`, ajuste clássico ao avanço e ajuste `fitpath` à tinta) são desenhadas em cada página de cabeçalho/rodapé selecionada como texto girado com cor de preenchimento e translucidez, centralizado na caixa de margens ou na página. Formas DrawingML flutuantes (`wp:anchor`) de cabeçalho/rodapé desenham imagens, retângulos preenchidos e contornados, conectores retos e caixas de texto com layout de parágrafos e ancoragem vertical, posicionadas em relação às caixas de página, margem, coluna ou parágrafo. Cada forma flutuante registra seu parágrafo de cabeçalho/rodapé de nível superior, de modo que âncoras em vários parágrafos usem a caixa de linha correspondente; o espaço depois do último parágrafo do cabeçalho também afasta o corpo. As predefinições ellipse e roundRect são desenhadas com curvas Bézier cúbicas (roundRect usa por padrão um raio de um sexto do lado menor); VML herdado rect/line, oval e roundrect também é lido, com prioridade do DrawingML sobre o fallback VML. |
| Imagens e mídia vetorial | JPEG incorporado diretamente; variantes de PNG com tons de cinza, alfa, diferentes profundidades de bits e entrelaçamento. Primeiro quadro de GIF; Form XObjects nativos de PDF para caminhos SVG estáticos compatíveis, EMF limitado e WMF com cabeçalho placeable. Caminhos, recortes e traços GDI são limitados a subconjuntos verificados. |
| Desenhos e gráficos nativos | Tipos de gráficos compatíveis, formas WPS, caixas de texto, conectores, objetos em linha e quebra de texto quadrada ou acima/abaixo relativa à página. Objetos compatíveis permanecem vetoriais com texto extraível. |
| Colunas de seção | Larguras iguais e desiguais, quebras explícitas de coluna ou página, casos compatíveis de balanceamento em seções contínuas e notas de rodapé em colunas de mesma largura com continuação. |
| Fórmulas OMML | Frações, subscritos/sobrescritos, radicais, matrizes, operadores n-ários, acentos comuns, funções, limites e índices à esquerda; variantes e montagens OpenType MATH reais quando disponíveis. |
| Saída PDF | PDF 1.7 com fluxos FlateDecode, um subconjunto Type0 CID por face que desenha glifos (contornos `glyf` e CFF convertido para curvas quadráticas TrueType) com nome `BaseFont` PostScript e prefixo de subconjunto de 6 letras, além de anotações de links URI e de âncora. |

**Limitações conhecidas:** a execução de VBA e os pacotes criptografados estão fora do escopo. A renderização de controle de alterações, funções arbitrárias de gráficos/DrawingML/GDI, combinações complexas de disposição de texto, seções e tabelas, certas construções OMML e a reordenação bidirecional e composição contextual de múltiplas escritas ainda são incompletas. `--strict` retorna um código diferente de zero diante de omissões conhecidas ou layouts não suportados e preserva o PDF parcial; código zero não certifica fidelidade total ao Word. Consulte o [histórico de alterações](../../CHANGELOG.md).

O [guia de compatibilidade DOCX (em inglês)](../compatibility.md) detalha os subconjuntos testados, as limitações conhecidas e o significado de `--strict`.

`w:hyperlink` gera anotações de link URI sobre o retângulo do texto; links de âncora (`w:anchor` e favoritos do sumário) apontam para a página que contém o favorito.

## Arquitetura

A conversão segue um pipeline linear em `ream-core/src`; `lib.rs` orquestra o carregamento das fontes e a diagramação não chama nenhuma API gráfica do sistema operacional.

![Ream conversion pipeline](../assets/architecture.svg)

| Módulo | Responsabilidade |
|---|---|
| `container.rs` · `xml.rs` | Leitura de entradas ZIP via `zip` (apenas recurso deflate) e auxiliares de percurso XML sobre `quick-xml`. |
| `doc.rs` | Análise do corpo, tabelas, cabeçalhos/rodapés e notas em runs, parágrafos, linhas e seções. |
| `styles.rs` · `theme.rs` | Cascata de estilos (cadeias `basedOn`, `docDefaults`, `pPr`/`rPr` de `tblStyle` e camadas condicionais `tblStylePr`) e resolução do esquema de fontes `theme1.xml` por sistema de escrita. |
| `model.rs` | Estruturas de documento em memória compartilhadas pelo parser, motor de diagramação e escritor PDF. |
| `numbering.rs` | Numeração de listas a partir de `word/numbering.xml`: busca de nível, mesclagem `lvlOverride`, estado dos contadores, modelos de rótulo, formatos numéricos e recuos de parágrafo. |
| `font.rs` | Tabela de aliases, cache de bytes de fontes compartilhado no processo e índice de nomes memoizado, fallback de `rFonts`, busca por `themeFontLang` e métricas por face (`em_height`, `ascent`, `descender`, `line_gap`). |
| `layout.rs` | Quebra de linha, kinsoku, ajuste à grade, entrelinhas e justificação, paginação, tabelas, notas de rodapé, tabulações, líderes e posição das linhas de base. |
| `subset.rs` | Subconjuntização de `glyf` TrueType e conversão de curvas cúbicas CFF em quadráticas com tolerância de 1/500 de em, emitindo contornos TrueType. |
| `image.rs` · `pdf.rs` | Decodificação de imagens raster, mídia vetorial nativa limitada, recursos e fluxos PDF 1.7, incorporação Type0 CID e anotações de links. |
| `chart.rs` · `math.rs` · `layout/math.rs` | Modelos de gráficos nativos, análise OMML e composição de fórmulas com métricas, variantes e montagens de fontes. |

### Invariantes de projeto

- **Duas passagens condicionais**: a primeira passagem coleta as páginas dos favoritos, e a segunda só roda quando existem referências `PAGEREF`.
- **Ordem de iteração determinística**: nomes de fontes, conjuntos de caracteres e IDs de glifos usados passam por `BTreeSet`/`BTreeMap`; 18/18 amostras manuais geraram o mesmo SHA-256 em duas execuções seguidas.
- **Superfície de dependências pequena e auditável**: 4 crates diretos, `zip` com `default-features = false` e só `deflate`, `unsafe_code` proibido em todo o workspace.

## Início rápido

### Compilação

CI e builds de release fixam Rust **1.100.1** (edition 2021). Na raiz do repositório:

```sh
cargo build --release --locked
# target/release/ream (.exe on Windows)
```

O perfil de release define `opt-level="z"`, LTO, `codegen-units=1`, `strip` e `panic="abort"`. Se um build Windows GNU/lld local falhar com caminhos não ASCII, configure `target-dir` para um caminho ASCII no `.cargo/config.toml` não rastreado; não é uma limitação geral do MSVC.

Uma tag `v*` correspondente à versão do workspace publica os arquivos somente após a validação dos quatro builds nativos; o acionamento manual apenas compila. Linux x64 musl, Windows x64 MSVC e macOS ARM64/Intel: consulte [início rápido em inglês](../../README.md#quick-start) e [validação das plataformas](../release-readiness.md) para requisitos e fontes.

### CLI

```sh
ream convert input.docx output.pdf
ream convert a.docx b.docx c.docx --out-dir out --jobs 4
ream convert docs/ --out-dir out
ream parse input.docx
ream --help
ream --version
```

| Opção | Significado |
|---|---|
| `--font <path>` | Arquivo de fonte base (`.ttf`, `.ttc`, `.otf`). Precedência: `--font` > variável de ambiente `REAM_FONT` > lista de candidatos da plataforma. |
| `--size <pt>` | Tamanho usado quando o documento não declara nenhum; padrão `10.5` pt. |
| `--default-tab <pt>` | Intervalo de tabulação quando o documento não o define (padrão 36 pt; `21` para instalações do Word que usam 420 twips). A configuração do documento tem prioridade. |
| `--single` | Usa uma única fonte para todos os caracteres, para comparação glifo a glifo com o Word. |
| `--strict` | Retorna código diferente de zero diante de omissões conhecidas ou layout de texto não suportado; preserva o PDF parcial para inspeção. |
| `--out-dir <dir>` | Diretório de saída para conversão em lote. Obrigatório com vários arquivos de entrada ou pastas; pastas são expandidas para seus `.docx` diretos (não recursivo, ordenado por caminho). Stems repetidos viram `name-2.pdf`, `name-3.pdf`. |
| `--jobs <n>` | Threads de trabalho no modo em lote (`n >= 1`). Padrão: paralelismo de CPU disponível limitado ao número de tarefas. O modo de arquivo único `convert <input> <output>` continua em thread única. |

Os arquivos candidatos da plataforma são verificados nesta ordem: DengXian / Microsoft YaHei / SimSun / SimHei no Windows, PingFang / Hiragino Sans GB / Arial Unicode no macOS e Noto Sans CJK / WenQuanYi Micro Hei / WenQuanYi Zen Hei no Linux. `parse` imprime contagens estruturais (parágrafos, tabelas, runs, caracteres, nomes de fontes, tamanhos, cores) sem gravar PDF.

O modo em lote compartilha dentro de um único processo os bytes de fontes já carregados e os resultados de busca por stem. As linhas de resultado são impressas na ordem de entrada, independentemente da ordem de conclusão. A falha de um arquivo não interrompe os demais: sua linha mostra `ERR` e os PDFs gerados com sucesso são mantidos. Códigos de saída: `0` tudo certo, `1` ao menos uma falha, `2` argumentos inválidos ou nenhum arquivo `.docx` encontrado. Com `--strict`, um resultado parcial conhecido também é considerado falha (código `1`); sem a opção, uma conversão parcial pode retornar `0`. A incorporação de fonte não permitida sempre gera erro antes da gravação.

Exemplo histórico de saída de uma única execução (cada comando imprime uma linha com contagens e tempos por etapa em ms; quebrada abaixo para leitura, os tempos variam entre execuções e as medianas estão em Medições):

```text
$ ream convert samples/manual/zh-10p.docx out.pdf
pages=14 lines=392 glyphs=12572 tables=0 skippedTables=0 images=0 skippedImages=0 fonts=10
  font=91444 bytes pdf=92223 bytes  load=171.5ms(scan=9.2,read=105.4) parse=9.5ms layout=10.3ms
  subset=4.2ms write=23.3ms total=219.6ms
```

### Uso como biblioteca

`ream-core` expõe diretamente `convert` e `parse_file`. Passe um caminho válido para qualquer `.ttf`, `.ttc` ou `.otf` em `font_path`; as demais fontes são resolvidas a partir do documento e dos diretórios do sistema.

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

`ream_core::convert` mantém o estado do documento, dos slots de fonte e do layout local a cada chamada e não usa código `unsafe`. Várias threads podem chamá-la simultaneamente e geram PDFs byte a byte idênticos aos de uma execução serial para a mesma entrada e fontes:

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

Os bytes das fontes (`Arc<[u8]>`, apenas arquivos de até 256 MiB ficam retidos), o mapeamento de stem para caminho (incluindo ausências) e o índice do diretório de fontes são armazenados em cache uma vez por processo e compartilhados entre chamadas; acessos simultâneos iniciais ao mesmo arquivo compartilham uma única leitura de disco. O cache pressupõe que arquivos e diretórios de fontes não mudem durante a vida do processo; reinicie o processo após instalar ou substituir fontes.

## Medições

**Medições históricas em Windows de uma compilação de desenvolvimento anterior.** Não representam a versão atual nem resultados comparáveis entre plataformas. O [README em inglês](../../README.md#benchmarks) contém a comparação de regressão atual e suas limitações.

### Binário, memória e tamanho de saída

| Métrica | Medido | Método |
|---|---|---|
| Binário de release reduzido | [Medição atual](../../README.md#benchmarks) | Depende da plataforma e da compilação |
| Crates normais diretos / externos | 4 / 16 | `cargo tree -p ream-core --edges normal` (excluindo o próprio `ream-core`) |
| Pico de memória residente (`zh-10p`) | 143.5 MB | Máximo de `PeakWorkingSetSize` ao longo de 4 execuções de aquecimento e 10 medidas em `zh-10p`, fontes padrão; inclui faces bold/itálico pré-carregadas |
| Tempo de relógio do processo (18 amostras manuais) | 180.8–285.8 ms | Mediana do tempo real de processo por amostra em 10 execuções após 4 de aquecimento, incluindo criação e saída do processo |
| Razão de bytes `pdf` / `docx` (mediana / total) | 0.47 / 0.63 | Razão de bytes `pdf/docx` sobre os 115 arquivos válidos do corpus (mediana e total); razão máxima por arquivo 4.80 |
| Vazão em processo (12 threads) | 76.9 docs/s | Pool de 136 tarefas (34 documentos × 4), 12 threads no Ryzen 5 5500U: 513 MB de memória privada máxima, PDFs idênticos byte a byte a 1 thread |

### Tempos por etapa

| Amostra | Páginas / glifos | Carga (leit.), ms | Parse, ms | Diagram., ms | Subconj., ms | Escrita, ms | Total, ms |
|---|---|---|---|---|---|---|---|
| `zh-10p` | 14 / 12,572 | 174.0 (109.9) | 9.4 | 9.45 | 2.95 | 21.9 | **219.9** |
| `zh-toc` | 7 / 5,600 | 154.5 (20.1) | 3.1 | 3.55 | 0.7 | 5.2 | **167.2** |
| `zh-sections` | 5 / 2,349 | 176.3 (108.5) | 9.7 | 1 | 0.5 | 2.8 | **194.2** |
| `zh-table` | 2 / 1,067 | 174.2 (108.5) | 9.1 | 1.1 | 0.8 | 3.8 | **189.2** |
| `zh-sample` | 1 / 898 | 157.8 (16.8) | 0.5 | 0.6 | 3.15 | 9.6 | **172.3** |

Mediana de 10 execuções medidas após 4 de aquecimento no Windows com resolução padrão de fontes (sem `--font`). O carregamento das fontes domina o tempo: `load` inclui a leitura do índice de fontes e dos arquivos de face, e os parênteses mostram só a leitura de disco. O layout puro do `zh-10p` (14 páginas) leva 9.45 ms. `total` é o tempo total do motor e inclui também a cobertura de fontes e a resolução de slots de caracteres não listados em colunas próprias.

### Lotes e concorrência

Carga de trabalho: 136 conversões de 34 documentos repetidos quatro vezes (19 amostras de layout chinês e 15 documentos do corpus, incluindo um de 177 páginas) no Windows x86_64, AMD Ryzen 5 5500U (6 núcleos, 12 threads, 16 GB de RAM). As linhas de biblioteca chamam `ream_core::convert` a partir de um pool de threads (fonte base `Deng.ttf`, fallback completo de fontes ativo). As linhas de CLI executam `ream convert <dir> --out-dir <dir> --jobs N` em um processo novo por nível sobre 136 arquivos `.docx` com nomes distintos, com resolução de fontes padrão (sem `--font`). Os valores são medianas das execuções 2 a 4 após um aquecimento; o ganho é a razão dos tempos totais em relação a 1 worker:

Chamada de biblioteca em processo (`ream_core::convert`):

| Threads | Tempo total | Vazão (docs/s) | Memória privada máxima | Ganho |
|---|---|---|---|---|
| 1 | 4.78 s | 28.4 | 295 MB | 1.00× |
| 2 | 3.49 s | 38.9 | 365 MB | 1.37× |
| 4 | 2.98 s | 45.6 | 487 MB | 1.60× |
| 8 | 1.82 s | 74.6 | 514 MB | 2.63× |
| 12 | 1.77 s | 76.9 | 513 MB | 2.70× |

Lote de pasta pela CLI (`ream convert <dir> --out-dir <dir>`):

| `--jobs` | Tempo total | Vazão (arquivos/s) | Memória privada máxima | Ganho |
|---|---|---|---|---|
| 1 | 4.86 s | 28.0 | 295 MB | 1.00× |
| 2 | 3.00 s | 45.3 | 361 MB | 1.62× |
| 4 | 2.13 s | 64.0 | 482 MB | 2.28× |
| 8 | 1.91 s | 71.3 | 513 MB | 2.54× |
| 12 | 1.89 s | 71.9 | 513 MB | 2.57× |

Todas as contagens de threads acima geraram PDFs idênticos byte a byte (0 diferenças). Com 1 thread, o tempo médio de motor por tarefa é fontes 2.7 ms, parsing 11.9 ms, layout 7.2 ms, subconjuntos 1.0 ms e gravação do PDF 10.6 ms (33.4 ms no total). Os bytes das fontes são lidos uma vez por arquivo por processo, de modo que 12 threads usam apenas 1.74× a memória privada máxima de 1 thread. Em 6 núcleos físicos, a vazão estabiliza acima de 4–8 workers porque o parsing de XML, a alocação de memória do layout e o cache L3 compartilhado competem entre as threads, e a paginação dentro de um documento é sequencial; a conversão de um único arquivo `.docx` não é paralelizada internamente. Cada novo processo da CLI faz a leitura inicial das fontes antes de preencher o cache, por isso passar muitos arquivos a um único processo é mais rápido do que iniciar um processo por arquivo.

### Fidelidade ao Word e corpus

| Conjunto | Resultado |
|---|---|
| Conjunto manual (18 amostras com PDF de referência do Word) | 18/18 contagens de páginas iguais às do Word; sobreposição média por página de caracteres não brancos **100.00%** (18/18 documentos com 100.00% em todas as páginas) |
| Corpus público (128 arquivos Apache POI / ClusterFuzz) | **115** convertidos para PDFs válidos (`pdf-fail=0`, zero pânicos); **13** arquivos ClusterFuzz malformados rejeitados na análise de EOCD/CDFH do ZIP; **156.1 ms** de tempo médio de motor por arquivo |
| Subconjunto do corpus com PDF do Word (15 documentos) | **15/15** contagens de páginas coincidem com o Word; sobreposição média de caracteres não brancos por documento **100.00%** (15/15 documentos com Dice 100.00% em cada página, incluindo `55966`, cujos controles de conteúdo de espaço reservado `w:showingPlcHdr` adotam o conteúdo do controle semente) |
| `bug65649` (15 `sectPr`, 21 tabelas) | **177/177** páginas; os seis títulos de seção (`ЛОКАЛЬНАЯ СМЕТА № 1–6`) começam nas páginas exatas do Word (22, 35, 53, 70, 78, 88); sobreposição média de caracteres por página **100.00%** (177/177 páginas em 100 %); todas as seis notas de rodapé (uma dentro de uma célula de tabela) caem nas páginas do Word |
| Determinismo da saída (SHA-256 do PDF) | **18/18** com o mesmo SHA-256 em duas execuções consecutivas com fontes padrão |

![Detail crops](../assets/detail-crops.png)

### Como reproduzir os números

```sh
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test --release --all
cargo build --release
target/release/ream convert samples/manual/zh-10p.docx out.pdf
```

Compile com `cargo build --release` e execute `target/release/ream` (`target/release/ream.exe` no Windows). A sobreposição de caracteres é o coeficiente de Sørensen–Dice entre os multiconjuntos de caracteres não brancos extraídos de cada página do PDF do Ream e da página correspondente dos PDFs de referência do Word versionados em `samples/word-ref/manual/`. A paridade de páginas exige contagem igual nas 18 amostras com referência (`zh-scripts.docx` não tem PDF de referência porque essa compilação anterior não cobria a composição complexa de árabe e escritas indianas). Os tempos são medianas de 10 execuções após 4 de aquecimento do binário de release. O corpus público não versionado está listado em `samples/corpus.txt` (nomes de `apache/poi` `test-data/document`, branch `trunk`, baixáveis para `samples/corpus/`); os 15 PDFs locais de referência do Word em `samples/word-ref/corpus/` são opcionais. O comportamento de cada amostra está em `samples/README.md`.

## Fontes

As fontes são resolvidas caractere por caractere, e não por documento ou por run.

1. **Declaração do documento**: `w:rFonts` do run, herdado pela cadeia `rStyle`/`pStyle` e `docDefaults`, e depois o `fontScheme` do `theme1.xml` (`latin`, `ea` e `<a:font script="Hans|Hant|Jpan|Hang">`).
2. **Idioma de script do tema**: quando `a:ea` está vazio, `<a:font script="...">` é escolhido por `w:themeFontLang` `w:eastAsia` (`ja` → `Jpan`, `ko` → `Hang`, `zh-TW`/`zh-HK`/`zh-MO` → `Hant`, `zh` → `Hans`); `Hans` só é fallback para chinês.
3. **Do nome ao arquivo e às variantes**: aliases chineses e latinos (`宋体`, `微软雅黑`, `ＭＳ 明朝`, Times, Arial, Calibri…) mapeiam primeiro para nomes-base de arquivo, e um índice de diretório construído sob demanda varre as pastas de fontes do sistema. Os arquivos bold, itálico e bold-itálico (nomes `bd`/`b`/`bold`, `i`/`it`/`italic`, `bi`/`z`/`bolditalic`, verificados por flags OS/2 e head) são pré-carregados junto com as faces base.
4. **Cobertura de glifos e fallback por escrita**: caracteres ausentes da face escolhida caem para a fonte secundária, depois para as fontes Han da plataforma (Microsoft YaHei e SimSun no Windows) e então para fontes por escrita carregadas sob demanda (hangul, tailandês, devanágari, hebraico, árabe, símbolos). Sem `msmincho.ttc`, `MS Mincho` usa MS Gothic apenas como árbitro de cobertura: kanji cobertos são desenhados com contornos serif de SimSun, enquanto hanzi simplificados fora do repertório do MS Gothic vão direto para Microsoft YaHei.

- Hanzi e letras/dígitos latinos no mesmo run podem usar faces diferentes, contribuindo cada uma com suas métricas; um run de hanzi que só nomeia uma fonte latina é desenhado com a fonte han da plataforma e usa suas métricas para a altura da linha.
- Insere-se um quarto de em de cada lado entre hanzi e caracteres latinos conforme `autoSpaceDE` e `autoSpaceDN`; o parágrafo pode desativar isso.
- O `lineGap` declarado pela fonte fica fora da entrelinha de faces CJK (`base_lh = em_height × 1.298`); faces latinas usam `em_height + line_gap` (cerca de `1.15` em em Times).
- Contornos CFF (Noto CJK no Linux, PingFang no macOS) não têm tabela `glyf`; ao gerar subconjuntos, curvas cúbicas viram quadráticas com tolerância de 1/500 de em, mantendo o subconjunto em TrueType puro e nítido em ampliações grandes.
- Contornos reais bold, itálico e bold-itálico avançam pelas próprias métricas e sem flags sintéticas. Uma face sem variante real recai em preenchimento mais contorno PDF (`2 Tr`, largura de linha `size/35` pt) para negrito e cisalhamento de matriz de texto de 0.21 para itálico. Dicionários de fonte só são emitidos para faces que desenharam glifos, com nome `BaseFont` PostScript e prefixo determinístico de subconjunto de 6 letras.

## Modelo de paginação

A altura da linha depende apenas das métricas da fonte e de `w:spacing`, sem depender de superfície gráfica.

| Regra | Fórmula |
|---|---|
| Simples (`auto` 1.0) | `base_lh` por face: faces CJK `1.298 × (ascender − descender) / upem`, faces latinas `(ascender − descender + lineGap) / upem` |
| Múltipla (`auto` fator `m`) | `min(snap(f) × m, snap(f × m))` com `f = base_lh × size` (equivale a `f × m` sem `docGrid`) |
| Mínima (`atLeast`) | `max(pontos, linha simples)` em pt; sobrepõe `docGrid` |
| Exata (`exact`) | `pontos` em pt; sobrepõe `docGrid` |

- **Fonte mais alta da linha**: a altura natural da linha pega o maior `size × base_lh` entre seus glifos, logo linhas só latinas num parágrafo CJK ficam mais baixas. Parágrafos vazios pegam o tamanho da marca de parágrafo (`w:pPr/w:rPr`).
- **`docGrid` (`type="lines"`)**: `snap` arredonda para cima até o próximo múltiplo inteiro de `linePitch`. Numa grade de 18 pt com SimSun de 11 pt, simples, 1.5 e duplo avançam 18, 27 e 36 pt; Microsoft YaHei de 10.5 pt numa grade de 15.55 pt ocupa dois passos (31.1 pt) nos três fatores. Um `docGrid` com `linePitch` mas sem `w:type` não prende à grade.
- **Quebras de página**: o controle de viúvas e órfãs mantém pelo menos duas linhas de cada lado da quebra. `w:keepLines` move o parágrafo que cabe numa página inteiro para a página seguinte; `w:keepNext` une a última linha do parágrafo à primeira do bloco seguinte, com previsão de quebra de cadeia quando o próximo parágrafo, por suas próprias regras de `keepNext` ou viúvas, não colocaria nenhuma linha na página atual (verificação par a par evita que documentos com `keepNext` em quase todos os parágrafos se esvaziem em cascata). Na mesma página, parágrafos adjacentes se separam por `max(prev.after, next.before)`. `w:pageBreakBefore` inicia um parágrafo no topo de uma nova página, salvo se ele já estiver no topo de uma página, mantém `max(0, w:before - w:after do parágrafo anterior)` acima da primeira linha e é ignorado em células de tabela.
- **Fluxo de tabelas**: sem `cantSplit` ou `trHeight` `exact`, as linhas dividem-se no fim da página em fronteiras de linhas inteiras dentro do espaço restante após o preenchimento superior/inferior da célula (a linha inteira vai para a página seguinte, salvo se for mais alta que uma página). Se o primeiro trecho de uma linha na página não comportar pelo menos uma linha em cada célula que ainda tem linhas, o trecho inteiro passa para a página seguinte em vez de cortar a primeira faixa de linhas; se uma linha for mais alta que toda a área de texto, ainda assim avança uma linha por célula pendente a cada passagem para que a paginação sempre termine. As primeiras linhas `tblHeader` repetem-se em cada página. `before`/`after` e espaçamento entre linhas do `pPr` do estilo de tabela substituem `docDefaults`, salvo se o parágrafo ou seu `pStyle` declarar a mesma propriedade, e o `after` do último parágrafo da célula soma-se à altura da linha.
- **Tabulações e linhas de base**: `w:leader="dot"` coloca pontos em uma grade ancorada na origem da página `x=0` com passo `round(advance × 20) / 20` pt, posicionando cada ponto que termina antes do alvo. Fora de `docGrid`, o espaçamento `auto` coloca a linha de base a `ascent + (font_lh − ascent − descent) / 2` abaixo do topo da caixa de linha, de modo que o espaçamento múltiplo extra fica suspenso abaixo da linha de base; sob `docGrid` (`type="lines"`) a caixa em fica centralizada na altura de linha ajustada. As linhas de base das células de tabela ficam a `max((font_lh + ascent − descent) / 2, ascent)` abaixo do topo da caixa de linha.

## Lacunas conhecidas

| Área | Estado |
|---|---|
| Notas de fim | Tanto a posição no fim do documento (`docEnd`) quanto no fim da seção (`sectEnd`) são modeladas (a posição vem de `endnotePr/pos` em `settings.xml` e, para `sectEnd`, `numFmt`/`numStart`/`numRestart` vêm de `sectPr/endnotePr` de cada seção), com parágrafo separador, parágrafos `continuationSeparator` em páginas de transbordamento e `widowControl` herdado da cadeia de estilos do parágrafo da nota em vez de um estilo de parágrafo padrão não relacionado. As marcas de nota (`endnoteReference`, `endnoteRef`) recebem `w:vertAlign` da cascata do run e do estilo de caractere, e as marcas sobrescritas em slots CJK usam escala de 50% em meios pontos (marcas DengXian medem 5.0/5.5 pt contra 5.04/5.52 pt do Word, com elevação relativa em `c8_contsep_custom` dentro de 0.05 pt). Em `endnotes.docx`, Word e Ream produzem ambos 1 página com Dice de palavras de 100%; em relação à última linha de base do corpo, o deslocamento da primeira linha de nota difere em 0.07 pt e a posição da régua em 0.00 pt. Em 21 sondas direcionadas de posição, numeração e transbordamento, 21/21 têm a contagem de páginas igual à do Word e todas as 58 páginas atingem 100.00% de Dice de multiconjuntos de caracteres por página. Num `continuationSeparator` personalizado, cada espaço final antes de `<w:continuationSeparator/>` avança o início da régua em meio em vez do avanço de espaço da fonte; 20 sondas exportadas pelo Word com tamanhos de 8–24 pt e quatro fontes coincidem com o início da régua do Word dentro de 0.07 pt. Os parágrafos separadores de notas finais (inicial e `continuationSeparator`) ficam fora da grade `docGrid`, e uma nota com `w:snapToGrid="0"` explícito mantém sua altura de linha natural mesmo como primeira nota de uma página de continuação; em 8 sondas de grade exportadas pelo Word (linePitch de 15–21 pt, texto da nota de 10–12 pt, notas presas e não presas à grade) a linha separadora coincide com o Word em 0.08 pt e a linha de base da primeira nota em 0.16 pt, com 8/8 contagens de páginas iguais. |
| Controles de conteúdo com texto de espaço reservado (`w:sdt`) | Controles `w:sdt` que não são de texto de espaço reservado renderizam os runs armazenados em `sdtContent`. Quando `word/glossary/document.xml` está presente, os controles folha marcados com `w:showingPlcHdr` (salvo `w:val` igual a `0`, `false`, `off` ou `no`) cujo nome `w:placeholder/w:docPart` consta em `w:docParts/w:docPart/docPartPr/w:name` aplicam a resolução de espaços reservados na abertura do Word: a primeira folha elegível por `docPart` semeia o conteúdo e o conserva, e uma folha elegível posterior cuja posição atual de caractere no fluxo seja menor ou igual ao início original de conteúdo da última folha do corpo adota um clone dos filhos `sdtContent` da semente (incluindo formatação de run, estilos e quebras de linha, adaptando diferenças entre linha e bloco). Invólucros de contêineres `sdt` aninhados permanecem intactos enquanto suas folhas internas participam em suas próprias posições; controles em tabelas e controles de bloco multiparágrafo seguem o modelo de posição de caracteres do Word. Controles `w:showingPlcHdr` sem correspondência de `docPart` no glossário (ou em documentos sem `word/glossary/document.xml`) renderizam seu `sdtContent` armazenado; valores vinculados por `w:dataBinding` XML e outros comportamentos de `w:sdt` não são resolvidos. |
| Larguras de coluna | Em tabelas manuais de largura fixa (`zh-table`, `zh-table2`), as bordas verticais ficam a menos de 0.15 pt do Word; o posicionamento de `tblInd` por modo de compatibilidade e `w:jc` deixa as bordas de `bug65649` página 100 a 0.18–0.33 pt do Word e as bordas externas de tabelas centralizadas a até 0.12 pt. O autoajuste por conteúdo (`tblLayout="auto"`) calcula as larguras das colunas a partir das larguras mínima e preferida do conteúdo das células em conjunto com `tcW` (`dxa`/`pct`), `tblW` e as proporções de `tblGrid`; com margens de célula coincidentes, todos os 73 testes de layout automático posicionam as bordas de coluna a até 1 pt do Word (máximo 0.67 pt) e todos os 73 a até 3 pt; células mescladas (uma mesclagem `dxa` eleva a última coluna coberta pelo excedente não coberto, o ajuste automático escala proporcionalmente as colunas cobertas), colunas mistas percentuais/automáticas e tabelas automáticas totalmente percentuais seguem o mesmo modelo, e 39 testes adicionais de mesclagem coincidem com as larguras `gridCol` salvas pelo Word dentro de 0.1 pt, enquanto 20 testes de `tblInd` mantêm as bordas esquerdas a até 0.3 pt do Word. |
| Linha de base do rodapé | A caixa da última linha do rodapé alinha a base em `pgMar.footer`; a diferença restante da linha de base em relação ao Word (y a partir do topo da página, Ream menos Word) é −0.19 pt em `zh-header` e `zh-header-logo`, de −0.13 a −0.15 pt em `zh-sections` e −0.09 pt em `zh-first-even`. |
| Marcas d'água de texto | Marcas d'água de texto VML (`v:shape` com `v:textpath`) são desenhadas como texto girado com cor de preenchimento e opacidade, centralizados na caixa de margens ou na página e ajustados à altura e à largura de avanço da forma (textpath clássico) ou à caixa de tinta dos glifos (`fitpath`). |
| Formas de cabeçalho e rodapé | As âncoras relativas ao parágrafo são rastreadas por parágrafo de nível superior do cabeçalho/rodapé, incluindo deslocamentos da caixa de linha e a semântica superior do Word para alinhamento; o espaço depois do último parágrafo do cabeçalho é incluído no afastamento do corpo. Formas DrawingML flutuantes (`wp:anchor`) em cabeçalhos e rodapés desenham imagens (rotação horária e recorte `a:srcRect`), retângulos (`rect` com preenchimento sólido, contorno, opacidade e rotação), conectores retos (`line`) e caixas de texto (layout de parágrafos com margens internas e ancoragem superior/central/inferior); suas âncoras são resolvidas em relação às caixas de página, margem, coluna e parágrafo por deslocamentos ou alinhamento (incluindo `wp:effectExtent`). As cores de preenchimento e contorno resolvem `srgbClr`, `schemeClr` do tema (com aliases `tx1`/`bg1`/`tx2`/`bg2`) e `sysClr`, aplicando `tint`, `shade`, `lumMod`/`lumOff`, `satMod`/`satOff` e `alpha`. Outras geometrias predefinidas e combinações de transformações têm suporte parcial; VML rect/line, oval e roundrect estão entre os subconjuntos verificados. |
| `vMerge` dividido entre páginas | As linhas de uma célula `vMerge` abaixo da margem inferior continuam na primeira linha de continuação da página seguinte; o alinhamento vertical e o espaçamento entre faixas são resolvidos por segmento de linha, e não sobre uma única caixa mesclada entre páginas. |

Nomes numéricos de amostras (`bug65649`, `55966`) referem-se aos nomes de arquivo na lista de corpus externo [samples/corpus.txt](../../samples/corpus.txt) (Apache POI `test-data/document`); nomes `zh-*` referem-se às fixtures manuais listadas em [samples/README.md](../../samples/README.md).

## Contribuir

Configuração de build, regeneração de amostras, regras de código (comentários e saída CLI em inglês, sem `unsafe`) e verificações de CI estão em [CONTRIBUTING.md](../../CONTRIBUTING.md).

Relatos de segurança seguem [SECURITY.md](../../SECURITY.md), conduta da comunidade segue [CODE_OF_CONDUCT.md](../../CODE_OF_CONDUCT.md), e mudanças publicadas e não publicadas estão listadas em [CHANGELOG.md](../../CHANGELOG.md).

O comportamento isolado por cada amostra manual `.docx` está descrito em [samples/README.md](../../samples/README.md).

## Licença

Licenciado sob MIT ou Apache-2.0, à sua escolha. Textos integrais: [LICENSE-MIT](../../LICENSE-MIT) · [LICENSE-APACHE](../../LICENSE-APACHE)<br>
Copyright (c) 2026 Tan Lei

## Star history

<div align="center">

[![Star history](https://api.star-history.com/svg?repos=tanlei888/ream&type=Date)](https://github.com/tanlei888/ream/stargazers)

</div>
