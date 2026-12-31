<div align="center">

<img src="../assets/logo.svg" width="112" alt="Ream logo">

# Ream

**단일 네이티브 바이너리로 `.docx`를 결정론적으로 `.pdf`로 변환한다.**

순수 Rust 레이아웃 엔진, TrueType/CFF 서브셋터, PDF 1.7 라이터 — Office, LibreOffice, 브라우저 런타임이 필요 없다.

[![CI](https://github.com/tanlei888/ream/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/tanlei888/ream/actions/workflows/ci.yml) [![Platform](https://img.shields.io/badge/platform-Windows%20%7C%20Linux%20%7C%20macOS-lightgrey)](#빠른-시작) [![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue)](../../LICENSE-MIT) [![Rust](https://img.shields.io/badge/rust-stable%20%C2%B7%20edition%202021-orange?logo=rust)](https://www.rust-lang.org/) [![Unsafe code](https://img.shields.io/badge/unsafe-forbidden-success)](../../Cargo.toml)

[English](../../README.md) | [简体中文](README.zh-CN.md) | [繁體中文](README.zh-TW.md) | [日本語](README.ja.md) | **한국어**<br>
[Español](README.es.md) | [Français](README.fr.md) | [Deutsch](README.de.md) | [Русский](README.ru.md) | [Português (BR)](README.pt-BR.md)

[지원 범위](#지원-범위) · [아키텍처](#아키텍처) · [빠른 시작](#빠른-시작) · [측정값](#측정값) · [페이지 분할](#페이지-분할-모델) · [알려진 차이](#알려진-차이)

</div>

---

Ream은 하나의 스트립된 네이티브 바이너리로 `.docx`를 PDF 1.7로 변환합니다. 컨테이너 파싱, 스타일 캐스케이드, 글꼴 해석, 레이아웃, 서브셋팅, PDF 출력이 모두 `ream-core`에 있으며 **4개 직접 크레이트**(`zip`은 `deflate`만 활성화, `quick-xml`, `ttf-parser`, `miniz_oxide`. 일반 의존 트리에서 외부 크레이트 16개)만 사용합니다. 워크스페이스 전체에서 `unsafe_code = "forbid"`를 적용하고 `BTreeSet`/`BTreeMap`의 정렬된 순회를 사용하므로 같은 입력과 같은 글꼴로 반복 변환한 PDF는 바이트 단위로 동일합니다. 플랫폼별 최신 측정값은 [영문 README](../../README.md#benchmarks)를 참고하세요.

Ream은 출력하기 전에 실제 사용된 글꼴의 임베딩 권한을 확인합니다. 윤곽선 임베딩이나 서브셋팅이 허용되지 않거나 권한을 확인할 수 없으면 임의로 다른 글꼴로 바꾸지 않고 오류를 반환합니다. [글꼴 임베딩 권한 및 이전 형식 글꼴의 제약](../font-embedding.md)을 참고하세요.

![Word vs Ream on page 1 of zh-10p](../assets/preview-word-vs-ream.png)

왼쪽은 Word `ExportAsFixedFormat`으로 낸 기준 PDF이고, 오른쪽은 `--font` 없이 기본 글꼴 해석을 사용한 Ream 릴리스 바이너리다. 두 페이지의 비공백 문자가 같으며 `zh-10p`는 14페이지 전부 페이지 수가 일치한다.

## 지원 범위

아래 상세 내용에는 이전 개발 단계의 검증 결과도 포함됩니다. 최신 검증 범위는 [영문 README](../../README.md#capabilities) 및 [변경 내역](../../CHANGELOG.md)을 참고하세요.

| 영역 | 지원 내용 |
|---|---|
| 문서 구조 | `sectPr`로 섹션별 용지 크기·여백·방향 변경, `docDefaults` 및 `basedOn`을 따라 상속되는 단락·글자·표 스타일. `keepNext` 체인은 아직 시작되지 않은 첫 문단에서 현재 페이지에 전체가 맞지 않을 때만 다음 페이지로 이동하며, 마지막 행에 `keepNext`가 있는 표와의 연결도 유지합니다. 문단 남부의 강제 쪽 나눔(페이지 유형 `w:br`)은 쪽 나눔 위치에서 정확히 텍스트를 분리하며, `w:contextualSpacing`은 기본 스타일을 사용하는 문단 사이에도 적용됩니다. 섹션 시작의 `w:type`은 `nextPage`, `continuous`, `oddPage`, `evenPage`를 지원합니다. `oddPage`/`evenPage`는 항상 새 페이지에서 시작하며 다음 페이지 번호의 홀짝이 맞지 않으면 머리글·바닥글이 없는 완전히 빈 과도 페이지(새 섹션의 페이지 기하 사용)를 한 장 삽입합니다. `evenAndOddHeaders`는 인쇄된 페이지 번호의 홀짝으로 머리글·바닥글 슬롯을 고르고, 첫 섹션이 `evenPage`로 시작하면 PDF 페이지를 늘리지 않고 인쇄 페이지 번호를 2로 이동하며, 문서 끝의 비연속 섹션 나누기 뒤에 본문 블록이 없는 빈 섹션이 있어도 해당 섹션 자체의 페이지를 머리글·바닥글과 함께 출력합니다. 페이지 번호 다시 시작이 없는 Word PDF 변환 프로브 36개(홀짝 섹션 나누기, 홀짝 머리글, 첫 섹션 번호 이동, 빈 섹션 사슬, 끝 빈 섹션)에서 36/36이 Word와 페이지 수 및 페이지 크기가 일치하고 95/95페이지의 비공백 문자 Dice가 100.00%입니다. `w:pgNumType`에서 `w:start`는 인쇄되는 `PAGE` 번호를 다시 시작하고(`start="0"`이면 `0` 출력) 물리적 과도 빈 페이지 없이 `oddPage`/`evenPage` 홀짝에 맞게 위로 조정합니다. `w:fmt`는 `decimal`, `lowerRoman`, `upperRoman`, `lowerLetter`(예: `z`, `aa`, `bb`), `upperLetter`, `decimalZero`를 지원하며 뒤따르는 섹션에서 생략하면 `decimal`로 돌아갑니다. 페이지를 공유하는 `continuous` 섹션은 `pgNumType`을 무시합니다. 머리글·바닥글에서 `NUMPAGES`는 십진수 물리적 총 페이지 수이고 `SECTIONPAGES`는 현재 섹션의 십진수 물리적 페이지 수이며, `titlePg`는 각 섹션 자체의 첫 페이지에서 첫 페이지 슬롯을 선택하고(이전 섹션과 페이지를 공유하는 `continuous` 섹션은 이전 섹션의 머리글·바닥글을 유지), `PAGEREF`는 기본적으로 대상 페이지의 쪽 번호 형식을 따르거나 `\* arabic`/`roman`/`ROMAN`/`alphabetic`/`ALPHABETIC` 스위치로 재정의할 수 있습니다. Word `ExportAsFixedFormat`과 비교한 결과 `pgNumType start` 홀짝 다시 시작 프로브 4개(10/10페이지)와 `pgNumType`/`titlePg`/`SECTIONPAGES`/`PAGEREF` 전용 프로브 26개(76/76페이지)가 모두 페이지 수가 일치하고 페이지별 비공백 문자 Dice가 100.00%이며, 끝 빈 섹션 프로브 8개(16/16페이지)도 모두 100.00%입니다. |
| 글자 스타일 | 라틴·CJK·다국어 run의 글자 크기, `w:color`(`auto`로 스타일 색상 상속 차단), 굵게, 기울임, `w:caps`, 밑줄, 취소선. 색상은 글리프 채움, 합성 굵게 윤곽선, 장식선에 모두 적용되며 실제 굵은/기울임 글꼴 파일이 있으면 우선 사용하고 없으면 PDF 윤곽선과 기울임 변환으로 보완합니다. `w:vertAlign` 위/아래 첨자는 글자를 실제로 그리는 페이스 슬롯을 따릅니다. Latin 슬롯은 반 포인트로 반올림한 65%를 쓰고 위 첨자 상승량은 `base - size`입니다. CJK 슬롯(`'中'` 글리프를 가진 DengXian·SimSun 등의 페이스)은 정수 포인트로 반올림한 본문 크기의 절반(최소 2 pt)을 쓰며, 위 첨자 상승량은 첨자 크기와 같고 아래 첨자 하강량은 `(round(base / 8) × 0.5).max(0.5)`이며 `vertAlign`만으로는 줄 상자를 키우지 않습니다. `w:position`(반 포인트, 양수는 위로)은 크기를 바꾸지 않고 `val/2` pt만큼 기준선을 이동합니다(`vertAlign` 상승량과 합산, 직접 `rPr`·단락 표시 `rPr`·문자 스타일 및 `0` 재정의 지원). 본문과 표 셀의 위치 지정 run이 있는 줄은 일반 글리프 반줄간격 상자와 이동 글리프 상자의 공통 봉투로 줄 높이를 정합니다. 그리드 비스냅 `auto`는 `(up + down - font_lh).max(0)`을 더하고, `atLeast`는 `max(spaced_min, up + down)`을 취하며, `multiple`은 배율 적용 높이에 봉투 초과분을 한 번만 더하고, 그리드 스냅 줄은 `up + down`을 그리드 피치 정수배로 올림하고, 페이지 수용 판정에는 텍스트 실점유 하단을 사용합니다. `lineRule="exact"`는 고정 줄 상자 높이 `H`를 유지하고 `docGrid` 스냅을 적용하지 않으며(`w:snapToGrid`와 무관), 본문·머리말·바닥글·표 셀의 일반 기준선을 줄 상자 상단 아래 `0.8 × H` 위치에 놓고 위치 지정 글리프는 여기서 `rise`만큼 이동합니다. |
| 타이포그래피와 문자 체계 | 글자별 CJK/라틴 슬롯 선택, `rFonts`와 `theme1.xml` `fontScheme`(`themeFontLang` 스크립트 글꼴 포함), 동아시아 금칙 규칙, `autoSpaceDE`/`autoSpaceDN`의 1/4 em 자동 간격. 커닝은 `<w:kern w:val="..."/>`이 설정되고 run의 반 포인트 크기가 `w:val` 이상일 때 수평 TrueType `kern` 형식 0 서브테이블에서 적용됩니다(`w:kern`이 없거나 `w:val`이 0이면 꺼짐). 본문 양쪽 정렬 줄은 상대 줄 너비 초과가 2.0% 이내인 범위에서 단어 사이 공백을 자연 너비의 75% 이상으로 압축합니다(표 셀은 1.8% 상대 범위 유지). |
| 표 | 표 스타일 `pPr` 간격 캐스케이드, `tblLook`으로 선택되는 `tblStylePr` 조건부 문자 서식과 셀 음영(`wholeTable`, 행/열 밴드, 첫/마지막 행과 열, 네 모서리 셀), `gridSpan`, `vMerge`, `nil`을 포함한 가장자리별 `tcBorders`, `tcMar`/`tblCellMar`, `trHeight`(`atLeast`/`exact`), `cantSplit`, `tblHeader` 머리글 행 반복.표 `tblInd` 위치는 `settings.xml`의 `compatibilityMode` 규칙을 사용하며(15 이상은 외곽 테두리 기준, 14 이하는 첫 셀 텍스트 기준), `w:tblPr/w:jc` 수평 정렬(`left`, `center`, `right`)을 지원합니다. 열 너비는 `w:tblLayout`을 따륩니다. `fixed`는 `tcW`와 `tblGrid` 기하를 사용하고 `auto`는 셀 콘텐츠 최소·선호 너비와 `tcW`, `tblW`, `tblGrid`, 병합 셀을 종합해 분배합니다. 셀 텍스트는 셀 너비에서 `max(왼쪽 여백, 왼쪽 테두리 절반)`, `max(오른쪽 여백, 오른쪽 테두리 절반)`과 문단 좌우 들여쓰기를 뺀 너비로 줄바꿈하며, 양쪽 정렬 셀 줄의 공백은 자연 너비의 75% 이상을 유지합니다. |
| 목록과 번호 매기기 | `word/numbering.xml`의 `abstractNum`/`num` 수준, `lvlOverride` 병합, `w:numPr` 레이블 템플릿, 들여쓰기와 `suff` 구분자. `decimal`, `decimalZero`, 대소문자 `Letter`, 대소문자 `Roman`, `ordinal` 형식을 지원합니다. |
| 간격과 페이지 나눔 | `w:spacing` `auto`/`atLeast`/`exact`, `docGrid`(`type="lines"`) 행 간격 스냅과 문단별 `w:snapToGrid` 설정, 미말이띄기·고아행 제어, `w:keepNext`·`w:keepLines` 페이지 유지, 같은 페이지 인접 문단 사이 `max(after, before)`, 왼쪽/중앙/오른쪽/양쪽 맞춤, 탭과 점선 리더. 생략된 `w:after`와 `w:line`은 `pPrDefault`가 있으면 해당 시드 기본값(문단 후 0 pt, 배수 1.0)을, 없으면 내장 기본값(문단 후 8 pt, `line="278"` 자동 줄 간격)을 적용하며, 정의되지 않았거나 단락이 아닌 `w:pStyle`은 기본 단락 스타일로 돌아갑니다. 캐스케이드 후에도 `w:sz`나 `w:rFonts`가 없으면 기본값은 `w:rPrDefault` 존재 여부에 따라 달라집니다. `w:rPrDefault`가 있으면 글자 크기 10 pt, 라틴 글꼴 Times New Roman이고, 없으면 11 pt, 라틴 글꼴은 테마 minor 라틴 서체(테마가 없으면 DengXian)이며 동아시아 글꼴은 테마 동아시아 매핑 또는 DengXian으로 돌아갑니다. 양쪽 맞춤 줄에서 마지막 단어가 조금만 너비를 초과하면 미리 줄을 바꾸는 대신 공백을 비율 내에서 적게 압축하며, 페이지를 넘는 표 행 분할은 셀 문단 안에 고아행/미망인행 제어를 적용합니다. |
| 머리글·바닥글과 필드 | 기본·첫 페이지·짝수/홀수 페이지 머리글과 바닥글(`titlePg`, `evenAndOddHeaders`), 본문이나 표 셀에서 참조된 각주를 참조 페이지 하단에 배치, 미주 영역(`endnotes.xml`)은 문서 끝·섹션 끝(`docEnd`/`sectEnd`), 섹션별 `endnotePr`(`numFmt`/`numStart`/`numRestart`) 및 페이지 넘김 계속 구분 문단 지원, `PAGE`·`NUMPAGES`·`PAGEREF` 필드. 각주·미주 표시(`footnoteReference`, `footnoteRef`, `endnoteReference`, `endnoteRef`)의 `w:vertAlign`은 강제 위 첨자가 아니라 run과 문자 스타일 캐스케이드에서 가져오며, `rStyle`(`FootnoteReference`/`EndnoteReference` 등)이나 직접 `vertAlign`으로 위 첨자가 지정되지 않으면 표시는 run 자체 크기로 주석 본문과 같은 기준선에 놓입니다. 인접한 각주 사이 간격은 앞 각주 마지막 단락의 `after`와 뒤 각주 첫 단락의 `before` 중 큰 값(`max(after, before)`)을 적용하고, 마지막 각주의 `after`도 아래쪽 정렬 각주 블록 높이에 포함됩니다. `endnotes.xml`에 구분선 단락이 없을 때 합성되는 기본 구분선 단락의 줄 상자는 본문 기본 단락 크기가 아니라 캐스케이드된 기본 글자 크기(`defaults.size_hp`: `rPrDefault`가 있으면 10 pt, 없으면 11 pt)로 정해집니다. 머리글·바닥글 `PAGE`는 `pgNumType` 다시 시작 및 형식을 따르고, `NUMPAGES`는 십진수 물리 총 페이지 수, `SECTIONPAGES`는 섹션의 십진수 페이지 수이며 `titlePg`는 각 섹션의 첫 페이지에 적용되고 `PAGEREF`는 `\* arabic`/`roman`/`ROMAN`/`alphabetic`/`ALPHABETIC` 스위치를 지원합니다. 머리글/바닥글의 VML 텍스트 워터마크(`v:shape`와 `v:textpath`, 클래식 전진 폭 맞춤 및 `fitpath` 잉크 맞춤)를 선택된 페이지마다 본문 영역 또는 페이지 중앙에 채우기 색과 투명도를 갖는 회전 텍스트로 그립니다. 머리글/바닥글의 떠 있는 DrawingML 도형(`wp:anchor`)은 그림, 채우기·외곽선이 있는 사각형, 직선 연결선, 단락 레이아웃과 세로 앵커가 있는 텍스트 상자를 그리며 페이지·여백·단·단락 기준 상자에 맞춰 배치합니다. 각 떠 있는 도형은 속한 머리글/바닥글 최상위 단락을 기록하여 여러 단락 앵커를 해당 단락의 줄 상자에 맞추며, 머리글 마지막 단락의 뒤 여백도 본문 회피 거리에 포함합니다. ellipse와 roundRect 프리셋을 3차 베지어 경로로 렌더링하며 roundRect의 기본 반경은 짧은 변의 1/6입니다. 레거시 VML rect/line, oval, roundrect도 읽고 DrawingML Choice를 VML 대체본보다 우선합니다. |
| 이미지 및 벡터 미디어 | JPEG 직접 임베딩, 회색조·알파·다양한 비트 깊이·인터레이스 PNG 지원. GIF의 첫 프레임, 지원되는 정적 SVG 경로 및 제한된 EMF와 placeable WMF를 네이티브 PDF Form XObject로 출력합니다. GDI 경로·클리핑·점선은 검증된 범위로 제한됩니다. |
| 네이티브 도형 및 차트 | 지원되는 차트 유형, WPS 도형, 텍스트 상자, 연결선, 인라인 개체, 페이지 기준 사각형/위아래 텍스트 배치. 지원 개체는 벡터 및 추출 가능한 텍스트를 유지합니다. |
| 구역의 단 | 같은 폭과 서로 다른 폭, 명시적 단/페이지 나누기, 지원되는 연속 구역의 단 균형 맞춤, 같은 폭의 단에서 각주와 이어지는 각주. |
| OMML 수식 | 분수, 위첨자/아래첨자, 근호, 행렬, n항 연산자, 일반 악센트, 함수, 극한, 왼쪽 위첨자/아래첨자. 가능한 경우 실제 OpenType MATH 변형 글리프 및 조립 글리프를 사용합니다. |
| PDF 출력 | FlateDecode 압축 콘텐츠 스트림을 사용하는 PDF 1.7. 실제로 글자를 그리는 서체 하나당 Type0 CID 서브셋 1개를 생성하고(`glyf` 윤곽, CFF는 TrueType 2차 곡선으로 변환) PostScript `BaseFont` 이름과 6글자 서브셋 접두사를 기록하며 URI·앵커 링크 주석을 지원합니다. |

**알려진 제약:** VBA 실행과 암호화된 패키지는 지원 범위 밖입니다. 변경 내용 추적의 렌더링, 임의 차트/DrawingML/GDI 기능, 복잡한 텍스트 배치·구역·표 조합, 일부 OMML 구조, 여러 문자 체계의 양방향 처리 및 문맥적 셰이핑은 아직 불완전합니다. `--strict`는 알려진 누락이나 미지원 레이아웃을 종료 코드 0이 아닌 값으로 보고하고 부분 PDF를 보존합니다. 종료 코드 0은 Word와의 완전한 일치를 보증하지 않습니다. [변경 내역](../../CHANGELOG.md)을 참고하세요.

검증된 지원 범위, 알려진 제약 및 `--strict`의 의미는 [DOCX 호환성 안내(영문)](../compatibility.md)를 참고하세요.

`w:hyperlink`은 텍스트 사각형 위에 URI 링크 주석을 만들고, 앵커 링크(`w:anchor`와 목차 북마크)는 북마크가 있는 페이지로 연결한다.

## 아키텍처

변환은 `ream-core/src`의 일직선 파이프라인으로 진행되며, 글꼴 로딩은 `lib.rs`가 통괄한다. 레이아웃은 OS 그래픽 API를 전혀 호출하지 않는다.

![Ream conversion pipeline](../assets/architecture.svg)

| 모듈 | 책임 |
|---|---|
| `container.rs` · `xml.rs` | `zip`(deflate 기능만 활성화)을 통한 ZIP 항목 읽기와 `quick-xml` 기반 XML 순회 헬퍼. |
| `doc.rs` | 본문, 표, 머리글·바닥글, 각주 XML을 run, 단락, 행, 섹션으로 파싱. |
| `styles.rs` · `theme.rs` | 스타일 캐스케이드(`basedOn` 체인, `docDefaults`, `tblStyle`의 `pPr`/`rPr` 및 `tblStylePr` 조건 계층)와 문자 체계별 `theme1.xml` 글꼴 구성 해석. |
| `model.rs` | 파서, 레이아웃 엔진, PDF 라이터가 공유하는 메모리상 문서 구조. |
| `numbering.rs` | `word/numbering.xml` 목록 번호 해석: 수준 조회, `lvlOverride` 병합, 카운터 상태, 레이블 템플릿, 숫자 형식과 문단 들여쓰기. |
| `font.rs` | 별칭 테이블, 프로세스 전체가 공유하는 글꼴 바이트 캐시와 메모이즈된 stem 인덱스, `rFonts` 폴리백, `themeFontLang` 스크립트 조회, 글꼴 면(face)별 `Metrics`(`em_height`, `ascent`, `descender`, `line_gap`). |
| `layout.rs` | 줄 나눔, 금칙 규칙, 그리드 스냅, 줄 간격과 양쪽 정렬, 페이지 분할, 표, 각주, 탭, 리더, 기준선 배치. |
| `subset.rs` | TrueType `glyf` 서브셋팅과 1/500 em 허용 오차의 CFF 3차 곡선→2차 곡선 변환(출력은 TrueType 윤곽선). |
| `image.rs` · `pdf.rs` | 래스터 이미지 디코딩, 제한적인 네이티브 벡터 미디어, PDF 1.7 리소스 및 콘텐츠 스트림, Type0 CID 임베딩과 링크 주석. |
| `chart.rs` · `math.rs` · `layout/math.rs` | 네이티브 차트 모델, OMML 파싱 및 글꼴 메트릭·변형·조립 글리프를 활용한 수식 레이아웃. |

### 설계 불변 조건

- **조걸부 2패스 레이아웃**: 첫 패스에서 북마크 페이지를 수집하고, `PAGEREF` 참조가 있을 때만 두 번째 레이아웃을 수행한다.
- **결정론적 반복 순서**: 글꼴 이름, 문자 집합, 사용된 글리프 ID를 모두 `BTreeSet`/`BTreeMap`에 넣어 순서를 고정한다. 18/18 수기 샘플에서 두 번 연속 실행한 PDF의 SHA-256이 일치했다.
- **작고 감사 가능한 의존성 범위**: 직접 크레이트 4개, `zip`은 `default-features = false`에서 `deflate`만 활성화, 워크스페이스 전역에서 `unsafe_code` 금지.

## 빠른 시작

### 빌드

CI 및 릴리스 빌드는 Rust **1.100.1**(edition 2021)을 고정합니다. 저장소 루트에서 실행합니다:

```sh
cargo build --release --locked
# target/release/ream (.exe on Windows)
```

릴리스 프로필은 `opt-level="z"`, LTO, `codegen-units=1`, `strip`, `panic="abort"`를 설정합니다. 로컬 Windows GNU/lld 빌드에서 비 ASCII 경로 링크 오류가 발생하면 추적하지 않는 `.cargo/config.toml`의 `target-dir`을 ASCII 경로로 지정할 수 있습니다. 일반적인 MSVC 제한이 아닙니다.

워크스페이스 버전과 일치하는 `v*` 태그는 네 가지 네이티브 빌드가 모두 검증된 후에만 아카이브를 게시합니다. 수동 워크플로는 빌드만 수행합니다. Linux x64 musl, Windows x64 MSVC, macOS ARM64/Intel 요구사항과 글꼴은 [영문 빠른 시작](../../README.md#quick-start)과 [플랫폼 검증](../release-readiness.md)을 참조하세요.

### CLI

```sh
ream convert input.docx output.pdf
ream convert a.docx b.docx c.docx --out-dir out --jobs 4
ream convert docs/ --out-dir out
ream parse input.docx
ream --help
ream --version
```

| 옵션 | 의미 |
|---|---|
| `--font <path>` | 기본 글꼴 파일(`.ttf`, `.ttc`, `.otf`). 우선순위는 `--font` > `REAM_FONT` 환경 변수 > OS별 후보 목록 순이다. |
| `--size <pt>` | 문서에 크기가 지정되지 않았을 때 쓰는 크기이며 기본값은 `10.5` pt다. |
| `--default-tab <pt>` | 문서에 기본 탭 간격이 없을 때 사용할 값(기본 36 pt, 420 twip을 사용하는 Word 환경은 `21`). 문서의 명시적 설정이 우선합니다. |
| `--single` | 모든 글자를 하나의 글꼴로 그린다(Word와 글리프 단위로 비교할 때 사용). |
| `--strict` | 알려진 누락이나 미지원 텍스트 레이아웃이 있으면 0이 아닌 종료 코드를 반환하며 확인용 부분 PDF는 보존합니다. |
| `--out-dir <dir>` | 일괄 변환 출력 디렉터리. 입력 파일을 여러 개 지정하거나 디렉터리를 입력할 때 필요하다. 디렉터리는 바로 아래 `.docx` 파일만 대상으로 하며 하위 디렉터리까지 재귀하지 않고 경로순으로 정렬한다. 같은 stem이 있으면 `name-2.pdf`, `name-3.pdf`로 저장해 덮어쓰기를 막는다. |
| `--jobs <n>` | 일괄 모드의 작업 스레드 수(`n >= 1`). 기본값은 사용 가능한 CPU 병렬도와 작업 수 중 더 작은 값이다. 단일 파일 `convert <input> <output>`은 기존처럼 단일 스레드로 실행된다. |

플랫폼 후보 파일은 다음 순서로 확인합니다. Windows는 DengXian / Microsoft YaHei / SimSun / SimHei, macOS는 PingFang / Hiragino Sans GB / Arial Unicode, Linux는 Noto Sans CJK / WenQuanYi Micro Hei / WenQuanYi Zen Hei입니다. `parse`는 PDF를 쓰지 않고 구조 통계(문단·표·run·문자 수·글꼴 이름·크기·색상)만 출력합니다.

일괄 모드는 한 프로세스 안에서 읽어들인 글꼴 바이트와 stem 조회 결과를 파일들끼리 공유한다. 결과 줄은 끝난 순서와 상관없이 입력 순서대로 출력된다. 어떤 입력이 실패하면 그 줄에 `ERR`을 출력하고 나머지 작업을 계속하며, 성공한 PDF는 지우지 않는다. 종료 코드: `0` 전부 성공, `1` 하나 이상 실패, `2` 인자 오류 또는 `.docx` 파일을 찾지 못함. `--strict`에서는 알려진 부분 변환도 실패(종료 코드 `1`)로 처리합니다. 지정하지 않으면 부분 변환에서 `0`이 반환될 수 있습니다. 허용되지 않은 글꼴 임베딩은 옵션과 무관하게 출력 전에 실패합니다.

이전 빌드의 출력 예시 (각 명령은 출력 건수와 단계별 밀리초 시간을 한 줄로 출력하며 아래는 보기 편하게 줄을 바꿨습니다. 실행마다 시간이 달라지므로 중앙값은 벤치마크 절을 참고하세요):

```text
$ ream convert samples/manual/zh-10p.docx out.pdf
pages=14 lines=392 glyphs=12572 tables=0 skippedTables=0 images=0 skippedImages=0 fonts=10
  font=91444 bytes pdf=92223 bytes  load=171.5ms(scan=9.2,read=105.4) parse=9.5ms layout=10.3ms
  subset=4.2ms write=23.3ms total=219.6ms
```

### 라이브러리로 사용

`ream-core`는 `convert`와 `parse_file`을 직접 공개한다. `font_path`에 유효한 `.ttf`, `.ttc`, `.otf` 경로를 넘기면 나머지 글꼴은 문서 선언과 시스템 글꼴 디렉터리에서 해석된다.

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

`ream_core::convert`는 문서·글꼴 슬롯·레이아웃 상태를 호출마다 독립적으로 보관하고 `unsafe` 코드를 사용하지 않는다. 여러 스레드에서 동시에 호출할 수 있으며, 같은 입력과 글꼴에 대해 순차 실행과 바이트 단위로 같은 PDF를 만든다:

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

글꼴 바이트(`Arc<[u8]>`, 256 MiB 이하 파일만 유지), stem에서 경로로의 조회 결과(조회 실패 포함)와 글꼴 디렉터리 인덱스는 프로세스마다 한 번만 만들어 호출들끼리 공유한다. 같은 파일을 처음 읽는 요청이 동시에 들어와도 디스크 읽기는 한 번만 실행한다. 캐시는 프로세스가 실행되는 동안 글꼴 파일과 디렉터리가 바뀌지 않는다고 가정하므로, 글꼴을 설치하거나 교체한 뒤에는 프로세스를 다시 시작해야 한다.

## 측정값

**이전 개발 빌드에서 Windows로 측정한 참고 수치입니다.** 현재 빌드의 측정값도, 플랫폼 간 비교 결과도 아닙니다. [영문 README의 최신 회귀 비교](../../README.md#benchmarks)에서 현재 수치와 한계를 확인하세요.

### 바이너리, 메모리, 출력 크기

| 항목 | 실측값 | 측정 기준 |
|---|---|---|
| 스트립된 릴리스 바이너리 | [최신 측정값](../../README.md#benchmarks) | 플랫폼 및 빌드에 따라 달라짐 |
| 직접 / 외부 일반 의존성 크레이트 수 | 4 / 16 | `cargo tree -p ream-core --edges normal`(`ream-core` 자체 제외) |
| 최대 상주 메모리(`zh-10p`) | 143.5 MB | `zh-10p`에서 예열 4회와 실측 10회 동안의 최대 `PeakWorkingSetSize`(기본 글꼴, 미리 로드한 굵기·기울임 글꼴 포함) |
| 프로세스 실제 경과 시간(수기 18개 샘플) | 180.8–285.8 ms | 샘플별로 예열 4회 후 실측 10회 실행한 프로세스 실시간 중앙값(프로세스 생성과 종료 포함) |
| 출력 `pdf` / 입력 `docx` 바이트 비율(중앙값 / 전체 합계) | 0.47 / 0.63 | 유효한 115개 코퍼스의 `pdf/docx` 바이트 비율(중앙값과 총합 비율). 파일당 최대 비율 4.80 |
| 프로세스 내 처리량(12스레드) | 76.9 docs/s | 136작업 묶음(문서 34개 × 4), Ryzen 5 5500U 12스레드 기준 최대 개인 메모리 513 MB, PDF는 1스레드와 바이트 단위 일치 |

### 단계별 소요 시간

| 샘플 | 페이지 / 글리프 | 글꼴 로딩(I/O) ms | 파싱 ms | 레이아웃 ms | 서브셋 ms | 쓰기 ms | 합계 ms |
|---|---|---|---|---|---|---|---|
| `zh-10p` | 14 / 12,572 | 174.0 (109.9) | 9.4 | 9.45 | 2.95 | 21.9 | **219.9** |
| `zh-toc` | 7 / 5,600 | 154.5 (20.1) | 3.1 | 3.55 | 0.7 | 5.2 | **167.2** |
| `zh-sections` | 5 / 2,349 | 176.3 (108.5) | 9.7 | 1 | 0.5 | 2.8 | **194.2** |
| `zh-table` | 2 / 1,067 | 174.2 (108.5) | 9.1 | 1.1 | 0.8 | 3.8 | **189.2** |
| `zh-sample` | 1 / 898 | 157.8 (16.8) | 0.5 | 0.6 | 3.15 | 9.6 | **172.3** |

Windows 기본 글꼴 해석(`--font` 미지정)에서 예열 4회 후 실측 10회의 중앙값입니다. 시간은 글꼴 로딩이 좌우하며, `load`에는 글꼴 인덱스와 서체 파일 읽기가 포함됩니다(괄호 안은 순수 디스크 읽기 시간). 14쪽 `zh-10p`의 레이아웃 단독 시간은 9.45 ms입니다. `total`은 엔진 전체 시간으로 별도 열에 없는 글꼴 범위 판정과 문자 슬롯 해석 시간도 포함합니다.

### 일괄 처리와 병렬 처리 측정

작업 부하는 문서 34개를 각각 4회 반복한 136회 변환(중국어 레이아웃 샘플 19개와 177페이지 문서를 포함한 코퍼스 문서 15개)이며, 환경은 Windows x86_64, AMD Ryzen 5 5500U(6코어·12스레드, 16 GB RAM)이다. 라이브러리 측정은 스레드 풀에서 `ream_core::convert`를 동시 호출한 값이다(기본 글꼴 `Deng.ttf`, 전체 글꼴 대체 활성). CLI 측정은 파일명이 모두 다른 `.docx` 136개에 대해 `ream convert <dir> --out-dir <dir> --jobs N`을 단계별로 새 프로세스에서 실행한 값이며 기본 글꼴 해석을 사용한다(`--font` 미지정). 수치는 워밍업 1회 후 2~4회 실행의 중앙값이고, 속도 향상 배율은 1워커 기준 실행 시간 비율이다:

프로세스 내 라이브러리 호출(`ream_core::convert`):

| 스레드 수 | 실행 시간 | 처리량(문서/초) | 최대 개인 메모리 | 속도 향상 |
|---|---|---|---|---|
| 1 | 4.78 s | 28.4 | 295 MB | 1.00× |
| 2 | 3.49 s | 38.9 | 365 MB | 1.37× |
| 4 | 2.98 s | 45.6 | 487 MB | 1.60× |
| 8 | 1.82 s | 74.6 | 514 MB | 2.63× |
| 12 | 1.77 s | 76.9 | 513 MB | 2.70× |

CLI 폴더 일괄 변환(`ream convert <dir> --out-dir <dir>`):

| `--jobs` | 실행 시간 | 처리량(파일/초) | 최대 개인 메모리 | 속도 향상 |
|---|---|---|---|---|
| 1 | 4.86 s | 28.0 | 295 MB | 1.00× |
| 2 | 3.00 s | 45.3 | 361 MB | 1.62× |
| 4 | 2.13 s | 64.0 | 482 MB | 2.28× |
| 8 | 1.91 s | 71.3 | 513 MB | 2.54× |
| 12 | 1.89 s | 71.9 | 513 MB | 2.57× |

위 모든 스레드 수에서 출력된 PDF는 바이트 단위로 동일했다(바이트 차이 0). 1스레드에서 작업당 평균 엔진 시간은 글꼴 2.7 ms, 파싱 11.9 ms, 레이아웃 7.2 ms, 서브셋 생성 1.0 ms, PDF 쓰기 10.6 ms(합계 33.4 ms)이다. 글꼴 바이트는 한 프로세스 안에서 파일마다 한 번만 읽으므로 12스레드의 최대 개인 메모리는 1스레드의 1.74배에 그친다. 물리 코어가 6개인 환경에서는 워커가 4~8개를 넘으면 XML 파싱, 레이아웃 힙 할당, 공유 L3 캐시 경합이 늘고 한 문서 안의 페이지 배치가 순차적으로 진행되므로 처리량 증가가 멈춘다. 단일 `.docx` 파일 남부 연산은 병렬로 나누지 않는다. 새 CLI 프로세스는 캐시가 찰 때까지 첫 글꼴 읽기 비용을 지불하므로, 많은 파일을 한 프로세스에 넘기는 편이 파일마다 프로세스를 새로 띄우는 것보다 빠르다.

### Word와의 일치도와 코퍼스

| 테스트 세트 | 결과 |
|---|---|
| 수기 회귀 스위트(Word 기준 PDF가 있는 18개) | 페이지 수가 Word와 일치: 18/18. 쪽별 공백 제외 문자 일치율 평균 **100.00%**(18/18개 문서가 모든 쪽에서 100.00%) |
| 공개 코퍼스(Apache POI / ClusterFuzz 128개 파일) | 유효한 PDF 변환 성공 **115**개(`pdf-fail=0`, 패닉 0건), ClusterFuzz 손상 압축 파일 **13**개를 ZIP EOCD/CDFH 파싱 단계에서 거부, 파일당 평균 엔진 시간 **156.1 ms** |
| Word 기준 PDF가 있는 코퍼스 하위 집합(15개) | **15/15** 페이지 수가 Word와 일치하며 문서 평균 비공백 문자 일치율 **100.00%**(`w:showingPlcHdr` 자리 표시자 콘텐츠 컨트롤이 시드 컨트롤 내용을 채택하는 `55966` 포함, 15/15 문서의 모든 페이지 Dice 100.00%) |
| `bug65649` (`sectPr` 15개, 표 21개) | **177/177** 페이지; 6개 섹션 제목(`ЛОКАЛЬНАЯ СМЕТА № 1–6`)이 모두 Word와 정확히 같은 페이지(22, 35, 53, 70, 78, 88페이지)에서 시작합니다. 페이지별 문자 일치율 평균 **100.00%**(177/177페이지가 100.00%)이며, 6개 각주(표 안의 1개 포함) 모두 Word와 같은 페이지에 놓입니다 |
| 출력 결정론(PDF의 SHA-256) | 기본 글꼴에서 연속 두 번 실행한 결과의 SHA-256 바이트 일치 **18/18** |

![Detail crops](../assets/detail-crops.png)

### 재현 방법

```sh
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test --release --all
cargo build --release
target/release/ream convert samples/manual/zh-10p.docx out.pdf
```

`cargo build --release`로 빌드한 뒤 `target/release/ream`(Windows는 `target/release/ream.exe`)을 실행하세요. 문자 일치율은 Ream PDF 각 페이지에서 추출한 비공백 문자 다중집합과 `samples/word-ref/manual/`에 추적된 대응 Word 참조 PDF 페이지의 비공백 문자 다중집합 사이의 Sørensen–Dice 지수입니다. 페이지 수 일치는 참조 PDF가 있는 18개 수기 샘플의 페이지 수가 모두 같은지로 판정합니다(`zh-scripts.docx`는 해당 이전 빌드에서는 아랍어 및 인도 문자 복합 셰이핑을 다루지 않았으므로 참조 PDF가 없음). 시간은 릴리스 바이너리를 4회 예열한 뒤 10회 측정한 중앙값입니다. Git에 추적되지 않는 공개 코퍼스 파일명 목록은 `samples/corpus.txt`에 있으며 (`apache/poi` 저장소 `test-data/document`의 `trunk` 브랜치 파일들로 `samples/corpus/`에 남겨 받음), `samples/word-ref/corpus/`의 15개 로컬 Word 참조 PDF는 선택 사항입니다. 샘플별 검증 동작은 `samples/README.md`에 정리돼 있습니다.

## 글꼴

글꼴은 문서나 run 단위가 아니라 글자별로 해석된다.

1. **문서 선언**: run의 `w:rFonts`를 시작으로 `rStyle`/`pStyle` 체인과 `docDefaults`에서 상속받고, 이후 `theme1.xml`의 `fontScheme`(`latin`, `ea`, `<a:font script="Hans|Hant|Jpan|Hang">`)으로 넘어간다.
2. **테마 스크립트 언어**: `a:ea`가 비어 있으면 `w:themeFontLang`의 `w:eastAsia`에 따라 `<a:font script="...">`를 고른다(`ja` → `Jpan`, `ko` → `Hang`, `zh-TW`/`zh-HK`/`zh-MO` → `Hant`, `zh` → `Hans`). `Hans`는 중국어 폴리백에만 적용된다.
3. **글꼴 이름에서 파일과 변체로**: 한중일·라틴 별칭(`宋体`, `微软雅黑`, `ＭＳ 明朝`, Times, Arial, Calibri 등)을 먼저 파일명 stem으로 매핑한 뒤 지연 생성된 디렉터리 인덱스로 시스템 글꼴 폴터를 검색합니다. 굵게·기울임·굵은 기울임 파일(`bd`/`b`/`bold`, `i`/`it`/`italic`, `bi`/`z`/`bolditalic` 명명이며 OS/2와 head 테이블 플래그로 검증)을 기본 서체와 함께 미리 로드합니다.
4. **글리프 범위와 문자 체계별 대체**: 선택한 서체에 없는 글자는 보조 서체, 플랫폼 한자 서체(Windows의 Microsoft YaHei와 SimSun), 필요 시 로드하는 문자 체계별 서체(한글, 태국어, 데바나가리, 히브리어, 아랍어, 기호) 순으로 대체합니다. `msmincho.ttc`가 없는 시스템의 `MS Mincho`는 MS Gothic을 범위 판정에만 써서, 범위 안의 한자는 SimSun 명조 윤곽으로 그리고 MS Gothic 범위 밖의 간체 전용 한자는 바로 Microsoft YaHei로 그립니다.

- 같은 run의 한자와 라틴 문자·숫자는 서로 다른 글꼴 면을 쓸 수 있고 각자의 메트릭이 계산에 반영된다. 라틴 전용 글꼴이 지정된 run의 한자는 플랫폼 한자 글꼴로 그려지며 그 메트릭이 줄 높이를 정한다.
- `autoSpaceDE`와 `autoSpaceDN`에 따라 한자와 라틴 문자·숫자 사이 양쪽에 각각 1/4 em 간격을 넣으며, 단락별로 끌 수 있다.
- 글꼴이 선언한 `lineGap`은 CJK 글꼴의 줄 높이에서 제외한다(`base_lh = em_height × 1.298`). 라틴 글꼴은 `em_height + line_gap`을 쓴다(Times 계열에서 약 `1.15` em).
- CFF 윤곽선 글꼴(Linux의 Noto CJK, macOS의 PingFang)에는 `glyf` 테이블이 없다. 서브셋팅 시 3차 곡선을 1/500 em 허용 오차로 2차 곡선으로 바꾸므로, 임베드된 서브셋은 순수 TrueType 상태로 고배율 확대에서도 부드럽게 유지된다.
- 실제 굵은·기울임·굵은 기울임 윤곽은 자체 폭으로 진행하며 합성 플래그를 갖지 않습니다. 대응하는 실제 변체가 없는 서체는 굵게에 PDF 채움+선 그리기(`2 Tr`, 선 두께 `size/35` pt)를, 기울임에 0.21 텍스트 행렬 기울임 변환을 적용합니다. 글자를 실제로 그린 슬롯에만 글꼴 사전을 만들고 PostScript `BaseFont` 이름과 결정론적인 6글자 서브셋 접두사를 붙입니다.

## 페이지 분할 모델

줄 높이는 글꼴 메트릭과 `w:spacing`만으로 계산되며 어떤 그래픽 표면에도 의존하지 않는다.

| 규칙 | 공식 |
|---|---|
| 단일(`auto` 1.0배) | 글꼴 면(face)별 `base_lh`: CJK 면은 `1.298 × (ascender − descender) / upem`, 라틴 면은 `(ascender − descender + lineGap) / upem` |
| 배수(`auto` `m`배) | `min(snap(f) × m, snap(f × m))` (`f = base_lh × size`이며, `docGrid`가 없으면 `snap`이 항등 함수가 되어 `f × m`과 같다) |
| 최소(`atLeast`) | `max(포인트 값, 단일 줄 높이)`(pt). `docGrid`를 무시하고 적용한다 |
| 정확히(`exact`) | `포인트 값`(pt). `docGrid`를 무시하고 적용한다 |

- **행 내 최대 글꼴 기준**: 한 줄의 자연 높이는 행 안 글리프들의 `size × base_lh` 최댓값을 따라가므로 CJK 단락 속 라틴 전용 줄은 더 짧아진다. 빈 단락의 크기는 단락 표시(`w:pPr/w:rPr`)에서 가져온다.
- **`docGrid`(`type="lines"`)**: `snap`은 다음 정수 배수 `linePitch`로 올림한다. 18 pt 그리드에서 11 pt SimSun의 단일·1.5배·2배 줄 간격은 각각 18, 27, 36 pt로 나아간다. 15.55 pt 그리드의 10.5 pt Microsoft YaHei는 세 배율 모두에서 2피치(31.1 pt)를 차지한다. `w:type` 없이 `linePitch`만 있는 `docGrid`는 스냅하지 않는다.
- **페이지 분할**: 미말이띄기·고아행 제어는 분할 앞뒤로 최소 2줄씩 남깁니다. `w:keepLines`는 한 쪽에 다 들어가는 문단을 다음 쪽으로 통째로 옮기고, `w:keepNext`는 문단 마지막 줄을 다음 블록 첫 줄과 묶습니다. 다음 문단이 자체 `keepNext`·고아행 규칙 때문에 현재 쪽에 한 줄도 놓이지 못하면 현재 문단도 함께 옮기는지 예측하되, 실제로 함께 옮겼을 때 배치가 개선될 때만 발동해 `keepNext`가 거의 모든 문단에 설정된 문서가 연쇄적으로 빈 쪽을 만들지 않도록 합니다. 같은 쪽 인접 문단 간격은 `max(prev.after, next.before)`입니다. `w:pageBreakBefore`는 문단을 새 페이지 맨 위에서 시작하며(이미 페이지 맨 위에 있으면 추가 분할하지 않음), 첫 줄 위에는 `max(0, w:before - 이전 문단 w:after)` 간격을 유지하고 표 셀 안에서는 무시됩니다.
- **표 페이지 나눔**: `cantSplit` 또는 `exact` `trHeight`가 없는 행은 셀 위아래 여백을 뺀 남은 공간 안에서 줄 단위 경계로 나뉩니다(한 쪽에 다 들어가지 않으면 행 전체가 다음 쪽으로 이동). 페이지에서 행의 첫 조각이 남은 줄이 있는 모든 셀에 최소 1줄씩 담지 못하면 첫 줄을 중간에서 자르지 않고 조각 전체를 다음 쪽으로 옮기며, 한 줄 높이가 한 쪽의 본문 영역보다 크더라도 레이아웃이 항상 끝나도록 셀마다 1줄씩 진행합니다. 선두 `tblHeader` 행은 매 쪽에 반복됩니다. 표 스타일 `pPr`의 `before`/`after`와 줄 간격은 단락이나 `pStyle`이 같은 속성을 선언하지 않는 한 `docDefaults`를 덮어쓰며, 셀 마지막 단락의 `after`는 행 높이에 더해집니다.
- **탭과 기준선**: `w:leader="dot"`는 페이지 원점 `x=0`에 고정된 간격 `round(advance × 20) / 20` pt의 격자 위에 점을 배치하며 끝이 목표 위치를 넘지 않는 점만 찍습니다. `docGrid` 밖의 `auto` 줄 간격에서는 기준선을 줄 상자 위쪽에서 `ascent + (font_lh − ascent − descent) / 2` 아래에 두어 배수 줄 간격의 추가 여백이 기준선 아래로 걸리게 합니다. `docGrid`(`type="lines"`) 아래에서는 em 상자를 스냅된 줄 높이의 가울데에 배치합니다. 표 셀의 기준선은 줄 상자 위쪽에서 `max((font_lh + ascent − descent) / 2, ascent)` 아래입니다.

## 알려진 차이

| 영역 | 현황 |
|---|---|
| 미주(Endnote) | 문서 끝(`docEnd`)과 섹션 끝(`sectEnd`) 배치를 모두 모델링합니다(배치는 `settings.xml`의 `endnotePr/pos`에서, `sectEnd`의 `numFmt`/`numStart`/`numRestart`는 각 섹션의 `sectPr/endnotePr`에서 가져옴). 구분 문단, 넘침 페이지의 `continuationSeparator` 계속 구분 문단, 무관한 기본 문단 스타일이 아닌 미주 문단 스타일 체인을 따르는 `widowControl`을 지원합니다. 미주 표시(`endnoteReference`, `endnoteRef`)의 `w:vertAlign`은 run과 문자 스타일 캐스케이드에서 가져오며, CJK 슬롯의 위 첨자 표시는 반 포인트 단위 50%로 축소됩니다(DengXian 표시는 5.0/5.5 pt로 Word의 5.04/5.52 pt에 대응하고 `c8_contsep_custom` 상대 상승량 차이는 0.05 pt 이내). `endnotes.docx`에서는 Word와 Ream 모두 1페이지이며 단어 Dice는 100%입니다. 마지막 본문 줄 기준선에 대한 미주 첫 줄 오프셋 차이는 0.07 pt, 선 위치 차이는 0.00 pt입니다. 배치·번호·넘침 대상 프로브 21개에서 21/21의 페이지 수가 Word와 일치하고 총 58페이지 모두 페이지별 문자 다중집합 Dice 100.00%를 기록합니다. 사용자 지정 `continuationSeparator`에서 `<w:continuationSeparator/>` 앞의 후행 공백은 글꼴의 공백 진폭이 아니라 각각 반 em씩 선 시작 위치를 진행합니다. 8–24 pt 크기와 4개 서체에 걸친 Word 내보내기 프로브 20개에서 선 시작 위치가 Word와 0.07 pt 이내로 일치합니다. 미주 구분 문단(첫 구분과 `continuationSeparator`)은 `docGrid` 격자 스냅 대상이 아니며, `w:snapToGrid="0"`을 명시한 미주는 연속 페이지의 첫 미주에서도 자연 줄 높이를 유지합니다. Word 내보내기 격자 프로브 8개(줄 간격 15–21 pt, 미주 10–12 pt, 스냅·비스냅 미주)에서 구분선은 Word와 0.08 pt 이내, 첫 미주 기준선은 0.16 pt 이내로 일치하고 페이지 수도 8/8 일치합니다. |
| 자리 표시자 콘텐츠 컨트롤(`w:sdt`) | 자리 표시자가 아닌 `w:sdt` 컨트롤은 저장된 `sdtContent` 런을 렌더링합니다. `word/glossary/document.xml`이 있으면 `w:showingPlcHdr`가 켜져 있고(`w:val`이 `0`/`false`/`off`/`no`가 아님) `w:placeholder/w:docPart` 이름이 `w:docParts/w:docPart/docPartPr/w:name`에 등록된 리프 컨트롤에 Word의 열기 시 자리 표시자 해석이 적용됩니다. `docPart`별 첫 번째 적격 리프가 시드 콘텐츠가 되어 자기 내용을 유지하고, 이후에 오며 현재 스토리 문자 위치가 본문 마지막 리프의 원래 콘텐츠 시작 위치 이하인 적격 리프는 시드의 `sdtContent` 하위 노드(문자 서식, 스타일, 줄 바꿈 포함, 인라인/블록 불일치는 조정)의 깊은 복사본으로 대첩니다. 중첩 컨테이너 `sdt`의 바깥 틀은 그대로 두고 안쪽 리프가 자신의 위치에서 참여하며, 표 내 컨트롤과 여러 단락으로 된 블록 컨트롤도 Word의 문자 위치 모델을 따릅니다. glossary의 `docPart`와 일치하지 않거나 `word/glossary/document.xml`이 없는 문서의 `w:showingPlcHdr` 컨트롤은 저장된 `sdtContent`를 렌더링합니다. `w:dataBinding` XML 바인딩 값과 기타 `w:sdt` 동작은 해석하지 않습니다. |
| 표 열 너비 | 고정 너비 수기 표(`zh-table`, `zh-table2`)의 세로 테두리는 Word와 0.15 pt 이내로 일치합니다. 호환 모드별 `tblInd`와 `w:jc` 배치로 `bug65649` 100쪽 테두리 편차는 0.18–0.33 pt, 중앙 정렬 표의 바깥 테두리 편차는 0.12 pt 이하입니다. 콘텐츠 기반 자동 맞춤(`tblLayout="auto"`)은 셀 콘텐츠 최소·선호 너비와 `tcW`(`dxa`/`pct`), `tblW`, `tblGrid` 비율을 함께 고려해 열 너비를 계산합니다. 셀 여백이 일치하는 조건에서 73개 자동 레이아웃 프로브 모두 열 테두리 위치가 Word와 1 pt 이내(최대 0.67 pt), 73개 모두 3 pt 이내로 일치합니다. 병합 셀(`dxa` 병합은 부족분만큼 마지막 열을 올리고 자동 병합은 대상 열을 비례 확대), 백분율·자동 혼합 열, 전체 백분율 자동 표도 같은 모델을 따르며, 별도 39개 병합 셀 프로브는 Word가 저장한 `gridCol` 너비와 0.1 pt 이내, 20개 `tblInd` 프로브는 왼쪽 테두리가 Word와 0.3 pt 이내로 일치합니다. |
| 바닥글 기준선 | 바닥글의 마지막 줄 상자 바닥은 `pgMar.footer`에 정렬됩니다. Word와의 기준선 차이(페이지 상단에서 아래로 y 차이, Ream 빼기 Word)는 `zh-header`와 `zh-header-logo` −0.19 pt, `zh-sections` −0.13~−0.15 pt, `zh-first-even` −0.09 pt입니다. |
| 텍스트 워터마크 | VML 텍스트 워터마크(`v:shape` 내 `v:textpath`)를 채우기 색과 투명도가 있는 회전 텍스트로 그리며, 본문 영역 또는 페이지 중앙에 배치하고 클래식 방식(도형 높이와 전진 폭) 또는 `fitpath`(글리프 잉크 상자)에 맞춰 크기를 조정합니다. |
| 머리글/바닥글 도형 | 단락 기준 앵커는 머리글/바닥글 최상위 단락별로 추적되며 줄 상자 오프셋과 Word의 단락 정렬 맨 위 의미를 지원합니다. 머리글 마지막 단락의 뒤 여백은 본문 회피 거리에 포함됩니다. 머리글/바닥글 파트의 떠 있는 DrawingML 도형(`wp:anchor`)은 그림(시계 방향 회전과 `a:srcRect` 자르기), 사각형(`rect`, 단색 채우기·외곽선·투명도·회전 포함), 직선 연결선(`line`), 텍스트 상자(여백과 세로 앵커가 있는 단락 레이아웃)를 렌더링하며, 앵커는 오프셋 또는 정렬(`wp:effectExtent` 포함)로 페이지·여백·단·단락 기준 상자에 맞춰 계산됩니다. 채우기와 외곽선 색은 `srgbClr`, 테마 `schemeClr`(`tx1`/`bg1`/`tx2`/`bg2` 별칭 포함), `sysClr`을 해석하고 `tint`, `shade`, `lumMod`/`lumOff`, `satMod`/`satOff`, `alpha`를 적용합니다. 그 밖의 프리셋 도형과 변환 조합은 제한적으로 지원됩니다. 레거시 VML rect/line, oval, roundrect는 검증된 범위에 포함됩니다. |
| 페이지를 가로지르는 세로 병합 셀 | 페이지 하단을 넘는 `vMerge` 셀의 줄은 다음 페이지의 첫 번째 연속 행에서 이어집니다. 페이지를 가로지르는 세로 정렬과 행 간격은 하나의 교차 페이지 병합 상자가 아닌 행 슬라이스별로 결정됩니다. |

숫자 번호 샘플 이름(`bug65649`, `55966`)은 외부 코퍼스 목록 [samples/corpus.txt](../../samples/corpus.txt)의 파일 이름(Apache POI `test-data/document`)을 가리키며, `zh-*` 이름은 [samples/README.md](../../samples/README.md)에 색인된 수동 픽스처를 가리킵니다.

## 기여하기

빌드 설정, 샘플 재생성 규칙, 코딩 규약(주석과 CLI 출력은 영어, `unsafe` 금지)과 CI 검사 항목은 [CONTRIBUTING.md](../../CONTRIBUTING.md)을 참조하세요.

보안 문제 신고는 [SECURITY.md](../../SECURITY.md), 커뮤니티 행동 강령은 [CODE_OF_CONDUCT.md](../../CODE_OF_CONDUCT.md), 릴리스 및 미릴리스 변경 사항은 [CHANGELOG.md](../../CHANGELOG.md)에 있습니다.

각 수기 `.docx` 샘플이 개별적으로 검증하는 동작 목록은 [samples/README.md](../../samples/README.md)에 있습니다.

## 라이선스

MIT 또는 Apache-2.0 듀얼 라이선스이며 둘 중 하나를 선택할 수 있다. 전문은 다음 파일에 있다: [LICENSE-MIT](../../LICENSE-MIT) · [LICENSE-APACHE](../../LICENSE-APACHE)<br>
Copyright (c) 2026 Tan Lei

## Star history

<div align="center">

[![Star history](https://api.star-history.com/svg?repos=tanlei888/ream&type=Date)](https://github.com/tanlei888/ream/stargazers)

</div>
