-- kindle 命令的 pandoc 过滤器（转 Typst 之前），见 apps/kindle/src/render.rs。
-- 元数据：srcdir（源文件目录）、workdir（临时目录）、mathfile（行内公式原文，JSON 数组）。
--
-- 0. 行内公式占位符（U+E000 序号 U+E001）换回 Math，原因见 render.rs 的 protect_inline_math。
-- 1. 图片：相对路径改成绝对路径（typst 以 / 为根编译，正文在临时目录里）；
--    远程图片下载到 workdir（typst 不联网）。下载失败换成一行说明。
-- 2. 原始 HTML 表格（arXiv 转来的论文常见，带 rowspan/colspan）交给 pandoc 的 HTML 读取器
--    解析成真正的表格；否则 Typst 输出会把原始 HTML 整个丢掉。
-- 3. 空表格（只有空单元格）删掉。
-- 4. texmath 不认识的写法会让整个公式原样显示 TeX 源码，先改写：arXiv HTML 残留的排版命令
--    （\centering、\rm、\vskip-2.8pt、\textsubscript）和引号（`` "）。
local srcdir, workdir = "", ""
local maths = {}
local MATH = "\u{E000}(%d+)\u{E001}"
local fetched = 0

local ext_of = {
  ["image/png"] = "png", ["image/jpeg"] = "jpg", ["image/gif"] = "gif",
  ["image/svg+xml"] = "svg", ["image/webp"] = "webp",
}

local function fetch(url)
  -- 偶尔会失败（实测同一篇论文两次渲染，一次 21 张图下载失败、一次全成功），重试几次
  local ok, mime, contents
  for _ = 1, 4 do
    ok, mime, contents = pcall(pandoc.mediabag.fetch, url)
    if ok then break end
  end
  if not ok then return nil, tostring(mime) end
  local ext = ext_of[(mime or ""):match("^[^;]+")]
  if not ext then return nil, "不支持的图片类型 " .. tostring(mime) end
  fetched = fetched + 1
  local path = string.format("%s/img-%03d.%s", workdir, fetched, ext)
  local f = assert(io.open(path, "wb"))
  f:write(contents)
  f:close()
  return path
end

local function has_text(tbl)
  return pandoc.utils.stringify(tbl):match("%S") ~= nil
end

return {
  {
    Meta = function(m)
      srcdir = pandoc.utils.stringify(m.srcdir or "")
      workdir = pandoc.utils.stringify(m.workdir or "")
      local f = io.open(pandoc.utils.stringify(m.mathfile or ""), "r")
      if f then
        maths = pandoc.json.decode(f:read("a"))
        f:close()
      end
    end,
  },
  {
    Str = function(el)
      if not el.text:find(MATH) then return nil end
      local out, pos = {}, 1
      for s, n, e in el.text:gmatch("()" .. MATH .. "()") do
        if s > pos then table.insert(out, pandoc.Str(el.text:sub(pos, s - 1))) end
        table.insert(out, pandoc.Math("InlineMath", maths[tonumber(n) + 1]))
        pos = e
      end
      if pos <= #el.text then table.insert(out, pandoc.Str(el.text:sub(pos))) end
      return out
    end,
    -- 占位符落进了代码（行内代码、缩进式代码块里的 $`…`$）：还原成原文
    Code = function(el)
      el.text = el.text:gsub(MATH, function(n) return "$`" .. maths[tonumber(n) + 1] .. "`$" end)
      return el
    end,
    CodeBlock = function(el)
      el.text = el.text:gsub(MATH, function(n) return "$`" .. maths[tonumber(n) + 1] .. "`$" end)
      return el
    end,
    RawBlock = function(el)
      if el.format == "html" and el.text:match("<table") then
        return pandoc.read(el.text, "html").blocks
      end
    end,
  },
  {
    Table = function(el)
      if not has_text(el) then return {} end
    end,
    Math = function(el)
      el.text = el.text:gsub("\\@add@centering", ""):gsub("\\centering", ""):gsub("\\rm{", "\\mathrm{")
        :gsub("\\vskip%s*%-?[%d.]+%a%a", ""):gsub("\\textsubscript{", "_{")
        -- texmath 不接受数学里的 "（实测）；'' 不动，它在数学里是二阶导数（f''）
        :gsub("``", "\\text{“}"):gsub('"', "\\text{”}")
      return el
    end,
    Image = function(el)
      if el.src:match("^https?://") then
        local path, err = fetch(el.src)
        if not path then
          io.stderr:write("kindle: 图片下载失败 " .. el.src .. "：" .. err .. "\n")
          return pandoc.Emph({ pandoc.Str("[图片下载失败：" .. el.src .. "]") })
        end
        el.src = path
      elseif not el.src:match("^/") then
        el.src = srcdir .. "/" .. el.src
      end
      return el
    end,
  },
}
