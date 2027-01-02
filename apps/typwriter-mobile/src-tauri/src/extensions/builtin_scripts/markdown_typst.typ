// Markdown -> Typst converter written in pure Typst scripting.
//
// Architecture:
//   - Pre-pass collects reference link definitions (`[id]: url`) and footnote
//     definitions (`[^id]: body`) outside fenced code blocks.
//   - Line-based block parser handles fenced code blocks (`` ``` `` / `~~~`),
//     display math blocks (`$$`), ATX & Setext headings, horizontal rules,
//     nested blockquotes (plus GitHub/Obsidian callouts), GFM pipe tables
//     (with alignment), unordered/ordered/task lists, and paragraphs.
//   - Single-pass O(N) inline parser handles escapes, code spans, math spans,
//     common HTML tags & autolinks, images, inline/reference links, footnotes,
//     nested emphasis (`***`, `**`, `__`, `*`, `_`), strikethrough (`~~`),
//     highlights (`==`), and safe escaping of Typst-special characters
//     (`#`, `@`, currency `$`, stray `<label>`, `//`, `/*`).
//   - High-precision `_looks_like_markdown` guard ensures `on_paste` never
//     corrupts plain text, pure LaTeX math, or already-valid Typst code.

#import "@typwriter/ext:0.1.0": pass, replace-selection, setting, toast, to-int
#import "@ext/latex-math:0.1.0" as latex_ext

// ─── Small helpers ───────────────────────────────────────────────────────────

#let _join(arr, sep: "") = {
  if arr.len() == 0 { "" } else { arr.join(sep) }
}

#let _slice_c(chars, from, to) = {
  if from >= to { return "" }
  chars.slice(from, to).join()
}

#let _is_ascii_letter(c) = {
  c.len() == 1 and ((c >= "a" and c <= "z") or (c >= "A" and c <= "Z"))
}

#let _is_ascii_digit(c) = {
  c.len() == 1 and c >= "0" and c <= "9"
}

#let _is_alnum(c) = {
  _is_ascii_letter(c) or _is_ascii_digit(c)
}

#let _is_ident_char(c) = {
  _is_alnum(c) or c == "_" or c == "-"
}

#let _is_ws(c) = {
  c == " " or c == "\t"
}

#let _escape_typst_str(s) = {
  s.replace("\\", "\\\\").replace("\"", "\\\"")
}

#let _normalize_newlines(s) = {
  s.replace("\r\n", "\n").replace("\r", "\n")
}

#let _repeat(ch, n) = {
  if n <= 0 { "" } else { ch * n }
}

#let _leading_spaces(line) = {
  let chars = line.clusters()
  let n = chars.len()
  let count = 0
  let i = 0
  while i < n {
    let c = chars.at(i)
    if c == " " {
      count += 1
      i += 1
    } else if c == "\t" {
      count += 2
      i += 1
    } else {
      break
    }
  }
  (spaces: count, idx: i)
}

#let _strip_leading_ws(line) = {
  let chars = line.clusters()
  let info = _leading_spaces(line)
  _slice_c(chars, info.idx, chars.len())
}

// ─── Fence detection ─────────────────────────────────────────────────────────

#let _parse_fence_open(line) = {
  let info = _leading_spaces(line)
  if info.spaces > 3 { return none }
  let rest = _strip_leading_ws(line)
  let chars = rest.clusters()
  let n = chars.len()
  if n < 3 { return none }
  let ch = chars.at(0)
  if ch != "`" and ch != "~" { return none }
  let k = 0
  while k < n and chars.at(k) == ch {
    k += 1
  }
  if k < 3 { return none }
  let after = _slice_c(chars, k, n).trim()
  // Backtick info strings cannot contain backticks in CommonMark
  if ch == "`" and after.contains("`") { return none }
  let lang = if after == "" {
    ""
  } else {
    let parts = after.split(" ")
    parts.at(0)
  }
  (ch: ch, len: k, lang: lang)
}

#let _is_fence_close(line, fence_ch, min_len) = {
  let info = _leading_spaces(line)
  if info.spaces > 3 { return false }
  let rest = _strip_leading_ws(line).trim()
  let chars = rest.clusters()
  let n = chars.len()
  if n < min_len { return false }
  for c in chars {
    if c != fence_ch { return false }
  }
  true
}

// Count the longest contiguous run of backticks in a string.
#let _max_backtick_run(s) = {
  let best = 0
  let cur = 0
  for c in s.clusters() {
    if c == "`" {
      cur += 1
      if cur > best { best = cur }
    } else {
      cur = 0
    }
  }
  best
}

// ─── Pre-pass: reference links & footnote definitions ────────────────────────

#let _parse_ref_def(line) = {
  // `[label]: url` or `[label]: <url> "title"`
  let m = line.match(regex("^ {0,3}\\[([^\\]^][^\\]]*)\\]:\\s*(\\S+)(?:\\s+(?:\"[^\"]*\"|'[^']*'|\\([^)]*\\)))?\\s*$"))
  if m == none { return none }
  let key = lower(m.captures.at(0).trim())
  let url = m.captures.at(1).trim()
  if url.starts-with("<") and url.ends-with(">") and url.len() >= 2 {
    url = url.slice(1, url.len() - 1)
  }
  if key == "" or url == "" { return none }
  (key: key, url: url)
}

#let _parse_footnote_def(line) = {
  let m = line.match(regex("^ {0,3}\\[\\^([^\\]\\s]+)\\]:\\s*(.*)$"))
  if m == none { return none }
  (key: m.captures.at(0), body: m.captures.at(1))
}

#let _collect_definitions(lines) = {
  let refs = (:)
  let footnotes = (:)
  let def_lines = ()
  let n = lines.len()
  let i = 0
  let in_fence = none
  let in_math = false

  while i < n {
    let line = lines.at(i)
    if in_fence != none {
      if _is_fence_close(line, in_fence.ch, in_fence.len) {
        in_fence = none
      }
      i += 1
      continue
    }
    if in_math {
      if line.trim() == "$$" { in_math = false }
      i += 1
      continue
    }
    let fence = _parse_fence_open(line)
    if fence != none {
      in_fence = fence
      i += 1
      continue
    }
    if line.trim() == "$$" {
      in_math = true
      i += 1
      continue
    }

    if line.contains("]:") {
      let fn_def = _parse_footnote_def(line)
      if fn_def != none {
        let body_parts = (fn_def.body.trim(),)
        def_lines.push(i)
        let j = i + 1
        while j < n {
          let nxt = lines.at(j)
          let lead = _leading_spaces(nxt)
          if nxt.trim() != "" and lead.spaces >= 2 {
            body_parts.push(nxt.trim())
            def_lines.push(j)
            j += 1
          } else {
            break
          }
        }
        footnotes.insert(fn_def.key, _join(body_parts.filter(p => p != ""), sep: " "))
        i = j
        continue
      }

      let ref_def = _parse_ref_def(line)
      if ref_def != none {
        if ref_def.key not in refs {
          refs.insert(ref_def.key, ref_def.url)
        }
        def_lines.push(i)
        i += 1
        continue
      }
    }

    i += 1
  }

  (refs: refs, footnotes: footnotes, def_lines: def_lines)
}

// ─── Inline scanner helpers ──────────────────────────────────────────────────

#let _TYPST_SPECIAL_ESCAPES = (
  "*", "_", "#", "@", "$", "<", ">", "`", "\\", "/", "=", "+", "-", "~", "[", "]",
)

#let _MD_ESCAPABLE = (
  "!", "\"", "#", "$", "%", "&", "'", "(", ")", "*", "+", ",", "-", ".", "/",
  ":", ";", "<", "=", ">", "?", "@", "[", "\\", "]", "^", "_", "`", "{", "|", "}", "~",
)

#let _find_closing_backticks(chars, start, tick_count) = {
  let n = chars.len()
  let i = start
  while i < n {
    if chars.at(i) == "`" {
      let k = 0
      while i + k < n and chars.at(i + k) == "`" {
        k += 1
      }
      if k == tick_count {
        return i
      }
      i += k
    } else {
      i += 1
    }
  }
  none
}

