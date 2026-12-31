<div align="center">

<img src="../assets/logo.svg" width="112" alt="Ream logo">

# Ream

**在單一原生執行檔內完成確定性的 `.docx` → `.pdf` 轉換。**

純 Rust 排版引擎、TrueType/CFF 子集化器與 PDF 1.7 寫出器，不依賴 Office、LibreOffice 或瀏覽器執行環境。

[![CI](https://github.com/tanlei888/ream/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/tanlei888/ream/actions/workflows/ci.yml) [![Platform](https://img.shields.io/badge/platform-Windows%20%7C%20Linux%20%7C%20macOS-lightgrey)](#快速開始) [![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue)](../../LICENSE-MIT) [![Rust](https://img.shields.io/badge/rust-stable%20%C2%B7%20edition%202021-orange?logo=rust)](https://www.rust-lang.org/) [![Unsafe code](https://img.shields.io/badge/unsafe-forbidden-success)](../../Cargo.toml)

[English](../../README.md) | [简体中文](README.zh-CN.md) | **繁體中文** | [日本語](README.ja.md) | [한국어](README.ko.md)<br>
[Español](README.es.md) | [Français](README.fr.md) | [Deutsch](README.de.md) | [Русский](README.ru.md) | [Português (BR)](README.pt-BR.md)

[功能範圍](#功能範圍) · [架構](#架構) · [快速開始](#快速開始) · [實測數據](#實測數據) · [分頁模型](#分頁模型) · [已知差異](#已知差異)

</div>

---

Ream 以單一精簡原生二進位檔將 `.docx` 轉換為 PDF 1.7。容器解析、樣式層疊、字型解析、排版、子集化與 PDF 寫出皆位於 `ream-core`，僅連結 **4 個直接依賴**（`zip` 僅啟用 `deflate`、`quick-xml`、`ttf-parser`、`miniz_oxide`；正常依賴樹共 16 個外部 crate）。全工作區 `unsafe_code = "forbid"`，搭配 `BTreeSet`/`BTreeMap` 有序迭代，相同輸入與相同字型檔重複轉換會產生逐位元組相同的 PDF。 各平台的最新實測大小請參閱[英文版 README](../../README.md#benchmarks)。

Ream 在寫出 PDF 前會確認實際使用的字型面是否允許嵌入。若不允許輪廓嵌入、子集化，或無法確認授權資訊，將回報錯誤，而不會悄悄替換字型。請參閱[字型嵌入權限與舊式字型的限制](../font-embedding.md)。

![Word vs Ream on page 1 of zh-10p](../assets/preview-word-vs-ream.png)

左：Word `ExportAsFixedFormat` 匯出的參照 PDF。右：不傳 `--font`、使用預設字型解析的 Ream 發布執行檔。兩頁的非空白字元完全一致，`zh-10p` 全部 14 頁頁數一致。

## 功能範圍

下方詳細說明包含早期開發階段的驗證結果；完整的最新驗證範圍請參閱[英文版 README](../../README.md#capabilities)與[變更紀錄](../../CHANGELOG.md)。

| 範圍 | 支援內容 |
|---|---|
| 文件結構 | 多節文件，每節獨立的頁面尺寸、頁邊界與方向（`sectPr`）；`docDefaults` 以及沿 `basedOn` 繼承的段落、字元與表格樣式。 `keepNext` 鏈在未開始鏈首於目前頁排不下整鏈時整體移至次頁，並保持與末列帶 `keepNext` 表格的鏈連接。 段落內部的強制分頁符號（`w:br` 分頁類型）會精確在分頁符號位置拆分文字，`w:contextualSpacing` 同樣適用於使用預設樣式的段落之間。 `w:type` 支援 `nextPage`、`continuous`、`oddPage` 與 `evenPage` 分節起始方式：`oddPage`/`evenPage` 一律另起新頁，當下一頁頁碼奇偶不符時插入一張完全空白、無頁首頁尾的過渡頁（頁面幾何採用新節尺寸）；`evenAndOddHeaders` 按印刷頁碼奇偶選擇頁首頁尾槽位；首節從 `evenPage` 起排時印刷頁碼平移為 2 而不增加 PDF 頁；末尾非連續分節符後的最後一節若為空節（無正文區塊），仍輸出該節帶頁首頁尾的自身頁面。36 組不涉及頁碼重啟的 Word 匯出奇偶分節、奇偶頁首、首節平移、空節鏈與末尾空節探針中，36/36 頁數與頁面尺寸和 Word 一致，95/95 頁逐頁非空白字元 Dice 均為 100.00%。 對於 `w:pgNumType`，`w:start` 會重啟 `PAGE` 印刷頁碼（含 `start="0"` 輸出 `0`），並向上微調以符合 `oddPage`/`evenPage` 奇偶要求而不插入實體過渡空白頁；`w:fmt` 支援 `decimal`、`lowerRoman`、`upperRoman`、`lowerLetter`（如 `z`、`aa`、`bb`）、`upperLetter` 與 `decimalZero`，後續節省略 `fmt` 時回落為 `decimal`。共享當前頁的 `continuous` 分節忽略 `pgNumType`。頁首頁尾中 `NUMPAGES` 為十進位實體總頁數，`SECTIONPAGES` 為本節十進位實體頁數；`titlePg` 在每一節自身的起始頁啟用首頁槽位（與前一節共享頁面的 `continuous` 分節沿用前一節頁首頁尾）；`PAGEREF` 預設按目標頁頁碼格式輸出，並支援 `\* arabic`/`roman`/`ROMAN`/`alphabetic`/`ALPHABETIC` 覆寫。經 Word `ExportAsFixedFormat` 真值驗證：4 組 `pgNumType start` 奇偶重啟探針（10/10 頁）與 26 組 `pgNumType`/`titlePg`/`SECTIONPAGES`/`PAGEREF` 專項探針（76/76 頁）頁數全部與 Word 一致且逐頁非空白字元 Dice 均為 100.00%，8 組末尾空節探針（16/16 頁）同樣全部達到 100.00%。 |
| 字元樣式 | 字級、`w:color`（`auto` 截斷樣式顏色繼承）、粗體、斜體、`w:caps`、底線與刪除線，涵蓋拉丁、CJK 與多文字 run。顏色套用至字形填滿、合成粗體描邊與裝飾線；有真粗/斜體字型檔時優先使用，缺少時回退 PDF 描邊與斜切。`w:vertAlign` 上下標按實際繪製的字面孔槽縮放：Latin 槽位取 65% 半磅取整、上標升幅為 `base - size`；CJK 槽位（含 `'中'` 字形覆蓋的等線、宋體等字體）取整數字號一半的半磅字號（下限 2 pt），上標升幅等於縮放後字號、下標降幅為 `(round(base / 8) × 0.5).max(0.5)`，純 `vertAlign` 不撐大行盒。`w:position`（半磅單位，正值上移）按 `val/2` pt 平移基線且字號不變（與 `vertAlign` 升幅疊加，支援直接 `rPr`、段落標記 `rPr`、字元樣式與 `0` 覆蓋）。正文與表格儲存格中含位移 run 的行統一按普通字形半行距盒與位移字形平移盒的包絡建行高：非網格 `auto` 增加 `(up + down - font_lh).max(0)`，`atLeast` 取 `max(spaced_min, up + down)`，`multiple` 在倍乘行高上只加一次包絡增量，吸格線行將 `up + down` 向上取整到格線行距整數倍，分頁容納判定使用文字實際佔據底部。`lineRule="exact"` 保持固定行盒高 `H`、不吸 `docGrid` 格線（與 `w:snapToGrid` 無關），正文、頁首、頁尾與表格儲存格的普通基線均位於行盒頂下方 `0.8 × H` 處，位移字形在此基礎上按 `rise` 平移。 |
| 文字排印與文字系統 | 按字元分槽選擇中西文字型、`rFonts` 與 `theme1.xml` `fontScheme`（含 `themeFontLang` 腳本字型）、東亞避頭點禁則、`autoSpaceDE`/`autoSpaceDN` 的 1/4 em 中西文間距。 字偶距調整（kerning）在設定 `<w:kern w:val="..."/>` 且 run 半磅字級不小於 `w:val` 時啟用水平 TrueType `kern` format 0 子表（未設定 `w:kern` 或 `w:val` 為 0 時不啟用）。 正文兩端對齊列在相對列寬超出不超過 2.0% 的區間內將詞間空格壓縮至自然寬度的 75% 以上（表格儲存格維持 1.8% 相對區間）。 |
| 表格 | 表格樣式 `pPr` 間距級聯、依 `tblLook` 選取的 `tblStylePr` 條件字元格式與儲存格底紋（`wholeTable`、列/欄條帶、首尾列與首尾欄、四角儲存格），以及 `gridSpan`、`vMerge`、含 `nil` 的逐邊 `tcBorders`、`tcMar`/`tblCellMar`、`trHeight`（`atLeast`/`exact`）、`cantSplit` 與 `tblHeader` 跨頁重複標題列。表格 `tblInd` 定位依 `settings.xml` 的 `compatibilityMode` 區分基準（15 及以後相對外框，14 及更早相對首格文字），並支援 `w:tblPr/w:jc` 水平對齊（`left`、`center`、`right`）。 欄寬遵循 `w:tblLayout`：`fixed` 採用 `tcW` 與 `tblGrid` 幾何，`auto` 綜合儲存格內容最小寬與首選寬、`tcW`、`tblW`、`tblGrid` 及跨欄儲存格平衡分配。 儲存格文字按格寬扣除 `max(左內邊距, 左半框線寬)`、`max(右內邊距, 右半框線寬)` 及段落左右縮排後的內寬折行，兩端對齊的儲存格列空格壓縮下限為自然寬度的 75%。 |
| 清單與編號 | `word/numbering.xml` 的 `abstractNum`/`num` 層級、`lvlOverride` 合併、`w:numPr` 標籤範本、縮排與 `suff` 分隔符；支援 `decimal`、`decimalZero`、大小寫 `Letter`、大小寫 `Roman` 與 `ordinal` 格式。 |
| 間距與分頁 | `w:spacing` `auto`/`atLeast`/`exact`、`docGrid`（`type="lines"`）格線對齊與段落級 `w:snapToGrid` 開關、寡行控制、`w:keepNext` 與 `w:keepLines` 分頁、同頁相鄰段落 `max(after, before)`、左/中/右/左右對齊、定位點與導前字元。 缺省的 `w:after` 與 `w:line` 在存在 `pPrDefault` 時按其種子預設（段後 0 pt、單倍行距）播種，缺省 `pPrDefault` 時按內建 8 pt 段後與 `line="278"` 自動行距播種；未定義或非段落類型的 `w:pStyle` 回退到預設段落樣式。級聯後仍缺 `w:sz` 或 `w:rFonts` 時，預設值取決於 `w:rPrDefault`：存在 `w:rPrDefault` 時預設字號 10 pt、西文字型 Times New Roman；不存在時預設字號 11 pt、西文字型取佈景主題次要西文字型（無主題時為等線），東亞文字回退到佈景主題東亞字型對應或等線。 兩端對齊列出現輕微整詞超寬時按比例小幅度壓縮空格而非提前折列，跨頁表格列切片在儲存格段落內套用孤行/寡行控制。 |
| 頁首頁尾與欄位 | 預設、首頁、奇偶頁頁首頁尾（`titlePg`、`evenAndOddHeaders`），正文或表格儲存格內引用的註腳排在參照頁底部，尾註區（`endnotes.xml`）支援文件末或節末位置（`docEnd`/`sectEnd`）、節級 `endnotePr` 的 `numFmt`/`numStart`/`numRestart` 以及跨頁續排分隔段，以及 `PAGE`、`NUMPAGES`、`PAGEREF` 欄位。腳註與尾註標號（`footnoteReference`、`footnoteRef`、`endnoteReference`、`endnoteRef`）的 `w:vertAlign` 取自 run 與字元樣式級聯而非強制上標，未透過 `rStyle`（如 `FootnoteReference`/`EndnoteReference`）或直接 `vertAlign` 宣告上標的標號按 run 自身字號排在註文同一基線上。 相鄰註腳之間按前一則註腳末段的 `after` 與後一則註腳首段的 `before` 取 `max(after, before)` 分隔，且末則註腳的段後 `after` 計入底對齊註腳區塊高度。 當 `endnotes.xml` 缺少分隔段時，合成的預設分隔段行盒按級聯預設字號（`defaults.size_hp`：有 `rPrDefault` 時 10 pt、無 `rPrDefault` 時 11 pt）定高，而非正文預設段落字號。 頁首頁尾 `PAGE` 遵循 `pgNumType` 重啟與格式，`NUMPAGES` 為十進位實體總頁數，`SECTIONPAGES` 為本節十進位頁數，`titlePg` 在每節起始頁生效，`PAGEREF` 支援 `\* arabic`/`roman`/`ROMAN`/`alphabetic`/`ALPHABETIC` 格式開關。 頁首頁尾中的 VML 文字浮水印（`v:shape` 與 `v:textpath`，含經典字寬擬合與 `fitpath` 墨跡擬合）在對應選取頁面上繪製為置中於版心或頁面、帶填色與透明度的旋轉文字。 頁首頁尾中的浮動 DrawingML 圖案（`wp:anchor`）可繪製圖片、帶填色與外框線的矩形、直線連接符號以及含段落排版與垂直錨定的文字方塊，並依頁面、頁邊距、欄或段落基準框定位。 浮動圖案記錄所屬頁首/頁尾頂層段落，多段頁首頁尾依對應段落行框定位；頁首末段的段後距也計入正文避讓。 新增 ellipse 與 roundRect 預設幾何的三次貝茲路徑繪製（roundRect 預設圓角半徑為短邊的 1/6）；同時讀取舊式 VML rect/line、oval 與 roundrect，DrawingML 選擇分支優先於 VML 回退。 |
| 影像與向量媒體 | JPEG 直接嵌入；支援灰階、Alpha、不同位元深度及交錯 PNG。GIF 取第一個影格；支援的靜態 SVG 路徑、限定範圍的 EMF 與 placeable WMF 以原生 PDF Form XObject 輸出。GDI 路徑、裁剪及虛線限定於已驗證的子集。 |
| 原生圖案與圖表 | 支援的圖表種類、WPS 圖案、文字方塊、連接線、行內物件及相對於頁面的四周型／上下型文字環繞；支援的物件保留原生向量及可擷取的文字。 |
| 節內分欄 | 等寬與不等寬、明確的分欄／分頁符號、支援範圍內的連續分節欄高平衡，以及等寬分欄的註腳與續排。 |
| OMML 數學公式 | 分數、上下標、根式、矩陣、n 元運算子、常見重音符號、函數、極限及前置上下標；在字型提供相關資料時採用真正的 OpenType MATH 變體及組合字形。 |
| PDF 輸出 | PDF 1.7，FlateDecode 壓縮內容流，每個實際繪製的字型面產生獨立 Type0 CID 子集（`glyf` 輪廓，CFF 轉 TrueType 二次曲線），寫入 PostScript `BaseFont` 名稱與 6 字母子集前綴，附 URI 與錨點連結註釋。 |

**已知限制：** 不執行 VBA 巨集，亦不支援加密文件套件。修訂追蹤的呈現、任意圖表／DrawingML／GDI 功能、複雜的文字環繞／分節／表格組合、部分 OMML 結構及多種文字系統的雙向處理與情境字形塑形尚不完整。`--strict` 遇到已知缺漏或不支援的版面配置時傳回非零結束代碼，並保留部分 PDF；結束代碼為零不代表完全還原 Word 版面。詳見[變更紀錄](../../CHANGELOG.md)。

已驗證的功能子集、已知限制及 `--strict` 的意義，請參閱 [DOCX 相容性說明（英文）](../compatibility.md)。

`w:hyperlink` 會在文字矩形上產生 URI 連結註釋；錨點連結（`w:anchor` 與目錄書籤）連結到書籤所在頁面。

## 架構

轉換沿 `ream-core/src` 內一條直線流水線推進，字型載入由 `lib.rs` 統一編排，排版過程不呼叫任何作業系統圖形介面。

![Ream conversion pipeline](../assets/architecture.svg)

| 模組 | 職責 |
|---|---|
| `container.rs` · `xml.rs` | 透過 `zip`（僅 deflate 功能）讀取 ZIP 條目，基於 `quick-xml` 的 XML 走訪輔助函式。 |
| `doc.rs` | 將內文、表格、頁首頁尾與註腳 XML 解析為 run、段落、列與節結構。 |
| `styles.rs` · `theme.rs` | 樣式級聯（`basedOn` 繼承鏈、`docDefaults`、`tblStyle` 的 `pPr`/`rPr` 與 `tblStylePr` 條件層）及依文字類別解析 `theme1.xml` 字型方案。 |
| `model.rs` | 解析器、排版引擎與 PDF 寫出器共享的記憶體文件結構。 |
| `numbering.rs` | 解析 `word/numbering.xml` 清單編號：層級查找、`lvlOverride` 合併、計數器狀態、標籤範本、數字格式與段落縮排。 |
| `font.rs` | 別名表、行程級共享字型位元組快取與備忘 stem 索引、`rFonts` 回退、`themeFontLang` 腳本查詢，以及各字型面的度量（`em_height`、`ascent`、`descender`、`line_gap`）。 |
| `layout.rs` | 斷行、避頭點禁則、網格吸附、行距與左右對齊、分頁、表格、註腳、定位點、前導符與基線定位。 |
| `subset.rs` | TrueType `glyf` 子集化與誤差 1/500 em 的 CFF 三次曲線轉二次曲線，輸出純 TrueType 輪廓。 |
| `image.rs` · `pdf.rs` | 點陣影像解碼、限定範圍的原生向量媒體、PDF 1.7 資源與內容串流、Type0 CID 字型嵌入與連結註釋。 |
| `chart.rs` · `math.rs` · `layout/math.rs` | 原生圖表模型、OMML 解析及運用字型度量、變體與組合字形的公式排版。 |

### 設計不變量

- **按需兩遍排版**：先跑一遍排版收集書籤頁碼，僅在存在 `PAGEREF` 參照時才執行第二遍排版。
- **確定性迭代順序**：字型名稱、字元集與已用字形 ID 均經 `BTreeSet`/`BTreeMap` 排序；18/18 手工樣本連續兩次轉換的 PDF SHA-256 完全一致。
- **精簡可稽核的依賴面**：4 個直接依賴；`zip` 關閉 `default-features` 且僅啟用 `deflate`；全工作區禁止 `unsafe_code`。

## 快速開始

### 建置

CI 與發行建置固定 Rust **1.100.1**（edition 2021）。在儲存庫根目錄執行：

```sh
cargo build --release --locked
# target/release/ream (.exe on Windows)
```

發行設定啟用 `opt-level="z"`、LTO、`codegen-units=1`、`strip` 與 `panic="abort"`。若 Windows GNU/lld 本機建置遇到非 ASCII 路徑連結失敗，可在不入庫的 `.cargo/config.toml` 中設定 ASCII 路徑的 `target-dir`；這不是 MSVC 的普遍限制。

與 workspace 版本相符的 `v*` 標籤須通過四平台原生建置與檢查才發行封存檔；手動工作流程只建置不發行。Linux x64 musl、Windows x64 MSVC 與 macOS ARM64/Intel 的要求與字型設定見[英文快速開始](../../README.md#quick-start)與[平台驗證](../release-readiness.md)。

### 命令列

```sh
ream convert input.docx output.pdf
ream convert a.docx b.docx c.docx --out-dir out --jobs 4
ream convert docs/ --out-dir out
ream parse input.docx
ream --help
ream --version
```

| 選項 | 說明 |
|---|---|
| `--font <path>` | 基礎字型檔案（`.ttf`、`.ttc`、`.otf`）。優先順序：`--font` > 環境變數 `REAM_FONT` > 平台候選清單。 |
| `--size <pt>` | 文件未宣告字級時的預設字級，預設為 `10.5` pt。 |
| `--default-tab <pt>` | 文件未指定預設定位點間距時的備援值（預設 36 pt；使用 420 twip 的 Word 環境可指定 `21`）。文件明確設定優先。 |
| `--single` | 強制所有字元使用同一字型，用於與 Word 做字形級對照。 |
| `--strict` | 遇到已知缺漏或不支援的文字排版時傳回非零結束代碼，並保留部分 PDF 以便檢視。 |
| `--out-dir <dir>` | 批次轉換的輸出目錄。傳入多個輸入檔或資料夾時必需；資料夾展開為其直接子層的 `.docx` 檔（不遞迴，依路徑排序）。相同主檔名輸出為 `name-2.pdf`、`name-3.pdf` 以避免覆寫。 |
| `--jobs <n>` | 批次模式的工作執行緒數（`n >= 1`），預設取可用 CPU 平行度與任務數的較小值。單檔 `convert <input> <output>` 維持單執行緒執行。 |

平台候選字型檔依以下順序檢查：Windows 為 DengXian / Microsoft YaHei / SimSun / SimHei，macOS 為 PingFang / Hiragino Sans GB / Arial Unicode，Linux 為 Noto Sans CJK / WenQuanYi Micro Hei / WenQuanYi Zen Hei。`parse` 只輸出結構統計（段落、表格、run、字元、字型名稱、字級、顏色），不寫出 PDF。

批次模式在同一行程內跨檔案共用已載入的字型位元組與 stem 查詢結果。結果列一律依輸入順序輸出，與完成先後無關。單一檔案失敗不會中斷其餘任務，該列輸出 `ERR`，已產生的 PDF 保留。結束代碼：`0` 全部成功、`1` 至少一個輸入失敗、`2` 參數錯誤或找不到 `.docx` 檔。 啟用 `--strict` 時，已知的部分轉換也視為失敗（結束代碼 `1`）；未指定此選項時，部分轉換可能傳回 `0`。不允許的字型嵌入一律在寫入前回報錯誤。

舊版單次執行的輸出範例 （每個指令列印一行含產物計數與各階段毫秒耗時的統計；下方為方便閱讀折行，逐次耗時會波動，中位數見實測數據一節）：

```text
$ ream convert samples/manual/zh-10p.docx out.pdf
pages=14 lines=392 glyphs=12572 tables=0 skippedTables=0 images=0 skippedImages=0 fonts=10
  font=91444 bytes pdf=92223 bytes  load=171.5ms(scan=9.2,read=105.4) parse=9.5ms layout=10.3ms
  subset=4.2ms write=23.3ms total=219.6ms
```

### 作為 Rust 函式庫呼叫

`ream-core` 直接公開 `convert` 與 `parse_file`。`font_path` 傳入任意有效的 `.ttf`、`.ttc` 或 `.otf` 路徑即可；其餘字型依文件宣告與系統字型目錄解析。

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

`ream_core::convert` 的文件、字型槽位與排版狀態皆為單次呼叫內的區域狀態，不使用 `unsafe` 程式碼。多個執行緒可並行呼叫此函式，相同輸入與字型條件下產生的 PDF 與序列執行逐位元組一致：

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

字型檔位元組（`Arc<[u8]>`，僅常駐不超過 256 MiB 的檔案）、stem 對路徑的查詢結果（含未命中）以及字型目錄索引在行程內快取一次並跨呼叫共用；並行首次未命中同一檔案時也只進行一次磁碟讀取。快取以行程執行期間字型檔與目錄不被修改為前提，安裝或替換字型後需重新啟動行程。

## 實測數據

**較早開發版本在 Windows 上的歷史實測數據。** 下列數據不是目前版本的最新結果，也不是跨平台比較。最新的回歸比較與測量限制請參閱[英文版 README](../../README.md#benchmarks)。

### 二進位檔、記憶體與產物大小

| 指標 | 實測值 | 測量口徑 |
|---|---|---|
| 精簡後的發布二進位檔 | [最新實測值](../../README.md#benchmarks) | 因平台與建置版本而異 |
| 直接 / 外部常規依賴 crate 數 | 4 / 16 | `cargo tree -p ream-core --edges normal`（不含 `ream-core` 本身） |
| 峰值常駐記憶體（`zh-10p`） | 143.5 MB | `zh-10p` 在 4 次預熱與 10 次實測間的最大 `PeakWorkingSetSize`（預設字型，含預先載入的粗斜體變體字型面） |
| 程序牆鐘耗時（18 份手工樣本） | 180.8–285.8 ms | 各樣本在 4 次預熱後 10 次執行的行程牆鐘時間中位數（含行程建立與結束） |
| 產物 `pdf` / 原始 `docx` 位元組比（中位數 / 整體） | 0.47 / 0.63 | 115 份有效語料的 `pdf/docx` 位元組比（中位數與總比值）；單檔最大比值 4.80 |
| 行程內並行處理量（12 執行緒） | 76.9 docs/s | 136 任務集合（34 份文件 × 4），Ryzen 5 5500U 12 執行緒峰值私有記憶體 513 MB，輸出 PDF 與 1 執行緒逐位元組一致 |

### 分階段耗時

| 樣本 | 頁數 / 字形數 | 字型載入(讀檔) ms | 解析 ms | 排版 ms | 子集化 ms | 寫出 ms | 總計 ms |
|---|---|---|---|---|---|---|---|
| `zh-10p` | 14 / 12,572 | 174.0 (109.9) | 9.4 | 9.45 | 2.95 | 21.9 | **219.9** |
| `zh-toc` | 7 / 5,600 | 154.5 (20.1) | 3.1 | 3.55 | 0.7 | 5.2 | **167.2** |
| `zh-sections` | 5 / 2,349 | 176.3 (108.5) | 9.7 | 1 | 0.5 | 2.8 | **194.2** |
| `zh-table` | 2 / 1,067 | 174.2 (108.5) | 9.1 | 1.1 | 0.8 | 3.8 | **189.2** |
| `zh-sample` | 1 / 898 | 157.8 (16.8) | 0.5 | 0.6 | 3.15 | 9.6 | **172.3** |

Windows 下預設字型解析（不帶 `--font`）於 4 次預熱後 10 次實測的中位數。字型載入占主要耗時：`load` 包含字型索引與字型面檔案讀取，括號內為純磁碟讀取時間。14 頁的 `zh-10p` 純排版（layout）耗時為 9.45 ms。`total` 為引擎內部總耗時，還包含未單列的字型涵蓋掃描與字元字槽解析時間。

### 批次與並行實測

工作負載為 34 份文件各重複 4 次共 136 次轉換（19 份中文排版樣本與 15 份語料文件，含一份 177 頁長文件），環境為 Windows x86_64、AMD Ryzen 5 5500U（6 實體核、12 邏輯執行緒、16 GB 記憶體）。行程內函式庫呼叫透過執行緒池並行呼叫 `ream_core::convert`（基礎字型 `Deng.ttf`，開啟完整字型回退）。CLI 批次在 136 個不同檔名的 `.docx` 檔案上執行 `ream convert <dir> --out-dir <dir> --jobs N`，每檔獨立啟動行程，使用預設字型解析（不指定 `--font`）。表中數值為 1 輪暖機後第 2–4 輪的中位數，加速比按牆鐘耗時相對 1 執行緒 / `--jobs 1` 計算：

行程內函式庫呼叫（`ream_core::convert`）：

| 執行緒數 | 牆鐘耗時 | 處理量（檔/秒） | 峰值私有記憶體 | 加速比 |
|---|---|---|---|---|
| 1 | 4.78 s | 28.4 | 295 MB | 1.00× |
| 2 | 3.49 s | 38.9 | 365 MB | 1.37× |
| 4 | 2.98 s | 45.6 | 487 MB | 1.60× |
| 8 | 1.82 s | 74.6 | 514 MB | 2.63× |
| 12 | 1.77 s | 76.9 | 513 MB | 2.70× |

CLI 資料夾批次（`ream convert <dir> --out-dir <dir>`）：

| `--jobs` | 牆鐘耗時 | 處理量（檔/秒） | 峰值私有記憶體 | 加速比 |
|---|---|---|---|---|
| 1 | 4.86 s | 28.0 | 295 MB | 1.00× |
| 2 | 3.00 s | 45.3 | 361 MB | 1.62× |
| 4 | 2.13 s | 64.0 | 482 MB | 2.28× |
| 8 | 1.91 s | 71.3 | 513 MB | 2.54× |
| 12 | 1.89 s | 71.9 | 513 MB | 2.57× |

以上所有執行緒檔輸出的 PDF 均逐位元組一致（位元組差異為 0）。1 執行緒下單一任務的平均引擎耗時為：字型 2.7 ms、解析 11.9 ms、排版 7.2 ms、子集化 1.0 ms、PDF 寫出 10.6 ms（合計 33.4 ms）。字型位元組在同一行程內每個檔案只讀取一次，因此 12 執行緒的峰值私有記憶體僅為 1 執行緒的 1.74 倍。在 6 個實體核上，執行緒數超過 4–8 後處理量趨於平穩：XML 解析、排版堆配置與共用 L3 快取競爭增加，且單一文件內的分頁為循序執行；單一 `.docx` 檔案轉換本身不做內部並行。每個新啟動的 CLI 行程在快取填滿前都要做一次初始字型讀取，因此將大量檔案交由同一個行程批次處理比每個檔案單獨啟動一個行程更快。

### Word 一致性與語料穩健性

| 測試集 | 結果 |
|---|---|
| 手工回歸集（18 份附 Word 參照 PDF 的樣本） | 18/18 頁數與 Word 一致；逐頁非空白字元重合率均值 **100.00%**（18/18 份樣本每一頁皆達 100.00%） |
| 公開語料集（128 份 Apache POI / ClusterFuzz 檔案） | **115** 份轉出有效 PDF（`pdf-fail=0`，0 次 panic）；**13** 個 ClusterFuzz 畸形封存檔在 ZIP EOCD/CDFH 解析階段被拒絕；單檔平均引擎耗時 **156.1 ms** |
| 附 Word 參照 PDF 的語料子集（15 份） | **15/15** 頁數與 Word 一致；文件平均非空白字元重合率 **100.00%**（15/15 份文件每一頁 Dice 均為 100.00%，含 `55966` 的 `w:showingPlcHdr` 預留位置內容控制項採用種子控制項內容） |
| `bug65649` (15 個 `sectPr`、21 張表) | **177/177** 頁；全部 6 個分節標題（`ЛОКАЛЬНАЯ СМЕТА № 1–6`）均落在 Word 的精確起始頁（22、35、53、70、78、88）；平均逐頁字元重合率 **100.00%**（177/177 頁達 100.00%）；全部 6 條註腳（含 1 條表格內註腳）均落在 Word 對應頁 |
| 輸出確定性（PDF 的 SHA-256） | 預設字型下連續兩次產生的 SHA-256 逐位元組一致：**18/18** |

![Detail crops](../assets/detail-crops.png)

### 重現方式

```sh
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test --release --all
cargo build --release
target/release/ream convert samples/manual/zh-10p.docx out.pdf
```

先執行 `cargo build --release`，再執行 `target/release/ream`（Windows 為 `target/release/ream.exe`）。字元重合率是以 Sørensen–Dice 係數比較 Ream PDF 某頁非空白字元多重集與 `samples/word-ref/manual/` 內對應 Word 參照 PDF 頁面的非空白字元多重集。頁數一致性要求 18 份帶參照的手寫樣本頁數全部相等（`zh-scripts.docx` 無參照 PDF，因該早期版本未涵蓋阿拉伯文與印度文字系統的複雜字形塑形）。耗時數據為發行二進位檔預熱 4 次後實測 10 次的中位數。不入庫的公開語料檔名清單見 `samples/corpus.txt`（來自 `apache/poi` 儲存庫 `test-data/document`，`trunk` 分支，可下載至 `samples/corpus/`）；`samples/word-ref/corpus/` 內 15 份本機 Word 參照 PDF 為選用目錄。各樣本驗證的行為見 `samples/README.md`。

## 字型

字型按字元逐一解析，而不是整份文件或整個 run 共用一個字型。

1. **文件宣告**：run 上的 `w:rFonts`，沿 `rStyle`/`pStyle` 鏈與 `docDefaults` 繼承，再回退到 `theme1.xml` `fontScheme`（`latin`、`ea` 與 `<a:font script="Hans|Hant|Jpan|Hang">`）。
2. **佈景腳本語言**：當 `a:ea` 為空時，依 `w:themeFontLang` 的 `w:eastAsia` 選取 `<a:font script="...">`（`ja` → `Jpan`，`ko` → `Hang`，`zh-TW`/`zh-HK`/`zh-MO` → `Hant`，`zh` → `Hans`）；僅中文回退使用 `Hans`。
3. **字型名稱對應檔案與變體**：中文與西文別名（`宋體`、`微軟正黑體`、`ＭＳ 明朝`、Times、Arial、Calibri 等）先對應到檔名主幹，再由惰性建立目錄索引掃描系統字型目錄。粗體、斜體、粗斜體檔案（`bd`/`b`/`bold`、`i`/`it`/`italic`、`bi`/`z`/`bolditalic` 命名，並以 OS/2 與 head 表旗標驗證）隨主字型一併預先載入。
4. **字形涵蓋與文字回退**：所選字型面缺少的字元依序回退到次要字型、平台漢字字型（Windows 為微軟正黑體與宋體），再回退到依需求載入的文字專用字型（諺文、泰文、梵文天城體、希伯來文、阿拉伯文、符號）。系統未安裝 `msmincho.ttc` 時，`MS Mincho` 僅以 MS Gothic 作涵蓋判定：涵蓋內的漢字以宋體襯線輪廓繪製，超出 MS Gothic 字庫範圍的簡體專屬漢字直接採用微軟正黑體（Microsoft YaHei）。

- 同一 run 內的漢字與拉丁字母/數字可使用不同字型面並各自計入度量；只宣告西文字型的漢字 run 使用平台漢字字型繪製，並以該字型度量決定行高。
- 漢字與拉丁字母/數字相鄰時依 `autoSpaceDE` 與 `autoSpaceDN` 兩側各插入四分之一全形間距，段落可關閉此行為。
- CJK 字型面的單倍行高不計 `lineGap`（`base_lh = em_height × 1.298`）；西文字型面使用 `em_height + line_gap`（Times 約為 `1.15` em）。
- CFF 輪廓字型（Linux 的 Noto CJK、macOS 的 PingFang）沒有 `glyf` 表；子集化時將三次曲線按 1/500 em 誤差轉為二次曲線，嵌入結果維持純 TrueType，高倍放大依然平滑。
- 真粗體、真斜體與粗斜體輪廓依自身字寬前進，且不帶合成旗標。缺少對應真變體的字型面回退為 PDF 填充加描邊（`2 Tr`，線寬 `size/35` pt）模擬粗體、0.21 文字矩陣斜切模擬斜體。只為實際繪製過字元的槽位產生字型字典，並寫入 PostScript `BaseFont` 名稱與確定性 6 字母子集前綴。

## 分頁模型

行高只由字型度量與 `w:spacing` 決定，不依賴任何圖形輸出表面。

| 規則 | 公式 |
|---|---|
| 單倍（`auto` 1.0 倍） | 各字型的 `base_lh`：CJK 面 `1.298 × (ascender − descender) / upem`，西文面 `(ascender − descender + lineGap) / upem` |
| 多倍（`auto` `m` 倍） | `min(snap(f) × m, snap(f × m))`，其中 `f = base_lh × size`（無 `docGrid` 時 `snap` 為恆等，結果即 `f × m`） |
| 最小值（`atLeast`） | `max(點數, 單倍行高)`（單位 pt），覆蓋 `docGrid` |
| 固定值（`exact`） | `點數`（單位 pt），覆蓋 `docGrid` |

- **每行取最高字型**：一行自然高度取行內所有字形 `size × base_lh` 的最大值，因此中文段落中的純西文行會較矮。空段落字級取自段落標記（`w:pPr/w:rPr`）。
- **`docGrid`（`type="lines"`）**：`snap` 向上吸附至整數倍 `linePitch`。18 pt 網格下 11 pt 宋體的單倍、1.5 倍、雙倍行距分別前進 18、27、36 pt；15.55 pt 網格下 10.5 pt 微軟雅黑在這三檔下皆占 2 個網格（31.1 pt）。只寫 `linePitch` 而省略 `w:type` 的 `docGrid` 不吸附。
- **分頁規則**：寡行控制確保斷頁兩側至少各保留兩行。`w:keepLines` 將單頁可容納的整段移到下一頁；`w:keepNext` 將段落末行與下一區塊首行綁定，並做鏈式斷頁預測：若下一段因自身 `keepNext`/寡行規則在目前頁一行也放不下，則把目前段一併下移；預測僅在整體換頁確實能改善落位時觸發，避免整篇標了 `keepNext` 的文件被逐頁推空。同頁相鄰段落間距取 `max(prev.after, next.before)`。 `w:pageBreakBefore` 使段落從新頁頁首開始（已處於新頁頁首時不重複分頁），首行上方保留 `max(0, w:before - 前段 w:after)` 間距，在表格儲存格內不生效。
- **表格分頁**：未設定 `cantSplit` 或 `exact` `trHeight` 的列，在扣除儲存格上下內距後的剩餘空間內以完整文字行邊界拆分（除非整列高度超過一頁，否則放不下的列整列移到下一頁）。若某列在目前頁的首個分段無法讓每個仍有文字行的儲存格各放下至少一行，該分段移至下一頁，避免切斷第一行帶；當單行高度超過整個版心高度時，每次仍強制推進每個未完成儲存格一行，以保證排版過程必然終止。前置 `tblHeader` 列在每頁重複。表格樣式的 `pPr` `before`/`after` 與行距覆寫 `docDefaults`，除非段落或其 `pStyle` 明確宣告同名屬性；儲存格末段的 `after` 計入列高。
- **前導符與基線**：`w:leader="dot"` 在錨定於頁面原點 `x=0` 的網格上取點，步距為 `round(advance × 20) / 20` pt，每個點的末端不超過目標位置。非 `docGrid` 下 `auto` 行距的基線位於行盒頂部下方 `ascent + (font_lh − ascent − descent) / 2` 處，使倍數行距多出的間距掛在基線下方；`docGrid`（`type="lines"`）下字框在吸附後的行高內置中。表格儲存格基線位於行盒頂部下方 `max((font_lh + ascent − descent) / 2, ascent)` 處。

## 已知差異

| 範圍 | 現狀 |
|---|---|
| 尾註 | 已建模文件末（`docEnd`）與節末（`sectEnd`）兩種位置（位置取自 `settings.xml` 的 `endnotePr/pos`；`sectEnd` 時編號 `numFmt`/`numStart`/`numRestart` 取各節 `sectPr/endnotePr`），支援分隔段、跨頁溢位頁的 `continuationSeparator` 續排分隔段，尾註孤行控制取尾註段落自身樣式鏈而非無關的預設段落樣式。尾註標號（`endnoteReference`、`endnoteRef`）的 `w:vertAlign` 取自 run 與字元樣式級聯，CJK 字面孔槽上的上標標號按半整磅 50% 縮放（等線標號實測 5.0/5.5 pt，Word 為 5.04/5.52 pt，`c8_contsep_custom` 上相對升幅差在 0.05 pt 內）。`endnotes.docx` 實測 Word 與 Ream 均輸出 1 頁且詞級 Dice 為 100%；相對最後正文行基線的尾註首行偏移差 0.07 pt，分隔線位置差 0.00 pt。21 組針對性位置、編號與溢位探針的頁數 21/21 與 Word 一致，共 58 頁的逐頁字元多重集 Dice 全部為 100.00%。自訂 `continuationSeparator` 中，`<w:continuationSeparator/>` 前的每個尾隨空格按半 em 而非字型自身空格寬度推進橫線起點；涵蓋 8–24 pt 字號與四種字型的 20 組 Word 匯出探針中，橫線起點與 Word 相差不超過 0.07 pt。尾註分隔段（首個分隔段與 `continuationSeparator`）不參與 `docGrid` 格線吸附，明確設定 `w:snapToGrid="0"` 的尾註即使作為續排頁首條也維持自然行高；8 組 Word 匯出格線探針（行距 15–21 pt、尾註字號 10–12 pt，涵蓋吸附與不吸附尾註）中，分隔橫線與 Word 相差不超過 0.08 pt，首條尾註基線與 Word 相差不超過 0.16 pt，頁數 8/8 一致。 |
| 佔位內容控制項（`w:sdt`） | 非預留位置 `w:sdt` 內容控制項渲染其儲存的 `sdtContent` 文字執行。當套件內含 `word/glossary/document.xml` 時，標記了 `w:showingPlcHdr`（`w:val` 不為 `0`/`false`/`off`/`no`）且 `w:placeholder/w:docPart` 名稱列於 `w:docParts/w:docPart/docPartPr/w:name` 的葉子控制項按 Word 的開啟時預留位置解析規則處理：每個 `docPart` 的首個合格葉子控制項作為種子並保留自身內容；其後目前故事字元位置不超過本文最後一個葉子控制項原始內容起點的合格葉子控制項，替換為種子控制項 `sdtContent` 子節點的深拷貝（含字元格式、樣式與換行符號，並適配行內/區塊級類型差異）。巢狀容器 `sdt` 外框保持不變，其內部葉子控制項依自身位置參與；表格內控制項與多段區塊級控制項遵循 Word 的字元位置模型。未比對到 glossary `docPart`（或文件不含 `word/glossary/document.xml`）的 `w:showingPlcHdr` 控制項仍渲染其儲存的 `sdtContent`；`w:dataBinding` XML 資料繫結值及其他 `w:sdt` 行為不予解析。 |
| 表格欄寬 | 固基於內容的自動適應（`tblLayout="auto"`）綜合儲存格內容最小寬與首選寬、`tcW`（`dxa`/`pct`）、`tblW` 及 `tblGrid` 比例解析欄寬；在儲存格內邊距一致的探針上，73 組自動佈局探針的欄框線位置全部與 Word 相差不超過 1 pt（最大 0.67 pt），73 組全部不超過 3 pt；跨欄儲存格（`dxa` 跨欄按未滿足的餘量抬高末欄，自動跨欄按比例縮放各覆蓋欄）、百分比與自動混排欄及全百分比自動表遵循同一模型，另有 39 組跨欄探針與 Word 儲存的 `gridCol` 寬度相差不超過 0.1 pt，20 組 `tblInd` 探針左邊界與 Word 相差不超過 0.3 pt。 |
| 頁尾基線 | 頁尾末行線框底對齊 `pgMar.footer`；與 Word 的頁尾基線差（頁頂向下 y 差，Ream 減 Word）為：`zh-header` 與 `zh-header-logo` −0.19 pt，`zh-sections` −0.13 至 −0.15 pt，`zh-first-even` −0.09 pt。 |
| 文字浮水印 | VML 文字浮水印（`v:shape` 內含 `v:textpath`）以填色與透明度按旋轉文字繪製，置中於版心或頁面，並依經典模式（形狀高度與字寬）或 `fitpath`（字形墨跡框）調整尺寸。 |
| 頁首頁尾圖案 | 段落相對錨點依頁首/頁尾頂層段落分別記錄，包含行框位移以及 Word 對段落對齊採用的段頂語義；頁首末段的段後距計入正文避讓。 頁首頁尾部件中的浮動 DrawingML 圖案（`wp:anchor`）可繪製圖片（順時針旋轉與 `a:srcRect` 裁剪）、矩形（`rect`，含純色填色、外框線、透明度與旋轉）、直線連接符號（`line`）與文字方塊（含內距、垂直錨定的段落排版），錨點依頁面、頁邊距、欄或段落基準框以位移或對齊（計入 `wp:effectExtent`）解析定位。填色與外框線色彩可解析 `srgbClr`、主題 `schemeClr`（含 `tx1`/`bg1`/`tx2`/`bg2` 別名）與 `sysClr`，並套用 `tint`、`shade`、`lumMod`/`lumOff`、`satMod`/`satOff` 與 `alpha`。其他預設幾何與變形組合的支援仍有限；舊式 VML rect/line、oval 與 roundrect 屬於已驗證的子集。 |
| 跨頁垂直合併儲存格 | 縱向合併儲存格中超出頁底的文字列在下一頁首個續列中繼續；跨頁的垂直對齊與列帶間距按各頁列切片解析，而非按跨頁整體合併框統一計算。 |

純數字編號樣本名（`bug65649`、`55966`）對應外部語料清單 [samples/corpus.txt](../../samples/corpus.txt) 中的檔名（來自 Apache POI `test-data/document`）；`zh-*` 樣本名對應 [samples/README.md](../../samples/README.md) 中索引的手工建構樣本。

## 參與貢獻

建置設定、樣本重新產生規範、編碼約定（註解與 CLI 輸出統一英文、禁用 `unsafe`）與 CI 檢查項目見 [CONTRIBUTING.md](../../CONTRIBUTING.md)。

安全問題回報流程見 [SECURITY.md](../../SECURITY.md)，社群行為規範見 [CODE_OF_CONDUCT.md](../../CODE_OF_CONDUCT.md)，已發行與未發行變更紀錄見 [CHANGELOG.md](../../CHANGELOG.md)。

每份手寫 `.docx` 樣本所單獨驗證的行為索引見 [samples/README.md](../../samples/README.md)。

## 授權條款

採用 MIT 或 Apache-2.0 雙授權條款，可任選其一。完整條文見： [LICENSE-MIT](../../LICENSE-MIT) · [LICENSE-APACHE](../../LICENSE-APACHE)<br>
Copyright (c) 2026 Tan Lei

## Star history

<div align="center">

[![Star history](https://api.star-history.com/svg?repos=tanlei888/ream&type=Date)](https://github.com/tanlei888/ream/stargazers)

</div>
