# Fonts

The fonts rinpdf sets text in. It embeds the glyphs a document uses in its
PDF. Each font is under the SIL Open Font License 1.1; its licence is beside it.

| File | Font | Version | Source |
|---|---|---|---|
| `STIXTwoText-*.ttf` | STIX Two Text | 2.13 b171 | <https://github.com/stipub/stixfonts>, `fonts/static_ttf` |
| `STIXTwoMath-Regular.ttf` | STIX Two Math | 2.13 b171 | <https://github.com/stipub/stixfonts>, `fonts/static_ttf` at tag `v2.13b171` |
| `NotoSansMono-Regular.ttf` | Noto Sans Mono | 2.014 | <https://github.com/notofonts/notofonts.github.io>, `fonts/NotoSansMono/unhinted/ttf` |
| `NotoSerifCJKjp-*.otf` | Noto Serif CJK JP | 2.003 | <https://github.com/notofonts/noto-cjk>, `Serif/OTF/Japanese` |

STIX Two Text and Noto Sans Mono cover Latin (Vietnamese included), Greek
and Cyrillic. Noto Serif CJK covers Chinese, Japanese and Korean, drawing
characters the three share in their Japanese forms; text takes from it the
characters the others lack. STIX Two Math sets formulas: its MATH table
gives the sizes and distances rinpdf lays them out by.