// Skip `#box(...)[$...$]` / `#text(...)[$...$]` emitted by `latex-math` for
// `\boxed{...}` / `\textcolor{...}{...}` so closing `$` detection never splits
// a nested Typst math wrapper.
#let _skip_nested_typst_math_call(chars, i) = {
  let n = chars.len()
  if i >= n or chars.at(i) != "#" { return none }
  let k = i + 1
  while k < n and (_is_ascii_letter(chars.at(k)) or chars.at(k) == "_") {
    k += 1
  }
  if k == i + 1 or k >= n or chars.at(k) != "(" { return none }
  let depth = 1
  let j = k + 1
  let in_str = false
  while j < n and depth > 0 {
    let ch = chars.at(j)
    if in_str {
      if ch == "\\" and j + 1 < n { j += 2; continue }
      if ch == "\"" { in_str = false }
      j += 1
      continue
    }
    if ch == "\"" { in_str = true }
    else if ch == "(" { depth += 1 }
    else if ch == ")" { depth -= 1 }
    j += 1
  }
  if depth != 0 or j + 1 >= n or chars.at(j) != "[" or chars.at(j + 1) != "$" { return none }
  let m = j + 2
  while m + 1 < n {
    if chars.at(m) == "\\" and m + 1 < n { m += 2; continue }
    if chars.at(m) == "$" and chars.at(m + 1) == "]" {
      return m + 2
    }
    m += 1
  }
  none
}

#let _find_closing_math(chars, start, double) = {
  let n = chars.len()
  let i = start
  while i < n {
    let c = chars.at(i)
    if c == "\\" and i + 1 < n {
      i += 2
      continue
    }
    if not double and c == "#" {
      let skipped = _skip_nested_typst_math_call(chars, i)
      if skipped != none {
        i = skipped
        continue
      }
    }
    if double {
      if c == "$" and i + 1 < n and chars.at(i + 1) == "$" {
        return i
      }
    } else {
      if c == "$" and (i + 1 >= n or chars.at(i + 1) != "$") {
        return i
      }
    }
    i += 1
  }
  none
}

#let _looks_like_inline_math(body) = {
  let t = body.trim()
  if t == "" { return false }
  if body.contains("`") { return false }
  if body.starts-with(" ") or body.ends-with(" ") { return false }
  // Reject currency ranges like `$5 to $10`, `$19.99 per month`, or `$50/month`
  if t.match(regex("^[0-9,.]+(\\s|$)")) != none { return false }
  if t.match(regex("(?i)^[0-9,.]+\\s*/\\s*(mo|month|yr|year|wk|week|day|hr|hour|user|seat|gb|mb|tb|item|unit)\\b")) != none {
    return false
  }
  true
}

/// Recognize Typst display math (`$ ... $`) that was already produced by
/// `latex-math` (or pasted verbatim) so it is preserved rather than escaped as `$`.
#let _looks_like_typst_display_math(body) = {
  let t = body.trim()
  if t == "" { return false }
  if body.contains("`") { return false }
  if not (body.starts-with(" ") and body.ends-with(" ")) { return false }
  if t.match(regex("^[0-9,.]+(\\s|$)")) != none { return false }
  true
}

/// If `chars` at index `i` begins a math span (`$$...$$`, `$ ... $`, `$...$`,
/// `\(...\)`, or `\[...\]`), return the index right after its closing delimiter.
#let _skip_math_at(chars, i) = {
  let n = chars.len()
  if i >= n { return none }
  let c = chars.at(i)
  if c == "$" {
    if i + 1 < n and chars.at(i + 1) == "$" {
      let close = _find_closing_math(chars, i + 2, true)
      if close != none { return close + 2 }
      return none
    }
    let close = _find_closing_math(chars, i + 1, false)
    if close != none and close > i + 1 {
      let body = _slice_c(chars, i + 1, close)
      if _looks_like_inline_math(body) or _looks_like_typst_display_math(body) {
        return close + 1
      }
    }
    return none
  }
  if c == "\\" and i + 1 < n and (chars.at(i + 1) == "(" or chars.at(i + 1) == "[") {
    let close_ch = if chars.at(i + 1) == "(" { ")" } else { "]" }
    let j = i + 2
    while j + 1 < n {
      if chars.at(j) == "\\" and chars.at(j + 1) == close_ch {
        return j + 2
      }
      j += 1
    }
  }
  none
}

/// Escape any unmatched `[` or `]` outside escapes, inline code, and math so
/// content blocks like `#table([ [0, 1) ])` or `#link(...)[ [0, 1) ]` compile cleanly.
#let _escape_unbalanced_brackets(s) = {
  if not s.contains("[") and not s.contains("]") { return s }
  let chars = s.clusters()
  let n = chars.len()
  let stack = ()
  let bad = (:)
  let i = 0
  while i < n {
    let c = chars.at(i)
    if c == "\\" and i + 1 < n {
      i += 2
      continue
    }
    if c == "`" {
      let k = 0
      while i + k < n and chars.at(i + k) == "`" { k += 1 }
      let close = _find_closing_backticks(chars, i + k, k)
      if close != none {
        i = close + k
        continue
      }
      i += k
      continue
    }
    if c == "$" {
      let skip = _skip_math_at(chars, i)
      if skip != none {
        i = skip
        continue
      }
    }
    if c == "[" {
      stack.push(i)
    } else if c == "]" {
      if stack.len() > 0 {
        let _ = stack.pop()
      } else {
        bad.insert(str(i), true)
      }
    }
    i += 1
  }
  for open_idx in stack {
    bad.insert(str(open_idx), true)
  }
  if bad.len() == 0 { return s }
  let out = ()
  for idx in range(n) {
    let c = chars.at(idx)
    if str(idx) in bad {
      out.push("\\" + c)
    } else {
      out.push(c)
    }
  }
  _join(out)
}

#let _find_closing_double(chars, start, ch) = {
  let n = chars.len()
  let i = start
  while i + 1 < n {
    let c = chars.at(i)
    if c == "\\" and i + 1 < n {
      let mskip = _skip_math_at(chars, i)
      if mskip != none { i = mskip; continue }
      i += 2
      continue
    }
    if c == "`" {
      let k = 0
      while i + k < n and chars.at(i + k) == "`" { k += 1 }
      let close = _find_closing_backticks(chars, i + k, k)
      if close != none {
        i = close + k
        continue
      }
      i += k
      continue
    }
    if c == "$" {
      let mskip = _skip_math_at(chars, i)
      if mskip != none { i = mskip; continue }
    }
    if c == ch and chars.at(i + 1) == ch {
      // Do not close right after whitespace
      if i > start and not _is_ws(chars.at(i - 1)) {
        // For `__`, respect word boundary on the right
        if ch == "_" and i + 2 < n and _is_alnum(chars.at(i + 2)) {
          i += 1
          continue
        }
        return i
      }
    }
    i += 1
  }
  none
}

#let _find_closing_triple(chars, start, ch) = {
  let n = chars.len()
  let i = start
  while i + 2 < n {
    let c = chars.at(i)
    if c == "\\" and i + 1 < n {
      let mskip = _skip_math_at(chars, i)
      if mskip != none { i = mskip; continue }
      i += 2
      continue
    }
    if c == "`" {
      let k = 0
      while i + k < n and chars.at(i + k) == "`" { k += 1 }
      let close = _find_closing_backticks(chars, i + k, k)
      if close != none {
        i = close + k
        continue
      }
      i += k
      continue
    }
    if c == "$" {
      let mskip = _skip_math_at(chars, i)
      if mskip != none { i = mskip; continue }
    }
    if c == ch and chars.at(i + 1) == ch and chars.at(i + 2) == ch {
      if i > start and not _is_ws(chars.at(i - 1)) {
        if ch == "_" and i + 3 < n and _is_alnum(chars.at(i + 3)) {
          i += 1
          continue
        }
        return i
      }
    }
    i += 1
  }
  none
}

#let _find_closing_single(chars, start, ch) = {
  let n = chars.len()
  let i = start
  while i < n {
    let c = chars.at(i)
    if c == "\\" and i + 1 < n {
      let mskip = _skip_math_at(chars, i)
      if mskip != none { i = mskip; continue }
      i += 2
      continue
    }
    if c == "`" {
      let k = 0
      while i + k < n and chars.at(i + k) == "`" { k += 1 }
      let close = _find_closing_backticks(chars, i + k, k)
      if close != none {
        i = close + k
        continue
      }
      i += k
      continue
    }
    if c == "$" {
      let mskip = _skip_math_at(chars, i)
      if mskip != none { i = mskip; continue }
    }
    // Skip nested `**...**` when searching for single `*` (or `__...__` for `_`)
    if c == ch and i + 1 < n and chars.at(i + 1) == ch {
      let nested = _find_closing_double(chars, i + 2, ch)
      if nested != none {
        i = nested + 2
        continue
      }
    }
    if c == ch {
      if i > start and not _is_ws(chars.at(i - 1)) {
        // For `_`, forbid closing right before an alphanumeric char
        if ch == "_" and i + 1 < n and _is_alnum(chars.at(i + 1)) {
          i += 1
          continue
        }
        return i
      }
    }
    i += 1
  }
  none
}

