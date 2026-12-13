// pandoc 的 typst 模板：只输出正文，版式由 kindle.typ 负责。
// 下面两个定义来自 pandoc 默认模板（pandoc -D typst），正文里会用到。
#let horizontalrule = line(start: (25%, 0%), end: (75%, 0%), stroke: 0.5pt + luma(100))

#show terms: it => {
  it.children
    .map(child => [
      #strong[#child.term]
      #block(inset: (left: 1.5em, top: -0.4em))[#child.description]
    ])
    .join()
}

$body$
