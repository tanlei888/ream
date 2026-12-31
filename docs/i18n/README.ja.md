<div align="center">

<img src="../assets/logo.svg" width="112" alt="Ream logo">

# Ream

**単一のネイティブバイナリで決定的に `.docx` を `.pdf` へ変換する。**

純 Rust のレイアウトエンジン、TrueType/CFF サブセット化、PDF 1.7 ライター。Office、LibreOffice、ブラウザ実行環境は不要。

[![CI](https://github.com/tanlei888/ream/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/tanlei888/ream/actions/workflows/ci.yml) [![Platform](https://img.shields.io/badge/platform-Windows%20%7C%20Linux%20%7C%20macOS-lightgrey)](#クイックスタート) [![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue)](../../LICENSE-MIT) [![Rust](https://img.shields.io/badge/rust-stable%20%C2%B7%20edition%202021-orange?logo=rust)](https://www.rust-lang.org/) [![Unsafe code](https://img.shields.io/badge/unsafe-forbidden-success)](../../Cargo.toml)

[English](../../README.md) | [简体中文](README.zh-CN.md) | [繁體中文](README.zh-TW.md) | **日本語** | [한국어](README.ko.md)<br>
[Español](README.es.md) | [Français](README.fr.md) | [Deutsch](README.de.md) | [Русский](README.ru.md) | [Português (BR)](README.pt-BR.md)

[対応範囲](#対応範囲) · [アーキテクチャ](#アーキテクチャ) · [クイックスタート](#クイックスタート) · [計測値](#計測値) · [ページ分割](#ページ分割モデル) · [既知の差](#既知の差)

</div>

---

Ream は 単一のストリップ済みネイティブバイナリで `.docx` を PDF 1.7 に変換します。コンテナ解析、スタイルカスケード、フォント解決、レイアウト、サブセット化、PDF 出力はすべて `ream-core` にあり、直接依存は **4 クレート**（`zip` は `deflate` のみ有効、`quick-xml`、`ttf-parser`、`miniz_oxide`。通常依存ツリーは外部 16 クレート）です。ワークスペース全体で `unsafe_code = "forbid"` とし、`BTreeSet`/`BTreeMap` の順序付き走査により、同じ入力と同じフォントで繰り返し変換した PDF はバイト単位で一致します。 プラットフォーム別の最新計測値は[英語版 README](../../README.md#benchmarks)を参照してください。

Ream は出力前に、実際に使用するフォントの埋め込み許可を確認します。アウトライン埋め込みやサブセット化が許可されていない場合、または許可を確認できない場合は、他のフォントに暗黙に置き換えずエラーを返します。[フォントの埋め込み許可と旧形式フォントの制約](../font-embedding.md)を参照してください。

![Word vs Ream on page 1 of zh-10p](../assets/preview-word-vs-ream.png)

左：Word の `ExportAsFixedFormat` で書き出した参照 PDF。右：`--font` を指定しないデフォルトのフォント解決による Ream リリースバイナリ。両ページの非空白文字は一致し、`zh-10p` は全 14 ページでページ数が一致する。

## 対応範囲

以下の詳細には過去の開発時の検証結果も含まれます。現在の検証済み対応範囲は[英語版 README](../../README.md#capabilities)と[変更履歴](../../CHANGELOG.md)を参照してください。

| 項目 | 対応内容 |
|---|---|
| 文書構造 | `sectPr` によるセクションごとの用紙サイズ・余白・向きの変更、`docDefaults` および `basedOn` に沿った段落・文字・表スタイルの継承。 `keepNext` チェーンは、未開始の先頭段落で現在ページに全体が収まらない場合にのみ次ページへ移動し、最終行が `keepNext` の表との連結も維持されます。 段落内の強制改ページ（ページ型の `w:br`）は改ページ位置で正確にテキストを分割し、`w:contextualSpacing` は既定スタイルを使う段落間にも適用されます。 セクション開始の `w:type` は `nextPage`、`continuous`、`oddPage`、`evenPage` をサポートします。`oddPage`/`evenPage` は常に新しいページから始まり、次のページ番号の偶奇が合わない場合はヘッダー・フッターのない完全な空白の過渡ページ（新しいセクションの用紙ジオメトリ）を 1 枚挿入します。`evenAndOddHeaders` は印刷ページ番号の偶奇でヘッダー・フッターのスロットを選び、最初のセクションが `evenPage` で始まる場合は PDF ページを増やさず印刷ページ番号を 2 にシフトし、末尾の非連続のセクション区切り後に本文ブロックのない空セクションがある場合も、そのセクション自身のページをヘッダー・フッター付きで出力します。ページ番号の再スタートを含まない Word エクスポートの 36 組のプローブ（奇偶セクション区切り、奇偶ヘッダー、先頭セクションのシフト、空セクション連鎖、末尾空セクション）では、36/36 が Word とページ数・ページ寸法で一致し、全 95/95 ページの非空白文字 Dice が 100.00% です。 `w:pgNumType` では、`w:start` が印刷上の `PAGE` 番号を再開し（`start="0"` では `0` を出力）、物理的な過渡空白ページを挿入せずに `oddPage`/`evenPage` の偶奇へ上方向へ調整します。`w:fmt` は `decimal`、`lowerRoman`、`upperRoman`、`lowerLetter`（例: `z`、`aa`、`bb`）、`upperLetter`、`decimalZero` をサポートし、後続セクションで省略された場合は `decimal` に戻ります。ページを共有する `continuous` セクションでは `pgNumType` は無視されます。ヘッダー・フッターでは `NUMPAGES` が十進数の物理総ページ数、`SECTIONPAGES` が現在のセクションの十進数の物理ページ数を示し、`titlePg` は各セクション自身の先頭ページで最初のページ用スロットを選び（前のセクションとページを共有する `continuous` セクションは前のセクションのヘッダー・フッターを維持）、`PAGEREF` は既定で対象ページのページ番号形式に従い、`\* arabic`/`roman`/`ROMAN`/`alphabetic`/`ALPHABETIC` スイッチで上書きできます。Word `ExportAsFixedFormat` との照合で、4 組の `pgNumType start` 偶奇再開プローブ（10/10 ページ）と 26 組の `pgNumType`/`titlePg`/`SECTIONPAGES`/`PAGEREF` 専用プローブ（76/76 ページ）はすべてページ数が一致し、ページごとの非空白文字 Dice が 100.00%、8 組の末尾空セクションプローブ（16/16 ページ）もすべて 100.00% です。 |
| 文字スタイル | 欧文・和文・多文字種 run のフォントサイズ、`w:color`（`auto` によるスタイル色継承の解除）、太字、斜体、`w:caps`、下線、取り消し線。色は字形の塗りつぶし、合成太字の描線、装飾線に出力されます。実際の太字・斜体フォントを優先し、無い場合は PDF の描画線とシアーで補完します。`w:vertAlign` の上下付き文字は実際に描画するフェイスのスロットに従います。Latin スロットは 65% を半ポイントに丸め、上付きの昇高は `base - size` です。CJK スロット（`'中'` のグリフを持つ等線・宋体などのフェイス）は整数丸めした文字サイズの半分（下限 2 pt）とし、上付きの昇高はスクリプトサイズに等しく、下付きの降下は `(round(base / 8) × 0.5).max(0.5)` で、`vertAlign` 単独では行ボックスを高くしません。`w:position`（半ポイント、正で上）はサイズを変えずに `val/2` pt でベースラインを移動し（`vertAlign` の昇高と加算、直接 `rPr`・段落マーク `rPr`・文字スタイルと `0` 上書きに対応）、本文と表セルの位置指定 run を含む行は通常グリフの半行送りボックスと移動グリフのボックスの共通エンベロープで行高を決めます。グリッド非吸着の `auto` は `(up + down - font_lh).max(0)` を加え、`atLeast` は `max(spaced_min, up + down)`、`multiple` は倍率適用後の高さにエンベロープ超過分を一度だけ加え、グリッド吸着行は `up + down` をグリッドピッチの整数倍に切り上げ、ページ収容判定にはテキスト実占領下端を使います。`lineRule="exact"` は固定行ボックス高 `H` を保ち `docGrid` 吸着を行わず（`w:snapToGrid` に非依存）、本文・ヘッダー・フッター・表セルの通常ベースラインを行ボックス上端から `0.8 × H` の位置に置き、位置指定グリフはそこから `rise` 分移動します。 |
| 組版と文字体系 | 文字ごとの CJK/ラテンスロット選択、`rFonts` と `theme1.xml` `fontScheme`（`themeFontLang` のスクリプトフォントを含む）、約物禁則、`autoSpaceDE`/`autoSpaceDN` の 1/4 em 自動字間調整。 カーニングは `<w:kern w:val="..."/>` が設定され、run の半ポイント単位のサイズが `w:val` 以上のときに水平 TrueType `kern` 形式 0 サブテーブルから適用されます（`w:kern` がない場合や `w:val` が 0 の場合は無効）。 本文の両端揃え行では、相対行幅超過が 2.0% 以内の範囲で単語間スペースを自然幅の 75% 以上に圧縮します（表セルは 1.8% の相対範囲を維持）。 |
| 表 | 表スタイル `pPr` の間隔カスケード、`tblLook` に基づく `tblStylePr` の条件付き文字書式とセル塗りつぶし（`wholeTable`、行・列バンド、先頭・末尾の行と列、四隅セル）、および `gridSpan`、`vMerge`、`nil` を含む辺ごとの `tcBorders`、`tcMar`/`tblCellMar`、`trHeight`（`atLeast`/`exact`）、`cantSplit`、`tblHeader` による見出し行の繰り返し。表の `tblInd` 位置は `settings.xml` の `compatibilityMode` に従い（15 以降は外枠基準、14 以前は先頭セル文字基準）、`w:tblPr/w:jc` による水平配置（`left`、`center`、`right`）に対応しています。 列幅は `w:tblLayout` に従い、`fixed` は `tcW` と `tblGrid` のジオメトリを使い、`auto` はセル内容の最小・推奨幅、`tcW`、`tblW`、`tblGrid` および結合セルを考慮して配分します。 セル内の文字は、セル幅から `max(左余白, 左枠線の半分)`・`max(右余白, 右枠線の半分)` と段落の左右インデントを差し引いた幅で折り返され、両端揃えのセル行では空白幅を自然幅の 75% 以上に保ちます。 |
| リストと番号付け | `word/numbering.xml` の `abstractNum`/`num` レベル、`lvlOverride` のマージ、`w:numPr` のラベルテンプレート、インデント、`suff` 区切り。`decimal`、`decimalZero`、大小文字 `Letter`、大小文字 `Roman`、`ordinal` 書式に対応。 |
| 間隔と改ページ | `w:spacing` `auto`/`atLeast`/`exact`、`docGrid`（`type="lines"`）のピッチ吸着と段落ごとの `w:snapToGrid` 指定、禁則・ウィドウオーファン制御、`w:keepNext` と `w:keepLines` のページ制御、同ページ隣接段落の `max(after, before)`、左・中央・右・両端揃え、タブとドットリーダー。 省略された `w:after` と `w:line` は `pPrDefault` があるときそのシード既定（段後 0 pt・単一行間）、ないとき組み込みの段後 8 pt・`line="278"` 自動行間で初期化され、未定義または段落以外の `w:pStyle` は既定の段落スタイルにフォールバックします。カスケード後も `w:sz` または `w:rFonts` がない場合、既定値は `w:rPrDefault` の有無で決まります。`w:rPrDefault` があるとき文字サイズ 10 pt・欧文 Times New Roman、ないとき 11 pt・欧文はテーマのマイナーラテン書体（テーマなしなら DengXian）となり、東アジア文字はテーマの東アジアマッピングまたは DengXian にフォールバックします。 両端揃えの行で最後の単語がわずかに幅を超える場合、早期に折り返す代わりに空白を小幅に圧縮します。ページをまたぐ表の行スライスではセル段落内に孤行制御を適用します。 |
| ヘッダー・フッターとフィールド | 既定・最初のページ・偶数/奇数ページのヘッダーとフッター（`titlePg`、`evenAndOddHeaders`）、本文または表のセル内から参照される脚注を参照ページの下部に配置、末尾脚注領域（`endnotes.xml`）は文書末尾・セクション末尾（`docEnd`/`sectEnd`）、セクション単位の `endnotePr`（`numFmt`/`numStart`/`numRestart`）とページ跨ぎの継続区切り段落に対応、`PAGE`・`NUMPAGES`・`PAGEREF` フィールド。脚注・末尾脚注マーク（`footnoteReference`、`footnoteRef`、`endnoteReference`、`endnoteRef`）の `w:vertAlign` は強制上付きではなく run と文字スタイルのカスケードから取られ、`rStyle`（`FootnoteReference`/`EndnoteReference` など）や直接 `vertAlign` で上付きが指定されない限り、マークは run 自身のサイズで注本文と同じベースラインに置かれます。 隣接する脚注の間隔は、前の脚注の最終段落の `after` と次の脚注の先頭段落の `before` の大きい方（`max(after, before)`）になり、最後の脚注の `after` も下端揃えの脚注ブロック高さに含まれます。 `endnotes.xml` に区切り段落がない場合、合成される既定の区切り段落の行ボックスは本文の既定段落サイズではなく、カスケード後の既定文字サイズ（`defaults.size_hp`：`rPrDefault` ありで 10 pt、なしで 11 pt）で決まります。 ヘッダー・フッターの `PAGE` は `pgNumType` の再開と形式に従い、`NUMPAGES` は十進数の物理総ページ数、`SECTIONPAGES` は節の十進数ページ数、`titlePg` は各セクションの先頭ページに適用され、`PAGEREF` は `\* arabic`/`roman`/`ROMAN`/`alphabetic`/`ALPHABETIC` スイッチをサポートします。 ヘッダー/フッターの VML テキスト透かし（`v:shape` と `v:textpath`、クラシック送り幅フィットと `fitpath` インクフィット）を、選択された各ページに本文領域またはページ中央の回転テキストとして塗りつぶし色・透明度付きで描画します。 ヘッダー/フッターのフローティング DrawingML 図形（`wp:anchor`）は、画像、塗りつぶしと輪郭線付きの矩形、直線コネクタ、段落レイアウトと垂直アンカーを備えたテキスト ボックスを描画し、ページ・余白・段・段落の基準ボックスに合わせて配置します。 各フローティング図形は所属するヘッダー/フッターの最上位段落を記録し、複数段落のアンカーをその段落のラインボックスに合わせます。ヘッダー最終段落の後余白も本文の回避距離に含めます。 ellipse と roundRect プリセットを3次ベジェ曲線で描画し、roundRect の既定半径を短辺の1/6とします。旧式 VML の rect/line、oval、roundrect も読み込み、DrawingML の Choice を VML フォールバックより優先します。 |
| 画像とベクターメディア | JPEG は直接埋め込み。グレースケール、アルファ、各種ビット深度、インターレースの PNG に対応。GIF は最初のフレームのみ。対応する静的 SVG パス、限定的な EMF と placeable WMF はネイティブ PDF Form XObject として出力。GDI のパス、クリッピング、破線は検証済みの範囲に限定。 |
| ネイティブ図形とグラフ | 対応する種類のグラフ、WPS 図形、テキストボックス、コネクタ、インラインオブジェクト、ページ基準の四角形・上下回り込み。対応するオブジェクトはベクターと抽出可能なテキストを保持。 |
| セクションの段組み | 等幅・不等幅、明示的な段区切りと改ページ、対応範囲での連続セクションの段バランス、等幅段組み内の脚注とその継続。 |
| OMML 数式 | 分数、上下付き文字、根号、行列、n 項演算子、一般的なアクセント、関数、極限、前置上下付き文字。利用できる場合は実際の OpenType MATH バリアントと組み立て字形を使用。 |
| PDF 出力 | FlateDecode 圧縮コンテンツストリームを持つ PDF 1.7。実際に文字を描画した書体ごとに Type0 CID サブセットを 1 つ生成し（`glyf` 輪郭、CFF は TrueType 二次曲線へ変換）、PostScript `BaseFont` 名と 6 文字のサブセット接頭辞を記録。URI・内部アンカーリンク注釈に対応。 |

**既知の制約：** VBA の実行と暗号化パッケージは対象外です。変更履歴の描画、任意のグラフ・DrawingML・GDI 機能、複雑な回り込み・セクション・表の組み合わせ、一部の OMML 構造、複数の文字体系にわたる双方向処理や文脈依存のシェーピングは未完成です。`--strict` は既知の欠落や未対応のレイアウトを非ゼロの終了コードで報告し、部分的な PDF を保持します。終了コード 0 は Word との完全な一致を保証するものではありません。[変更履歴](../../CHANGELOG.md)を参照してください。

検証済みの対応範囲、既知の制約、`--strict` の意味については、[DOCX 互換性ガイド（英語）](../compatibility.md)を参照してください。

`w:hyperlink` は文字の矩形上に URI リンク注釈を生成する。`w:anchor` や目次のブックマークリンクはブックマークがあるページへ遷移する。

## アーキテクチャ

変換は `ream-core/src` 内の一直線のパイプラインで進み、フォント読み込みは `lib.rs` が統括する。レイアウト処理は OS の描画 API を一切呼び出さない。

![Ream conversion pipeline](../assets/architecture.svg)

| モジュール | 責務 |
|---|---|
| `container.rs` · `xml.rs` | `zip`（deflate 機能のみ）による ZIP エントリ読み出しと、`quick-xml` ベースの XML 走査ヘルパー。 |
| `doc.rs` | 本文、表、ヘッダー・フッター、脚注の XML を run・段落・行・セクションに解析。 |
| `styles.rs` · `theme.rs` | スタイルカスケード（`basedOn` チェーン、`docDefaults`、`tblStyle` の `pPr`/`rPr` と `tblStylePr` の条件層）と、文字体系別の `theme1.xml` フォントスキーム解決。 |
| `model.rs` | パーサー、レイアウトエンジン、PDF ライターが共有するメモリ上の文書構造。 |
| `numbering.rs` | `word/numbering.xml` からリスト番号を解決：レベル参照、`lvlOverride` マージ、カウンタ状態、ラベルテンプレート、数値書式と段落インデント。 |
| `font.rs` | エイリアス表、プロセス全体で共有するフォントバイトキャッシュとメモ化された stem 索引、`rFonts` フォールバック、`themeFontLang` スクリプト参照、フォント面ごとの `Metrics`（`em_height`、`ascent`、`descender`、`line_gap`）。 |
| `layout.rs` | 行分割、禁則処理、グリッドスナップ、行間と両端揃え、ページ分割、表、脚注、タブ、リーダー、ベースライン配置。 |
| `subset.rs` | TrueType `glyf` のサブセット化と、誤差 1/500 em での CFF 三次曲線から二次曲線への変換（TrueType アウトラインを出力）。 |
| `image.rs` · `pdf.rs` | ラスター画像のデコード、限定的なネイティブベクターメディア、PDF 1.7 のリソースとコンテンツストリーム、Type0 CID 埋め込み、リンク注釈。 |
| `chart.rs` · `math.rs` · `layout/math.rs` | ネイティブグラフモデル、OMML 解析、フォントメトリクス・バリアント・組み立て字形による数式組版。 |

### 設計上の不変条件

- **必要時のみの 2 パスレイアウト**：1 回目のレイアウトでブックマークのページ番号を集め、`PAGEREF` 参照が存在するときだけ 2 回目を実行する。
- **決定的な反復順序**：フォント名・文字集合・使用字形 ID は `BTreeSet`/`BTreeMap` を通す。手作りサンプル 18/18 件で 2 回連続実行の PDF の SHA-256 が一致した。
- **小さく監査可能な依存面**: 直接依存は 4 クレート。`zip` は `default-features = false` で `deflate` のみ有効。ワークスペース全体で `unsafe_code` を禁止。

## クイックスタート

### ビルド

CI とリリースビルドは Rust **1.100.1**（edition 2021）を固定して使用します。リポジトリのルートで実行します：

```sh
cargo build --release --locked
# target/release/ream (.exe on Windows)
```

リリースプロファイルは `opt-level="z"`、LTO、`codegen-units=1`、`strip`、`panic="abort"` を設定します。Windows GNU/lld のローカルビルドで非 ASCII パスによる失敗が起きた場合は、追跡対象外の `.cargo/config.toml` で `target-dir` を ASCII パスに設定できます。MSVC 全般の制限ではありません。

ワークスペースのバージョンと一致する `v*` タグは、4 つのネイティブビルドがすべて検証された場合にのみアーカイブを公開します。手動実行はビルドのみです。Linux x64 musl、Windows x64 MSVC、macOS ARM64/Intel の要件やフォントについては[英語のクイックスタート](../../README.md#quick-start)と[プラットフォーム検証](../release-readiness.md)を参照してください。

### CLI

```sh
ream convert input.docx output.pdf
ream convert a.docx b.docx c.docx --out-dir out --jobs 4
ream convert docs/ --out-dir out
ream parse input.docx
ream --help
ream --version
```

| オプション | 意味 |
|---|---|
| `--font <path>` | 基準フォントファイル（`.ttf`、`.ttc`、`.otf`）。優先順位は `--font` > 環境変数 `REAM_FONT` > OS 別の候補リスト。 |
| `--size <pt>` | 文書でサイズが指定されていない場合のフォントサイズ。既定は `10.5` pt。 |
| `--default-tab <pt>` | 文書に既定のタブ間隔がない場合の代替値（既定 36 pt。420 twip を使用する Word では `21`）。文書の明示設定が優先されます。 |
| `--single` | 全文字を 1 つのフォントで描画する（Word とのグリフ単位の比較用）。 |
| `--strict` | 既知の欠落や未対応のテキストレイアウトがある場合は非ゼロで終了し、確認用の部分的な PDF を保持します。 |
| `--out-dir <dir>` | 一括変換の出力ディレクトリ。入力ファイルを複数指定する場合やフォルダー入力時に必須。フォルダーは直下の `.docx` ファイルに展開される（再帰なし、パス順）。同名のステムは `name-2.pdf`、`name-3.pdf` となり上書きを防ぐ。 |
| `--jobs <n>` | 一括モードのワーカースレッド数（`n >= 1`）。既定は利用可能な CPU 並列度とタスク数の小さい方。単一ファイルの `convert <input> <output>` は従来どおりシングルスレッドで動作する。 |

プラットフォームの候補ファイルは次の順に確認します：Windows は DengXian / Microsoft YaHei / SimSun / SimHei、macOS は PingFang / Hiragino Sans GB / Arial Unicode、Linux は Noto Sans CJK / WenQuanYi Micro Hei / WenQuanYi Zen Hei。`parse` は PDF を書き出さず、構造の集計（段落・表・run・文字数・フォント名・サイズ・色）を出力します。

一括モードは 1 つのプロセス内で読み込み済みフォントバイトと stem 検索結果をファイル間で共有する。結果行は完了順に関係なく入力順に出力される。1 つの入力が失敗しても残りのジョブは継続し、その行に `ERR` と表示される。成功した PDF は保持される。終了コード：`0` すべて成功、`1` 1 つ以上失敗、`2` 引数エラーまたは `.docx` が見つからない場合。 `--strict` を指定すると、既知の部分的な変換も失敗（終了コード `1`）として扱います。指定しない場合、部分的な変換で `0` が返ることがあります。許可されていないフォント埋め込みは指定の有無にかかわらず書き出し前にエラーとなります。

旧バージョンの出力例 （各コマンドは出力件数と段階ごとのミリ秒時間を 1 行に出力します。以下は表示用に折り返しており、個々の実行時間はばらつきます。中央値はベンチマークの節を参照）：

```text
$ ream convert samples/manual/zh-10p.docx out.pdf
pages=14 lines=392 glyphs=12572 tables=0 skippedTables=0 images=0 skippedImages=0 fonts=10
  font=91444 bytes pdf=92223 bytes  load=171.5ms(scan=9.2,read=105.4) parse=9.5ms layout=10.3ms
  subset=4.2ms write=23.3ms total=219.6ms
```

### ライブラリとして使う

`ream-core` は `convert` と `parse_file` を直接公開している。`font_path` には有効な `.ttf`、`.ttc`、`.otf` のパスを渡す。追加のフォントは文書の指定とシステムのフォントディレクトリから解決される。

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

`ream_core::convert` はドキュメント・フォントスロット・レイアウトの各状態を呼び出しごとのローカルに保持し、`unsafe` コードを使用しない。複数スレッドから並行して呼び出せ、同じ入力とフォントに対してシリアル実行とバイト単位で一致する PDF を生成する：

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

フォントバイト（`Arc<[u8]>`、256 MiB 以下のファイルのみ常駐）、stem からパスへの検索結果（未命中を含む）およびフォントディレクトリ索引はプロセスごとに 1 回だけ作成され、呼び出し間で共有される。同一ファイルへの初回読み込みが並行して発生してもディスク読み込みは 1 回にまとめられる。キャッシュはプロセス実行中にフォントファイルやディレクトリが変更されないことを前提とするため、フォントの追加・置換後はプロセスを再起動する。

## 計測値

**以前の開発ビルドによる Windows 上の計測値（参考資料）。** 最新版の数値でも、プラットフォーム間の比較結果でもありません。現在の回帰比較とその制約は[英語版 README](../../README.md#benchmarks)を参照してください。

### バイナリ、メモリ、出力サイズ

| 項目 | 実測値 | 測定条件 |
|---|---|---|
| ストリップ済みリリースバイナリ | [最新計測値](../../README.md#benchmarks) | プラットフォームとビルドに依存 |
| 直接依存 / 外部クレート数（通常依存） | 4 / 16 | `cargo tree -p ream-core --edges normal`（`ream-core` 自身を除く） |
| ピーク常駐メモリ（`zh-10p`） | 143.5 MB | `zh-10p` で 4 回のウォームアップと 10 回の測定における最大 `PeakWorkingSetSize`（既定フォント、事前読込した太字・斜体バリアント含む） |
| プロセスの壁時計時間（手作り 18 サンプル） | 180.8–285.8 ms | 各サンプルについて 4 回のウォームアップ後 10 回実行したプロセスの実時間中央値（起動と終了を含む） |
| 出力 `pdf` / 入力 `docx` のバイト比（中央値 / 合計） | 0.47 / 0.63 | 有効な 115 件のコーパスにおける `pdf/docx` バイト比（中央値と合計比）。ファイルごとの最大比は 4.80 |
| プロセス内スループット（12 スレッド） | 76.9 docs/s | 136 タスク（34 文書 × 4）、Ryzen 5 5500U 12 スレッド時のピークプライベートメモリは 513 MB、PDF は 1 スレッドとバイト単位で一致 |

### 段階別の所要時間

| サンプル | ページ / グリフ | 読込(ファイルI/O) ms | 解析 ms | レイアウト ms | サブセット ms | 書出 ms | 合計 ms |
|---|---|---|---|---|---|---|---|
| `zh-10p` | 14 / 12,572 | 174.0 (109.9) | 9.4 | 9.45 | 2.95 | 21.9 | **219.9** |
| `zh-toc` | 7 / 5,600 | 154.5 (20.1) | 3.1 | 3.55 | 0.7 | 5.2 | **167.2** |
| `zh-sections` | 5 / 2,349 | 176.3 (108.5) | 9.7 | 1 | 0.5 | 2.8 | **194.2** |
| `zh-table` | 2 / 1,067 | 174.2 (108.5) | 9.1 | 1.1 | 0.8 | 3.8 | **189.2** |
| `zh-sample` | 1 / 898 | 157.8 (16.8) | 0.5 | 0.6 | 3.15 | 9.6 | **172.3** |

Windows の既定フォント解決（`--font` なし）で、4 回のウォームアップ後の 10 回の中央値です。処理時間はフォント読み込みが支配し、`load` にはフォント索引と書体ファイルの読み込みが含まれます（括弧内は純粋なディスク読み込み時間）。14 ページの `zh-10p` におけるレイアウト単体の時間は 9.45 ms です。`total` はエンジン全体の時間で、個別列に示していないフォント収録判定や文字スロット解決も含みます。

### 一括処理と並行処理の計測

ワークロードは 34 文書を各 4 回繰り返した 136 変換（中国語レイアウトサンプル 19 件と 177 ページの文書を含むコーパス文書 15 件）、環境は Windows x86_64、AMD Ryzen 5 5500U（6 コア・12 スレッド、16 GB RAM）。ライブラリ計測はスレッドプールから `ream_core::convert` を並行呼び出し（ベースフォント `Deng.ttf`、完全なフォントフォールバック有効）。CLI 計測は 136 個の異なるファイル名の `.docx` に対し `ream convert <dir> --out-dir <dir> --jobs N` を各段ごとに新規プロセスで実行し、既定のフォント解決を使用（`--font` なし）。値はウォームアップ 1 回後の 2〜4 回目の中央値で、加速率は 1 ワーカーに対する経過時間比：

プロセス内ライブラリ呼び出し（`ream_core::convert`）：

| スレッド数 | 経過時間 | スループット（文書/秒） | ピークプライベートメモリ | 加速率 |
|---|---|---|---|---|
| 1 | 4.78 s | 28.4 | 295 MB | 1.00× |
| 2 | 3.49 s | 38.9 | 365 MB | 1.37× |
| 4 | 2.98 s | 45.6 | 487 MB | 1.60× |
| 8 | 1.82 s | 74.6 | 514 MB | 2.63× |
| 12 | 1.77 s | 76.9 | 513 MB | 2.70× |

CLI フォルダー一括変換（`ream convert <dir> --out-dir <dir>`）：

| `--jobs` | 経過時間 | スループット（ファイル/秒） | ピークプライベートメモリ | 加速率 |
|---|---|---|---|---|
| 1 | 4.86 s | 28.0 | 295 MB | 1.00× |
| 2 | 3.00 s | 45.3 | 361 MB | 1.62× |
| 4 | 2.13 s | 64.0 | 482 MB | 2.28× |
| 8 | 1.91 s | 71.3 | 513 MB | 2.54× |
| 12 | 1.89 s | 71.9 | 513 MB | 2.57× |

上記のすべてのスレッド数で出力 PDF はバイト単位で一致した（バイト差 0）。1 スレッド時の 1 タスク平均エンジン時間は、フォント 2.7 ms、解析 11.9 ms、レイアウト 7.2 ms、サブセット化 1.0 ms、PDF 書き込み 10.6 ms（合計 33.4 ms）。フォントバイトは 1 プロセス内でファイルごとに 1 回だけ読み込まれるため、12 スレッドのピークプライベートメモリは 1 スレッドの 1.74 倍にとどまる。物理 6 コアでは 4〜8 ワーカーを超えると、XML 解析・レイアウトのヒープ確保・共有 L3 キャッシュの競合と、1 文書内のページネーションが逐次処理であることからスループットが頭打ちになる。単一 `.docx` ファイル内部の並列化は行わない。新しい CLI プロセスはキャッシュが埋まるまで初回フォント読み込みが必要なため、多数のファイルを 1 プロセスにまとめて渡す方がファイルごとに起動するより高速である。

### Word との一致度とコーパス

| 対象セット | 結果 |
|---|---|
| 手作り回帰スイート（Word 参照 PDF 付き 18 件） | ページ数が Word と一致: 18/18。ページごとの非空白文字重複率の平均 **100.00%**（18/18 文書が全ページで 100.00%） |
| 公開コーパス（Apache POI / ClusterFuzz 計 128 件） | 有効な PDF への変換成功 **115** 件（`pdf-fail=0`、パニック 0 件）、ClusterFuzz 由来の不正アーカイブ **13** 件を ZIP EOCD/CDFH 解析で拒否、変換 1 件あたりの平均エンジン時間 **156.1 ms** |
| Word 参照 PDF 付きのコーパス部分集合（15 件） | **15/15** が Word とページ数一致、文書平均の非空白文字重複率 **100.00%**（`w:showingPlcHdr` プレースホルダーコンテンツコントロールがシードコントロールの内容を採用する `55966` を含め、15/15 文書の全ページで Dice 100.00%） |
| `bug65649` (15 `sectPr`、表 21 個) | **177/177** ページ。6 つすべてのセクション見出し（`ЛОКАЛЬНАЯ СМЕТА № 1–6`）が Word と同じページ（22、35、53、70、78、88 ページ）に配置されます。ページごとの文字一致率の平均は **100.00%**（177/177 ページが 100.00%）。6 つすべての脚注（表内の 1 つを含む）が Word と同じページに配置されます |
| 出力の再現性（PDF の SHA-256） | 既定フォントでの連続 2 回の実行で SHA-256 がバイト単位で一致 **18/18** |

![Detail crops](../assets/detail-crops.png)

### 再現方法

```sh
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test --release --all
cargo build --release
target/release/ream convert samples/manual/zh-10p.docx out.pdf
```

`cargo build --release` でビルドし、`target/release/ream`（Windows では `target/release/ream.exe`）を実行します。文字一致度は、Ream PDF の各ページから抽出した非空白文字の多重集合と、`samples/word-ref/manual/` に追跡されている対応する Word 参照 PDF のページの非空白文字多重集合との Sørensen–Dice 係数です。ページ数一致は、参照 PDF を持つ18 件の手作りサンプルすべてのページ数が等しいことを条件とします（`zh-scripts.docx` はこの旧ビルドではアラビア文字・インド系文字の複雑なシェーピングに対応していなかったため参照 PDF がありません）。時間はリリースバイナリを 4 回ウォームアップした後の 10 回の中央値です。追跡対象外の公開コーパスのファイル名一覧は `samples/corpus.txt`（`apache/poi` の `test-data/document`、`trunk` ブランチ。`samples/corpus/` に取得）にあり、`samples/word-ref/corpus/` の15 件のローカルな Word 参照 PDF は任意です。サンプルごとの検証内容は `samples/README.md` を参照してください。

## フォント

フォントは文書や run 単位ではなく、文字ごとに解決される。

1. **文書の指定**：run の `w:rFonts` を起点に `rStyle`/`pStyle` チェーンと `docDefaults` から継承し、次に `theme1.xml` の `fontScheme`（`latin`、`ea`、`<a:font script="Hans|Hant|Jpan|Hang">`）へ回る。
2. **テーマのスクリプト言語**：`a:ea` が空の場合、`w:themeFontLang` の `w:eastAsia` に基づいて `<a:font script="...">` を選ぶ（`ja` → `Jpan`、`ko` → `Hang`、`zh-TW`/`zh-HK`/`zh-MO` → `Hant`、`zh` → `Hans`）。`Hans` は中国語のフォールバックに限定される。
3. **フォント名からファイルとバリアントへ**: 日本語・中国語・欧文のエイリアス（`宋体`、`微软雅黑`、`ＭＳ 明朝`、Times、Arial、Calibri など）をまずファイル名のステムに対応させ、遅延構築されたディレクトリ索引でシステムフォントディレクトリを走査します。太字・斜体・太字斜体のファイル（`bd`/`b`/`bold`、`i`/`it`/`italic`、`bi`/`z`/`bolditalic` の命名で、OS/2 および head テーブルのフラグで検証）はベースフォントとともに事前読み込みします。
4. **グリフ範囲と文字体系のフォールバック**: 選択した書体に無い文字は、第 2 フォント、プラットフォームの漢字フォント（Windows では Microsoft YaHei と SimSun）、必要に応じて読み込む文字体系別フォント（ハングル、タイ文字、デーヴァナーガリー、ヘブライ文字、アラビア文字、記号）へ順にフォールバックします。`msmincho.ttc` が無い環境の `MS Mincho` では、MS Gothic を収録判定にのみ使い、収録される漢字は SimSun の明朝輪郭で、MS Gothic の字庫に無い簡体字専用漢字は直接 Microsoft YaHei で描画します。

- 同じ run の漢字とラテン文字・数字は別のフォント面を使い、それぞれのメトリクスが計算に入る。ラテン用フォントだけが指定された run の漢字はプラットフォームの漢字フォントで描かれ、そのメトリクスが行高を決める。
- `autoSpaceDE` と `autoSpaceDN` に従い、漢字とラテン文字・数字の間に左右各 4 分の 1 em のスペースを挿入する（段落で無効化可能）。
- フォントが宣言する `lineGap` は CJK 面の行高に含めない（`base_lh = em_height × 1.298`）。ラテン面は `em_height + line_gap`（Times 系で約 `1.15` em）を使う。
- CFF アウトラインのフォント（Linux の Noto CJK、macOS の PingFang）には `glyf` テーブルがない。サブセット化時に三次曲線を 1/500 em の許容誤差で二次曲線へ変換するため、埋め込みデータは純粋な TrueType のまま拡大時も滑らかになる。
- 実際の太字・斜体・太字斜体の輪郭は自身の幅で進行し、合成フラグは付きません。対応する実バリアントを持たない書体では、太字に PDF の塗りつぶし＋線描画（`2 Tr`、線幅 `size/35` pt）、斜体に 0.21 のテキスト行列シアーを使います。フォント辞書は実際に文字を描画したスロットにだけ出力し、PostScript `BaseFont` 名と決定的な 6 文字のサブセット接頭辞を付与します。

## ページ分割モデル

行高はフォントのメトリクスと `w:spacing` だけで決まり、描画先のグラフィック面には依存しない。

| ルール | 式 |
|---|---|
| 単倍（`auto` 1.0 倍） | フォントごとの `base_lh`：CJK 面は `1.298 × (ascender − descender) / upem`、ラテン面は `(ascender − descender + lineGap) / upem` |
| 倍率指定（`auto` `m` 倍） | `min(snap(f) × m, snap(f × m))`（`f = base_lh × size`）。`docGrid` がなければ `snap` は恒等写像となり `f × m` に等しい |
| 最低値（`atLeast`） | `max(ポイント値, 単倍行高)`（pt）。`docGrid` を上書きする |
| 固定値（`exact`） | `ポイント値`（pt）。`docGrid` を上書きする |

- **行内の最大フォント基準**：行の自然な高さは行内グリフの `size × base_lh` の最大値を取るため、CJK 段落内のラテンのみの行は低くなる。空段落のサイズは段落マーク（`w:pPr/w:rPr`）から取る。
- **`docGrid`（`type="lines"`）**：`snap` は次の整数倍 `linePitch` へ切り上げる。18 pt グリッドで 11 pt SimSun の単倍・1.5 倍・2 倍行送りは 18、27、36 pt に進む。15.55 pt グリッドの 10.5 pt Microsoft YaHei は 3 つの係数すべてで 2 ピッチ（31.1 pt）進む。`linePitch` だけで `w:type` を省いた `docGrid` はスナップしない。
- **ページ分割**: ウィドウオーファン制御は分割位置の前後に最低 2 行ずつ残します。`w:keepLines` は 1 ページに収まる段落をまるごと次ページへ移し、`w:keepNext` は段落の最終行を次ブロックの先頭行に結び付けます。さらに次段落が自身の `keepNext`・ウィドウ規則によって現在ページに 1 行も置けない場合に限り、現在の段落も一緒に移すかを予測します（対になった段落ごとの判定により、`keepNext` を多用する文書が連鎖的に空ページ化するのを防ぎます）。同一ページ上の隣接段落の間隔は `max(prev.after, next.before)` です。 `w:pageBreakBefore` は段落を新しいページの先頭に開始します（既にページ先頭にある場合は追加改ページしません）。1 行目の上には `max(0, w:before - 前段落の w:after)` を残し、表のセル内では無視されます。
- **表のページ分割**: `cantSplit` や `exact` `trHeight` がない行は、セルの上下パディングを差し引いた残り領域内で行単位の境界で分割されます（行が 1 ページに収まらない場合を除き、行全体が次ページへ移ります）。ページ上の行の最初の区分けで、まだ行を残すすべてのセルに最低 1 行ずつ入らない場合は、先頭行の途中で切らずに区分け全体を次ページへ移します。1 行の高さが本文領域全体より大きい場合でも、レイアウトが必ず終了するよう各セルにつき 1 行ずつ進めます。先頭の `tblHeader` 行は各ページで繰り返されます。表スタイル `pPr` の `before`/`after` と行間隔は、`docDefaults` を上書きします（段落または `pStyle` が同じプロパティを宣言している場合を除く）。セルの最後の段落の `after` は行高に加算されます。
- **タブとベースライン**: `w:leader="dot"` はページ原点 `x=0` に固定されたピッチ `round(advance × 20) / 20` pt のグリッド上でドットを並べ、終端が目標位置を超えないドットを配置します。`docGrid` 外の `auto` 行間ではベースラインを行ボックス上端から `ascent + (font_lh − ascent − descent) / 2` の位置に置き、倍数行間の追加部分はベースラインの下にぶら下がります。`docGrid`（`type="lines"`）下では em ボックスを吸着後の行高の中央に配置します。表セル内のベースラインは行ボックス上端から `max((font_lh + ascent − descent) / 2, ascent)` の位置です。

## 既知の差

| 項目 | 状況 |
|---|---|
| 末尾脚注（エンドノート） | 文書末尾（`docEnd`）とセクション末尾（`sectEnd`）の両方に対応します（配置は `settings.xml` の `endnotePr/pos` から、`sectEnd` 時の `numFmt`/`numStart`/`numRestart` は各セクションの `sectPr/endnotePr` から取得）。区切り段落、オーバーフローページの `continuationSeparator` 継続区切り段落、および無関係な既定スタイルではなく末尾脚注段落のスタイル系統に従う `widowControl` を備えます。末尾脚注マーク（`endnoteReference`、`endnoteRef`）の `w:vertAlign` は run と文字スタイルのカスケードから取られ、CJK スロットの上付きマークは半ポイント単位の 50% に縮小されます（DengXian のマークは 5.0/5.5 pt で Word の 5.04/5.52 pt に対応し、`c8_contsep_custom` の相対昇高差は 0.05 pt 以内）。`endnotes.docx` では Word と Ream がともに 1 ページで単語 Dice 100% です。最後の本文行ベースラインからの相対位置は、末尾脚注の先頭行が 0.07 pt、罫線が 0.00 pt ずれています。位置・番号・オーバーフローの対象プローブ 21 件では 21/21 でページ数が Word と一致し、全 58 ページのページ単位の文字多重集合 Dice がすべて 100.00% です。カスタム `continuationSeparator` では、`<w:continuationSeparator/>` 直前の各末尾スペースがフォント本来の空白幅ではなく半 em ずつ罫線開始位置を進めます。8–24 pt のサイズと 4 書体にわたる Word 書き出しプローブ 20 件で、罫線開始位置は Word と 0.07 pt 以内で一致します。尾注の区切り段落（先頭区切りと `continuationSeparator`）は `docGrid` のグリッド吸着の対象外で、`w:snapToGrid="0"` を明示した尾注は継続ページの先頭でも自然な行高を保ちます。Word 書き出しのグリッドプローブ 8 件（行送り 15–21 pt、尾注 10–12 pt、吸着・非吸着の尾注）で、区切り罫線は Word と 0.08 pt 以内、最初の尾注ベースラインは 0.16 pt 以内で一致し、ページ数も 8/8 一致します。 |
| プレースホルダーコンテンツコントロール（`w:sdt`） | プレースホルダー以外の `w:sdt` コントロールは保存された `sdtContent` のランを描画します。`word/glossary/document.xml` が存在する場合、`w:showingPlcHdr` がオン（`w:val` が `0`/`false`/`off`/`no` 以外）で、`w:placeholder/w:docPart` の名前が `w:docParts/w:docPart/docPartPr/w:name` に登録されているリーフコントロールには Word のオープン時プレースホルダー解決が適用されます。`docPart` ごとに最初の適格リーフがシードコンテンツとなって自身の内容を保持し、その後ろにあり、現在のストーリー文字位置が本文内の最後のリーフの元の内容開始位置以下の適格リーフは、シードの `sdtContent` 子ノード（文字書式、スタイル、改行を含み、インライン／ブロックの相違は適合）のディープクローンに置き換わります。入れ子コンテナー `sdt` の外枠はそのまま維持され、内側のリーフがそれぞれの位置で参加します。表内のコントロールと複数段落のブロックコントロールも Word の文字位置モデルに従います。glossary の `docPart` に一致しない `w:showingPlcHdr` コントロールや `word/glossary/document.xml` がない文書では保存された `sdtContent` を描画します。`w:dataBinding` による XML バインド値やその他の `w:sdt` の動作は解決しません。 |
| 表の列幅 | 固コンテンツベースの自動調整（`tblLayout="auto"`）は、セル内容の最小幅・推奨幅に加えて `tcW`（`dxa`/`pct`）、`tblW` と `tblGrid` の比率から列幅を求めます。セル余白が一致する条件では、73 組すべての自動レイアウトプローブで列罫線位置が Word と 1 pt 以内（最大 0.67 pt）、73 組すべてで 3 pt 以内に収まります。結合セル（`dxa` 結合は不足分だけ最後の列を押し上げ、自動結合は対象列を比例拡大）、パーセントと自動幅の混在列、全パーセントの自動表も同じモデルに従い、別途 39 組の結合セルプローブは Word が保存した `gridCol` 幅と 0.1 pt 以内、20 組の `tblInd` プローブは左罫線が Word と 0.3 pt 以内で一致します。 |
| フッターのベースライン | フッターの最終行ボックス下端は `pgMar.footer` に配置されます。Word との基線差（ページ上端から下向きの y 差、Ream 引く Word）は、`zh-header` と `zh-header-logo` が −0.19 pt、`zh-sections` が −0.13～−0.15 pt、`zh-first-even` が −0.09 pt です。 |
| テキスト透かし | VML テキスト透かし（`v:shape` 内の `v:textpath`）を塗りつぶし色と不透明度付きの回転テキストとして描画し、本文領域またはページ中央に配置して、クラシック形式（図形の高さと送り幅）または `fitpath`（字形インク枠）に合わせてサイズを調整します。 |
| ヘッダー/フッター図形 | 段落基準のアンカーはヘッダー/フッターの最上位段落ごとに追跡され、ラインボックスのオフセットと Word の段落配置における上端セマンティクスに対応します。ヘッダー最終段落の後余白は本文の回避距離に含めます。 ヘッダー/フッター パーツ内のフローティング DrawingML 図形（`wp:anchor`）は、画像（時計回りの回転と `a:srcRect` トリミング）、矩形（純色塗りつぶし・輪郭線・不透明度・回転を含む `rect`）、直線コネクタ（`line`）、テキスト ボックス（余白と垂直方向のアンカーを含む段落レイアウト）を描画し、アンカーはオフセットまたは配置（`wp:effectExtent` を含む）によってページ・余白・段・段落の基準ボックスに合わせて解決されます。塗りつぶしと輪郭線の色は `srgbClr`、テーマの `schemeClr`（`tx1`/`bg1`/`tx2`/`bg2` 別名を含む）、`sysClr` を解決し、`tint`、`shade`、`lumMod`/`lumOff`、`satMod`/`satOff`、`alpha` を適用します。その他のプリセット形状や変換の組み合わせの対応は限定的です。旧式 VML の rect/line、oval、roundrect は検証済みの対応範囲に含まれます。 |
| ページを跨ぐ縦結合セル | ページ下端を超える縦結合セルの行は次ページの最初の継続行に続きます。ページをまたぐ垂直配置とバンド間隔は、跨ページの単一結合枠ではなく行スライスごとに解決されます。 |

数値番号のサンプル名（`bug65649`、`55966`）は外部コーパス一覧 [samples/corpus.txt](../../samples/corpus.txt) 内のファイル名（Apache POI `test-data/document`）を、`zh-*` の名前は [samples/README.md](../../samples/README.md) に一覧された手作りフィクスチャを指します。

## コントリビュート

ビルド構成、サンプル再生成の手順、コーディング規約（コメントと CLI 出力は英語、`unsafe` 禁止）と CI の検査項目は [CONTRIBUTING.md](../../CONTRIBUTING.md) を参照してください。

脆弱性の報告は [SECURITY.md](../../SECURITY.md)、コミュニティの行動規範は [CODE_OF_CONDUCT.md](../../CODE_OF_CONDUCT.md)、リリース済み・未リリースの変更は [CHANGELOG.md](../../CHANGELOG.md) に記載しています。

各手作り `.docx` サンプルが個別に検証する動作の一覧は [samples/README.md](../../samples/README.md) にあります。

## ライセンス

MIT または Apache-2.0 のデュアルライセンス（いずれか選択可能）。全文は次のファイルにある： [LICENSE-MIT](../../LICENSE-MIT) · [LICENSE-APACHE](../../LICENSE-APACHE)<br>
Copyright (c) 2026 Tan Lei

## Star history

<div align="center">

[![Star history](https://api.star-history.com/svg?repos=tanlei888/ream&type=Date)](https://github.com/tanlei888/ream/stargazers)

</div>