// Parse balanced `[...]` starting at `open_idx` (where `chars.at(open_idx) == "["`).
#let _find_closing_bracket(chars, open_idx) = {
  let n = chars.len()
  let depth = 1
  let i = open_idx + 1
  while i < n and depth > 0 {
    let c = chars.at(i)
    if c == "\\" and i + 1 < n {
      let mskip = _skip_math_at(chars, i)
      if mskip != none { i = mskip; continue }
      i += 2
      continue
    }
    if c == "`" {
      let k = 0
      while i + k < n and chars.at(i + k) == "`" { k += 1 }
      let close = _find_closing_backticks(chars, i + k, k)
      if close != none {
        i = close + k
        continue
      }
      i += k
      continue
    }
    if c == "$" {
      let mskip = _skip_math_at(chars, i)
      if mskip != none { i = mskip; continue }
    }
    if c == "[" {
      depth += 1
    } else if c == "]" {
      depth -= 1
      if depth == 0 { return i }
    }
    i += 1
  }
  none
}

// Parse Markdown link destination `(url "optional title")` starting at `open_idx` (`"("`).
// Handles balanced parentheses inside URLs (e.g. Wikipedia links) and `<url with spaces>`.
#let _parse_link_dest(chars, open_idx) = {
  let n = chars.len()
  if open_idx >= n or chars.at(open_idx) != "(" { return none }
  let i = open_idx + 1
  while i < n and _is_ws(chars.at(i)) { i += 1 }
  if i >= n { return none }

  // Angle-bracketed destination `<...>`
  if chars.at(i) == "<" {
    let j = i + 1
    while j < n and chars.at(j) != ">" and chars.at(j) != "\n" {
      if chars.at(j) == "\\" and j + 1 < n { j += 2 } else { j += 1 }
    }
    if j >= n or chars.at(j) != ">" { return none }
    let url = _slice_c(chars, i + 1, j).trim()
    let k = j + 1
    while k < n and chars.at(k) != ")" {
      if chars.at(k) == "\\" and k + 1 < n { k += 2 } else { k += 1 }
    }
    if k >= n or chars.at(k) != ")" { return none }
    return (url: url, end: k + 1)
  }

  let depth = 0
  let url_start = i
  let url_end = none
  while i < n {
    let c = chars.at(i)
    if c == "\\" and i + 1 < n {
      i += 2
      continue
    }
    if c == "(" {
      depth += 1
      i += 1
      continue
    }
    if c == ")" {
      if depth == 0 {
        if url_end == none { url_end = i }
        let url = _slice_c(chars, url_start, url_end).trim()
        return (url: url, end: i + 1)
      }
      depth -= 1
      i += 1
      continue
    }
    if _is_ws(c) and depth == 0 and url_end == none {
      url_end = i
      // Skip optional title `"..."`, `'...'`, or `(...)`
      let k = i + 1
      while k < n and _is_ws(chars.at(k)) { k += 1 }
      if k < n and chars.at(k) == ")" {
        let url = _slice_c(chars, url_start, url_end).trim()
        return (url: url, end: k + 1)
      }
      if k < n and (chars.at(k) == "\"" or chars.at(k) == "'") {
        let q = chars.at(k)
        k += 1
        while k < n and chars.at(k) != q {
          if chars.at(k) == "\\" and k + 1 < n { k += 2 } else { k += 1 }
        }
        if k < n and chars.at(k) == q {
          k += 1
          while k < n and _is_ws(chars.at(k)) { k += 1 }
          if k < n and chars.at(k) == ")" {
            let url = _slice_c(chars, url_start, url_end).trim()
            return (url: url, end: k + 1)
          }
        }
      }
      return none
    }
    i += 1
  }
  none
}

#let _format_inline_code(raw_inner, tick_count, next_char) = {
  let code = raw_inner
  // CommonMark strips one leading and one trailing space inside multi-backtick
  // spans when the content is not all spaces (e.g. `` `` ``` `` `` -> ```` ``` ````).
  if tick_count >= 2 and code.len() >= 2 and code.starts-with(" ") and code.ends-with(" ") and code.trim() != "" {
    code = code.slice(1, code.len() - 1)
  }
  // Typst's ` `` ` is an empty 1-backtick raw literal (NOT a 2-backtick delimiter),
  // so any inline code containing backticks MUST use `#raw("...")` to avoid
  // unclosed raw string errors.
  if not code.contains("`") {
    "`" + code + "`"
  } else {
    let needs_semi = next_char != none and (_is_alnum(next_char) or next_char in ("_", "(", "[", "."))
    "#raw(\"" + _escape_typst_str(code) + "\")" + if needs_semi { ";" } else { "" }
  }
}

#let _looks_like_already_typst_math(body) = {
  let t = body.trim()
  if t == "" { return true }
  if t.contains("\\") or t.contains("{") or t.contains("}") { return false }
  if t.match(regex("\\b[A-Za-z]+\\.[A-Za-z]+\\b")) != none { return true }
  if t.match(regex("\\b(mat|cases|lr|frac|op|bb|cal|frak|upright|bold|root|binom|overbrace|underbrace|cancel|mid|limits|scripts)\\(")) != none { return true }
  if t.contains("#none") or t.contains("#true") or t.contains("#false") or t.contains("#box(") or t.contains("#text(") or t.contains("dif ") { return true }
  if t.contains("_(") or t.contains("^(") { return true }
  false
}

#let _convert_math_via_peer(raw_math, is_block, opts) = {
  // Never double-convert when `latex-math` already ran earlier in the paste pipeline
  // or when the expression is already pure Typst math.
  if opts.already_latex {
    return raw_math
  }
  let inner_check = if raw_math.starts-with("$$") and raw_math.ends-with("$$") and raw_math.len() >= 4 {
    raw_math.slice(2, raw_math.len() - 2)
  } else if raw_math.starts-with("$") and raw_math.ends-with("$") and raw_math.len() >= 2 {
    raw_math.slice(1, raw_math.len() - 1)
  } else {
    raw_math
  }
  if _looks_like_already_typst_math(inner_check) {
    if is_block and raw_math.starts-with("$$") and raw_math.ends-with("$$") and raw_math.len() >= 4 {
      if inner_check.contains("\n") { return "$" + inner_check + "$" }
      return "$ " + inner_check.trim() + " $"
    }
    return raw_math
  }
  if opts.convert_math and latex_ext.available {
    return latex_ext.convert_latex_with_settings(
      raw_math,
      settings: latex_ext.settings,
      cursor_context: "prose",
    )
  }
  if is_block and raw_math.starts-with("$$") and raw_math.ends-with("$$") and raw_math.len() >= 4 {
    let body = raw_math.slice(2, raw_math.len() - 2)
    if not body.contains("\\") {
      if body.contains("\n") {
        return "$" + body + "$"
      }
      return "$ " + body.trim() + " $"
    }
  }
  raw_math
}

#let _format_image(url, alt_raw, convert_inline_fn, opts, depth) = {
  let clean_url = _escape_typst_str(url)
  let alt_trim = alt_raw.trim()
  if opts.image_style == "figure" and alt_trim != "" {
    let cap = _escape_unbalanced_brackets(convert_inline_fn(alt_trim, opts, depth: depth + 1))
    "#figure(image(\"" + clean_url + "\"), caption: [" + cap + "])"
  } else if alt_trim != "" {
    "#image(\"" + clean_url + "\", alt: \"" + _escape_typst_str(alt_trim) + "\")"
  } else {
    "#image(\"" + clean_url + "\")"
  }
}

// Match an inline HTML paired tag `<tag>...</tag>` at `chars` index `i`.
#let _try_html_paired_tag(chars, i) = {
  let n = chars.len()
  let rest = _slice_c(chars, i, calc.min(n, i + 16))
  let tags = (
    ("strong", "strong"),
    ("b", "strong"),
    ("em", "emph"),
    ("i", "emph"),
    ("del", "strike"),
    ("s", "strike"),
    ("u", "underline"),
    ("sup", "super"),
    ("sub", "sub"),
    ("code", "code"),
    ("kbd", "code"),
  )
  for pair in tags {
    let tag = pair.at(0)
    let kind = pair.at(1)
    let open = "<" + tag + ">"
    let open_upper = "<" + upper(tag) + ">"
    if rest.starts-with(open) or rest.starts-with(open_upper) {
      let open_len = open.clusters().len()
      let close_lower = "</" + tag + ">"
      let close_upper = "</" + upper(tag) + ">"
      let tail = _slice_c(chars, i + open_len, n)
      let pos = tail.position(close_lower)
      if pos == none { pos = tail.position(close_upper) }
      if pos != none {
        let inner = tail.slice(0, pos)
        let close_len = close_lower.clusters().len()
        let inner_len = inner.clusters().len()
        return (kind: kind, inner: inner, next: i + open_len + inner_len + close_len)
      }
    }
  }
  none
}

