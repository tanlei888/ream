<div align="center">

<img src="../assets/logo.svg" width="112" alt="Ream logo">

# Ream

**在单一原生二进制内完成确定性的 `.docx` → `.pdf` 转换。**

纯 Rust 排版引擎、TrueType/CFF 子集化器与 PDF 1.7 写出器，不依赖 Office、LibreOffice 或浏览器运行时。

[![CI](https://github.com/tanlei888/ream/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/tanlei888/ream/actions/workflows/ci.yml) [![Platform](https://img.shields.io/badge/platform-Windows%20%7C%20Linux%20%7C%20macOS-lightgrey)](#快速开始) [![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue)](../../LICENSE-MIT) [![Binary size](https://img.shields.io/badge/rehearsal%20binaries-%3C2%20MiB-blue)](#实测数据) [![Rust](https://img.shields.io/badge/rust-stable%20%C2%B7%20edition%202021-orange?logo=rust)](https://www.rust-lang.org/) [![Unsafe code](https://img.shields.io/badge/unsafe-forbidden-success)](../../Cargo.toml)

[English](../../README.md) | **简体中文** | [繁體中文](README.zh-TW.md) | [日本語](README.ja.md) | [한국어](README.ko.md)<br>
[Español](README.es.md) | [Français](README.fr.md) | [Deutsch](README.de.md) | [Русский](README.ru.md) | [Português (BR)](README.pt-BR.md)

[功能范围](#功能范围) · [架构](#架构) · [快速开始](#快速开始) · [实测数据](#实测数据) · [分页模型](#分页模型) · [已知差异](#已知差异)

</div>

---

Ream 以单个精简原生二进制将 `.docx` 转换为 PDF 1.7。最近一次私有发行演练的四个平台原生二进制均 **小于 2 MiB**。详见[平台结果与限制](../release-readiness.md)。容器解析、样式层叠、字体解析、排版、子集化与 PDF 写出全部位于 `ream-core`，仅链接 **4 个直接依赖**（`zip` 仅开启 `deflate`、`quick-xml`、`ttf-parser`、`miniz_oxide`；正常依赖树共 16 个外部 crate）。全工作区 `unsafe_code = "forbid"`，配合 `BTreeSet`/`BTreeMap` 有序遍历，相同输入与相同字体文件重复转换得到逐字节一致的 PDF。

![Word vs Ream on page 1 of zh-10p](../assets/preview-word-vs-ream.png)

左：Word `ExportAsFixedFormat` 导出的参照 PDF。右：不传 `--font`、使用默认字体解析的 Ream 发布二进制。两页的非空白字符完全一致，`zh-10p` 全部 14 页页数一致。


Ream 在写出 PDF 前检查实际使用字体的嵌入权限，旧字体兼容限制及错误说明见 [字体嵌入权限](../font-embedding.md)。

## 功能范围

| 范围 | 支持内容 |
|---|---|
| 文档结构 | 多节文档，每节独立的页面尺寸、页边距与方向（`sectPr`）；`docDefaults` 以及沿 `basedOn` 继承的段落、字符与表格样式。 `keepNext` 链在未开始链首于当前页排不下整链时整体移至次页，并保持与末行带 `keepNext` 表格的链连接。 段落内部的强制分页符（`w:br` 分页类型）会精确在分页符位置拆分文本，`w:contextualSpacing` 同样适用于使用默认样式的段落之间。 `w:type` 支持 `nextPage`、`continuous`、`oddPage` 与 `evenPage` 分节起始方式：`oddPage`/`evenPage` 总是另起新页，当下一页页码奇偶不符时插入一张完全空白、无页眉页脚的过渡页（页面几何采用新节尺寸）；`evenAndOddHeaders` 按印刷页码奇偶选择页眉页脚槽位；首节从 `evenPage` 起排时印刷页码平移为 2 而不增加 PDF 页；末尾非连续分节符后的最后一节若为空节（无正文块），仍输出该节带页眉页脚的自身页面。36 组不涉及页码重启的 Word 导出奇偶分节、奇偶页眉、首节平移、空节链与末尾空节探针中，36/36 页数与页面尺寸和 Word 一致，95/95 页逐页非空白字符 Dice 均为 100.00%。 对于 `w:pgNumType`，`w:start` 会重启 `PAGE` 印刷页码（含 `start="0"` 输出 `0`），并向上微调以符合 `oddPage`/`evenPage` 奇偶要求而不插入物理过渡空白页；`w:fmt` 支持 `decimal`、`lowerRoman`、`upperRoman`、`lowerLetter`（如 `z`、`aa`、`bb`）、`upperLetter` 与 `decimalZero`，后续节省略 `fmt` 时回落为 `decimal`。共享当前页的 `continuous` 分节忽略 `pgNumType`。页眉页脚中 `NUMPAGES` 为十进制物理总页数，`SECTIONPAGES` 为本节十进制物理页数；`titlePg` 在每一节自身的起始页启用首页槽位（与前一节共享页面的 `continuous` 分节沿用前一节页眉页脚）；`PAGEREF` 默认按目标页页码格式输出，并支持 `\* arabic`/`roman`/`ROMAN`/`alphabetic`/`ALPHABETIC` 覆盖。经 Word `ExportAsFixedFormat` 真值验证：4 组 `pgNumType start` 奇偶重启探针（10/10 页）与 26 组 `pgNumType`/`titlePg`/`SECTIONPAGES`/`PAGEREF` 专项探针（76/76 页）页数全部与 Word 一致且逐页非空白字符 Dice 均为 100.00%，8 组末尾空节探针（16/16 页）同样全部达到 100.00%。 |
| 字符样式 | 字号、`w:color`（`auto` 截断样式颜色继承）、粗体、斜体、`w:caps`、下划线与删除线，覆盖拉丁、CJK 与多文字 run。颜色输出到字形填充、合成粗体描边和装饰线；有真粗/斜体字形文件时优先使用，缺失时回退 PDF 描边与斜切。`w:vertAlign` 上下标按实际绘制的字面孔槽缩放：Latin 槽位取 65% 半磅取整、上标升幅为 `base - size`；CJK 槽位（含 `'中'` 字形覆盖的等线、宋体等字体）取整数字号一半的半磅字号（下限 2 pt），上标升幅等于缩放后字号、下标降幅为 `(round(base / 8) × 0.5).max(0.5)`，纯 `vertAlign` 不撑大行盒。`w:position`（半磅单位，正值上移）按 `val/2` pt 平移基线且字号不变（与 `vertAlign` 升幅叠加，支持直接 `rPr`、段落标记 `rPr`、字符样式与 `0` 覆盖）。正文与表格单元格中含位移 run 的行统一按普通字形半行距盒与位移字形平移盒的包络建行高：非网格 `auto` 增加 `(up + down - font_lh).max(0)`，`atLeast` 取 `max(spaced_min, up + down)`，`multiple` 在倍乘行高上只加一次包络增量，吸网格行将 `up + down` 向上取整到网格行距整数倍，分页容纳判定使用文字实际占据底部。`lineRule="exact"` 保持固定行盒高 `H`、不吸 `docGrid` 网格（与 `w:snapToGrid` 无关），正文、页眉、页脚与表格单元格的普通基线均位于行盒顶下方 `0.8 × H` 处，位移字形在此基础上按 `rise` 平移。 |
| 文字排印与文字系统 | 按字符分槽选择中西文字体、`rFonts` 与 `theme1.xml` `fontScheme`（含 `themeFontLang` 脚本字体）、东亚避头尾禁则、`autoSpaceDE`/`autoSpaceDN` 的 1/4 em 中西文间距。 字偶距调整（kerning）在设置 `<w:kern w:val="..."/>` 且 run 半磅字号不小于 `w:val` 时启用水平 TrueType `kern` format 0 子表（未设置 `w:kern` 或 `w:val` 为 0 时不启用）。 正文两端对齐行在相对行宽超出不超过 2.0% 的带宽内将词间空格压缩至自然宽度的 75% 以上（表格单元格保持 1.8% 相对带宽）。 |
| 表格 | 表格样式 `pPr` 间距级联、按 `tblLook` 选取的 `tblStylePr` 条件字符格式与单元格底纹（`wholeTable`、行/列条带、首末行与首末列、四角单元格），以及 `gridSpan`、`vMerge`、含 `nil` 的逐边 `tcBorders`、`tcMar`/`tblCellMar`、`trHeight`（`atLeast`/`exact`）、`cantSplit` 与 `tblHeader` 跨页重复表头。表格 `tblInd` 定位按 `settings.xml` 的 `compatibilityMode` 区分基准（15 及以后相对外框，14 及更早相对首格文字），并支持 `w:tblPr/w:jc` 水平对齐（`left`、`center`、`right`）。 列宽遵循 `w:tblLayout`：`fixed` 采用 `tcW` 与 `tblGrid` 几何，`auto` 综合单元格内容最小宽与首选宽、`tcW`、`tblW`、`tblGrid` 及跨列单元格平衡分配。 单元格文字按格宽扣除 `max(左内边距, 左半边框宽)`、`max(右内边距, 右半边框宽)` 及段落左右缩进后的内宽折行，两端对齐的单元格行空格压缩下限为自然宽度的 75%。 |
| 列表与编号 | `word/numbering.xml` 的 `abstractNum`/`num` 级别、`lvlOverride` 合并、`w:numPr` 标签模板、缩进与 `suff` 分隔符；支持 `decimal`、`decimalZero`、大小写 `Letter`、大小写 `Roman` 与 `ordinal` 格式。 |
| 间距与分页 | `w:spacing` `auto`/`atLeast`/`exact`、`docGrid`（`type="lines"`）网格吸附与段落级 `w:snapToGrid` 开关、孤行控制、`w:keepNext` 与 `w:keepLines` 分页、同页相邻段落 `max(after, before)`、左/中/右/两端对齐、制表位与点前导。 缺省的 `w:after` 与 `w:line` 在存在 `pPrDefault` 时按其种子默认（段后 0 pt、单倍行距）播种，缺省 `pPrDefault` 时按内置 8 pt 段后与 `line="278"` 自动行距播种；未定义或非段落类型的 `w:pStyle` 回退到默认段落样式。级联后仍缺 `w:sz` 或 `w:rFonts` 时，默认值取决于 `w:rPrDefault`：存在 `w:rPrDefault` 时默认字号 10 pt、西文字体 Times New Roman；不存在时默认字号 11 pt、西文字体取主题次要西文字体（无主题时为等线），东亚文字回退到主题东亚字体映射或等线。 两端对齐行出现轻微整词超宽时按比例小幅度压缩空格而非提前折行，跨页表格行切片在单元格段落内应用孤行/寡行控制。 |
| 页眉页脚与域 | 默认、首页、奇偶页页眉页脚（`titlePg`、`evenAndOddHeaders`），正文或表格单元格内引用的脚注排在引用页底部，尾注区（`endnotes.xml`）支持文档末或节末位置（`docEnd`/`sectEnd`）、节级 `endnotePr` 的 `numFmt`/`numStart`/`numRestart` 以及跨页续排分隔段，以及 `PAGE`、`NUMPAGES`、`PAGEREF` 域。脚注与尾注标号（`footnoteReference`、`footnoteRef`、`endnoteReference`、`endnoteRef`）的 `w:vertAlign` 取自 run 与字符样式级联而非强制上标，未通过 `rStyle`（如 `FootnoteReference`/`EndnoteReference`）或直接 `vertAlign` 声明上标的标号按 run 自身字号排在注文同一基线上。 相邻脚注之间按前一条脚注末段的 `after` 与后一条脚注首段的 `before` 取 `max(after, before)` 分隔，且末条脚注的段后 `after` 计入底对齐脚注块高度。 当 `endnotes.xml` 缺少分隔段时，合成的默认分隔段行盒按级联默认字号（`defaults.size_hp`：有 `rPrDefault` 时 10 pt、无 `rPrDefault` 时 11 pt）定高，而非正文默认段落字号。 页眉页脚 `PAGE` 遵循 `pgNumType` 重启与格式，`NUMPAGES` 为十进制物理总页数，`SECTIONPAGES` 为本节十进制页数，`titlePg` 在每节起始页生效，`PAGEREF` 支持 `\* arabic`/`roman`/`ROMAN`/`alphabetic`/`ALPHABETIC` 格式开关。 页眉页脚中的 VML 文字水印（`v:shape` 与 `v:textpath`，含经典字宽拟合与 `fitpath` 墨迹拟合）在对应选中页上绘制为居中于版心或页面、带填充色和透明度的旋转文本。 页眉页脚中的浮动 DrawingML 形状（`wp:anchor`）可绘制图片、带填充与描边的矩形、直线连接符以及含段落排版与垂直锚定的文本框，并按页面、页边距、栏或段落基准框定位。 浮动形状记录所属页眉/页脚顶层段落，多段页眉页脚按对应段落行框定位；页眉末段的段后距也计入正文避让。 新增 ellipse 与 roundRect 预设几何的三次贝塞尔路径绘制（roundRect 默认圆角半径为短边的 1/6）；同时读取旧式 VML rect/line、oval 与 roundrect，DrawingML 选择分支优先于 VML 回退。 |
| 图像与矢量媒体 | 灰度/RGB JPEG、静态 PNG、GIF 首帧；有界静态 SVG（含不透明渐变、局部裁剪与基本图形引用）、EMF 和 placeable WMF 几何原生输出为 PDF Form，不任意回放 GDI。 |
| 原生图形和图表 | 支持基于缓存数据的柱形/条形、折线、饼图/环形、雷达、股票、箱线及旭日图子集；基本 WPS 形状、扁平 WPG 组、文本框及连接符，在已验证的内嵌/浮动版式中原生绘制。 |
| 多栏 | 等宽、不等宽多栏、显式栏符/页符、可支持的连续节平衡及等宽多栏脚注续排。 |
| OMML 公式 | 分式、上下标、根式、矩阵、积分求和乘积、常见重音、函数、极限与前置脚标；可用时使用原生 OpenType MATH 字形变体及拼接。 |
| PDF 输出 | PDF 1.7，FlateDecode 压缩内容流，每个实际绘制的字形面生成独立 Type0 CID 子集（`glyf` 轮廓，CFF 转 TrueType 二次曲线），写入 PostScript `BaseFont` 名与 6 字母子集前缀，附 URI 与锚点链接注释。 |

**已知限制。** 不执行 VBA 宏，不支持加密包。修订文档只提供当前内容近似显示：显式删除/移出的运行内容和旧属性快照不进入渲染，段落、行、单元格等结构修订与原始/批注视图仍不完整，并报告 `revisionParts`。绑定或重复内容控件仅保留缓存并报告 `dynamicControlParts`。任意图表、DrawingML/GDI 特性、复杂绕排/分栏/表格组合、部分 OMML 与多脚本双向/上下文整形仍不完整。`--strict` 对已知遗漏返回非零并保留部分 PDF；退出码为零不保证与 Word 完全一致。可复核范围见 [更新记录](../../CHANGELOG.md)。

已验证的功能子集、已知限制及严格模式语义见 [DOCX 兼容性说明（英文）](../compatibility.md)。

`w:hyperlink` 会在文字矩形上生成 URI 链接注释；锚点链接（`w:anchor` 与目录书签）链接到书签所在的页面。

## 架构

转换沿 `ream-core/src` 内一条直线流水线推进，字体加载由 `lib.rs` 统一编排，排版过程不调用任何操作系统图形接口。

![Ream conversion pipeline](../assets/architecture.svg)

| 模块 | 职责 |
|---|---|
| `container.rs` · `xml.rs` | 通过 `zip`（仅 deflate 特性）读取 ZIP 条目，基于 `quick-xml` 的 XML 遍历辅助函数。 |
| `doc.rs` | 将正文、表格、页眉页脚与脚注 XML 解析为 run、段落、行与节结构。 |
| `styles.rs` · `theme.rs` | 样式级联（`basedOn` 继承链、`docDefaults`、`tblStyle` 的 `pPr`/`rPr` 与 `tblStylePr` 条件层）及按文字种属解析 `theme1.xml` 字体方案。 |
| `model.rs` | 解析器、排版引擎与 PDF 写出器共享的内存文档结构。 |
| `numbering.rs` | 解析 `word/numbering.xml` 列表编号：级别查找、`lvlOverride` 合并、计数器状态、标签模板、数字格式与段落缩进。 |
| `font.rs` | 别名表、进程级共享字体字节缓存与备忘 stem 索引、`rFonts` 回退、`themeFontLang` 脚本查询，以及各字体面的度量（`em_height`、`ascent`、`descender`、`line_gap`）。 |
| `layout.rs` | 断行、避头尾禁则、网格吸附、行距与两端对齐、分页、表格、脚注、制表位、前导符与基线定位。 |
| `subset.rs` | TrueType `glyf` 子集化与误差 1/500 em 的 CFF 三次曲线转二次曲线，输出纯 TrueType 轮廓。 |
| `image.rs` · `pdf.rs` | 栅格解码、受限的原生矢量媒体、PDF 1.7 资源及内容流、Type0 CID 字体嵌入与链接注释。 |
| `chart.rs` · `math.rs` · `layout/math.rs` | 原生图表模型、OMML 解析及使用字体度量、字形变体和拼接的公式排版。 |

### 设计不变量

- **按需两遍排版**：先跑一遍排版收集书签页码，仅在存在 `PAGEREF` 引用时才执行第二遍排版。
- **确定性迭代顺序**：字体名、字符集与已用字形 ID 均经 `BTreeSet`/`BTreeMap` 排序；18/18 手工样本连续两次转换的 PDF SHA-256 完全一致。
- **精简可审计的依赖面**：4 个直接依赖；`zip` 关闭 `default-features` 且仅开启 `deflate`；全工作区禁用 `unsafe_code`。

## 快速开始

### 从 crates.io 安装

```sh
cargo install ream-cli --locked
ream --version
```

安装后的可执行文件名为 `ream`。集成 Rust 库可使用 `cargo add ream-core`。可直接下载 [GitHub 最新预构建发行包](https://github.com/tanlei888/ream/releases/latest)。本地 Cargo 构建的体积与链接方式可能不同。

### 构建

源码构建使用 Rust（edition 2021）；CI 与发行构建固定为 Rust **1.100.1**，其他本地工具链结果需独立验证。在仓库根目录执行：

```sh
cargo build --release --locked
# target/release/ream (.exe on Windows)
```

发行 profile 使用 `opt-level="z"`、LTO、`codegen-units=1`、`strip` 与 `panic="abort"`。若 Windows GNU/lld 本地构建遇到非 ASCII 路径链接失败，可在不入库的 `.cargo/config.toml` 中将 `target-dir` 指向 ASCII 目录；这不是所有 Windows/MSVC 构建的普遍限制。

推送与 workspace 版本一致的 `v*` 标签且四个平台的测试、构建、解包和内容检查全部通过后，发行工作流才会创建包含发行归档和 `SHA256SUMS.txt` 的 [GitHub Release](https://github.com/tanlei888/ream/releases) 草稿。维护者确认草稿及许可证来源后再发布。手动运行工作流默认仅做构建和测试演练；如果在 `main` 上明确选择 `prepare_release`，则同一轮全部通过后创建匹配标签及发行草稿。

- `ream-linux-x86_64.tar.gz`：静态 x86-64 musl，仍需兼容的 Linux 内核、架构和字体。
- `ream-windows-x86_64.zip`：x86-64 MSVC，实际导入 VCRUNTIME140、UCRT 和系统 DLL；干净 Windows 系统运行库可用性和最低支持版本仍需独立验证。
- `ream-macos-aarch64.tar.gz` 与 `ream-macos-x86_64.tar.gz`：Apple Silicon 与 Intel；已核二进制声明的部署目标分别为 macOS 11.0 与 10.12，但真实验收在 macOS 15，旧版系统兼容性尚未验证。当前工作流未包含代码签名或公证。

Unix tar.gz 包含与资产同名的顶层目录；Windows zip 在解压根目录放置 `ream.exe`。演练归档附项目许可证、第三方 crate 声明、实际 Rust 工具链标准库许可原文、双语文档和字体嵌入说明；其他目标运行库声明的边界见[发行前核验](../release-readiness.md)。README 其他文档与示例链接以源码仓库为准。2 MiB（2,097,152 字节）限制针对解压后的可执行文件，而非压缩归档。下载后请先比对 `SHA256SUMS.txt`。

字体不随归档分发：Windows/macOS 使用系统字体；Linux 查找 Noto Sans CJK 或文泉驿（Debian/Ubuntu 可安装 `fonts-noto-cjk`）。任何平台均可用 `--font <path>` 或 `REAM_FONT` 指定字体。见[字体嵌入说明](../font-embedding.md)。

### 命令行

```sh
ream convert input.docx output.pdf
ream convert a.docx b.docx c.docx --out-dir out --jobs 4
ream convert docs/ --out-dir out
ream parse input.docx
ream --help
ream --version
```

| 选项 | 说明 |
|---|---|
| `--font <path>` | 基础字体文件（`.ttf`、`.ttc`、`.otf`）。优先级：`--font` > 环境变量 `REAM_FONT` > 平台候选列表。 |
| `--size <pt>` | 文档未声明字号时的默认字号，默认为 `10.5` pt。 |
| `--default-tab <pt>` | 文档未指定默认制表间距时的回退值（默认 36 pt；使用 420 twip 的 Word 环境可指定 `21`）。文档显式设置优先。 |
| `--single` | 强制所有字符使用同一字体，用于与 Word 做字形级对照。 |
| `--strict` | 已知遗漏或不支持的文字排版返回非零，保留部分 PDF 供检查。 |
| `--out-dir <dir>` | 批量转换的输出目录。传入多个输入文件或目录时必需；目录展开为其直接子级中的 `.docx` 文件（不递归，按路径排序）。同名主文件名输出为 `name-2.pdf`、`name-3.pdf` 以避免覆盖。 |
| `--jobs <n>` | 批量模式的工作线程数（`n >= 1`），默认为可用 CPU 并行度与任务数中的较小值。单文件 `convert <input> <output>` 仍保持单线程运行。 |

平台候选字体文件按以下顺序检查：Windows 为等线 / 微软雅黑 / 宋体 / 黑体，macOS 为 PingFang / Hiragino Sans GB / Arial Unicode，Linux 为 Noto Sans CJK / 文泉驿微米黑 / 文泉驿正黑。`parse` 只输出结构统计（段落、表格、run、字符、字体名、字号、颜色），不写出 PDF。

批量模式在同一进程内跨文件共享已加载的字体字节与 stem 查找结果。结果行始终按输入顺序输出，与完成先后无关。单个文件失败不会中断其余任务，该行输出 `ERR`，已生成的 PDF 保留。退出码：`0` 全部成功，`1` 至少一个输入失败，`2` 参数非法或未找到 `.docx` 文件。

单次运行的原始输出示例（每条命令打印一行包含产物计数和各阶段毫秒耗时的统计；下方为便于阅读折行，逐次耗时存在波动，中位数见实测数据一节）：

```text
$ ream convert samples/manual/zh-10p.docx out.pdf
pages=14 lines=392 glyphs=12572 tables=0 skippedTables=0 images=0 skippedImages=0 fonts=10
  font=91444 bytes pdf=92223 bytes  load=171.5ms(scan=9.2,read=105.4) parse=9.5ms layout=10.3ms
  subset=4.2ms write=23.3ms total=219.6ms
```

### 作为 Rust 库调用

`ream-core` 直接暴露 `convert` 与 `parse_file`。`font_path` 传入任意有效的 `.ttf`、`.ttc` 或 `.otf` 路径即可；其余字体按文档声明与系统字体目录解析。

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

`ream_core::convert` 的文档、字体槽位与排版状态均为单次调用内的局部状态，不使用 `unsafe` 代码。多个线程可并发调用该函数，相同输入与字体条件下生成的 PDF 与串行执行逐字节一致：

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

字体文件字节（`Arc<[u8]>`，仅驻留不超过 256 MiB 的文件）、stem 到路径的查找结果（含未命中）以及字体目录索引在进程内缓存一次并跨调用共享；并发首次未命中同一文件时也只触发一次磁盘读取。缓存以进程运行期间字体文件与目录不被修改为语义前提，安装或替换字体后需重启进程。

## 实测数据

**原生发行演练（候选10，2026-12-26）：** Windows x64 MSVC **1,521,152 B**、Linux x64 musl **1,987,536 B**、macOS ARM64 **1,351,632 B**、macOS Intel **1,608,080 B**。四个平台的原生 CI 及归档/转换冒烟验证均通过；尚未创建公开 Release。上述均为未压缩的可执行文件大小，不是压缩包体积。详见[平台与发行边界](../release-readiness.md)。

**同机 CLI 吞吐实测（冻结候选9）：** 固定同一批86份文档各3轮交错执行（516次正式测时，另4次预热），两款普通CLI均生成258/258份有效PDF，零超时。Ream中位/P95耗时136.876/201.502 ms，office2pdf为423.803/593.550 ms；有效PDF吞吐6.908/2.303份每秒，约3倍。Ream有6次已知partial，office2pdf无等价诊断。Ream主进程峰值工作集内存中位113.717 MiB，对方43.188 MiB（Ream高2.63倍）；不是进程树或私有内存。这是固定Windows工作负载的预热单文件CLI实测，不代表新独立盲测或服务端吞吐。[协议、全部明细和限制](../../benchmarks/throughput86/README.md)。

**独立剩余经典样本评估（2026-12-26，冻结候选9）：** 转换前固定全部 86 对此前未评估的生成式 DOCX/Word PDF。相同 Windows x86_64 与本机字体，Ream（1,639,936 B）和 office2pdf 0.12.1（72,211,968 B）的严格汇总墨迹 Dice 为 85.672% / 54.570%，SSIM 为 0.95874 / 0.91296，逐文档宏平均单词召回率为 97.629% / 99.774%。Ream 严格成功 84/86，两份明确 partial 按零分计；office2pdf 86/86 生成 PDF。两者实际页数均与 86 份 Word 参考一致（102 页）。仅代表固定普通文档语料，不能证明全格式保真。[协议、二进制身份及详细结果](../../benchmarks/heldout86/README.md)。两份 partial 后续用于修复，对更新候选而言此组仅为回归资料。

**开发阶段回归对照（2026-12-26）：** 同一台 Windows 电脑、18 对 SHA 固定的 DOCX/Word PDF、相同本机 Microsoft 字体，串行打乱顺序各跑三轮。Ream 候选2（1,482,240 B，Windows GNU）和 office2pdf 0.12.1（72,211,968 B）均 18/18 转换成功且页数匹配；正文墨迹重合率（Ink Dice）为 83.51%/57.28%，单文件转换墙钟时间中位数 157/485 ms，单词召回率 97.70%/98.08%。此组是参与开发调优的固定回归资料，不是完全独立的泛化评估，也不能证明全面领先。这是历史候选2的回归对照，不代表当前候选版本。

以下详细数据为早期 1,029,632 B 构建的历史 Windows 实测，不代表最新候选或其他平台的表现。

### 二进制、内存与产物体积

| 指标 | 实测值 | 测量口径 |
|---|---|---|
| 剥离后的发布二进制 | 1,029,632 B (1005.5 KiB) | Windows x86_64 上 `cargo build --release`（`opt-level="z"`、LTO、`strip`） |
| 直接 / 外部常规依赖 crate 数 | 4 / 16 | `cargo tree -p ream-core --edges normal`（不含 `ream-core` 自身） |
| 峰值常驻内存（`zh-10p`） | 143.5 MB | `zh-10p` 经 4 次预热与 10 次实测的最大 `PeakWorkingSetSize`（默认字体，含预加载粗斜体变体字形面） |
| 进程墙钟耗时（18 份手工样本） | 180.8–285.8 ms | 每个样本 4 次预热后 10 次运行的进程墙钟时间中位数（含进程创建与退出） |
| 产物 `pdf` / 源 `docx` 字节比（中位数 / 总体） | 0.47 / 0.63 | 115 份有效语料的 `pdf/docx` 字节比（中位数与总比值）；单文件最大比值 4.80 |
| 进程内并发吞吐（12 线程） | 76.9 docs/s | 136 任务集合（34 份文档 × 4），Ryzen 5 5500U 12 线程峰值私有内存 513 MB，输出 PDF 与 1 线程逐字节一致 |

### 分阶段耗时

| 样本 | 页数 / 字形数 | 字体加载(读盘) ms | 解析 ms | 排版 ms | 子集化 ms | 写出 ms | 总计 ms |
|---|---|---|---|---|---|---|---|
| `zh-10p` | 14 / 12,572 | 174.0 (109.9) | 9.4 | 9.45 | 2.95 | 21.9 | **219.9** |
| `zh-toc` | 7 / 5,600 | 154.5 (20.1) | 3.1 | 3.55 | 0.7 | 5.2 | **167.2** |
| `zh-sections` | 5 / 2,349 | 176.3 (108.5) | 9.7 | 1 | 0.5 | 2.8 | **194.2** |
| `zh-table` | 2 / 1,067 | 174.2 (108.5) | 9.1 | 1.1 | 0.8 | 3.8 | **189.2** |
| `zh-sample` | 1 / 898 | 157.8 (16.8) | 0.5 | 0.6 | 3.15 | 9.6 | **172.3** |

Windows 下默认字体解析（不传 `--font`）经 4 次预热后 10 次实测的中位数。字体加载占主要耗时：`load` 包含字体索引与字形面文件读取，括号内为纯磁盘读取时间。14 页的 `zh-10p` 纯排版（layout）耗时为 9.45 ms。`total` 为引擎内部总耗时，还包含未单列的字体覆盖扫描与字符字槽解析时间。

### 批量与并发实测

工作负载为 34 份文档各重复 4 次共 136 次转换（19 份中文排版样本与 15 份语料文档，含一份 177 页长文档），环境为 Windows x86_64、AMD Ryzen 5 5500U（6 物理核、12 逻辑线程、16 GB 内存）。进程内库调用通过线程池并发调用 `ream_core::convert`（基础字体 `Deng.ttf`，开启完整字体回退）。CLI 批量在 136 个不同文件名的 `.docx` 文件上执行 `ream convert <dir> --out-dir <dir> --jobs N`，每档独立启动进程，使用默认字体解析（不指定 `--font`）。表中数值为 1 轮预热后第 2–4 轮的中位数，加速比按墙钟耗时相对 1 线程 / `--jobs 1` 计算：

进程内库调用（`ream_core::convert`）：

| 线程数 | 墙钟耗时 | 吞吐（文件/秒） | 峰值私有内存 | 加速比 |
|---|---|---|---|---|
| 1 | 4.78 s | 28.4 | 295 MB | 1.00× |
| 2 | 3.49 s | 38.9 | 365 MB | 1.37× |
| 4 | 2.98 s | 45.6 | 487 MB | 1.60× |
| 8 | 1.82 s | 74.6 | 514 MB | 2.63× |
| 12 | 1.77 s | 76.9 | 513 MB | 2.70× |

CLI 目录批量（`ream convert <dir> --out-dir <dir>`）：

| `--jobs` | 墙钟耗时 | 吞吐（文件/秒） | 峰值私有内存 | 加速比 |
|---|---|---|---|---|
| 1 | 4.86 s | 28.0 | 295 MB | 1.00× |
| 2 | 3.00 s | 45.3 | 361 MB | 1.62× |
| 4 | 2.13 s | 64.0 | 482 MB | 2.28× |
| 8 | 1.91 s | 71.3 | 513 MB | 2.54× |
| 12 | 1.89 s | 71.9 | 513 MB | 2.57× |

以上所有线程档输出的 PDF 均逐字节一致（字节差异为 0）。1 线程下单个任务的平均引擎耗时为：字体 2.7 ms、解析 11.9 ms、排版 7.2 ms、子集化 1.0 ms、PDF 写出 10.6 ms（合计 33.4 ms）。字体字节在同一进程内每个文件只读取一次，因此 12 线程的峰值私有内存仅为 1 线程的 1.74 倍。在 6 个物理核上，线程数超过 4–8 后吞吐趋于平稳：XML 解析、排版堆分配与共享 L3 缓存争用增加，且单个文档内部的分页为顺序执行；单 `.docx` 文件转换本身不做内部并行。每个新启动的 CLI 进程在缓存填满前都要做一次初始字体读取，因此把大量文件交给同一个进程批量处理比每个文件单独启动一个进程更快。

### Word 一致性与语料鲁棒性

| 测试集 | 结果 |
|---|---|
| 手工回归集（18 份带 Word 参照 PDF 的样本） | 18/18 页数与 Word 一致；逐页非空白字符重合率均值 **100.00%**（18/18 份样本每一页均达到 100.00%） |
| 公开语料集（128 份 Apache POI / ClusterFuzz 文件） | **115** 份转出有效 PDF（`pdf-fail=0`，0 次 panic）；**13** 个 ClusterFuzz 畸形压缩包在 ZIP EOCD/CDFH 解析阶段被拒绝；单文件平均引擎耗时 **156.1 ms** |
| 带 Word 参照 PDF 的语料子集（15 份） | **15/15** 页数与 Word 一致；文档平均非空白字符重合率 **100.00%**（15/15 份文档每一页 Dice 均为 100.00%，含 `55966` 的 `w:showingPlcHdr` 占位符内容控件采用种子控件内容） |
| `bug65649` (15 个 `sectPr`、21 张表) | **177/177** 页；全部 6 个分节标题（`ЛОКАЛЬНАЯ СМЕТА № 1–6`）均落在 Word 的精确起始页（22、35、53、70、78、88）；平均逐页字符重合率 **100.00%**（177/177 页达 100.00%）；全部 6 条脚注（含 1 条表格内脚注）均落在 Word 对应页 |
| 输出确定性（PDF 的 SHA-256） | 默认字体下连续两次生成的 SHA-256 逐字节一致：**18/18** |

![Detail crops](../assets/detail-crops.png)

### 复现方式

```sh
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test --release --locked --all
cargo build --release --locked
target/release/ream convert samples/manual/zh-10p.docx out.pdf
```

先运行 `cargo build --release`，再执行 `target/release/ream`（Windows 为 `target/release/ream.exe`）。字符重合率是 Ream PDF 某页非空白字符多重集与 `samples/word-ref/manual/` 内对应 Word 参照 PDF 页面非空白字符多重集之间的 Sørensen–Dice 系数。页数一致性要求 18 份带参照的手工样本页数全部相等（`zh-scripts.docx` 无参照 PDF，因为阿拉伯文与印度文复杂 shaping 不在范围内）。耗时数据为发布二进制预热 4 次后实测 10 次的中位数。不入库的公开语料文件名清单见 `samples/corpus.txt`（来自 `apache/poi` 仓库 `test-data/document`，`trunk` 分支，可下载到 `samples/corpus/`）；`samples/word-ref/corpus/` 中 15 份本地 Word 参照 PDF 为可选目录。各样本验证的行为见 `samples/README.md`。

## 字体

字体按字符逐个解析，而不是整份文档或整个 run 共用一个字体。

1. **文档声明**：run 上的 `w:rFonts`，沿 `rStyle`/`pStyle` 链和 `docDefaults` 继承，再回退到 `theme1.xml` `fontScheme`（`latin`、`ea` 与 `<a:font script="Hans|Hant|Jpan|Hang">`）。
2. **主题脚本语言**：当 `a:ea` 为空时，按 `w:themeFontLang` 的 `w:eastAsia` 选取 `<a:font script="...">`（`ja` → `Jpan`，`ko` → `Hang`，`zh-TW`/`zh-HK`/`zh-MO` → `Hant`，`zh` → `Hans`）；只有中文回退才使用 `Hans`。
3. **字体名到文件及变体**：中文与西文别名（`宋体`、`微软雅黑`、`ＭＳ 明朝`、Times、Arial、Calibri 等）先映射到文件名主干，再由惰性构建的目录索引扫描系统字体目录。粗体、斜体、粗斜体文件（`bd`/`b`/`bold`、`i`/`it`/`italic`、`bi`/`z`/`bolditalic` 命名，并通过 OS/2 与 head 表标志校验）随主字体一并预取。
4. **字形覆盖与文字回退**：所选字形面缺少的字符依次回退到副字体、平台汉字字体（Windows 为微软雅黑与宋体），再回退到按需加载的文字专用字体（谚文、泰文、天城文、希伯来文、阿拉伯文、符号）。系统未安装 `msmincho.ttc` 时，`MS Mincho` 仅以 MS Gothic 作覆盖判定：覆盖内的汉字用宋体衬线轮廓绘制，超出 MS Gothic 字库范围的简体专属汉字直接使用微软雅黑。

- 同一 run 内的汉字与拉丁字母/数字可使用不同字体面并各自计入度量；只声明西文字体的汉字 run 使用平台汉字字体绘制，并按该字体度量决定行高。
- 汉字与拉丁字母/数字相邻时按 `autoSpaceDE` 与 `autoSpaceDN` 两侧各插入四分之一全角间距，段落可关闭该行为。
- CJK 字体面的单倍行高不计 `lineGap`（`base_lh = em_height × 1.298`）；西文字体面使用 `em_height + line_gap`（Times 约为 `1.15` em）。
- CFF 轮廓字体（Linux 的 Noto CJK、macOS 的 PingFang）没有 `glyf` 表；子集化时把三次曲线按 1/500 em 误差转换为二次曲线，嵌入结果保持纯 TrueType，高倍放大依然平滑。
- 真粗体、真斜体与粗斜体轮廓按自身字宽步进，且不携带合成标志。缺少对应真变体的字形面回退为 PDF 填充加描边（`2 Tr`，线宽 `size/35` pt）模拟粗体、0.21 文本矩阵斜切模拟斜体。只为实际绘制过字符的槽位生成字体字典，并写入 PostScript `BaseFont` 名与确定性 6 字母子集前缀。

## 分页模型

行高只由字体度量与 `w:spacing` 决定，不依赖任何图形输出表面。

| 规则 | 公式 |
|---|---|
| 单倍（`auto` 1.0 倍） | 各字体的 `base_lh`：CJK 面 `1.298 × (ascender − descender) / upem`，西文面 `(ascender − descender + lineGap) / upem` |
| 多倍（`auto` `m` 倍） | `min(snap(f) × m, snap(f × m))`，其中 `f = base_lh × size`（无 `docGrid` 时 `snap` 为恒等，结果即 `f × m`） |
| 最小值（`atLeast`） | `max(磅值, 单倍行高)`（单位 pt），覆盖 `docGrid` |
| 固定值（`exact`） | `磅值`（单位 pt），覆盖 `docGrid` |

- **按行取最高字体**：一行自然高度取行内所有字形 `size × base_lh` 的最大值，因此中文段落里的纯西文行会更矮。空段落字号取自段落标记（`w:pPr/w:rPr`）。
- **`docGrid`（`type="lines"`）**：`snap` 向上吸附到整数倍 `linePitch`。18 pt 网格下 11 pt 宋体的单倍、1.5 倍、双倍行距分别走 18、27、36 pt；15.55 pt 网格下 10.5 pt 微软雅黑在这三档下都占 2 个网格（31.1 pt）。只写 `linePitch` 而省略 `w:type` 的 `docGrid` 不吸附。
- **分页规则**：孤行控制保证断页两侧至少各留两行。`w:keepLines` 将单页可容纳的整段移到下一页；`w:keepNext` 将段落末行与下一块首行绑定，并做链式断页预测：若下一段因自身 `keepNext`/孤行规则在当前页一行也放不下，则把当前段一并下移；预测仅在整体换页确实能改善落位时触发，避免整篇标了 `keepNext` 的文档被逐页推空。同页相邻段落间距取 `max(prev.after, next.before)`。 `w:pageBreakBefore` 使段落从新页页首开始（已处于新页页首时不重复分页），首行上方保留 `max(0, w:before - 前段 w:after)` 间距，在表格单元格内不生效。
- **表格分页**：未设置 `cantSplit` 或 `exact` `trHeight` 的行，按扣除单元格上下内边距后的剩余空间以完整文本行边界拆分（除非整行高度超过一页，否则无法容纳的行整行移到下一页）。若某行在当前页的首个分段无法为每个仍有文本行的单元格各放下至少一行，则该分段移到下一页，避免横向切断第一行带；当单行高度超过整个版心高度时，每次仍强制推进每个未完成单元格一行，以保证排版过程必然终止。前导 `tblHeader` 行在每页重复。表格样式的 `pPr` `before`/`after` 与行距覆盖 `docDefaults`，除非段落或其 `pStyle` 显式声明了同名属性；单元格末段的 `after` 计入行高。
- **前导符与基线**：`w:leader="dot"` 在锚定于页原点 `x=0` 的网格上取点，步距为 `round(advance × 20) / 20` pt，每个点的末端不超过目标位置。非 `docGrid` 下 `auto` 行距的基线位于行盒顶部下方 `ascent + (font_lh − ascent − descent) / 2` 处，使倍数行距多出的行距挂在基线下方；`docGrid`（`type="lines"`）下字框在吸附后的行高内居中。表格单元格基线位于行盒顶部下方 `max((font_lh + ascent − descent) / 2, ascent)` 处。

## 已知差异

| 范围 | 现状 |
|---|---|
| 尾注 | 已建模文档末（`docEnd`）与节末（`sectEnd`）两种位置（位置取自 `settings.xml` 的 `endnotePr/pos`；`sectEnd` 时编号 `numFmt`/`numStart`/`numRestart` 取各节 `sectPr/endnotePr`），支持分隔段、跨页溢出页的 `continuationSeparator` 续排分隔段，尾注孤行控制取尾注段落自身样式链而非无关的默认段落样式。尾注标号（`endnoteReference`、`endnoteRef`）的 `w:vertAlign` 取自 run 与字符样式级联，CJK 字面孔槽上的上标标号按半整磅 50% 缩放（等线标号实测 5.0/5.5 pt，Word 为 5.04/5.52 pt，`c8_contsep_custom` 上相对升幅差在 0.05 pt 内）。`endnotes.docx` 实测 Word 与 Ream 均输出 1 页且词级 Dice 为 100%；相对最后正文行基线的尾注首行偏移差 0.07 pt，分隔线位置差 0.00 pt。21 组针对性位置、编号与溢出探针的页数 21/21 与 Word 一致，共 58 页的逐页字符多重集 Dice 全部为 100.00%。自定义 `continuationSeparator` 中，`<w:continuationSeparator/>` 前的每个尾随空格按半 em 而非字体自身空格宽度推进横线起点；覆盖 8–24 pt 字号与四种字体的 20 组 Word 导出探针中，横线起点与 Word 相差不超过 0.07 pt。尾注分隔段（首个分隔段与 `continuationSeparator`）不参与 `docGrid` 网格吸附，显式 `w:snapToGrid="0"` 的尾注即使作为续排页首条也保持自然行高；8 组 Word 导出网格探针（行距 15–21 pt、尾注字号 10–12 pt，覆盖吸网格与不吸网格尾注）中，分隔横线与 Word 相差不超过 0.08 pt，首条尾注基线与 Word 相差不超过 0.16 pt，页数 8/8 一致。 |
| 占位内容控件（`w:sdt`） | 非占位符 `w:sdt` 内容控件渲染其存储的 `sdtContent` 文本运行。当包内含 `word/glossary/document.xml` 时，标记了 `w:showingPlcHdr`（`w:val` 不为 `0`/`false`/`off`/`no`）且 `w:placeholder/w:docPart` 名称列于 `w:docParts/w:docPart/docPartPr/w:name` 的叶子控件按 Word 的打开时占位符解析规则处理：每个 `docPart` 的首个合格叶子控件作为种子并保留自身内容；其后当前故事字符位置不超过正文最后一个叶子控件原始内容起点的合格叶子控件，替换为种子控件 `sdtContent` 子节点的深拷贝（含字符格式、样式与换行符，并适配行内/块级类型差异）。嵌套容器 `sdt` 外壳保持不变，其内部叶子控件按自身位置参与；表格内控件与多段块级控件遵循 Word 的字符位置模型。未匹配到 glossary `docPart`（或文档不含 `word/glossary/document.xml`）的 `w:showingPlcHdr` 控件仍渲染其存储的 `sdtContent`；`w:dataBinding` XML 数据绑定值及其他 `w:sdt` 行为不予解析。 |
| 表格列宽 | 固基于内容的自动适应（`tblLayout="auto"`）综合单元格内容最小宽与首选宽、`tcW`（`dxa`/`pct`）、`tblW` 及 `tblGrid` 比例解析列宽；在单元格内边距一致的探针上，73 组自动布局探针的列边框位置全部与 Word 相差不超过 1 pt（最大 0.67 pt），73 组全部不超过 3 pt；跨列单元格（`dxa` 跨列按未满足的余量抬高末列，自动跨列按比例缩放各覆盖列）、百分比与自动混排列及全百分比自动表遵循同一模型，另有 39 组跨列探针与 Word 保存的 `gridCol` 宽度相差不超过 0.1 pt，20 组 `tblInd` 探针左边界与 Word 相差不超过 0.3 pt。 |
| 页脚基线 | 页脚末行线盒底对齐 `pgMar.footer`；与 Word 的页脚基线差（页顶向下 y 差，Ream 减 Word）为：`zh-header` 与 `zh-header-logo` −0.19 pt，`zh-sections` −0.13 至 −0.15 pt，`zh-first-even` −0.09 pt。 |
| 文字水印 | VML 文字水印（`v:shape` 内含 `v:textpath`）以填充色与透明度按旋转文本绘制，居中于版心或页面，并按经典模式（形状高度与字宽）或 `fitpath`（字形墨迹框）拟合尺寸。 |
| 页眉页脚形状 | 段落相对锚点按页眉/页脚顶层段落分别记录，包含行框偏移以及 Word 对段落对齐采用的段顶语义；页眉末段的段后距计入正文避让。 页眉页脚部件中的浮动 DrawingML 形状（`wp:anchor`）可绘制图片（顺时针旋转与 `a:srcRect` 裁剪）、矩形（`rect`，含纯色填充、描边、透明度与旋转）、直线连接符（`line`）与文本框（含内边距、垂直锚定的段落排版），锚点按页面、页边距、栏或段落基准框以偏移或对齐（计入 `wp:effectExtent`）解析定位。填充与描边颜色可解析 `srgbClr`、主题 `schemeClr`（含 `tx1`/`bg1`/`tx2`/`bg2` 别名）与 `sysClr`，并应用 `tint`、`shade`、`lumMod`/`lumOff`、`satMod`/`satOff` 与 `alpha`。除 ellipse/roundRect 外的其他预设几何、图片翻转与旋转文本框仍跳过；旧式 VML rect/line、oval 与 roundrect 已支持。 |
| 跨页纵向合并单元格 | 纵向合并单元格中超出页底的文本行在下一页首个续行中继续；跨页的垂直对齐与行带间距按各页行切片解析，而非按跨页整体合并框统一计算。 |

纯数字编号样本名（`bug65649`、`55966`）对应外部语料清单 [samples/corpus.txt](../../samples/corpus.txt) 中的文件名（来自 Apache POI `test-data/document`）；`zh-*` 样本名对应 [samples/README.md](../../samples/README.md) 中索引的手工构造样本。

## 参与贡献

构建配置、样本重新生成规范、编码约定（注释与 CLI 输出统一英文、禁用 `unsafe`）与 CI 检查项见 [CONTRIBUTING.md](../../CONTRIBUTING.md)。

安全问题报告流程见 [SECURITY.md](../../SECURITY.md)，社区行为规范见 [CODE_OF_CONDUCT.md](../../CODE_OF_CONDUCT.md)，已发布与未发布变更记录见 [CHANGELOG.md](../../CHANGELOG.md)。

每份手工 `.docx` 样本所隔离验证的行为索引见 [samples/README.md](../../samples/README.md)。

## 许可证

本项目采用 MIT 或 Apache-2.0 双许可证，二者任选其一。全文见 [LICENSE-MIT](../../LICENSE-MIT) 与 [LICENSE-APACHE](../../LICENSE-APACHE)。上游 crate 的许可证与版权通知见 [THIRD_PARTY_LICENSES.txt](../../THIRD_PARTY_LICENSES.txt)；字体不随发行归档分发。<br>
Copyright (c) 2026 Tan Lei

## Star history

<div align="center">

[![Star history](https://api.star-history.com/svg?repos=tanlei888/ream&type=Date)](https://github.com/tanlei888/ream/stargazers)

</div>
