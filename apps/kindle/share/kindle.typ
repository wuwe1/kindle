// Kindle Oasis 3 的页面。像素尺寸由 kindle 命令传入（定义在 crates/kindle-api：文档页是屏幕减去
// 阅读页顶部的 header，壁纸是整屏）。kindle 命令用 --ppi 300 渲染，1pt = 300/72 像素，
// 所以下面的尺寸就是屏幕的物理尺寸，字号即实际看到的大小。
#let page-width = int(sys.inputs.page-width) * 1pt * 72 / 300
#let page-height = int(sys.inputs.page-height) * 1pt * 72 / 300

// 标题的纯文本（目录用）：去掉粗体、代码等格式，公式丢掉
#let plain(it) = if type(it) == str { it } else if it.has("text") { it.text } else if it.has("children") {
  it.children.map(plain).sum(default: "")
} else if it.has("body") { plain(it.body) } else if it.func() == [ ].func() { " " } else { "" }

// 墨水屏只有 16 级灰度，太浅的灰会直接变白，所以背景灰不浅于 luma(235)。
#let kindle(bare: false, doc) = {
  if bare {
    set page(width: page-width, height: page-height, margin: 0pt)
    doc
  } else {
    set page(
      width: page-width,
      height: page-height,
      // 页码和标题在 Kindle 的 header 里，页面不再放页脚
      margin: (x: 16pt, top: 12pt, bottom: 16pt),
    )
    // 语言由 kindle 命令按正文判断（render.rs 的 detect_lang）。英文文档用 Source Sans 3 打头：
    // Noto Sans CJK 的英文字形本来就来自 Source Sans，字样不变，但它的撇号和引号是全角的，
    // 英文里会排成 `didn ’t`（2026-12-13 实测）。中文文档仍由 CJK 字体打头，中文引号保持全角
    // （不能写成 if 里各自 set：set 规则只在所在的块里生效）
    let lang = sys.inputs.at("lang", default: "zh")
    set text(
      font: if lang == "en" { ("Source Sans 3", "Noto Sans CJK SC", "Noto Emoji") } else { ("Noto Sans CJK SC", "Noto Emoji") },
      lang: lang,
      region: if lang == "zh" { "cn" } else { none },
      size: 10pt,
    )
    set par(leading: 0.8em, spacing: 1.2em, justify: true)
    show heading: set block(above: 1.3em, below: 0.7em)
    show heading.where(level: 1): set text(size: 14pt)
    show heading.where(level: 2): set text(size: 12pt)
    show heading.where(level: 3): set text(size: 10.5pt)
    // 彩色语法高亮转成灰度后浅色字会发虚，墨水屏上统一用黑字
    set raw(theme: none)
    show raw: set text(font: ("JetBrains Mono", "Noto Sans CJK SC", "Noto Emoji"), size: 8pt)
    show raw.where(block: true): it => block(fill: luma(235), inset: 6pt, radius: 2pt, width: 100%, it)
    show raw.where(block: false): it => box(fill: luma(235), inset: (x: 2pt), outset: (y: 2pt), radius: 1pt, it)
    set table(stroke: 0.5pt + luma(100), inset: 3pt)
    // 图片铺满版心宽度：屏幕只有 4.2 英寸宽，论文插图按原始尺寸放太小（实测）
    set image(width: 100%)
    // 论文里的表格常有 8 列以上，正文字号放不下
    // 窄列里两端对齐会把单词挤到相邻单元格上（实测表头重叠），表格内不对齐
    show table: set text(size: 8pt)
    show table: set par(justify: false)
    show table.cell.where(y: 0): set text(weight: "bold")
    show link: underline
    show quote.where(block: true): it => block(inset: (left: 8pt), stroke: (left: 1.5pt + luma(120)), it.body)
    set list(indent: 0.5em)
    set enum(indent: 0.5em)
    // 目录：每个标题的级别、文字、所在页（从 0 起），kindle 命令排完后用 typst eval 读出来
    // 随推送交给 Kindle。metadata 不占版面，不会多出页
    // 标签要贴在 metadata 上（context 里面），贴在 context 外面查到的是 context 元素
    context [#metadata(query(heading).map(h => (
      level: h.level,
      title: plain(h.body),
      page: h.location().page() - 1,
    ))) <kindle-outline>]
    doc
  }
}