// ─── Single-pass inline Markdown -> Typst converter ──────────────────────────

#let _convert_inline(s, opts, depth: 0) = {
  if s == "" or depth > 16 { return s }
  let chars = s.clusters()
  let n = chars.len()
  let parts = ()
  let i = 0

  while i < n {
    let c = chars.at(i)

    // 1. Backslash escapes & LaTeX `\(...\)` / `\[...\]` preservation
    if c == "\\" {
      if i + 1 >= n {
        // Trailing backslash -> Typst hard line break
        parts.push("\\")
        i += 1
        continue
      }
      let nxt = chars.at(i + 1)
      // LaTeX inline `\(...\)` and display `\[...\]`
      if nxt == "(" or nxt == "[" {
        let close_ch = if nxt == "(" { ")" } else { "]" }
        let j = i + 2
        let found = none
        while j + 1 < n {
          if chars.at(j) == "\\" and chars.at(j + 1) == close_ch {
            found = j
            break
          }
          j += 1
        }
        if found != none {
          let seg = _slice_c(chars, i, found + 2)
          parts.push(_convert_math_via_peer(seg, nxt == "[", opts))
          i = found + 2
          continue
        }
      }
      if nxt in _MD_ESCAPABLE {
        if nxt in _TYPST_SPECIAL_ESCAPES {
          parts.push("\\" + nxt)
        } else {
          parts.push(nxt)
        }
        i += 2
        continue
      }
      parts.push("\\")
      i += 1
      continue
    }

    // 2. Inline code spans (`` `...` ``, ```` ``...`` ````)
    if c == "`" {
      let k = 0
      while i + k < n and chars.at(i + k) == "`" { k += 1 }
      let close = _find_closing_backticks(chars, i + k, k)
      if close != none {
        let inner_code = _slice_c(chars, i + k, close)
        let after_char = if close + k < n { chars.at(close + k) } else { none }
        parts.push(_format_inline_code(inner_code, k, after_char))
        i = close + k
        continue
      }
      // Unclosed backticks -> escape so Typst won't fail with unclosed raw
      parts.push(_repeat("\\`", k))
      i += k
      continue
    }

    // 3. Inline / display math (`$$...$$`, Typst `$ ... $`, `$...$`) vs currency (`$5`)
    if c == "$" {
      if i + 1 < n and chars.at(i + 1) == "$" {
        let close = _find_closing_math(chars, i + 2, true)
        if close != none {
          let body = _slice_c(chars, i + 2, close)
          if body.trim() != "" and not body.contains("`") {
            let seg = _slice_c(chars, i, close + 2)
            parts.push(_convert_math_via_peer(seg, true, opts))
            i = close + 2
            continue
          }
        }
      } else {
        let close = _find_closing_math(chars, i + 1, false)
        if close != none and close > i + 1 {
          let body = _slice_c(chars, i + 1, close)
          if _looks_like_typst_display_math(body) {
            // Preserve Typst display math (`$ ... $`, e.g. already converted by `latex-math`)
            if opts.already_latex or _looks_like_already_typst_math(body) {
              parts.push("$" + body + "$")
            } else {
              parts.push(_convert_math_via_peer("$$" + body + "$$", true, opts))
            }
            i = close + 1
            continue
          }
          if _looks_like_inline_math(body) {
            let seg = "$" + body + "$"
            parts.push(_convert_math_via_peer(seg, false, opts))
            i = close + 1
            continue
          }
        }
      }
      // Currency or unmatched `$` -> escape so Typst does not open math mode
      parts.push("\\$")
      i += 1
      continue
    }

    // 4. HTML comments, `<br>`, autolinks, inline HTML tags, and stray `<label>`
    if c == "<" {
      let tail_short = _slice_c(chars, i, calc.min(n, i + 12))
      // HTML comment `<!-- ... -->`
      if tail_short.starts-with("<!--") {
        let tail_all = _slice_c(chars, i + 4, n)
        let end_pos = tail_all.position("-->")
        if end_pos != none {
          let comment_body = tail_all.slice(0, end_pos)
          parts.push("/*" + comment_body + "*/")
          i += 4 + comment_body.clusters().len() + 3
          continue
        }
      }
      // `<br>`, `<br/>`, `<br />`
      let br_match = tail_short.match(regex("^(?i)<br\\s*/?>"))
      if br_match != none {
        parts.push("\\ ")
        i += br_match.text.clusters().len()
        continue
      }
      // Paired inline HTML tags (`<strong>`, `<em>`, `<del>`, `<sup>`, `<sub>`, `<u>`, `<code>`, `<kbd>`)
      let paired = _try_html_paired_tag(chars, i)
      if paired != none {
        if paired.kind == "code" {
          let after_char = if paired.next < n { chars.at(paired.next) } else { none }
          parts.push(_format_inline_code(paired.inner, 1, after_char))
        } else {
          let inner = _convert_inline(paired.inner, opts, depth: depth + 1)
          if paired.kind == "strong" {
            parts.push("*" + inner + "*")
          } else if paired.kind == "emph" {
            parts.push("_" + inner + "_")
          } else {
            parts.push("#" + paired.kind + "[" + _escape_unbalanced_brackets(inner) + "]")
          }
        }
        i = paired.next
        continue
      }
      // Autolink `<https://...>`, `<http://...>`, or `<user@domain.tld>`
      let gt = i + 1
      while gt < n and chars.at(gt) != ">" and not _is_ws(chars.at(gt)) and chars.at(gt) != "<" {
        gt += 1
      }
      if gt < n and chars.at(gt) == ">" {
        let inside = _slice_c(chars, i + 1, gt)
        if inside.starts-with("http://") or inside.starts-with("https://") {
          parts.push("#link(\"" + _escape_typst_str(inside) + "\")")
          i = gt + 1
          continue
        }
        if inside.match(regex("^[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\\.[A-Za-z]{2,}$")) != none {
          let display = inside.replace("@", "\\@")
          parts.push("#link(\"mailto:" + _escape_typst_str(inside) + "\")[" + display + "]")
          i = gt + 1
          continue
        }
        // Escape `<foo>` that Typst would parse as a `<label>`
        if inside.match(regex("^[A-Za-z0-9_.:/-]+$")) != none {
          parts.push("\\<" + inside + ">")
          i = gt + 1
          continue
        }
      }
      parts.push("<")
      i += 1
      continue
    }

    // 5. Images `![alt](url)` or `![alt][ref]`
    if c == "!" and i + 1 < n and chars.at(i + 1) == "[" {
      let close_b = _find_closing_bracket(chars, i + 1)
      if close_b != none {
        let alt_raw = _slice_c(chars, i + 2, close_b)
        // Inline destination `![alt](url)`
        if close_b + 1 < n and chars.at(close_b + 1) == "(" {
          let dest = _parse_link_dest(chars, close_b + 1)
          if dest != none and dest.url != "" {
            parts.push(_format_image(dest.url, alt_raw, _convert_inline, opts, depth))
            i = dest.end
            continue
          }
        }
        // Reference destination `![alt][ref]` or `![alt][]`
        if close_b + 1 < n and chars.at(close_b + 1) == "[" {
          let close_r = _find_closing_bracket(chars, close_b + 1)
          if close_r != none {
            let ref_label = _slice_c(chars, close_b + 2, close_r).trim()
            let key = lower(if ref_label == "" { alt_raw.trim() } else { ref_label })
            let url = opts.refs.at(key, default: none)
            if url != none {
              parts.push(_format_image(url, alt_raw, _convert_inline, opts, depth))
              i = close_r + 1
              continue
            }
          }
        }
      }
      parts.push("!")
      i += 1
      continue
    }

    // 6. Footnotes `[^id]` and Links `[text](url)` / `[text][ref]` / `[ref]`
    if c == "[" {
      let close_b = _find_closing_bracket(chars, i)
      if close_b != none {
        let label_raw = _slice_c(chars, i + 1, close_b)

        // Footnote reference `[^id]`
        if label_raw.starts-with("^") and label_raw.len() > 1 and not label_raw.contains(" ") {
          let fn_key = label_raw.slice(1)
          let fn_body = opts.footnotes.at(fn_key, default: none)
          if fn_body != none {
            let conv_body = _escape_unbalanced_brackets(_convert_inline(fn_body, opts, depth: depth + 1))
            parts.push("#footnote[" + conv_body + "]")
            i = close_b + 1
            continue
          }
        }

        // Inline link `[text](url)`
        if close_b + 1 < n and chars.at(close_b + 1) == "(" {
          let dest = _parse_link_dest(chars, close_b + 1)
          if dest != none and dest.url != "" {
            let escaped_url = _escape_typst_str(dest.url)
            let label_conv = _escape_unbalanced_brackets(_convert_inline(label_raw, opts, depth: depth + 1))
            if label_conv.trim() == "" {
              parts.push("#link(\"" + escaped_url + "\")")
            } else {
              parts.push("#link(\"" + escaped_url + "\")[" + label_conv + "]")
            }
            i = dest.end
            continue
          }
        }

        // Reference link `[text][ref]` or `[text][]`
        if close_b + 1 < n and chars.at(close_b + 1) == "[" {
          let close_r = _find_closing_bracket(chars, close_b + 1)
          if close_r != none {
            let ref_label = _slice_c(chars, close_b + 2, close_r).trim()
            let key = lower(if ref_label == "" { label_raw.trim() } else { ref_label })
            let url = opts.refs.at(key, default: none)
            if url != none {
              let label_conv = _escape_unbalanced_brackets(_convert_inline(label_raw, opts, depth: depth + 1))
              parts.push("#link(\"" + _escape_typst_str(url) + "\")[" + label_conv + "]")
              i = close_r + 1
              continue
            }
          }
        }

        // Shortcut reference link `[ref]`
        let shortcut_key = lower(label_raw.trim())
        if shortcut_key != "" and shortcut_key in opts.refs {
          let url = opts.refs.at(shortcut_key)
          let label_conv = _escape_unbalanced_brackets(_convert_inline(label_raw, opts, depth: depth + 1))
          parts.push("#link(\"" + _escape_typst_str(url) + "\")[" + label_conv + "]")
          i = close_b + 1
          continue
        }
      }
      parts.push("[")
      i += 1
      continue
    }

    // 7. Strikethrough `~~text~~`
    if c == "~" and i + 1 < n and chars.at(i + 1) == "~" {
      if i + 2 < n and not _is_ws(chars.at(i + 2)) {
        let close = _find_closing_double(chars, i + 2, "~")
        if close != none and close > i + 2 {
          let inner = _escape_unbalanced_brackets(_convert_inline(_slice_c(chars, i + 2, close), opts, depth: depth + 1))
          parts.push("#strike[" + inner + "]")
          i = close + 2
          continue
        }
      }
      parts.push("~")
      i += 1
      continue
    }

    // 8. Highlight `==text==` (Obsidian / extended Markdown)
    if c == "=" and i + 1 < n and chars.at(i + 1) == "=" {
      if i + 2 < n and not _is_ws(chars.at(i + 2)) and chars.at(i + 2) != "=" {
        let close = _find_closing_double(chars, i + 2, "=")
        if close != none and close > i + 2 {
          let inner = _escape_unbalanced_brackets(_convert_inline(_slice_c(chars, i + 2, close), opts, depth: depth + 1))
          parts.push("#highlight[" + inner + "]")
          i = close + 2
          continue
        }
      }
      parts.push("=")
      i += 1
      continue
    }

    // 9. Emphasis & Strong (`***`, `**`, `*`, `___`, `__`, `_`)
    if c == "*" or c == "_" {
      let prev_alnum = i > 0 and _is_alnum(chars.at(i - 1))
      let can_open = not (c == "_" and prev_alnum)

      // Triple `***...***` or `___...___` -> `*_..._*`
      if can_open and i + 2 < n and chars.at(i + 1) == c and chars.at(i + 2) == c {
        if i + 3 < n and not _is_ws(chars.at(i + 3)) {
          let close = _find_closing_triple(chars, i + 3, c)
          if close != none and close > i + 3 {
            let inner = _convert_inline(_slice_c(chars, i + 3, close), opts, depth: depth + 1)
            parts.push("*_" + inner + "_*")
            i = close + 3
            continue
          }
        }
      }

      // Double `**...**` or `__...__` -> `*...*`
      if can_open and i + 1 < n and chars.at(i + 1) == c {
        if i + 2 < n and not _is_ws(chars.at(i + 2)) {
          let close = _find_closing_double(chars, i + 2, c)
          if close != none and close > i + 2 {
            let inner = _convert_inline(_slice_c(chars, i + 2, close), opts, depth: depth + 1)
            parts.push("*" + inner + "*")
            i = close + 2
            continue
          }
        }
      }

      // Single `*...*` or `_..._` -> `_..._`
      if can_open and i + 1 < n and not _is_ws(chars.at(i + 1)) {
        let close = _find_closing_single(chars, i + 1, c)
        if close != none and close > i + 1 {
          let inner = _convert_inline(_slice_c(chars, i + 1, close), opts, depth: depth + 1)
          let next_alnum = close + 1 < n and _is_alnum(chars.at(close + 1))
          if prev_alnum or next_alnum {
            parts.push("#emph[" + inner + "]")
          } else {
            parts.push("_" + inner + "_")
          }
          i = close + 1
          continue
        }
      }

      // Unmatched `*` (or non-intraword `_`) -> escape so Typst won't open bold/italic
      if c == "*" {
        parts.push("\\*")
      } else if prev_alnum and i + 1 < n and _is_alnum(chars.at(i + 1)) {
        parts.push("_")
      } else {
        parts.push("\\_")
      }
      i += 1
      continue
    }

    // 10. Escape Typst `#` code trigger in prose (`#tag`, `#123`, `#{`, `#[`, `#(`, `#"`)
    if c == "#" {
      if i + 1 < n and not _is_ws(chars.at(i + 1)) {
        parts.push("\\#")
      } else {
        parts.push("#")
      }
      i += 1
      continue
    }

    // 11. Escape Typst `@` reference trigger (`@user`, `user@example.com`)
    if c == "@" {
      if i + 1 < n and _is_ident_char(chars.at(i + 1)) {
        parts.push("\\@")
      } else {
        parts.push("@")
      }
      i += 1
      continue
    }

    // 12. Escape Typst comments (`//` outside URL schemes, and `/*`)
    if c == "/" and i + 1 < n {
      let nxt = chars.at(i + 1)
      if nxt == "/" {
        let prev_colon = i > 0 and chars.at(i - 1) == ":"
        if not prev_colon {
          parts.push("\\/\\/")
          i += 2
          continue
        }
      } else if nxt == "*" {
        parts.push("\\/\\*")
        i += 2
        continue
      }
    }

    parts.push(c)
    i += 1
  }

  _join(parts)
}

// ─── Block-level helpers ─────────────────────────────────────────────────────

#let _parse_atx_heading(line) = {
  let info = _leading_spaces(line)
  if info.spaces > 3 { return none }
  let rest = _strip_leading_ws(line)
  let chars = rest.clusters()
  let n = chars.len()
  let level = 0
  while level < n and level < 6 and chars.at(level) == "#" {
    level += 1
  }
  if level == 0 { return none }
  if level < n and not _is_ws(chars.at(level)) { return none }
  let title = _slice_c(chars, level, n).trim()
  // Strip optional closing ` ###` sequence
  let stripped = title.replace(regex("\\s+#+\\s*$"), "")
  if stripped.match(regex("^#+$")) != none { stripped = "" }
  (level: level, title: stripped)
}

#let _parse_setext_underline(line) = {
  let info = _leading_spaces(line)
  if info.spaces > 3 { return none }
  let t = line.trim()
  if t.len() < 3 { return none }
  if t.match(regex("^=+$")) != none { return 1 }
  if t.match(regex("^-+$")) != none { return 2 }
  none
}

#let _is_thematic_break(line) = {
  let info = _leading_spaces(line)
  if info.spaces > 3 { return false }
  let t = line.trim()
  if t.len() < 3 { return false }
  let ch = none
  let count = 0
  for c in t.clusters() {
    if _is_ws(c) { continue }
    if c != "-" and c != "*" and c != "_" { return false }
    if ch == none { ch = c }
    if c != ch { return false }
    count += 1
  }
  count >= 3
}

#let _parse_blockquote_line(line) = {
  let info = _leading_spaces(line)
  if info.spaces > 3 { return none }
  let rest = _strip_leading_ws(line)
  if not rest.starts-with(">") { return none }
  let after = rest.slice(1)
  if after.starts-with(" ") { after = after.slice(1) }
  after
}

#let _parse_list_item(line) = {
  let info = _leading_spaces(line)
  let rest = _strip_leading_ws(line)
  if rest == "" { return none }
  let c0 = rest.clusters().at(0)
  // Fast-path reject non-list lines before invoking regex
  if c0 == "-" or c0 == "*" or c0 == "+" {
    let u = rest.match(regex("^([-*+])([ \\t]+)(.*)$"))
    if u != none {
      let body = u.captures.at(2)
      return (kind: "ul", indent: info.spaces, body: body)
    }
    return none
  }
  if _is_ascii_digit(c0) {
    let o = rest.match(regex("^([0-9]{1,9})[.)]([ \\t]+)(.*)$"))
    if o != none {
      let num = int(o.captures.at(0))
      let body = o.captures.at(2)
      return (kind: "ol", indent: info.spaces, num: num, body: body)
    }
  }
  none
}

// Split a GFM table row into cell strings, respecting `\|`, inline `` `...` ``,
// and math spans (`$...$`, `$$...$$`, `\(...\)`).
#let _split_table_row(line) = {
  let t = line.trim()
  let chars = t.clusters()
  let n = chars.len()
  let start = if n > 0 and chars.at(0) == "|" { 1 } else { 0 }
  let end = n
  if end > start and chars.at(end - 1) == "|" {
    // Only strip trailing `|` when it is not escaped (`\|`)
    if end < 2 or chars.at(end - 2) != "\\" {
      end -= 1
    }
  }
  let cells = ()
  let cur = ()
  let i = start
  while i < end {
    let c = chars.at(i)
    if c == "\\" and i + 1 < end and chars.at(i + 1) == "|" {
      cur.push("|")
      i += 2
      continue
    }
    if c == "`" {
      let k = 0
      while i + k < end and chars.at(i + k) == "`" { k += 1 }
      let close = _find_closing_backticks(chars, i + k, k)
      if close != none and close + k <= end {
        cur.push(_slice_c(chars, i, close + k))
        i = close + k
        continue
      }
      cur.push(_slice_c(chars, i, i + k))
      i += k
      continue
    }
    if c == "$" or (c == "\\" and i + 1 < end and (chars.at(i + 1) == "(" or chars.at(i + 1) == "[")) {
      let mskip = _skip_math_at(chars, i)
      if mskip != none and mskip <= end {
        cur.push(_slice_c(chars, i, mskip))
        i = mskip
        continue
      }
    }
    if c == "|" {
      cells.push(_join(cur).trim())
      cur = ()
      i += 1
      continue
    }
    cur.push(c)
    i += 1
  }
  cells.push(_join(cur).trim())
  cells
}

#let _parse_table_delimiter(line) = {
  if not line.contains("-") { return none }
  if not line.contains("|") and line.trim().match(regex("^:?-+:?$")) == none {
    return none
  }
  let cells = _split_table_row(line)
  if cells.len() == 0 { return none }
  // Require at least a pipe in the delimiter row so `---` alone isn't a 1-col table
  if cells.len() == 1 and not line.contains("|") { return none }
  let aligns = ()
  for cell in cells {
    let c = cell.trim()
    if c.match(regex("^:?-+:?$")) == none { return none }
    let left_c = c.starts-with(":")
    let right_c = c.ends-with(":")
    if left_c and right_c {
      aligns.push("center")
    } else if right_c {
      aligns.push("right")
    } else if left_c {
      aligns.push("left")
    } else {
      aligns.push("auto")
    }
  }
  aligns
}

#let _has_hard_break(line) = {
  if line.ends-with("  ") { return (hard: true, trimmed: line.trim(at: end)) }
  if line.ends-with("\\") and not line.ends-with("\\\\") {
    return (hard: true, trimmed: line.slice(0, line.len() - 1))
  }
  (hard: false, trimmed: line)
}

#let _indent_block(text, prefix) = {
  let out = ()
  for l in text.split("\n") {
    if l == "" { out.push("") } else { out.push(prefix + l) }
  }
  _join(out, sep: "\n")
}

#let _MATH_BLOCK_ENVS = (
  "align", "align*", "aligned",
  "equation", "equation*",
  "gather", "gather*", "gathered",
  "multline", "multline*",
  "split",
  "eqnarray", "eqnarray*",
  "flalign", "flalign*",
  "alignat", "alignat*",
  "subequations",
  "cases", "dcases", "cases*", "rcases",
  "pmatrix", "pmatrix*", "bmatrix", "bmatrix*",
  "Bmatrix", "Bmatrix*", "vmatrix", "vmatrix*",
  "Vmatrix", "Vmatrix*", "matrix", "matrix*", "smallmatrix", "array",
)

#let _count_unescaped_dollars(s) = {
  let chars = s.clusters()
  let n = chars.len()
  let count = 0
  let i = 0
  while i < n {
    let c = chars.at(i)
    if c == "\\" and i + 1 < n { i += 2; continue }
    if c == "`" {
      let k = 0
      while i + k < n and chars.at(i + k) == "`" { k += 1 }
      let close = _find_closing_backticks(chars, i + k, k)
      if close != none { i = close + k; continue }
      i += k
      continue
    }
    if c == "$" { count += 1 }
    i += 1
  }
  count
}

// ─── Block-level Markdown -> Typst converter ─────────────────────────────────

#let _convert_blocks(lines, opts, def_lines: (), depth: 0) = {
  if depth > 12 { return _join(lines, sep: "\n") }
  let n = lines.len()
  let out = ()
  let i = 0
  // Track active ordered-list indentation levels so custom start numbers emit `N.` once
  let active_ol = (:)

  while i < n {
    // Skip reference link / footnote definition lines collected in pre-pass
    if i in def_lines {
      i += 1
      continue
    }

    let line = lines.at(i)
    let trimmed = line.trim()

    // Blank line resets ordered-list continuity
    if trimmed == "" {
      active_ol = (:)
      out.push("")
      i += 1
      continue
    }

    // 1. Fenced code block (`` ``` `` or `~~~`)
    let fence = _parse_fence_open(line)
    if fence != none {
      active_ol = (:)
      let body_lines = ()
      let j = i + 1
      while j < n and not _is_fence_close(lines.at(j), fence.ch, fence.len) {
        body_lines.push(lines.at(j))
        j += 1
      }
      let body = _join(body_lines, sep: "\n")
      let tick_len = if fence.ch == "`" {
        fence.len
      } else {
        calc.max(3, _max_backtick_run(body) + 1)
      }
      let ticks = _repeat("`", tick_len)
      out.push(ticks + fence.lang)
      if body_lines.len() > 0 {
        out.push(body)
      }
      out.push(ticks)
      i = if j < n { j + 1 } else { j }
      continue
    }

    // 2. Display math block (`$$` on its own line, preserving indentation inside lists)
    if trimmed == "$$" {
      active_ol = (:)
      let indent_prefix = _repeat(" ", _leading_spaces(line).spaces)
      let math_lines = ()
      let j = i + 1
      while j < n and lines.at(j).trim() != "$$" {
        math_lines.push(lines.at(j))
        j += 1
      }
      if j < n {
        let body = _join(math_lines, sep: "\n")
        let rendered = if opts.convert_math and not opts.already_latex and latex_ext.available {
          _convert_math_via_peer("$$\n" + body + "\n$$", true, opts)
        } else if body.contains("\\") {
          if math_lines.len() > 0 { "$$\n" + body + "\n$$" } else { "$$\n$$" }
        } else {
          if math_lines.len() > 0 { "$\n" + body + "\n$" } else { "$\n$" }
        }
        out.push(if indent_prefix != "" { _indent_block(rendered, indent_prefix) } else { rendered })
        i = j + 1
        continue
      }
    }

    // 2b. Standalone LaTeX display math block (`\[` ... `\]` across lines)
    if trimmed == "\\[" {
      active_ol = (:)
      let indent_prefix = _repeat(" ", _leading_spaces(line).spaces)
      let math_lines = ()
      let j = i + 1
      while j < n and lines.at(j).trim() != "\\]" {
        math_lines.push(lines.at(j))
        j += 1
      }
      if j < n {
        let body = _join(math_lines, sep: "\n")
        let rendered = _convert_math_via_peer("\\[\n" + body + "\n\\]", true, opts)
        out.push(if indent_prefix != "" { _indent_block(rendered, indent_prefix) } else { rendered })
        i = j + 1
        continue
      }
    }

    // 2c. Standalone LaTeX math environment (`\begin{align*}...\end{align*}`, etc.)
    if trimmed.starts-with("\\begin{") {
      let close_brace = trimmed.position("}")
      if close_brace != none {
        let env_name = trimmed.slice(7, close_brace).trim()
        if env_name in _MATH_BLOCK_ENVS {
          let end_tag = "\\end{" + env_name + "}"
          let indent_prefix = _repeat(" ", _leading_spaces(line).spaces)
          if trimmed.contains(end_tag) {
            active_ol = (:)
            let rendered = _convert_math_via_peer(trimmed, true, opts)
            out.push(if indent_prefix != "" { _indent_block(rendered, indent_prefix) } else { rendered })
            i += 1
            continue
          }
          let env_lines = (trimmed,)
          let j = i + 1
          let found_end = false
          while j < n {
            let cur_t = lines.at(j).trim()
            env_lines.push(cur_t)
            if cur_t.contains(end_tag) {
              found_end = true
              break
            }
            j += 1
          }
          if found_end {
            active_ol = (:)
            let rendered = _convert_math_via_peer(_join(env_lines, sep: "\n"), true, opts)
            out.push(if indent_prefix != "" { _indent_block(rendered, indent_prefix) } else { rendered })
            i = j + 1
            continue
          }
        }
      }
    }

    // 2d. Multi-line Typst display math block (`$ ... \n ... $`, e.g. from `latex-math` running first)
    if (trimmed == "$" or trimmed.starts-with("$ ")) and not trimmed.starts-with("$$") and calc.rem(_count_unescaped_dollars(trimmed), 2) == 1 {
      let math_lines = (line,)
      let j = i + 1
      let found_close = false
      while j < n {
        let nxt = lines.at(j)
        math_lines.push(nxt)
        if calc.rem(_count_unescaped_dollars(nxt), 2) == 1 {
          found_close = true
          break
        }
        j += 1
      }
      if found_close {
        active_ol = (:)
        out.push(_join(math_lines, sep: "\n"))
        i = j + 1
        continue
      }
    }

    // 3. ATX Heading (`#` .. `######`)
    let atx = _parse_atx_heading(line)
    if atx != none {
      active_ol = (:)
      let lvl = calc.max(1, atx.level + opts.heading_offset)
      let conv_title = _convert_inline(atx.title, opts)
      if conv_title == "" {
        out.push(_repeat("=", lvl))
      } else {
        out.push(_repeat("=", lvl) + " " + conv_title)
      }
      i += 1
      continue
    }

    // 4. Blockquote (`> ...`)
    let bq_first = _parse_blockquote_line(line)
    if bq_first != none {
      active_ol = (:)
      let bq_lines = (bq_first,)
      let j = i + 1
      while j < n {
        let nxt_bq = _parse_blockquote_line(lines.at(j))
        if nxt_bq != none {
          bq_lines.push(nxt_bq)
          j += 1
        } else {
          break
        }
      }
      // GitHub / Obsidian alert header `> [!NOTE]`, `> [!TIP]`, etc.
      let alert_match = bq_lines.at(0).trim().match(regex("^\\[!(NOTE|TIP|IMPORTANT|WARNING|CAUTION)\\]$"))
      let inner_text = if alert_match != none {
        let raw_kind = alert_match.captures.at(0)
        let label = upper(raw_kind.slice(0, 1)) + lower(raw_kind.slice(1))
        let rest_lines = bq_lines.slice(1)
        let body = _convert_blocks(rest_lines, opts, depth: depth + 1).trim()
        if body == "" {
          "*" + label + "*"
        } else if body.contains("\n") {
          "*" + label + "*\n\n" + body
        } else {
          "*" + label + ":* " + body
        }
      } else {
        _convert_blocks(bq_lines, opts, depth: depth + 1).trim()
      }

      let safe_inner = _escape_unbalanced_brackets(inner_text)
      if safe_inner.contains("\n") {
        out.push("#quote(block: true)[\n" + _indent_block(safe_inner, "  ") + "\n]")
      } else {
        out.push("#quote(block: true)[" + safe_inner + "]")
      }
      i = j
      continue
    }

    // 5. GFM Pipe Table (`header` + `| --- | --- |`)
    if i + 1 < n and line.contains("|") {
      let aligns = _parse_table_delimiter(lines.at(i + 1))
      if aligns != none {
        active_ol = (:)
        let header_cells = _split_table_row(line)
        let col_count = aligns.len()
        if header_cells.len() == col_count {
          let rows = ()
          let j = i + 2
          while j < n {
            let rline = lines.at(j)
            if rline.trim() == "" or not rline.contains("|") { break }
            if _parse_fence_open(rline) != none or _parse_atx_heading(rline) != none { break }
            rows.push(_split_table_row(rline))
            j += 1
          }

          let has_explicit_align = aligns.any(a => a != "auto")
          let tbl_lines = (
            "#table(",
            "  columns: " + str(col_count) + ",",
          )
          if has_explicit_align {
            tbl_lines.push("  align: (" + _join(aligns, sep: ", ") + "),")
          }
          let h_rendered = header_cells.map(c => "[" + _escape_unbalanced_brackets(_convert_inline(c, opts)) + "]")
          tbl_lines.push("  table.header(" + _join(h_rendered, sep: ", ") + "),")
          for row in rows {
            let cells = ()
            for ci in range(col_count) {
              let raw_cell = if ci < row.len() { row.at(ci) } else { "" }
              cells.push("[" + _escape_unbalanced_brackets(_convert_inline(raw_cell, opts)) + "]")
            }
            tbl_lines.push("  " + _join(cells, sep: ", ") + ",")
          }
          tbl_lines.push(")")
          out.push(_join(tbl_lines, sep: "\n"))
          i = j
          continue
        }
      }
    }

    // 6. Horizontal rule / thematic break (`---`, `***`, `___`)
    if _is_thematic_break(line) {
      active_ol = (:)
      out.push("#line(length: 100%)")
      i += 1
      continue
    }

    // 7. Lists (unordered `-`/`*`/`+`, ordered `1.`/`1)`, task lists `- [ ]`/`- [x]`)
    let item = _parse_list_item(line)
    if item != none {
      let indent_str = _repeat(" ", item.indent)
      let indent_key = str(item.indent)
      if item.kind == "ul" {
        if indent_key in active_ol {
          let _ = active_ol.remove(indent_key)
        }
        let task = item.body.match(regex("^\\[([ xX])\\]([ \\t]+)(.*)$"))
        let body_conv = if task != none {
          let mark = if task.captures.at(0) == " " { " " } else { "x" }
          "[" + mark + "] " + _convert_inline(task.captures.at(2), opts)
        } else {
          _convert_inline(item.body, opts)
        }
        out.push(indent_str + "- " + body_conv)
      } else {
        let body_conv = _convert_inline(item.body, opts)
        if indent_key not in active_ol {
          active_ol.insert(indent_key, true)
          if item.num != 1 {
            out.push(indent_str + str(item.num) + ". " + body_conv)
          } else {
            out.push(indent_str + "+ " + body_conv)
          }
        } else {
          out.push(indent_str + "+ " + body_conv)
        }
      }
      i += 1
      continue
    }

    // 8. Setext heading (`Heading\n=======` or `Subheading\n-------`)
    if i + 1 < n and not (i + 1 in def_lines) {
      let setext_lvl = _parse_setext_underline(lines.at(i + 1))
      if setext_lvl != none and not _is_thematic_break(line) {
        active_ol = (:)
        let lvl = calc.max(1, setext_lvl + opts.heading_offset)
        out.push(_repeat("=", lvl) + " " + _convert_inline(trimmed, opts))
        i += 2
        continue
      }
    }

    // 9. Normal paragraph line (preserve hard line breaks)
    let hb = _has_hard_break(line)
    let conv_line = _convert_inline(hb.trimmed, opts)
    let has_next_para = i + 1 < n and lines.at(i + 1).trim() != ""
    if hb.hard and has_next_para {
      out.push(conv_line + " \\")
    } else {
      out.push(conv_line)
    }
    i += 1
  }

  // Collapse excess leading/trailing blank lines left behind if definitions were stripped
  if def_lines.len() > 0 {
    while out.len() > 0 and out.last() == "" {
      let _ = out.pop()
    }
    while out.len() > 1 and out.at(0) == "" {
      out = out.slice(1)
    }
  }

  _join(out, sep: "\n")
}

// ─── Public conversion entry point ───────────────────────────────────────────

#let convert_markdown(raw, heading_offset: 0, image_style: "image", convert_math: true, already_latex: false) = {
  let norm = _normalize_newlines(raw)
  if norm.trim() == "" { return raw }
  let lines = norm.split("\n")
  let defs = _collect_definitions(lines)
  let opts = (
    heading_offset: calc.max(0, calc.min(5, heading_offset)),
    image_style: image_style,
    convert_math: convert_math,
    already_latex: already_latex,
    refs: defs.refs,
    footnotes: defs.footnotes,
  )
  _convert_blocks(lines, opts, def_lines: defs.def_lines)
}

// ─── High-precision Markdown detector for `on_paste` ─────────────────────────

/// Strip fenced code blocks before heuristic detection so code inside `` ``` ``
/// never tricks `_looks_like_markdown` or the Typst-source guard.
#let _strip_fences_for_detect(lines) = {
  let out = ()
  let in_fence = none
  let has_tilde_fence = false
  for line in lines {
    if in_fence != none {
      if _is_fence_close(line, in_fence.ch, in_fence.len) {
        in_fence = none
      }
      continue
    }
    let fence = _parse_fence_open(line)
    if fence != none {
      if fence.ch == "~" { has_tilde_fence = true }
      in_fence = fence
      continue
    }
    out.push(line)
  }
  (lines: out, has_tilde_fence: has_tilde_fence)
}

#let _looks_like_typst_code(text) = {
  text.match(regex("(?m)^\\s*#(let|set|show|import|include|table|figure|grid|align|page|heading|text|block|rect|box|stack|place)\\b")) != none
}

/// Strip `#raw("...")` and exact-length inline backtick spans (never crossing
/// blank lines `\n\n`) so multi-backtick spans like `` `` ``` `` `` never confuse
/// `_looks_like_markdown` heuristics.
#let _strip_inline_code_for_detect(text) = {
  let chars = text.clusters()
  let n = chars.len()
  let out = ()
  let i = 0
  while i < n {
    let c = chars.at(i)
    if c == "#" and _slice_c(chars, i, calc.min(n, i + 6)) == "#raw(\"" {
      let j = i + 6
      while j < n and chars.at(j) != "\"" {
        if chars.at(j) == "\\" and j + 1 < n { j += 2 } else { j += 1 }
      }
      i = if j < n { if j + 1 < n and chars.at(j + 1) == ")" { j + 2 } else { j + 1 } } else { n }
      continue
    }
    if c == "`" {
      let k = 0
      while i + k < n and chars.at(i + k) == "`" { k += 1 }
      let j = i + k
      let found = none
      while j < n {
        if chars.at(j) == "\n" and j + 1 < n and chars.at(j + 1) == "\n" {
          break
        }
        if chars.at(j) == "`" {
          let m = 0
          while j + m < n and chars.at(j + m) == "`" { m += 1 }
          if m == k { found = j; break }
          j += m
        } else {
          j += 1
        }
      }
      i = if found != none { found + k } else { i + k }
      continue
    }
    out.push(c)
    i += 1
  }
  _join(out)
}

#let _looks_like_markdown(raw) = {
  let norm = _normalize_newlines(raw)
  let t = norm.trim()
  if t.len() < 3 or t.len() > 32000 { return false }

  let lines = norm.split("\n")
  let stripped = _strip_fences_for_detect(lines)
  let prose_lines = stripped.lines
  let prose = _join(prose_lines, sep: "\n")

  // Never hijack already-valid Typst source code on paste
  if _looks_like_typst_code(prose) { return false }

  // Strip inline code spans (exact backtick runs + `#raw("...")`) and replace
  // math spans with a placeholder so Markdown inside backticks/math never
  // false-triggers AND `*`/`]` inside `$a * b$` or `$[0, 1]$` never hide
  // surrounding `**...**` or `[...](url)`.
  let prose_no_code = _strip_inline_code_for_detect(prose)
    .replace(regex("\\$\\$[^$]+\\$\\$"), "MATH")
    .replace(regex("\\$[^$\\n]+\\$"), "MATH")

  // 1. Tilde fenced code block (`~~~`)
  if stripped.has_tilde_fence { return true }

  // 2. ATX heading (`# Heading` .. `###### Heading`)
  if prose.match(regex("(?m)^ {0,3}#{1,6}[ \\t]+\\S")) != none { return true }

  // 3. Markdown bold (`**text**` or `__text__`)
  if prose_no_code.match(regex("\\*\\*[^*\\s](?:[^*\\n]*[^*\\s])?\\*\\*")) != none { return true }
  if prose_no_code.match(regex("(?:^|[^A-Za-z0-9_])__[^_\\s](?:[^_\\n]*[^_\\s])?__(?:[^A-Za-z0-9_]|$)")) != none { return true }

  // 4. Markdown inline link or image (`[text](url)` / `![alt](url)`)
  if prose_no_code.match(regex("!?\\[[^\\]\\n]+\\]\\([^)\\s\\n][^)\\n]*\\)")) != none { return true }

  // 5. Reference link or footnote definition (`[id]: url`, `[^1]: note`)
  if prose.match(regex("(?m)^ {0,3}\\[[^\\]]+\\]:\\s+\\S")) != none { return true }

  // 6. Blockquote (`> text`)
  if prose.match(regex("(?m)^ {0,3}>(?: |$)")) != none { return true }

  // 7. Strikethrough (`~~text~~`)
  if prose_no_code.match(regex("~~[^~\\s](?:[^~\\n]*[^~\\s])?~~")) != none { return true }

  // 8. GFM pipe table (`| a | b |\n| --- | --- |`)
  let pn = prose_lines.len()
  for idx in range(pn) {
    let l = prose_lines.at(idx)
    if idx + 1 < pn and l.contains("|") and _parse_table_delimiter(prose_lines.at(idx + 1)) != none {
      return true
    }
    // 9. Setext heading (`Title\n=====` or `Subtitle\n-----`)
    if idx + 1 < pn and l.trim() != "" and _parse_setext_underline(prose_lines.at(idx + 1)) != none and not _is_thematic_break(l) {
      return true
    }
    // 10. Markdown `* item` bullet (in Typst `*` is bold, not a list bullet)
    if l.match(regex("^ {0,3}\\*[ \\t]+[^*\\n]+$")) != none {
      return true
    }
    // 11. Horizontal rule (`---`, `***`, `___`) when paired with other content
    if pn >= 2 and _is_thematic_break(l) {
      return true
    }
  }

  // 12. Common Markdown inline HTML tags or autolinks
  if prose_no_code.match(regex("<https?://[^\\s<>]+>")) != none { return true }
  if prose_no_code.match(regex("(?i)<(strong|em|del|sup|sub|code|kbd)>.*</(strong|em|del|sup|sub|code|kbd)>")) != none {
    return true
  }

  false
}

// ─── Settings & handlers ─────────────────────────────────────────────────────

#let _read_opts(ctx) = (
  heading_offset: to-int(setting(ctx, "heading_offset", default: 0), fallback: 0),
  image_style: setting(ctx, "image_style", default: "image"),
  convert_math: setting(ctx, "convert_math", default: true),
)

#let on_convert(ctx) = {
  let sel = ctx.selection
  if sel.text.trim() == "" {
    return (
      handled: true,
      toast: toast("Select Markdown text to convert, or run \"Convert entire document from Markdown to Typst\".", level: "warning"),
    )
  }
  let opts = _read_opts(ctx)
  let converted = convert_markdown(
    sel.text,
    heading_offset: opts.heading_offset,
    image_style: opts.image_style,
    convert_math: opts.convert_math,
  )
  if converted == _normalize_newlines(sel.text) {
    return (
      handled: true,
      toast: toast("Selection is already valid Typst.", level: "info"),
    )
  }
  replace-selection(
    ctx,
    converted,
    toast: toast("Converted Markdown to Typst", level: "success"),
  )
}

#let on_convert_document(ctx) = {
  if "text" not in ctx or type(ctx.text) != str or ctx.text.trim() == "" {
    return (
      handled: true,
      toast: toast("Document is empty.", level: "warning"),
    )
  }
  let opts = _read_opts(ctx)
  let converted = convert_markdown(
    ctx.text,
    heading_offset: opts.heading_offset,
    image_style: opts.image_style,
    convert_math: opts.convert_math,
  )
  if converted == _normalize_newlines(ctx.text) {
    return (
      handled: true,
      toast: toast("Document did not require Markdown conversion.", level: "info"),
    )
  }
  (
    handled: true,
    edits: ((
      from: 0,
      to: ctx.text.len(),
      insert: converted,
    ),),
    toast: toast("Converted document from Markdown to Typst", level: "success"),
  )
}

#let on_paste(ctx) = {
  if not setting(ctx, "auto_paste", default: true) {
    return pass()
  }
  let cursor_ctx = if "cursor_context" in ctx and ctx.cursor_context != none {
    str(ctx.cursor_context)
  } else {
    "unknown"
  }
  // Only transform Markdown pasted into prose; skip code, raw blocks, comments, strings, and math.
  if cursor_ctx in ("raw", "comment", "string", "math-inline", "math-block", "code") {
    return pass()
  }
  let pasted = ctx.paste_text
  if not _looks_like_markdown(pasted) {
    return pass()
  }
  let opts = _read_opts(ctx)
  let already_latex = (
    "transformed_by" in ctx
      and type(ctx.transformed_by) == array
      and "latex-math" in ctx.transformed_by
  )
  let converted = convert_markdown(
    pasted,
    heading_offset: opts.heading_offset,
    image_style: opts.image_style,
    convert_math: opts.convert_math,
    already_latex: already_latex,
  )
  if converted == _normalize_newlines(pasted) {
    return pass()
  }
  replace-selection(
    ctx,
    converted,
    toast: toast("Converted pasted Markdown to Typst", level: "info"),
  )
}
