// Bidirectional LaTeX <-> Typst math converter written in pure Typst scripting.
//
// Architecture:
//   - Single-pass O(N) tokenizer + recursive-descent converter (no prefix-collision
//     bugs like `\rightarrow` aborting `\right`, no O(N^2) cluster rescans, and
//     arbitrary nesting depth).
//   - Document-level math segment scanner that preserves surrounding prose when
//     pasting mixed Markdown/LaTeX paragraphs or multiple equations.
//   - Cursor-context aware (`prose`, `math-inline`, `math-block`, `raw`, `comment`)
//     so pasting inside `$...$` strips outer delimiters, pasting bare LaTeX into
//     prose wraps it in `$...$`, and pasting into raw blocks/comments is ignored.

// ─── LaTeX symbol lookup table (O(1) dict access) ────────────────────────────

#let _LATEX_SYMBOLS = (
  // Arrows
  "\\Longleftrightarrow": "<==>",
  "\\Longrightarrow": "==>",
  "\\Longleftarrow": "<==",
  "\\longleftrightarrow": "<-->",
  "\\longrightarrow": "-->",
  "\\longleftarrow": "<--",
  "\\longmapsto": "|-->",
  "\\Leftrightarrow": "<=>",
  "\\leftrightarrow": "<->",
  "\\Rightarrow": "=>",
  "\\Leftarrow": "arrow.l.double",
  "\\rightarrow": "->",
  "\\leftarrow": "<-",
  "\\to": "->",
  "\\gets": "<-",
  "\\mapsto": "|->",
  "\\implies": "==>",
  "\\impliedby": "<==",
  "\\iff": "<==>",
  "\\uparrow": "arrow.t",
  "\\downarrow": "arrow.b",
  "\\updownarrow": "arrow.t.b",
  "\\Uparrow": "arrow.t.double",
  "\\Downarrow": "arrow.b.double",
  "\\Updownarrow": "arrow.t.b.double",
  "\\nearrow": "arrow.tr",
  "\\searrow": "arrow.br",
  "\\swarrow": "arrow.bl",
  "\\nwarrow": "arrow.tl",
  "\\hookrightarrow": "arrow.r.hook",
  "\\hookleftarrow": "arrow.l.hook",
  "\\twoheadrightarrow": "arrow.r.twohead",
  "\\twoheadleftarrow": "arrow.l.twohead",
  "\\rightharpoonup": "harpoon.rt",
  "\\rightharpoondown": "harpoon.rb",
  "\\leftharpoonup": "harpoon.lt",
  "\\leftharpoondown": "harpoon.lb",
  "\\rightleftharpoons": "harpoons.rtlb",
  "\\leftrightharpoons": "harpoons.ltrb",
  "\\leadsto": "arrow.r.squiggly",
  "\\rightsquigarrow": "arrow.r.squiggly",
  "\\nrightarrow": "arrow.r.not",
  "\\nRightarrow": "arrow.r.double.not",
  "\\nleftarrow": "arrow.l.not",
  "\\nLeftarrow": "arrow.l.double.not",
  "\\nleftrightarrow": "arrow.l.r.not",
  "\\nLeftrightarrow": "arrow.l.r.double.not",

  // Relations
  "\\leq": "<=",
  "\\le": "<=",
  "\\leqslant": "<=",
  "\\geq": ">=",
  "\\ge": ">=",
  "\\geqslant": ">=",
  "\\neq": "!=",
  "\\ne": "!=",
  "\\approx": "approx",
  "\\equiv": "equiv",
  "\\simeq": "tilde.eq",
  "\\cong": "tilde.equiv",
  "\\sim": "tilde.op",
  "\\propto": "prop",
  "\\ll": "<<",
  "\\gg": ">>",
  "\\prec": "prec",
  "\\succ": "succ",
  "\\preceq": "prec.eq",
  "\\succeq": "succ.eq",
  "\\nleq": "lt.eq.not",
  "\\ngeq": "gt.eq.not",
  "\\coloneqq": ":=",
  "\\eqqcolon": "=:",
  "\\triangleq": "eq.delta",
  "\\doteq": "eq.dot",
  "\\lesssim": "lt.tilde",
  "\\gtrsim": "gt.tilde",
  "\\asymp": "asymp",
  "\\bowtie": "bowtie",
  "\\vdash": "tack.r",
  "\\dashv": "tack.l",
  "\\models": "models",
  "\\vDash": "tack.r.double",
  "\\nvdash": "tack.r.not",
  "\\mid": "mid(|)",
  "\\colon": ":",

  // Sets & logic
  "\\forall": "forall",
  "\\exists": "exists",
  "\\nexists": "exists.not",
  "\\emptyset": "emptyset",
  "\\varnothing": "emptyset",
  "\\setminus": "without",
  "\\smallsetminus": "without",
  "\\subseteq": "subset.eq",
  "\\supseteq": "supset.eq",
  "\\subsetneq": "subset.neq",
  "\\supsetneq": "supset.neq",
  "\\nsubseteq": "subset.eq.not",
  "\\nsupseteq": "supset.eq.not",
  "\\subset": "subset",
  "\\supset": "supset",
  "\\sqsubseteq": "subset.eq.sq",
  "\\sqsupseteq": "supset.eq.sq",
  "\\sqsubset": "subset.sq",
  "\\sqsupset": "supset.sq",
  "\\notin": "in.not",
  "\\in": "in",
  "\\ni": "in.rev",
  "\\owns": "in.rev",
  "\\cup": "union",
  "\\cap": "inter",
  "\\bigcup": "union.big",
  "\\bigcap": "inter.big",
  "\\sqcup": "union.sq",
  "\\sqcap": "inter.sq",
  "\\bigsqcup": "union.sq.big",
  "\\uplus": "union.plus",
  "\\biguplus": "union.plus.big",
  "\\land": "and",
  "\\wedge": "and",
  "\\lor": "or",
  "\\vee": "or",
  "\\bigwedge": "and.big",
  "\\bigvee": "or.big",
  "\\lnot": "not",
  "\\neg": "not",
  "\\therefore": "therefore",
  "\\because": "because",
  "\\top": "top",
  "\\bot": "bot",
  "\\perp": "perp",
  "\\parallel": "parallel",
  "\\complement": "complement",

  // Operators & punctuation
  "\\infty": "infinity",
  "\\partial": "partial",
  "\\nabla": "nabla",
  "\\cdot": "dot.op",
  "\\cdotp": "dot.op",
  "\\centerdot": "dot.op",
  "\\cdots": "dots.h.c",
  "\\ldots": "dots.h",
  "\\vdots": "dots.v",
  "\\ddots": "dots.down",
  "\\dots": "dots",
  "\\dotsb": "dots.h.c",
  "\\dotsc": "dots.h",
  "\\dotsm": "dots.h.c",
  "\\dotso": "dots.h",
  "\\times": "times",
  "\\div": "div",
  "\\ast": "ast.op",
  "\\star": "star.op",
  "\\bullet": "bullet.op",
  "\\otimes": "times.o",
  "\\oplus": "plus.o",
  "\\ominus": "minus.o",
  "\\odot": "dot.o",
  "\\oslash": "slash.o",
  "\\bigotimes": "times.o.big",
  "\\bigoplus": "plus.o.big",
  "\\bigodot": "dot.o.big",
  "\\circ": "compose",
  "\\pm": "plus.minus",
  "\\mp": "minus.plus",
  "\\dagger": "dagger",
  "\\ddagger": "dagger.double",
  "\\backslash": "\\",
  "\\wr": "wreath",
  "\\triangleleft": "triangle.l",
  "\\triangleright": "triangle.r",
  "\\triangle": "triangle.t",
  "\\Box": "square",
  "\\square": "square",
  "\\blacksquare": "square.filled",
  "\\Diamond": "diamond",
  "\\diamond": "diamond",
  "\\ltimes": "times.l",
  "\\rtimes": "times.r",
  "\\amalg": "product.co",
  "\\coprod": "product.co",
  "\\bmod": "mod",

  // Delimiters
  "\\langle": "chevron.l",
  "\\rangle": "chevron.r",
  "\\lfloor": "floor.l",
  "\\rfloor": "floor.r",
  "\\lceil": "ceil.l",
  "\\rceil": "ceil.r",
  "\\lVert": "bar.v.double",
  "\\rVert": "bar.v.double",
  "\\Vert": "bar.v.double",
  "\\lvert": "|",
  "\\rvert": "|",
  "\\vert": "|",

  // Big operators & named functions
  "\\sum": "sum",
  "\\prod": "product",
  "\\oint": "integral.cont",
  "\\oiint": "integral.surf",
  "\\oiiint": "integral.vol",
  "\\iint": "integral.double",
  "\\iiint": "integral.triple",
  "\\iiiint": "integral.quad",
  "\\int": "integral",
  "\\lim": "lim",
  "\\limsup": "limsup",
  "\\liminf": "liminf",
  "\\log": "log",
  "\\ln": "ln",
  "\\lg": "lg",
  "\\exp": "exp",
  "\\sin": "sin",
  "\\cos": "cos",
  "\\tan": "tan",
  "\\cot": "cot",
  "\\sec": "sec",
  "\\csc": "csc",
  "\\arcsin": "arcsin",
  "\\arccos": "arccos",
  "\\arctan": "arctan",
  "\\sinh": "sinh",
  "\\cosh": "cosh",
  "\\tanh": "tanh",
  "\\coth": "coth",
  "\\sech": "sech",
  "\\csch": "csch",
  "\\det": "det",
  "\\min": "min",
  "\\max": "max",
  "\\sup": "sup",
  "\\inf": "inf",
  "\\arg": "arg",
  "\\deg": "deg",
  "\\dim": "dim",
  "\\ker": "ker",
  "\\gcd": "gcd",
  "\\hom": "hom",
  "\\Pr": "Pr",
  "\\argmax": "op(\"arg max\", limits: #true)",
  "\\argmin": "op(\"arg min\", limits: #true)",

  // Greek letters (lowercase)
  "\\alpha": "alpha",
  "\\beta": "beta",
  "\\gamma": "gamma",
  "\\delta": "delta",
  "\\varepsilon": "epsilon",
  "\\epsilon": "epsilon.alt",
  "\\zeta": "zeta",
  "\\eta": "eta",
  "\\theta": "theta",
  "\\vartheta": "theta.alt",
  "\\iota": "iota",
  "\\kappa": "kappa",
  "\\varkappa": "kappa.alt",
  "\\lambda": "lambda",
  "\\mu": "mu",
  "\\nu": "nu",
  "\\xi": "xi",
  "\\pi": "pi",
  "\\varpi": "pi.alt",
  "\\rho": "rho",
  "\\varrho": "rho.alt",
  "\\sigma": "sigma",
  "\\varsigma": "sigma.alt",
  "\\tau": "tau",
  "\\upsilon": "upsilon",
  "\\varphi": "phi",
  "\\phi": "phi.alt",
  "\\chi": "chi",
  "\\psi": "psi",
  "\\omega": "omega",

  // Greek letters (uppercase)
  "\\Gamma": "Gamma",
  "\\Delta": "Delta",
  "\\Theta": "Theta",
  "\\Lambda": "Lambda",
  "\\Xi": "Xi",
  "\\Pi": "Pi",
  "\\Sigma": "Sigma",
  "\\Upsilon": "Upsilon",
  "\\Phi": "Phi",
  "\\Psi": "Psi",
  "\\Omega": "Omega",

  // Special letters & miscellaneous
  "\\ell": "ell",
  "\\hbar": "planck",
  "\\hslash": "planck",
  "\\imath": "dotless.i",
  "\\jmath": "dotless.j",
  "\\wp": "pee",
  "\\Re": "Re",
  "\\Im": "Im",
  "\\aleph": "aleph",
  "\\beth": "beth",
  "\\gimel": "gimel",
  "\\angle": "angle",
  "\\measuredangle": "angle.arc",
  "\\sphericalangle": "angle.spheric",
  "\\degree": "degree",
  "\\prime": "prime",
  "\\backprime": "prime.rev",
  "\\checkmark": "checkmark",
  "\\surd": "sqrt",
  "\\flat": "flat",
  "\\natural": "natural",
  "\\sharp": "sharp",

  // Spacing
  "\\quad": "quad",
  "\\qquad": "wide",
  "\\enspace": "med",
  "\\enskip": "med",
  "\\thinspace": "thin",
  "\\medspace": "med",
  "\\thickspace": "thick",
  "\\negthinspace": "",
)

#let _TYPST_BUILTIN_OPS = (
  "sin", "cos", "tan", "cot", "sec", "csc",
  "arcsin", "arccos", "arctan", "sinh", "cosh", "tanh", "coth", "sech", "csch",
  "log", "ln", "lg", "exp", "lim", "limsup", "liminf",
  "max", "min", "sup", "inf", "det", "dim", "gcd", "ker", "deg", "arg", "hom", "Pr", "mod",
  "dif", "alpha", "beta", "gamma", "delta", "epsilon", "zeta", "eta", "theta",
  "iota", "kappa", "lambda", "mu", "nu", "xi", "pi", "rho", "sigma", "tau",
  "upsilon", "phi", "chi", "psi", "omega",
  "Gamma", "Delta", "Theta", "Lambda", "Xi", "Pi", "Sigma", "Upsilon", "Phi", "Psi", "Omega",
  "infinity", "nabla", "partial", "forall", "exists", "emptyset", "in", "union", "inter",
  "sum", "product", "integral", "sqrt", "root", "binom", "mat", "cases", "vec",
  "bold", "upright", "italic", "sans", "mono", "cal", "frak", "bb", "op", "lr", "mid",
  "hat", "tilde", "overline", "underline", "arrow", "dot", "cancel", "limits", "scripts",
  "times", "approx", "equiv", "prop", "perp", "parallel", "dagger", "therefore", "because",
  "subset", "supset", "compose", "dots", "quad", "wide", "thin", "thick", "frac", "sect",
  "diff", "caron", "breve", "acute", "grave", "overbrace", "underbrace", "hide",
  "prec", "succ", "star", "bullet", "circle", "diamond", "triangle", "square",
  "aleph", "hbar", "planck", "angle", "degree", "prime", "chevron", "floor", "ceil",
  "tack", "models", "bowtie", "smile", "frown", "flat", "natural", "sharp", "checkmark",
  "RR", "ZZ", "NN", "QQ", "CC",
)

#let _TYPST_SHORT_MATH_KEYWORDS = (
  "and", "or", "not", "div", "top", "bot", "med", "space", "bar", "ell", "ast",
)

#let _BB_SHORTHANDS = ("C", "N", "Q", "R", "Z")

#let _SIZING_CMDS = (
  "\\big", "\\Big", "\\bigg", "\\Bigg",
  "\\bigl", "\\bigr", "\\Bigl", "\\Bigr",
  "\\biggl", "\\biggr", "\\Biggl", "\\Biggr",
  "\\bigm", "\\Bigm", "\\biggm", "\\Biggm",
)

#let _STRIP_CMDS = (
  "\\displaystyle", "\\textstyle", "\\scriptstyle", "\\scriptscriptstyle",
  "\\nonumber", "\\notag", "\\allowdisplaybreaks", "\\displaybreak",
  "\\hline", "\\qedhere", "\\mathstrut", "\\strut", "\\protect",
  "\\relax", "\\noindent", "\\centering", "\\raggedright",
)

#let _MATRIX_ENVS = (
  "pmatrix": "(",
  "pmatrix*": "(",
  "bmatrix": "[",
  "bmatrix*": "[",
  "Bmatrix": "{",
  "Bmatrix*": "{",
  "vmatrix": "|",
  "vmatrix*": "|",
  "Vmatrix": "bar.v.double",
  "Vmatrix*": "bar.v.double",
  "matrix": "#none",
  "matrix*": "#none",
  "smallmatrix": "#none",
)

#let _ALIGN_ENVS = (
  "align", "align*", "aligned",
  "equation", "equation*",
  "gather", "gather*", "gathered",
  "multline", "multline*",
  "split",
  "eqnarray", "eqnarray*",
  "flalign", "flalign*",
  "alignat", "alignat*",
  "subequations",
)

#let _SAFE_COLORS = (
  "black", "gray", "silver", "white", "navy", "blue", "aqua", "teal",
  "eastern", "purple", "fuchsia", "maroon", "red", "orange", "yellow",
  "olive", "green", "lime",
)

// ─── Single-pass LaTeX tokenizer ─────────────────────────────────────────────

#let _is_ascii_letter(c) = {
  c.len() == 1 and ((c >= "a" and c <= "z") or (c >= "A" and c <= "Z"))
}

#let _is_ascii_digit(c) = {
  c.len() == 1 and c >= "0" and c <= "9"
}

#let _tokenize_latex(s) = {
  // Normalize CRLF/CR before clustering: in Unicode grapheme clustering,
  // `"\r\n"` is a single cluster (`!= "\n"`), which would break `%` line
  // comments and newline handling on Windows clipboard text.
  let norm = s.replace("\r\n", "\n").replace("\r", "\n")
  let chars = norm.clusters()
  let n = chars.len()
  let toks = ()
  let i = 0
  while i < n {
    let c = chars.at(i)
    if c == "%" {
      // Strip LaTeX line comment to newline
      while i < n and chars.at(i) != "\n" {
        i += 1
      }
      continue
    }
    if c == "\r" {
      i += 1
      continue
    }
    if c == "\n" {
      toks.push((k: "nl", v: "\n"))
      i += 1
      continue
    }
    if c == " " or c == "\t" {
      while i < n and (chars.at(i) == " " or chars.at(i) == "\t") {
        i += 1
      }
      toks.push((k: "ws", v: " "))
      continue
    }
    if c == "\\" {
      if i + 1 >= n {
        toks.push((k: "esc", v: "\\"))
        i += 1
        continue
      }
      let next_c = chars.at(i + 1)
      if _is_ascii_letter(next_c) {
        let name = "\\"
        let j = i + 1
        while j < n and _is_ascii_letter(chars.at(j)) {
          name += chars.at(j)
          j += 1
        }
        toks.push((k: "cmd", v: name))
        i = j
      } else {
        toks.push((k: "esc", v: "\\" + next_c))
        i += 2
      }
      continue
    }
    if c == "{" {
      toks.push((k: "lbrace", v: "{"))
      i += 1
      continue
    }
    if c == "}" {
      toks.push((k: "rbrace", v: "}"))
      i += 1
      continue
    }
    if c == "[" {
      toks.push((k: "lbrack", v: "["))
      i += 1
      continue
    }
    if c == "]" {
      toks.push((k: "rbrack", v: "]"))
      i += 1
      continue
    }
    if c == "_" {
      toks.push((k: "sub", v: "_"))
      i += 1
      continue
    }
    if c == "^" {
      toks.push((k: "sup", v: "^"))
      i += 1
      continue
    }
    if c == "&" {
      toks.push((k: "amp", v: "&"))
      i += 1
      continue
    }
    if _is_ascii_letter(c) {
      let word = ""
      let j = i
      while j < n and _is_ascii_letter(chars.at(j)) {
        word += chars.at(j)
        j += 1
      }
      toks.push((k: "word", v: word))
      i = j
      continue
    }
    if _is_ascii_digit(c) {
      let num = ""
      let j = i
      while j < n and (_is_ascii_digit(chars.at(j)) or (chars.at(j) == "." and j + 1 < n and _is_ascii_digit(chars.at(j + 1)))) {
        num += chars.at(j)
        j += 1
      }
      toks.push((k: "num", v: num))
      i = j
      continue
    }
    toks.push((k: "punct", v: c))
    i += 1
  }
  toks
}

#let _escape_typst_str(s) = {
  s.replace("\\", "\\\\").replace("\"", "\\\"")
}

#let _skip_ws(toks, pos) = {
  let n = toks.len()
  let i = pos
  while i < n and (toks.at(i).k == "ws" or toks.at(i).k == "nl") {
    i += 1
  }
  i
}

// Reconstruct raw text from a token slice (for `\text{...}`, `\begin{env}`, etc.)
#let _raw_tokens_text(toks) = {
  let out = ""
  for t in toks {
    if t.k == "esc" and t.v == "\\ " {
      out += " "
    } else if t.k == "esc" and (t.v == "\\," or t.v == "\\;" or t.v == "\\:") {
      out += " "
    } else if t.k == "esc" and t.v == "\\!" {
      out += ""
    } else if t.k == "esc" and t.v in ("\\$", "\\%", "\\#", "\\_", "\\&", "\\{", "\\}") {
      out += t.v.slice(1)
    } else if t.k == "nl" {
      out += " "
    } else {
      out += t.v
    }
  }
  out
}

// Read one LaTeX argument: either `{ ... }` (returns inner token slice) or a single token.
#let _read_arg(toks, pos) = {
  let n = toks.len()
  let i = _skip_ws(toks, pos)
  if i >= n { return none }
  let t = toks.at(i)
  if t.k == "lbrace" {
    let depth = 1
    let inner = ()
    let j = i + 1
    while j < n and depth > 0 {
      let cur = toks.at(j)
      if cur.k == "lbrace" {
        depth += 1
        inner.push(cur)
      } else if cur.k == "rbrace" {
        depth -= 1
        if depth > 0 { inner.push(cur) }
      } else {
        inner.push(cur)
      }
      j += 1
    }
    return (toks: inner, next: j, braced: true)
  }
  // Single token fallback (e.g. `\frac12` -> `1` and `2`, or `x^2n` -> `2`)
  if t.k == "num" and t.v.len() > 1 {
    let c0 = t.v.clusters().at(0)
    return (toks: ((k: "num", v: c0),), next: i + 1, braced: false, remainder: (k: "num", v: t.v.slice(c0.len())))
  }
  if t.k == "word" and t.v.len() > 1 {
    let c0 = t.v.clusters().at(0)
    return (toks: ((k: "word", v: c0),), next: i + 1, braced: false, remainder: (k: "word", v: t.v.slice(c0.len())))
  }
  (toks: (t,), next: i + 1, braced: false)
}

// Read an optional `[...]` bracket argument if present immediately at `pos`.
#let _read_opt_bracket(toks, pos) = {
  let n = toks.len()
  let i = _skip_ws(toks, pos)
  if i >= n or toks.at(i).k != "lbrack" { return none }
  let depth = 1
  let inner = ()
  let j = i + 1
  while j < n and depth > 0 {
    let cur = toks.at(j)
    if cur.k == "lbrack" {
      depth += 1
      inner.push(cur)
    } else if cur.k == "rbrack" {
      depth -= 1
      if depth > 0 { inner.push(cur) }
    } else {
      inner.push(cur)
    }
    j += 1
  }
  (toks: inner, next: j)
}

// Parse a single delimiter token after `\left`, `\right`, `\middle`, or `\big*`.
#let _parse_delim_tok(toks, pos) = {
  let n = toks.len()
  let i = _skip_ws(toks, pos)
  if i >= n { return none }
  let t = toks.at(i)
  if t.k == "punct" {
    if t.v == "." { return (delim: "", next: i + 1) }
    if t.v == "<" { return (delim: "chevron.l", next: i + 1) }
    if t.v == ">" { return (delim: "chevron.r", next: i + 1) }
    if t.v in ("(", ")", "|", "/") { return (delim: t.v, next: i + 1) }
    return none
  }
  if t.k == "lbrack" { return (delim: "[", next: i + 1) }
  if t.k == "rbrack" { return (delim: "]", next: i + 1) }
  if t.k == "esc" {
    if t.v == "\\{" { return (delim: "\\{", raw_delim: "{", next: i + 1) }
    if t.v == "\\}" { return (delim: "\\}", raw_delim: "}", next: i + 1) }
    if t.v == "\\|" { return (delim: "bar.v.double", next: i + 1) }
    return none
  }
  if t.k == "cmd" {
    let map = (
      "\\langle": "chevron.l",
      "\\rangle": "chevron.r",
      "\\lfloor": "floor.l",
      "\\rfloor": "floor.r",
      "\\lceil": "ceil.l",
      "\\rceil": "ceil.r",
      "\\lVert": "bar.v.double",
      "\\rVert": "bar.v.double",
      "\\Vert": "bar.v.double",
      "\\lvert": "|",
      "\\rvert": "|",
      "\\vert": "|",
      "\\backslash": "\\",
      "\\lbrace": "\\{",
      "\\rbrace": "\\}",
    )
    let found = map.at(t.v, default: none)
    if found != none {
      let raw_d = if found == "\\{" { "{" } else if found == "\\}" { "}" } else { found }
      return (delim: found, raw_delim: raw_d, next: i + 1)
    }
  }
  none
}

#let _delim_raw(parsed) = {
  if "raw_delim" in parsed { parsed.raw_delim } else { parsed.delim }
}

#let _format_mat_delim_arg(d) = {
  if d == "" { return "#none" }
  if d in ("chevron.l", "chevron.r", "floor.l", "floor.r", "ceil.l", "ceil.r", "bar.v.double") {
    return d
  }
  "\"" + d + "\""
}

#let _format_mat_delim_code(d) = {
  if d == "" { return "none" }
  if d in ("chevron.l", "chevron.r", "floor.l", "floor.r", "ceil.l", "ceil.r", "bar.v.double") {
    return "sym." + d
  }
  "\"" + d + "\""
}

#let _is_valid_mat_delim(d) = {
  d in ("", "(", ")", "[", "]", "{", "}", "|", "bar.v.double", "chevron.l", "chevron.r", "floor.l", "floor.r", "ceil.l", "ceil.r")
}

#let _is_matching_delim_pair(l, r) = {
  (l, r) in (
    ("(", ")"),
    ("[", "]"),
    ("{", "}"),
    ("|", "|"),
    ("bar.v.double", "bar.v.double"),
    ("chevron.l", "chevron.r"),
    ("floor.l", "floor.r"),
    ("ceil.l", "ceil.r"),
  )
}

#let _wrap_lr(l_parsed, body, r_parsed) = {
  let inner = body.trim()
  let l_raw = _delim_raw(l_parsed)
  let r_raw = _delim_raw(r_parsed)
  // Fuse `\left<L> mat(delim: #none, ...) \right<R>` directly into Typst `mat(delim: ...)`
  if inner.starts-with("mat(delim: #none, ") and inner.ends-with(")") and _is_valid_mat_delim(l_raw) and _is_valid_mat_delim(r_raw) {
    let mat_body = inner.slice(18, inner.len() - 1)
    if l_raw == "(" and r_raw == ")" {
      return "mat(" + mat_body + ")"
    }
    if _is_matching_delim_pair(l_raw, r_raw) {
      return "mat(delim: " + _format_mat_delim_arg(l_raw) + ", " + mat_body + ")"
    }
    return "mat(delim: #(" + _format_mat_delim_code(l_raw) + ", " + _format_mat_delim_code(r_raw) + "), " + mat_body + ")"
  }
  let parts = ()
  if l_parsed.delim != "" { parts.push(l_parsed.delim) }
  parts.push(inner)
  if r_parsed.delim != "" { parts.push(r_parsed.delim) }
  "lr(" + parts.join(" ") + ")"
}

// Split a token stream by top-level `\\` (ignoring optional `[6pt]` or `*`) into rows,
// and optionally each row by top-level `&` into cells.
#let _split_rows(toks) = {
  let rows = ()
  let cur = ()
  let depth = 0
  let env_depth = 0
  let n = toks.len()
  let i = 0
  while i < n {
    let t = toks.at(i)
    if t.k == "lbrace" {
      depth += 1
      cur.push(t)
      i += 1
      continue
    }
    if t.k == "rbrace" {
      if depth > 0 { depth -= 1 }
      cur.push(t)
      i += 1
      continue
    }
    if t.k == "cmd" and t.v == "\\begin" {
      env_depth += 1
      cur.push(t)
      i += 1
      continue
    }
    if t.k == "cmd" and t.v == "\\end" {
      if env_depth > 0 { env_depth -= 1 }
      cur.push(t)
      i += 1
      continue
    }
    if depth == 0 and env_depth == 0 and t.k == "esc" and t.v == "\\\\" {
      rows.push(cur)
      cur = ()
      i += 1
      // Skip optional `*` and `[6pt]` row-spacing argument
      if i < n and toks.at(i).k == "punct" and toks.at(i).v == "*" {
        i += 1
      }
      let opt = _read_opt_bracket(toks, i)
      if opt != none { i = opt.next }
      continue
    }
    cur.push(t)
    i += 1
  }
  if cur.len() > 0 { rows.push(cur) }
  rows
}

#let _split_cells(toks) = {
  let cells = ()
  let cur = ()
  let depth = 0
  let env_depth = 0
  let n = toks.len()
  let i = 0
  while i < n {
    let t = toks.at(i)
    if t.k == "lbrace" { depth += 1 }
    else if t.k == "rbrace" and depth > 0 { depth -= 1 }
    else if t.k == "cmd" and t.v == "\\begin" { env_depth += 1 }
    else if t.k == "cmd" and t.v == "\\end" and env_depth > 0 { env_depth -= 1 }

    if depth == 0 and env_depth == 0 and t.k == "amp" {
      cells.push(cur)
      cur = ()
    } else {
      cur.push(t)
    }
    i += 1
  }
  cells.push(cur)
  cells
}

// Find matching `\end{env}` for a `\begin{env}` whose body starts at `pos`.
#let _find_env_end(toks, pos, env_name) = {
  let depth = 1
  let n = toks.len()
  let i = pos
  let body = ()
  while i < n {
    let t = toks.at(i)
    if t.k == "cmd" and t.v == "\\begin" {
      let arg = _read_arg(toks, i + 1)
      if arg != none {
        let name = _raw_tokens_text(arg.toks).trim()
        if name == env_name { depth += 1 }
        for k in range(i, arg.next) { body.push(toks.at(k)) }
        i = arg.next
        continue
      }
    }
    if t.k == "cmd" and t.v == "\\end" {
      let arg = _read_arg(toks, i + 1)
      if arg != none {
        let name = _raw_tokens_text(arg.toks).trim()
        if name == env_name {
          depth -= 1
          if depth == 0 {
            return (body: body, next: arg.next)
          }
        }
        for k in range(i, arg.next) { body.push(toks.at(k)) }
        i = arg.next
        continue
      }
    }
    body.push(t)
    i += 1
  }
  (body: body, next: n)
}

// Find matching `\right` for `\left` starting at `pos` (tracking nested `\left`/`\right`).
#let _find_matching_right(toks, pos) = {
  let depth = 1
  let n = toks.len()
  let i = pos
  let body = ()
  while i < n {
    let t = toks.at(i)
    if t.k == "cmd" and t.v == "\\left" {
      depth += 1
      body.push(t)
      i += 1
      continue
    }
    if t.k == "cmd" and t.v == "\\right" {
      depth -= 1
      if depth == 0 {
        return (body: body, next: i + 1)
      }
      body.push(t)
      i += 1
      continue
    }
    body.push(t)
    i += 1
  }
  none
}

// Format a subscript/superscript argument cleanly in Typst.
#let _format_script_arg(s) = {
  let t = s.trim()
  if t == "" { return "()" }
  // Single ASCII letter or digit or single known symbol word without spaces/ops
  if t.len() == 1 and (_is_ascii_letter(t) or _is_ascii_digit(t)) {
    return t
  }
  if t.match(regex("^[A-Za-z]+(\\.[A-Za-z]+)*$")) != none {
    return t
  }
  "(" + t + ")"
}

// Convert a bare word token (e.g. `ax`, `dx`, `sin`, `x`).
#let _convert_word(word) = {
  if word.len() == 1 { return word }
  if word in _TYPST_BUILTIN_OPS { return word }
  let cs = word.clusters()
  // Differentials: `dx`, `dy`, `dz`, `dt`, `du`, `dv`, `dr`, `ds`, `dp`, `dq`, `dV`, `dA`, `dS`, `dW`, etc.
  if cs.len() == 2 and cs.at(0) == "d" and cs.at(1) in (
    "x", "y", "z", "t", "u", "v", "w", "r", "s", "p", "q", "f", "g", "h",
    "V", "A", "S", "W", "E", "F", "H", "L", "M", "P", "Q", "T", "U", "X", "Y", "Z",
  ) {
    return "dif " + cs.at(1)
  }
  // Split implicit multi-letter LaTeX multiplication (`ax` -> `a x`, `mc` -> `m c`, `ij` -> `i j`)
  cs.join(" ")
}

// Detect if an argument token list is a plain multi-letter ASCII word (e.g. `\mathrm{const}`).
#let _plain_ascii_word(arg_toks) = {
  let trimmed = ()
  for t in arg_toks {
    if t.k != "ws" and t.k != "nl" { trimmed.push(t) }
  }
  if trimmed.len() == 1 and trimmed.at(0).k == "word" and trimmed.at(0).v.len() >= 2 {
    return trimmed.at(0).v
  }
  none
}

// Check if a braced token list contains a top-level TeX infix operator (`\over`, `\choose`, `\atop`).
#let _find_top_infix(toks) = {
  let depth = 0
  let i = 0
  while i < toks.len() {
    let t = toks.at(i)
    if t.k == "lbrace" { depth += 1 }
    else if t.k == "rbrace" and depth > 0 { depth -= 1 }
    else if depth == 0 and t.k == "cmd" and t.v in ("\\over", "\\choose", "\\atop") {
      return (op: t.v, idx: i)
    }
    i += 1
  }
  none
}

// Join converted fragments with clean spacing (never smashing two identifier/digit
// tokens together, keeping unary `-1`/`-x` tight, and keeping spaces tidy around punctuation).
#let _join_parts(parts) = {
  let cleaned = parts.filter(p => p != "")
  let out = ""
  let n = cleaned.len()
  let idx = 0
  while idx < n {
    let p = cleaned.at(idx)
    if out == "" {
      out = p
      idx += 1
      continue
    }
    let prev = cleaned.at(idx - 1)
    let prev_prev = if idx >= 2 { cleaned.at(idx - 2) } else { "" }
    let last_c = out.clusters().last()
    let first_c = p.clusters().at(0)
    // Keep unary `-` / `+` tight against its operand (`-1`, `-x`, `= -4`, `(-x)`)
    let is_unary_sign = prev in ("-", "+") and (
      idx == 1 or prev_prev in ("=", "(", "[", ",", ";", "&", "<", ">", "<=", ">=", "!=", ":=", "->", "<-", "=>", "\\ ")
    )
    if is_unary_sign {
      out += p
    } else if last_c == " " or first_c == " " {
      out += p
    } else if first_c in ("_", "^", "'", ",", ";", ")", "]") {
      out += p
    } else if last_c in ("(", "[", "_", "^") {
      out += p
    } else if p == "/" or last_c == "/" {
      out += p
    } else {
      out += " " + p
    }
    idx += 1
  }
  out.replace(regex(" {2,}"), " ").trim()
}

// Recursive-descent LaTeX token list -> Typst math string.
#let _convert_tokens(toks, depth: 0) = {
  if depth > 24 { return _raw_tokens_text(toks) }

  // Handle TeX infix `{a \over b}` / `{n \choose k}`
  let infix = _find_top_infix(toks)
  if infix != none {
    let lhs = _convert_tokens(toks.slice(0, infix.idx), depth: depth + 1)
    let rhs = _convert_tokens(toks.slice(infix.idx + 1), depth: depth + 1)
    if infix.op == "\\over" { return "(" + lhs + ")/(" + rhs + ")" }
    if infix.op == "\\choose" { return "binom(" + lhs + ", " + rhs + ")" }
    return "vec(" + lhs + ", " + rhs + ")"
  }

  let parts = ()
  let n = toks.len()
  let i = 0
  while i < n {
    let t = toks.at(i)

    // Whitespace / newlines
    if t.k == "ws" or t.k == "nl" {
      i += 1
      continue
    }

    // Alignment tab
    if t.k == "amp" {
      parts.push("&")
      i += 1
      continue
    }

    // Bare grouping braces `{ ... }` (with old-style TeX switches like `{\bf x}`)
    if t.k == "lbrace" {
      let arg = _read_arg(toks, i)
      if arg != none {
        let inner = arg.toks
        // Empty `{}` before a script (`{}^n C_r`) needs an empty base `""` in Typst
        let inner_non_ws = inner.filter(x => x.k != "ws" and x.k != "nl")
        if inner_non_ws.len() == 0 {
          let nxt = _skip_ws(toks, arg.next)
          if nxt < n and toks.at(nxt).k in ("sub", "sup") {
            parts.push("\"\"")
          }
          i = arg.next
          continue
        }
        // Check old-style TeX switches (`{\bf x}`, `{\rm d}`, `{\it x}`, `{\cal L}`)
        let first_idx = _skip_ws(inner, 0)
        if first_idx < inner.len() and inner.at(first_idx).k == "cmd" and inner.at(first_idx).v in ("\\bf", "\\rm", "\\it", "\\cal", "\\sf", "\\tt") {
          let sw = inner.at(first_idx).v
          let rest_toks = inner.slice(first_idx + 1)
          let pw = _plain_ascii_word(rest_toks)
          let body = if pw != none and sw in ("\\bf", "\\rm", "\\it", "\\sf", "\\tt") {
            "\"" + _escape_typst_str(pw) + "\""
          } else {
            _convert_tokens(rest_toks, depth: depth + 1)
          }
          let fn = (
            "\\bf": "bold",
            "\\rm": "upright",
            "\\it": "italic",
            "\\cal": "cal",
            "\\sf": "sans",
            "\\tt": "mono",
          ).at(sw)
          parts.push(fn + "(" + body + ")")
          i = arg.next
          continue
        }
        let converted = _convert_tokens(inner, depth: depth + 1)
        if converted != "" { parts.push(converted) }
        i = arg.next
        continue
      }
      i += 1
      continue
    }

    // Stray closing brace
    if t.k == "rbrace" {
      i += 1
      continue
    }

    // Subscripts and superscripts
    if t.k == "sub" or t.k == "sup" {
      let op = t.v
      let arg = _read_arg(toks, i + 1)
      if arg != none {
        // Handle unary `-` or `+` in unbraced scripts like `x^-1` -> `x^(-1)`
        let arg_toks = arg.toks
        let next_i = arg.next
        if not arg.braced and arg_toks.len() == 1 and arg_toks.at(0).k == "punct" and arg_toks.at(0).v in ("-", "+") and next_i < n {
          let arg2 = _read_arg(toks, next_i)
          if arg2 != none {
            arg_toks = arg_toks + arg2.toks
            next_i = arg2.next
          }
        }
        let body = _convert_tokens(arg_toks, depth: depth + 1)
        let script = op + _format_script_arg(body)
        if parts.len() > 0 {
          let prev = parts.pop()
          // If attaching a script to a fraction `(a)/(b)`, wrap it so `^2` applies to the fraction
          if prev.contains(")/(") and not (prev.starts-with("(") and prev.ends-with(")")) {
            parts.push("(" + prev + ")" + script)
          } else {
            parts.push(prev + script)
          }
        } else {
          parts.push("\"\"" + script)
        }
        if "remainder" in arg {
          parts.push(_convert_word(arg.remainder.v))
        }
        i = next_i
        continue
      }
      i += 1
      continue
    }

    // Backslash escapes
    if t.k == "esc" {
      if t.v == "\\\\" {
        parts.push("\\ ")
        i += 1
        if i < n and toks.at(i).k == "punct" and toks.at(i).v == "*" { i += 1 }
        let opt = _read_opt_bracket(toks, i)
        if opt != none { i = opt.next }
        continue
      }
      if t.v == "\\ " { parts.push("space") }
      else if t.v == "\\," { parts.push("thin") }
      else if t.v == "\\;" or t.v == "\\:" { parts.push("med") }
      else if t.v == "\\!" { /* thin negative space: omit */ }
      else if t.v == "\\{" { parts.push("\\{") }
      else if t.v == "\\}" { parts.push("\\}") }
      else if t.v == "\\|" { parts.push("bar.v.double") }
      else if t.v == "\\%" { parts.push("%") }
      else if t.v in ("\\#", "\\$", "\\_", "\\&") { parts.push(t.v) }
      else { parts.push(t.v) }
      i += 1
      continue
    }

    // Words (multi-letter variables, differentials, or known Typst operators)
    if t.k == "word" {
      let w = _convert_word(t.v)
      // If a differential `dif x` is immediately followed by `/` (e.g. `dx/dt`), wrap it
      let nxt = _skip_ws(toks, i + 1)
      if w.starts-with("dif ") and nxt < n and toks.at(nxt).k == "punct" and toks.at(nxt).v == "/" {
        parts.push("(" + w + ")")
      } else if w.starts-with("dif ") and parts.len() > 0 and parts.last() == "/" {
        parts.push("(" + w + ")")
      } else {
        parts.push(w)
      }
      i += 1
      continue
    }

    // Numbers & punctuation
    if t.k == "num" or t.k == "lbrack" or t.k == "rbrack" or t.k == "punct" {
      parts.push(t.v)
      i += 1
      continue
    }

    // LaTeX commands (`\...`)
    if t.k == "cmd" {
      let cmd = t.v

      // Ignored layout/numbering switches
      if cmd in _STRIP_CMDS {
        i += 1
        continue
      }
      if cmd == "\\label" {
        let arg = _read_arg(toks, i + 1)
        i = if arg != none { arg.next } else { i + 1 }
        continue
      }
      if cmd == "\\tag" {
        let j = i + 1
        if j < n and toks.at(j).k == "punct" and toks.at(j).v == "*" { j += 1 }
        let arg = _read_arg(toks, j)
        i = if arg != none { arg.next } else { j }
        continue
      }
      if cmd in ("\\hspace", "\\vspace", "\\kern", "\\mkern", "\\mskip") {
        let j = i + 1
        if j < n and toks.at(j).k == "punct" and toks.at(j).v == "*" { j += 1 }
        let arg = _read_arg(toks, j)
        i = if arg != none { arg.next } else { j }
        parts.push("quad")
        continue
      }

      // `\limits` / `\nolimits` modify the preceding operator atom
      if cmd == "\\limits" or cmd == "\\nolimits" {
        let wrapper = if cmd == "\\limits" { "limits" } else { "scripts" }
        if parts.len() > 0 {
          let prev = parts.pop()
          parts.push(wrapper + "(" + prev + ")")
        }
        i += 1
        continue
      }

      // `\not` negation combinator (`\not=`, `\not\in`, `\not\subset`, etc.)
      if cmd == "\\not" {
        let nxt = _skip_ws(toks, i + 1)
        if nxt < n {
          let nt = toks.at(nxt)
          if nt.k == "punct" and nt.v == "=" { parts.push("!="); i = nxt + 1; continue }
          if nt.k == "cmd" and nt.v == "\\in" { parts.push("in.not"); i = nxt + 1; continue }
          if nt.k == "cmd" and nt.v == "\\subset" { parts.push("subset.not"); i = nxt + 1; continue }
          if nt.k == "cmd" and nt.v == "\\subseteq" { parts.push("subset.eq.not"); i = nxt + 1; continue }
          if nt.k == "cmd" and nt.v == "\\equiv" { parts.push("equiv.not"); i = nxt + 1; continue }
          if nt.k == "cmd" and nt.v == "\\approx" { parts.push("approx.not"); i = nxt + 1; continue }
          if nt.k == "cmd" and nt.v == "\\sim" { parts.push("tilde.not"); i = nxt + 1; continue }
          if nt.k == "cmd" and nt.v == "\\parallel" { parts.push("parallel.not"); i = nxt + 1; continue }
        }
        parts.push("not")
        i += 1
        continue
      }

      // Delimiter sizing macros (`\big`, `\Bigl`, `\biggm`, ...)
      if cmd in _SIZING_CMDS {
        let d = _parse_delim_tok(toks, i + 1)
        if d != none {
          if cmd.ends-with("m") and d.delim != "" {
            parts.push("mid(" + d.delim + ")")
          } else if d.delim != "" {
            parts.push(d.delim)
          }
          i = d.next
        } else {
          i += 1
        }
        continue
      }

      // `\middle <delim>` inside `\left...\right`
      if cmd == "\\middle" {
        let d = _parse_delim_tok(toks, i + 1)
        if d != none {
          if d.delim != "" { parts.push("mid(" + d.delim + ")") }
          i = d.next
        } else {
          i += 1
        }
        continue
      }

      // `\left <delim> ... \right <delim>`
      if cmd == "\\left" {
        let l_parsed = _parse_delim_tok(toks, i + 1)
        if l_parsed != none {
          let matched = _find_matching_right(toks, l_parsed.next)
          if matched != none {
            let r_parsed = _parse_delim_tok(toks, matched.next)
            if r_parsed != none {
              let inner = _convert_tokens(matched.body, depth: depth + 1)
              parts.push(_wrap_lr(l_parsed, inner, r_parsed))
              i = r_parsed.next
              continue
            }
          }
        }
        // Fallback if unmatched `\left`
        if l_parsed != none {
          if l_parsed.delim != "" { parts.push(l_parsed.delim) }
          i = l_parsed.next
        } else {
          i += 1
        }
        continue
      }

      // Stray `\right <delim>` fallback
      if cmd == "\\right" {
        let r_parsed = _parse_delim_tok(toks, i + 1)
        if r_parsed != none {
          if r_parsed.delim != "" { parts.push(r_parsed.delim) }
          i = r_parsed.next
        } else {
          i += 1
        }
        continue
      }

      // Environments: `\begin{...} ... \end{...}`
      if cmd == "\\begin" {
        let env_arg = _read_arg(toks, i + 1)
        if env_arg != none {
          let env_name = _raw_tokens_text(env_arg.toks).trim()
          let body_start = env_arg.next
          let found = _find_env_end(toks, body_start, env_name)
          let body_toks = found.body

          if env_name in _MATRIX_ENVS {
            let delim = _MATRIX_ENVS.at(env_name)
            // Skip optional `[r]`/`[c]`/`[l]` on starred mathtools matrices
            let start_idx = 0
            if env_name.ends-with("*") {
              let opt = _read_opt_bracket(body_toks, 0)
              if opt != none { start_idx = opt.next }
            }
            let rows = _split_rows(body_toks.slice(start_idx))
            let row_strs = ()
            for r in rows {
              let cells = _split_cells(r)
              let cell_strs = cells.map(c => _convert_tokens(c, depth: depth + 1))
              if cell_strs.any(s => s != "") {
                row_strs.push(cell_strs.join(", "))
              }
            }
            let joined = row_strs.join("; ")
            let mat_str = if delim == "(" {
              "mat(" + joined + ")"
            } else if delim == "#none" {
              "mat(delim: #none, " + joined + ")"
            } else if delim == "bar.v.double" {
              "mat(delim: bar.v.double, " + joined + ")"
            } else {
              "mat(delim: \"" + delim + "\", " + joined + ")"
            }
            parts.push(mat_str)
            i = found.next
            continue
          }

          if env_name == "array" {
            let colspec_arg = _read_arg(body_toks, 0)
            let augment_idx = none
            let body_slice = body_toks
            if colspec_arg != none {
              let spec = _raw_tokens_text(colspec_arg.toks).trim()
              let col_count = 0
              for ch in spec.clusters() {
                if ch in ("l", "c", "r") { col_count += 1 }
                else if ch == "|" and col_count > 0 and augment_idx == none { augment_idx = col_count }
              }
              body_slice = body_toks.slice(colspec_arg.next)
            }
            let rows = _split_rows(body_slice)
            let row_strs = ()
            for r in rows {
              let cells = _split_cells(r)
              let cell_strs = cells.map(c => _convert_tokens(c, depth: depth + 1))
              if cell_strs.any(s => s != "") {
                row_strs.push(cell_strs.join(", "))
              }
            }
            let joined = row_strs.join("; ")
            if augment_idx != none {
              parts.push("mat(delim: #none, augment: #" + str(augment_idx) + ", " + joined + ")")
            } else {
              parts.push("mat(delim: #none, " + joined + ")")
            }
            i = found.next
            continue
          }

          if env_name in ("cases", "dcases", "cases*", "rcases") {
            let rows = _split_rows(body_toks)
            let row_strs = ()
            for r in rows {
              let cells = _split_cells(r)
              let cell_strs = ()
              for (ci, c) in cells.enumerate() {
                // In `cases*`, the second column is text mode
                if env_name == "cases*" and ci == 1 {
                  let txt = _raw_tokens_text(c).trim()
                  if txt != "" { cell_strs.push("\"" + _escape_typst_str(txt) + "\"") }
                } else {
                  let s = _convert_tokens(c, depth: depth + 1)
                  if s != "" { cell_strs.push(s) }
                }
              }
              if cell_strs.len() > 0 {
                row_strs.push(cell_strs.join(" & "))
              }
            }
            if env_name == "rcases" {
              parts.push("cases(reverse: #true, " + row_strs.join(", ") + ")")
            } else {
              parts.push("cases(" + row_strs.join(", ") + ")")
            }
            i = found.next
            continue
          }

          if env_name in _ALIGN_ENVS {
            let start_idx = 0
            if env_name in ("alignat", "alignat*") {
              let narg = _read_arg(body_toks, 0)
              if narg != none { start_idx = narg.next }
            }
            let converted = _convert_tokens(body_toks.slice(start_idx), depth: depth + 1)
            if converted != "" { parts.push(converted) }
            i = found.next
            continue
          }

          // Unknown environment: still convert its body rather than failing
          let converted = _convert_tokens(body_toks, depth: depth + 1)
          if converted != "" { parts.push(converted) }
          i = found.next
          continue
        }
        i += 1
        continue
      }

      // Two-argument commands
      if cmd in ("\\frac", "\\dfrac", "\\tfrac", "\\cfrac") {
        let a1 = _read_arg(toks, i + 1)
        if a1 != none {
          let a2 = _read_arg(toks, a1.next)
          if a2 != none {
            let num = _convert_tokens(a1.toks, depth: depth + 1)
            let den = _convert_tokens(a2.toks, depth: depth + 1)
            parts.push("(" + num + ")/(" + den + ")")
            i = a2.next
            continue
          }
        }
        i += 1
        continue
      }

      if cmd in ("\\binom", "\\dbinom", "\\tbinom") {
        let a1 = _read_arg(toks, i + 1)
        if a1 != none {
          let a2 = _read_arg(toks, a1.next)
          if a2 != none {
            let x = _convert_tokens(a1.toks, depth: depth + 1)
            let y = _convert_tokens(a2.toks, depth: depth + 1)
            parts.push("binom(" + x + ", " + y + ")")
            i = a2.next
            continue
          }
        }
        i += 1
        continue
      }

      if cmd in ("\\overset", "\\stackrel") {
        let a1 = _read_arg(toks, i + 1)
        if a1 != none {
          let a2 = _read_arg(toks, a1.next)
          if a2 != none {
            let top = _convert_tokens(a1.toks, depth: depth + 1)
            let base = _convert_tokens(a2.toks, depth: depth + 1)
            parts.push("limits(" + base + ")^" + _format_script_arg(top))
            i = a2.next
            continue
          }
        }
        i += 1
        continue
      }

      if cmd == "\\underset" {
        let a1 = _read_arg(toks, i + 1)
        if a1 != none {
          let a2 = _read_arg(toks, a1.next)
          if a2 != none {
            let bot = _convert_tokens(a1.toks, depth: depth + 1)
            let base = _convert_tokens(a2.toks, depth: depth + 1)
            parts.push("limits(" + base + ")_" + _format_script_arg(bot))
            i = a2.next
            continue
          }
        }
        i += 1
        continue
      }

      // `\sqrt[n]{x}` or `\sqrt{x}`
      if cmd == "\\sqrt" {
        let opt = _read_opt_bracket(toks, i + 1)
        let next_pos = if opt != none { opt.next } else { i + 1 }
        let a1 = _read_arg(toks, next_pos)
        if a1 != none {
          let body = _convert_tokens(a1.toks, depth: depth + 1)
          if opt != none {
            let deg = _convert_tokens(opt.toks, depth: depth + 1)
            parts.push("root(" + deg + ", " + body + ")")
          } else {
            parts.push("sqrt(" + body + ")")
          }
          i = a1.next
          continue
        }
        i += 1
        continue
      }

      // `\xrightarrow[below]{above}` / `\xleftarrow[below]{above}`
      if cmd in ("\\xrightarrow", "\\xleftarrow") {
        let opt = _read_opt_bracket(toks, i + 1)
        let next_pos = if opt != none { opt.next } else { i + 1 }
        let a1 = _read_arg(toks, next_pos)
        let base_arrow = if cmd == "\\xrightarrow" { "->" } else { "<-" }
        let expr = "limits(stretch(" + base_arrow + "))"
        if a1 != none {
          let top = _convert_tokens(a1.toks, depth: depth + 1)
          if top != "" { expr += "^" + _format_script_arg(top) }
          if opt != none {
            let bot = _convert_tokens(opt.toks, depth: depth + 1)
            if bot != "" { expr += "_" + _format_script_arg(bot) }
          }
          parts.push(expr)
          i = a1.next
          continue
        }
        parts.push(base_arrow)
        i += 1
        continue
      }

      // `\overbrace{body}^{label}` / `\underbrace{body}_{label}`
      if cmd in ("\\overbrace", "\\underbrace") {
        let a1 = _read_arg(toks, i + 1)
        if a1 != none {
          let body = _convert_tokens(a1.toks, depth: depth + 1)
          let fn = if cmd == "\\overbrace" { "overbrace" } else { "underbrace" }
          let want_script = if cmd == "\\overbrace" { "sup" } else { "sub" }
          let nxt = _skip_ws(toks, a1.next)
          if nxt < n and toks.at(nxt).k == want_script {
            let sarg = _read_arg(toks, nxt + 1)
            if sarg != none {
              let ann = _convert_tokens(sarg.toks, depth: depth + 1)
              parts.push(fn + "(" + body + ", " + ann + ")")
              i = sarg.next
              continue
            }
          }
          parts.push(fn + "(" + body + ")")
          i = a1.next
          continue
        }
        i += 1
        continue
      }

      // Text-mode commands
      if cmd in ("\\text", "\\textrm", "\\textnormal", "\\mbox", "\\hbox", "\\intertext", "\\shortintertext") {
        let a1 = _read_arg(toks, i + 1)
        if a1 != none {
          let raw_txt = _escape_typst_str(_raw_tokens_text(a1.toks))
          parts.push("\"" + raw_txt + "\"")
          i = a1.next
          continue
        }
        i += 1
        continue
      }

      if cmd in ("\\textbf", "\\textit", "\\textsf", "\\texttt") {
        let a1 = _read_arg(toks, i + 1)
        if a1 != none {
          let raw_txt = _escape_typst_str(_raw_tokens_text(a1.toks))
          let fn = ("\\textbf": "bold", "\\textit": "italic", "\\textsf": "sans", "\\texttt": "mono").at(cmd)
          parts.push(fn + "(\"" + raw_txt + "\")")
          i = a1.next
          continue
        }
        i += 1
        continue
      }

      // `\operatorname*{...}` / `\operatorname{...}`
      if cmd == "\\operatorname" {
        let j = i + 1
        let has_star = false
        if j < n and toks.at(j).k == "punct" and toks.at(j).v == "*" {
          has_star = true
          j += 1
        }
        let a1 = _read_arg(toks, j)
        if a1 != none {
          let name = _escape_typst_str(_raw_tokens_text(a1.toks).trim())
          if has_star {
            parts.push("op(\"" + name + "\", limits: #true)")
          } else {
            parts.push("op(\"" + name + "\")")
          }
          i = a1.next
          continue
        }
        i = j
        continue
      }

      // `\mathbb{...}`
      if cmd == "\\mathbb" {
        let a1 = _read_arg(toks, i + 1)
        if a1 != none {
          let raw_inner = _raw_tokens_text(a1.toks).trim()
          if raw_inner in _BB_SHORTHANDS {
            parts.push(raw_inner + raw_inner)
          } else {
            let body = _convert_tokens(a1.toks, depth: depth + 1)
            parts.push("bb(" + body + ")")
          }
          i = a1.next
          continue
        }
        i += 1
        continue
      }

      // Font style wrappers (`\mathrm`, `\mathbf`, `\bm`, `\boldsymbol`, `\mathsf`, `\mathtt`, `\mathit`)
      if cmd in ("\\mathrm", "\\mathbf", "\\boldsymbol", "\\bm", "\\symbf", "\\mathbfit", "\\mathsf", "\\mathtt", "\\mathit") {
        let a1 = _read_arg(toks, i + 1)
        if a1 != none {
          let fn = (
            "\\mathrm": "upright",
            "\\mathbf": "bold",
            "\\boldsymbol": "bold",
            "\\bm": "bold",
            "\\symbf": "bold",
            "\\mathbfit": "bold",
            "\\mathsf": "sans",
            "\\mathtt": "mono",
            "\\mathit": "italic",
          ).at(cmd)
          let pw = _plain_ascii_word(a1.toks)
          if pw != none {
            // Quote multi-letter plain words so `\mathrm{const}` / `\mathbf{var}` compile cleanly!
            parts.push(fn + "(\"" + _escape_typst_str(pw) + "\")")
          } else {
            let body = _convert_tokens(a1.toks, depth: depth + 1)
            parts.push(fn + "(" + body + ")")
          }
          i = a1.next
          continue
        }
        i += 1
        continue
      }

      // Calligraphic & Fraktur
      if cmd in ("\\mathcal", "\\mathscr", "\\mathfrak") {
        let a1 = _read_arg(toks, i + 1)
        if a1 != none {
          let fn = if cmd == "\\mathfrak" { "frak" } else { "cal" }
          let body = _convert_tokens(a1.toks, depth: depth + 1)
          parts.push(fn + "(" + body + ")")
          i = a1.next
          continue
        }
        i += 1
        continue
      }

      // Accents, cancellation, hiding, boxing, modulo, substack
      let accent_map = (
        "\\hat": "hat",
        "\\widehat": "hat",
        "\\tilde": "tilde",
        "\\widetilde": "tilde",
        "\\bar": "overline",
        "\\overline": "overline",
        "\\underline": "underline",
        "\\vec": "arrow",
        "\\overrightarrow": "arrow",
        "\\overleftarrow": "arrow.l",
        "\\dot": "dot",
        "\\ddot": "dot.double",
        "\\dddot": "dot.triple",
        "\\check": "caron",
        "\\breve": "breve",
        "\\acute": "acute",
        "\\grave": "grave",
        "\\cancel": "cancel",
        "\\bcancel": "cancel",
        "\\xcancel": "cancel",
        "\\phantom": "std.hide",
        "\\hphantom": "std.hide",
        "\\vphantom": "std.hide",
      )
      if cmd in accent_map {
        let a1 = _read_arg(toks, i + 1)
        if a1 != none {
          let body = _convert_tokens(a1.toks, depth: depth + 1)
          parts.push(accent_map.at(cmd) + "(" + body + ")")
          i = a1.next
          continue
        }
        i += 1
        continue
      }

      if cmd in ("\\smash", "\\mathclap", "\\mathllap", "\\mathrlap", "\\mathbin", "\\mathrel", "\\mathord", "\\mathop", "\\mathopen", "\\mathclose", "\\mathpunct") {
        let j = i + 1
        if cmd == "\\smash" {
          let opt = _read_opt_bracket(toks, j)
          if opt != none { j = opt.next }
        }
        let a1 = _read_arg(toks, j)
        if a1 != none {
          let body = _convert_tokens(a1.toks, depth: depth + 1)
          if body != "" { parts.push(body) }
          i = a1.next
          continue
        }
        i = j
        continue
      }

      if cmd == "\\boxed" {
        let a1 = _read_arg(toks, i + 1)
        if a1 != none {
          let body = _convert_tokens(a1.toks, depth: depth + 1)
          parts.push("#box(stroke: 0.5pt, inset: 3pt)[$" + body + "$]")
          i = a1.next
          continue
        }
        i += 1
        continue
      }

      if cmd == "\\pmod" or cmd == "\\pod" {
        let a1 = _read_arg(toks, i + 1)
        if a1 != none {
          let body = _convert_tokens(a1.toks, depth: depth + 1)
          if cmd == "\\pmod" {
            parts.push("(mod " + body + ")")
          } else {
            parts.push("(" + body + ")")
          }
          i = a1.next
          continue
        }
        i += 1
        continue
      }

      if cmd == "\\substack" {
        let a1 = _read_arg(toks, i + 1)
        if a1 != none {
          let rows = _split_rows(a1.toks).map(r => _convert_tokens(r, depth: depth + 1)).filter(s => s != "")
          parts.push(rows.join(" \\ "))
          i = a1.next
          continue
        }
        i += 1
        continue
      }

      if cmd == "\\textcolor" or cmd == "\\color" {
        let c_arg = _read_arg(toks, i + 1)
        if c_arg != none {
          let color_name = lower(_raw_tokens_text(c_arg.toks).trim())
          if cmd == "\\textcolor" {
            let b_arg = _read_arg(toks, c_arg.next)
            if b_arg != none {
              let body = _convert_tokens(b_arg.toks, depth: depth + 1)
              if color_name in _SAFE_COLORS {
                parts.push("#text(fill: " + color_name + ")[$" + body + "$]")
              } else {
                parts.push(body)
              }
              i = b_arg.next
              continue
            }
          }
          i = c_arg.next
          continue
        }
        i += 1
        continue
      }

      // Direct symbol table lookup
      let sym = _LATEX_SYMBOLS.at(cmd, default: none)
      if sym != none {
        if sym != "" { parts.push(sym) }
        i += 1
        continue
      }

      // Unknown `\command`: keep as-is so user can see what wasn't mapped
      parts.push(cmd)
      i += 1
      continue
    }

    i += 1
  }

  _join_parts(parts)
}

#let _convert_latex_math_body(raw) = {
  let toks = _tokenize_latex(raw.trim())
  _convert_tokens(toks)
}

// ─── Document-level mixed prose + math scanner ───────────────────────────────

#let _looks_like_math_segment(body) = {
  let t = body.trim()
  if t == "" { return false }
  if t.contains("`") { return false }
  if t.contains("\\") { return true }
  if t.contains("^") or t.contains("_") { return true }
  // Single variable or short algebraic formula (not currency like `$5 to $10` or `$50/month`)
  if t.match(regex("^[0-9,.]+(\\s|$)")) != none { return false }
  if t.match(regex("(?i)^[0-9,.]+\\s*/\\s*(mo|month|yr|year|wk|week|day|hr|hour|user|seat|gb|mb|tb|item|unit)\\b")) != none {
    return false
  }
  true
}

// Skip `#box(...)[$...$]` / `#text(...)[$...$]` emitted by `\boxed` / `\textcolor`
// so searching for a closing `$` never splits a nested Typst math wrapper.
#let _skip_nested_typst_math_call(chars, i) = {
  let n = chars.len()
  if i >= n or chars.at(i) != "#" { return none }
  let k = i + 1
  while k < n and ((chars.at(k) >= "a" and chars.at(k) <= "z") or (chars.at(k) >= "A" and chars.at(k) <= "Z") or chars.at(k) == "_") {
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

#let _find_closing_delim(chars, start, d1, d2) = {
  let n = chars.len()
  let i = start
  while i < n {
    if chars.at(i) == "\\" and i + 1 < n {
      if d2 != none and chars.at(i) == d1 and chars.at(i + 1) == d2 {
        return i
      }
      i += 2
      continue
    }
    if d2 == none and d1 == "$" and chars.at(i) == "#" {
      let skipped = _skip_nested_typst_math_call(chars, i)
      if skipped != none {
        i = skipped
        continue
      }
    }
    if d2 == none {
      if chars.at(i) == d1 { return i }
    } else {
      if i + 1 < n and chars.at(i) == d1 and chars.at(i + 1) == d2 {
        return i
      }
    }
    i += 1
  }
  none
}

#let _slice_c(chars, from, to) = {
  if from >= to { return "" }
  chars.slice(from, to).join()
}

// Shared scanner for `#raw("...")`, fenced code blocks (`~~~` / ```` ``` ````),
// and exact-length inline backtick spans (never crossing blank lines `\n\n`).
// Returns the index immediately after the code construct, or `none`.
#let _skip_code_at(chars, i) = {
  let n = chars.len()
  if i >= n { return none }
  let c = chars.at(i)

  // Typst `#raw("...")` string literal
  if c == "#" and _slice_c(chars, i, calc.min(n, i + 6)) == "#raw(\"" {
    let j = i + 6
    while j < n and chars.at(j) != "\"" {
      if chars.at(j) == "\\" and j + 1 < n { j += 2 } else { j += 1 }
    }
    if j < n and chars.at(j) == "\"" {
      return if j + 1 < n and chars.at(j + 1) == ")" { j + 2 } else { j + 1 }
    }
    return n
  }

  let at_line_start = i == 0 or chars.at(i - 1) == "\n"
  if not at_line_start {
    // Allow up to 3 leading spaces before a fenced code block
    let p = i - 1
    let sp = 0
    while p >= 0 and chars.at(p) == " " and sp < 3 {
      sp += 1
      p -= 1
    }
    if p < 0 or chars.at(p) == "\n" {
      at_line_start = true
    }
  }

  // Tilde fenced code block (`~~~...~~~`)
  if c == "~" and at_line_start and i + 2 < n and chars.at(i + 1) == "~" and chars.at(i + 2) == "~" {
    let k = 0
    while i + k < n and chars.at(i + k) == "~" { k += 1 }
    let j = i + k
    while j < n and chars.at(j) != "\n" { j += 1 }
    while j < n {
      if chars.at(j) == "\n" {
        let ls = j + 1
        let sp = 0
        while ls < n and chars.at(ls) == " " and sp < 3 { ls += 1; sp += 1 }
        let m = 0
        while ls + m < n and chars.at(ls + m) == "~" { m += 1 }
        if m >= k {
          let le = ls + m
          while le < n and (chars.at(le) == " " or chars.at(le) == "\t") { le += 1 }
          if le >= n or chars.at(le) == "\n" {
            return le
          }
        }
      }
      j += 1
    }
    return n
  }

  // Backtick fenced code block (`k >= 3` at line start, no backticks in info string)
  // OR inline backtick code span (exact `m == k`, never crossing a blank line `\n\n`).
  if c == "`" {
    let k = 0
    while i + k < n and chars.at(i + k) == "`" { k += 1 }

    if at_line_start and k >= 3 {
      // Verify CommonMark rule: info string on opening backtick fence cannot contain `` ` ``
      let info_end = i + k
      let has_info_bt = false
      while info_end < n and chars.at(info_end) != "\n" {
        if chars.at(info_end) == "`" { has_info_bt = true; break }
        info_end += 1
      }
      if not has_info_bt {
        let j = info_end
        while j < n {
          if chars.at(j) == "\n" {
            let ls = j + 1
            let sp = 0
            while ls < n and chars.at(ls) == " " and sp < 3 { ls += 1; sp += 1 }
            let m = 0
            while ls + m < n and chars.at(ls + m) == "`" { m += 1 }
            if m >= k {
              let le = ls + m
              while le < n and (chars.at(le) == " " or chars.at(le) == "\t") { le += 1 }
              if le >= n or chars.at(le) == "\n" {
                return le
              }
            }
          }
          j += 1
        }
        return n
      }
    }

    // Inline code span: exact run length `m == k`, never crossing a paragraph break (`\n\n`)
    let j = i + k
    while j < n {
      if chars.at(j) == "\n" and j + 1 < n and chars.at(j + 1) == "\n" {
        break
      }
      if chars.at(j) == "`" {
        let m = 0
        while j + m < n and chars.at(j + m) == "`" { m += 1 }
        if m == k {
          return j + k
        }
        j += m
      } else {
        j += 1
      }
    }
    return i + k
  }

  none
}

// Determine whether a math body genuinely contains LaTeX syntax that needs
// conversion (vs already-valid Typst math like `$x = (-b plus.minus sqrt(...))/(2 a)$`).
// Making conversion idempotent guarantees that running `latex-math` before OR
// after `markdown-typst` (or twice in a row) never double-converts Typst math.
#let _body_needs_latex_conversion(body) = {
  let t = body.trim()
  if t == "" { return false }
  // Definite LaTeX constructs: backslash commands/escapes or brace grouping
  if t.contains("\\") or t.contains("{") or t.contains("}") { return true }
  // Already-converted Typst math signatures -> never re-tokenize as LaTeX
  if t.match(regex("\\b[A-Za-z]+\\.[A-Za-z]+\\b")) != none { return false }
  if t.match(regex("\\b(mat|cases|lr|frac|op|bb|cal|frak|upright|bold|root|binom|overbrace|underbrace|cancel|mid|limits|scripts)\\(")) != none { return false }
  if t.contains("#none") or t.contains("#true") or t.contains("#false") or t.contains("#box(") or t.contains("#text(") or t.contains("dif ") { return false }
  if t.contains("_(") or t.contains("^(") { return false }
  // Check for LaTeX implicit multi-letter products (e.g. `mc^2`, `ax^2`, `dx`)
  // outside quoted strings
  let no_str = t.replace(regex("\"[^\"]*\""), "")
  for m in no_str.matches(regex("[A-Za-z]{2,}")) {
    if m.text not in _TYPST_BUILTIN_OPS and m.text not in _TYPST_SHORT_MATH_KEYWORDS {
      return true
    }
  }
  false
}

// Detect whether the text on the current line immediately before `idx` is a
// Markdown blockquote prefix (e.g. `> ` or `> > `).
#let _blockquote_prefix_before(chars, idx) = {
  let start = idx
  while start > 0 and chars.at(start - 1) != "\n" {
    start -= 1
  }
  let before = _slice_c(chars, start, idx)
  if before.match(regex("^ {0,3}(?:> ?)+$")) != none {
    before
  } else {
    ""
  }
}

#let _strip_blockquote_prefix(body, prefix) = {
  if prefix == "" or not body.contains("\n") { return body }
  let out = ()
  for line in body.split("\n") {
    let cleaned = line.replace(regex("^ {0,3}(?:> ?)+"), "")
    out.push(cleaned)
  }
  out.join("\n")
}

// Check if `raw` contains delimited math segments (`$$...$$`, `\[...\]`, `\(...\)`,
// `\begin{...}...\end{...}`, or `$...$`) mixed with prose or multiple equations.
// Skips backtick/tilde code blocks, inline code spans, and already-valid Typst
// display/inline math so it composes cleanly with `markdown-typst` in any order.
#let _convert_mixed_document(raw) = {
  let norm = raw.replace("\r\n", "\n").replace("\r", "\n")
  let chars = norm.clusters()
  let n = chars.len()
  let i = 0
  let out = ()
  let converted_any = false

  while i < n {
    let c = chars.at(i)

    // Preserve `#raw("...")`, fenced code blocks (`~~~` / ```` ``` ````),
    // and inline backtick code spans verbatim.
    if c == "#" or c == "~" or c == "`" {
      let code_end = _skip_code_at(chars, i)
      if code_end != none {
        out.push(_slice_c(chars, i, code_end))
        i = code_end
        continue
      }
    }

    // Escaped `\$` in prose -> keep verbatim
    if c == "\\" and i + 1 < n and chars.at(i + 1) == "$" {
      out.push("\\$")
      i += 2
      continue
    }

    // `$$ ... $$` display math (never match across blank lines `\n\n` or backticks)
    if c == "$" and i + 1 < n and chars.at(i + 1) == "$" {
      let end = _find_closing_delim(chars, i + 2, "$", "$")
      if end != none {
        let raw_body = _slice_c(chars, i + 2, end)
        if not raw_body.contains("\n\n") and not raw_body.contains("`") and raw_body.trim() != "" {
          let bq = _blockquote_prefix_before(chars, i)
          let body = _strip_blockquote_prefix(raw_body, bq)
          let conv = _convert_latex_math_body(body)
          let rendered = if bq != "" and conv.contains("\n") {
            "$ " + conv.replace("\n", "\n" + bq) + " $"
          } else {
            "$ " + conv + " $"
          }
          out.push(rendered)
          converted_any = true
          i = end + 2
          continue
        }
      }
    }

    // `\[ ... \]` display math (reject Typst escaped brackets spanning `$`, `\n\n`, `` ` ``, or `], [`)
    if c == "\\" and i + 1 < n and chars.at(i + 1) == "[" {
      let end = _find_closing_delim(chars, i + 2, "\\", "]")
      if end != none {
        let bq = _blockquote_prefix_before(chars, i)
        let raw_body = _slice_c(chars, i + 2, end)
        if not raw_body.contains("$") and not raw_body.contains("\n\n") and not raw_body.contains("`") and not raw_body.contains("], [") and _looks_like_math_segment(raw_body) {
          let body = _strip_blockquote_prefix(raw_body, bq)
          let conv = _convert_latex_math_body(body)
          let rendered = if bq != "" and conv.contains("\n") {
            "$ " + conv.replace("\n", "\n" + bq) + " $"
          } else {
            "$ " + conv + " $"
          }
          out.push(rendered)
          converted_any = true
          i = end + 2
          continue
        }
      }
    }

    // `\( ... \)` inline math (reject escaped parens spanning `$`, `\n\n`, `` ` ``, or `], [`)
    if c == "\\" and i + 1 < n and chars.at(i + 1) == "(" {
      let end = _find_closing_delim(chars, i + 2, "\\", ")")
      if end != none {
        let body = _slice_c(chars, i + 2, end)
        if not body.contains("$") and not body.contains("\n\n") and not body.contains("`") and not body.contains("], [") and _looks_like_math_segment(body) {
          let conv = _convert_latex_math_body(body)
          out.push("$" + conv + "$")
          converted_any = true
          i = end + 2
          continue
        }
      }
    }

    // Top-level `\begin{align|equation|gather|multline|eqnarray|...} ... \end{...}`
    if c == "\\" and _slice_c(chars, i, calc.min(n, i + 7)) == "\\begin{" {
      let rest_str = _slice_c(chars, i, n)
      let brace_end = rest_str.position("}")
      if brace_end != none {
        let env_name = rest_str.slice(7, brace_end).trim()
        let end_tag = "\\end{" + env_name + "}"
        let end_pos = rest_str.position(end_tag)
        if end_pos != none and (env_name in _ALIGN_ENVS or env_name in _MATRIX_ENVS or env_name in ("cases", "dcases", "cases*", "rcases", "array")) {
          let seg = rest_str.slice(0, end_pos + end_tag.len())
          let conv = _convert_latex_math_body(seg)
          out.push("$ " + conv + " $")
          converted_any = true
          i += seg.clusters().len()
          continue
        }
      }
    }

    // Single `$ ... $`: distinguish Typst display math (`$ ... $`), LaTeX inline
    // math (`$...$`), already-valid Typst inline math, and currency (`$5 to $10`).
    if c == "$" and (i + 1 >= n or chars.at(i + 1) != "$") {
      if i + 1 < n and (chars.at(i + 1) == " " or chars.at(i + 1) == "\n") {
        // Typst display math (`$ ... $` or `$\n...\n$`): consume through its
        // matching `$` so the closing `$` can NEVER pair with a later equation!
        let end = _find_closing_delim(chars, i + 1, "$", none)
        if end != none and end > i + 1 {
          let body = _slice_c(chars, i + 1, end)
          if not body.contains("\n\n") and (body.ends-with(" ") or body.ends-with("\n")) and _looks_like_math_segment(body) {
            if _body_needs_latex_conversion(body) {
              let conv = _convert_latex_math_body(body)
              out.push("$ " + conv + " $")
              converted_any = true
            } else {
              out.push("$" + body + "$")
            }
            i = end + 1
            continue
          }
        }
      } else if i + 1 < n {
        let end = _find_closing_delim(chars, i + 1, "$", none)
        if end != none and end > i + 1 {
          let body = _slice_c(chars, i + 1, end)
          if not body.contains("\n\n") and not body.ends-with(" ") and _looks_like_math_segment(body) {
            if _body_needs_latex_conversion(body) {
              let conv = _convert_latex_math_body(body)
              out.push("$" + conv + "$")
              converted_any = true
            } else {
              out.push("$" + body + "$")
            }
            i = end + 1
            continue
          }
        }
      }
    }

    out.push(c)
    i += 1
  }

  let joined = if out.len() == 0 { "" } else { out.join("") }
  (text: joined, converted: converted_any)
}

#let _strip_single_outer_delim(t) = {
  // Check if `t` is ONE single delimited equation (not two equations `$$a$$ $$b$$`).
  if t.starts-with("$$") and t.ends-with("$$") and t.len() > 4 {
    let inner = t.slice(2, t.len() - 2)
    if not inner.contains("$$") {
      return (wrapped: true, block: true, body: inner)
    }
  }
  if t.starts-with("\\[") and t.ends-with("\\]") and t.len() > 4 {
    let inner = t.slice(2, t.len() - 2)
    if not inner.contains("\\]") {
      return (wrapped: true, block: true, body: inner)
    }
  }
  if t.starts-with("\\(") and t.ends-with("\\)") and t.len() > 4 {
    let inner = t.slice(2, t.len() - 2)
    if not inner.contains("\\)") {
      return (wrapped: true, block: false, body: inner)
    }
  }
  if t.starts-with("$") and t.ends-with("$") and t.len() > 2 and not t.starts-with("$$") {
    let inner = t.slice(1, t.len() - 1)
    if not inner.contains("$") {
      return (wrapped: true, block: false, body: inner)
    }
  }
  none
}

#let convert_latex(raw, cursor_context: "unknown", wrap_bare_in_prose: false) = {
  let norm = raw.replace("\r\n", "\n").replace("\r", "\n")
  let t = norm.trim()
  if t == "" { return norm }

  let in_math = cursor_context in ("math-inline", "math-block")

  // Case 1: Single delimited equation (`$$...$$`, `\[...\]`, `\(...\)`, `$...$`)
  let single = _strip_single_outer_delim(t)
  if single != none {
    let converted = _convert_latex_math_body(single.body)
    if in_math { return converted }
    return if single.block { "$ " + converted + " $" } else { "$" + converted + "$" }
  }

  // Case 2: Mixed prose + math or multiple delimited equations
  if not in_math and (t.contains("$$") or t.contains("\\[") or t.contains("\\(") or t.contains("\\begin{") or t.contains("$")) {
    let mixed = _convert_mixed_document(norm)
    if mixed.converted { return mixed.text }
    // If the input already contained `$`, backticks, or multi-paragraph prose
    // and `_convert_mixed_document` found no LaTeX to convert, NEVER fall
    // through to bare-equation wrapping (which would wrap the whole document in `$...$`).
    if t.contains("$") or t.contains("`") or t.contains("\n\n") {
      return norm
    }
  }

  // Case 3: Bare LaTeX math (no outer `$` / `\[` delimiters)
  // Guard against ever wrapping multi-paragraph prose or Typst markup as bare math.
  if not in_math and (t.contains("\n\n") or t.contains("`") or t.contains("#raw(") or t.contains("#table(") or t.contains("#link(") or t.contains("#quote(")) {
    return norm
  }
  let converted = _convert_latex_math_body(t)
  if in_math { return converted }
  if wrap_bare_in_prose and cursor_context == "prose" {
    let is_block = t.contains("\\begin{") or t.contains("\\\\") or t.contains("\\sum") or t.contains("\\int") or t.contains("\\prod")
    return if is_block { "$ " + converted + " $" } else { "$" + converted + "$" }
  }
  converted
}

/// Strip Typst `#raw("...")`, fenced code blocks (`` ``` `` / `~~~`), and
/// exact-length inline backtick spans using the same `_skip_code_at` scanner
/// as `_convert_mixed_document` so detection and conversion never diverge.
#let _strip_code_for_latex_detect(raw) = {
  let norm = raw.replace("\r\n", "\n").replace("\r", "\n")
  let chars = norm.clusters()
  let n = chars.len()
  let out = ()
  let i = 0
  while i < n {
    let c = chars.at(i)
    if c == "#" or c == "~" or c == "`" {
      let code_end = _skip_code_at(chars, i)
      if code_end != none {
        i = code_end
        continue
      }
    }
    out.push(c)
    i += 1
  }
  if out.len() == 0 { "" } else { out.join("") }
}

#let _looks_like_latex(text) = {
  let raw_t = text.replace("\r\n", "\n").replace("\r", "\n").trim()
  if raw_t.len() < 3 or raw_t.len() > 16000 { return false }
  let t = _strip_code_for_latex_detect(raw_t)
  if t.trim().len() < 3 { return false }
  // Require a matched pair with non-empty inner content and no blank-line / backtick span.
  for m in t.matches(regex("\\$\\$([^$]+)\\$\\$")) {
    let inner = m.captures.at(0)
    if inner.trim() != "" and not inner.contains("\n\n") and not inner.contains("`") {
      return true
    }
  }
  for m in t.matches(regex("\\\\\\[([^$]*?)\\\\\\]")) {
    let inner = m.captures.at(0)
    if inner.trim() != "" and not inner.contains("\n\n") and not inner.contains("`") and not inner.contains("], [") and _looks_like_math_segment(inner) {
      return true
    }
  }
  for m in t.matches(regex("\\\\\\(([^$]*?)\\\\\\)")) {
    let inner = m.captures.at(0)
    if inner.trim() != "" and not inner.contains("\n\n") and not inner.contains("`") and not inner.contains("], [") and _looks_like_math_segment(inner) {
      return true
    }
  }
  // Check ALL backslash commands so an earlier non-math macro (`\ref{eq1}`) or
  // path never masks a genuine LaTeX math command later in the paste.
  for m in t.matches(regex("\\\\[A-Za-z]{2,}")) {
    let cmd = m.text
    if cmd in _LATEX_SYMBOLS or cmd in _SIZING_CMDS or cmd in _STRIP_CMDS or cmd in (
      "\\frac", "\\dfrac", "\\tfrac", "\\cfrac", "\\binom", "\\dbinom", "\\tbinom",
      "\\sqrt", "\\begin", "\\end", "\\left", "\\right", "\\middle",
      "\\text", "\\textbf", "\\textit", "\\textrm", "\\mbox", "\\operatorname",
      "\\mathrm", "\\mathbf", "\\boldsymbol", "\\bm", "\\mathcal", "\\mathscr", "\\mathfrak", "\\mathbb",
      "\\mathsf", "\\mathtt", "\\mathit", "\\hat", "\\widehat", "\\tilde", "\\widetilde",
      "\\bar", "\\overline", "\\underline", "\\vec", "\\overrightarrow", "\\overleftarrow",
      "\\dot", "\\ddot", "\\dddot", "\\overbrace", "\\underbrace", "\\overset", "\\underset",
      "\\stackrel", "\\cancel", "\\boxed", "\\limits", "\\nolimits", "\\substack",
      "\\xrightarrow", "\\xleftarrow", "\\pmod", "\\not", "\\over", "\\choose",
    ) {
      return true
    }
  }
  // Inline `$ ... $` containing LaTeX brace scripts (`x^{2}`, `a_{i+1}`)
  if t.contains("$") and (t.contains("^{") or t.contains("_{")) {
    return true
  }
  false
}

// ─── Typst -> LaTeX converter (reverse direction) ────────────────────────────

#let _TYPST_TO_LATEX_SYMS = (
  "infinity": "\\infty",
  "partial": "\\partial",
  "diff": "\\partial",
  "nabla": "\\nabla",
  "forall": "\\forall",
  "exists": "\\exists",
  "exists.not": "\\nexists",
  "emptyset": "\\emptyset",
  "without": "\\setminus",
  "subset.eq": "\\subseteq",
  "supset.eq": "\\supseteq",
  "subset.neq": "\\subsetneq",
  "supset.neq": "\\supsetneq",
  "subset": "\\subset",
  "supset": "\\supset",
  "in.not": "\\notin",
  "in.rev": "\\ni",
  "in": "\\in",
  "union.big": "\\bigcup",
  "inter.big": "\\bigcap",
  "sect.big": "\\bigcap",
  "union": "\\cup",
  "inter": "\\cap",
  "sect": "\\cap",
  "and.big": "\\bigwedge",
  "or.big": "\\bigvee",
  "and": "\\land",
  "or": "\\lor",
  "not": "\\neg",
  "therefore": "\\therefore",
  "because": "\\because",
  "perp": "\\perp",
  "parallel": "\\parallel",
  "dagger": "\\dagger",
  "dagger.double": "\\ddagger",
  "star.op": "\\star",
  "ast.op": "\\ast",
  "bullet.op": "\\bullet",
  "top": "\\top",
  "bot": "\\bot",
  "approx": "\\approx",
  "equiv": "\\equiv",
  "tilde.eq": "\\simeq",
  "tilde.equiv": "\\cong",
  "tilde.op": "\\sim",
  "prop": "\\propto",
  "dot.op": "\\cdot",
  "dots.h.c": "\\cdots",
  "dots.h": "\\ldots",
  "dots.v": "\\vdots",
  "dots.down": "\\ddots",
  "dots": "\\dots",
  "times.o.big": "\\bigotimes",
  "plus.o.big": "\\bigoplus",
  "dot.o.big": "\\bigodot",
  "times.o": "\\otimes",
  "plus.o": "\\oplus",
  "minus.o": "\\ominus",
  "dot.o": "\\odot",
  "slash.o": "\\oslash",
  "times": "\\times",
  "div": "\\div",
  "compose": "\\circ",
  "plus.minus": "\\pm",
  "minus.plus": "\\mp",
  "chevron.l": "\\langle",
  "chevron.r": "\\rangle",
  "floor.l": "\\lfloor",
  "floor.r": "\\rfloor",
  "ceil.l": "\\lceil",
  "ceil.r": "\\rceil",
  "bar.v.double": "\\|",
  "arrow.l.double": "\\Leftarrow",
  "arrow.r.hook": "\\hookrightarrow",
  "arrow.l.hook": "\\hookleftarrow",
  "arrow.r.twohead": "\\twoheadrightarrow",
  "arrow.t": "\\uparrow",
  "arrow.b": "\\downarrow",
  "arrow.t.b": "\\updownarrow",
  "arrow.t.double": "\\Uparrow",
  "arrow.b.double": "\\Downarrow",
  "harpoons.rtlb": "\\rightleftharpoons",
  "sum": "\\sum",
  "product.co": "\\coprod",
  "product": "\\prod",
  "integral.cont": "\\oint",
  "integral.double": "\\iint",
  "integral.triple": "\\iiint",
  "integral": "\\int",
  "lim": "\\lim",
  "limsup": "\\limsup",
  "liminf": "\\liminf",
  "log": "\\log",
  "ln": "\\ln",
  "lg": "\\lg",
  "exp": "\\exp",
  "sin": "\\sin",
  "cos": "\\cos",
  "tan": "\\tan",
  "cot": "\\cot",
  "sec": "\\sec",
  "csc": "\\csc",
  "arcsin": "\\arcsin",
  "arccos": "\\arccos",
  "arctan": "\\arctan",
  "sinh": "\\sinh",
  "cosh": "\\cosh",
  "tanh": "\\tanh",
  "coth": "\\coth",
  "det": "\\det",
  "min": "\\min",
  "max": "\\max",
  "sup": "\\sup",
  "inf": "\\inf",
  "arg": "\\arg",
  "deg": "\\deg",
  "dim": "\\dim",
  "ker": "\\ker",
  "gcd": "\\gcd",
  "hom": "\\hom",
  "Pr": "\\Pr",
  "alpha": "\\alpha",
  "beta": "\\beta",
  "gamma": "\\gamma",
  "delta": "\\delta",
  "epsilon.alt": "\\epsilon",
  "epsilon": "\\varepsilon",
  "zeta": "\\zeta",
  "eta": "\\eta",
  "theta.alt": "\\vartheta",
  "theta": "\\theta",
  "iota": "\\iota",
  "kappa.alt": "\\varkappa",
  "kappa": "\\kappa",
  "lambda": "\\lambda",
  "mu": "\\mu",
  "nu": "\\nu",
  "xi": "\\xi",
  "pi.alt": "\\varpi",
  "pi": "\\pi",
  "rho.alt": "\\varrho",
  "rho": "\\rho",
  "sigma.alt": "\\varsigma",
  "sigma": "\\sigma",
  "tau": "\\tau",
  "upsilon": "\\upsilon",
  "phi.alt": "\\phi",
  "phi": "\\varphi",
  "chi": "\\chi",
  "psi": "\\psi",
  "omega": "\\omega",
  "Gamma": "\\Gamma",
  "Delta": "\\Delta",
  "Theta": "\\Theta",
  "Lambda": "\\Lambda",
  "Xi": "\\Xi",
  "Pi": "\\Pi",
  "Sigma": "\\Sigma",
  "Upsilon": "\\Upsilon",
  "Phi": "\\Phi",
  "Psi": "\\Psi",
  "Omega": "\\Omega",
  "ell": "\\ell",
  "planck": "\\hbar",
  "planck.reduce": "\\hbar",
  "pee": "\\wp",
  "Re": "\\Re",
  "Im": "\\Im",
  "aleph": "\\aleph",
  "angle": "\\angle",
  "degree": "\\degree",
  "prime": "\\prime",
  "quad": "\\quad",
  "wide": "\\qquad",
  "thin": "\\,",
  "med": "\\;",
  "thick": "\\;",
  "space": "\\ ",
  "RR": "\\mathbb{R}",
  "ZZ": "\\mathbb{Z}",
  "NN": "\\mathbb{N}",
  "QQ": "\\mathbb{Q}",
  "CC": "\\mathbb{C}",
)

#let _find_matching_paren(chars, open_idx) = {
  let n = chars.len()
  let depth = 0
  let in_str = false
  let i = open_idx
  while i < n {
    let c = chars.at(i)
    if in_str {
      if c == "\\" and i + 1 < n { i += 2; continue }
      if c == "\"" { in_str = false }
      i += 1
      continue
    }
    if c == "\"" { in_str = true; i += 1; continue }
    if c == "(" { depth += 1 }
    else if c == ")" {
      depth -= 1
      if depth == 0 { return i }
    }
    i += 1
  }
  none
}

#let _split_top_level(s, sep) = {
  let chars = s.clusters()
  let n = chars.len()
  let out = ()
  let cur = ""
  let depth = 0
  let in_str = false
  let i = 0
  while i < n {
    let c = chars.at(i)
    if in_str {
      if c == "\\" and i + 1 < n { cur += c + chars.at(i + 1); i += 2; continue }
      if c == "\"" { in_str = false }
      cur += c
      i += 1
      continue
    }
    if c == "\"" { in_str = true; cur += c; i += 1; continue }
    if c in ("(", "[", "{") { depth += 1 }
    else if c in (")", "]", "}") and depth > 0 { depth -= 1 }
    if depth == 0 and c == sep {
      out.push(cur.trim())
      cur = ""
    } else {
      cur += c
    }
    i += 1
  }
  out.push(cur.trim())
  out
}

#let _convert_typst_math_body(raw, depth: 0) = {
  if depth > 20 { return raw }
  let s = raw.replace("\r\n", "\n").replace("\r", "\n").trim()
  let chars = s.clusters()
  let n = chars.len()
  let parts = ()
  let i = 0

  while i < n {
    let c = chars.at(i)

    if c == " " or c == "\t" or c == "\n" or c == "\r" {
      i += 1
      continue
    }

    // Quoted string `"hello"` -> `\text{hello}`
    if c == "\"" {
      let j = i + 1
      let content = ""
      while j < n {
        if chars.at(j) == "\\" and j + 1 < n {
          content += chars.at(j + 1)
          j += 2
          continue
        }
        if chars.at(j) == "\"" { break }
        content += chars.at(j)
        j += 1
      }
      parts.push("\\text{" + content + "}")
      i = j + 1
      continue
    }

    // Typst math line break `\ ` or escaped braces `\{`, `\}`
    if c == "\\" {
      if i + 1 < n {
        let nc = chars.at(i + 1)
        if nc in (" ", "\n", "\t") {
          parts.push("\\\\")
          i += 2
          continue
        }
        if nc in ("{", "}", "#", "$", "%", "&", "_") {
          parts.push("\\" + nc)
          i += 2
          continue
        }
      }
      parts.push("\\\\")
      i += 1
      continue
    }

    // Multi-char operators (`<==>`, `==>`, `<==`, `<=>`, `<->`, `|->`, `=>`, `->`, `<-`, `<=`, `>=`, `!=`, `<<`, `>>`, `:=`)
    let rem4 = _slice_c(chars, i, calc.min(n, i + 4))
    let rem3 = _slice_c(chars, i, calc.min(n, i + 3))
    let rem2 = _slice_c(chars, i, calc.min(n, i + 2))
    if rem4 == "<==>" { parts.push("\\iff"); i += 4; continue }
    if rem4 == "|-->" { parts.push("\\longmapsto"); i += 4; continue }
    if rem3 == "==>" { parts.push("\\implies"); i += 3; continue }
    if rem3 == "<==" { parts.push("\\impliedby"); i += 3; continue }
    if rem3 == "<=>" { parts.push("\\Leftrightarrow"); i += 3; continue }
    if rem3 == "<->" { parts.push("\\leftrightarrow"); i += 3; continue }
    if rem3 == "|->" { parts.push("\\mapsto"); i += 3; continue }
    if rem3 == "-->" { parts.push("\\longrightarrow"); i += 3; continue }
    if rem3 == "<--" { parts.push("\\longleftarrow"); i += 3; continue }
    if rem2 == "=>" { parts.push("\\Rightarrow"); i += 2; continue }
    if rem2 == "->" { parts.push("\\to"); i += 2; continue }
    if rem2 == "<-" { parts.push("\\leftarrow"); i += 2; continue }
    if rem2 == "<=" { parts.push("\\leq"); i += 2; continue }
    if rem2 == ">=" { parts.push("\\geq"); i += 2; continue }
    if rem2 == "!=" { parts.push("\\neq"); i += 2; continue }
    if rem2 == "<<" { parts.push("\\ll"); i += 2; continue }
    if rem2 == ">>" { parts.push("\\gg"); i += 2; continue }
    if rem2 == ":=" { parts.push("\\coloneqq"); i += 2; continue }

    // Parenthesized expression (possibly numerator of a Typst `(a)/(b)` fraction)
    if c == "(" {
      let close = _find_matching_paren(chars, i)
      if close != none {
        let inner = _slice_c(chars, i + 1, close)
        let conv_inner = _convert_typst_math_body(inner, depth: depth + 1)
        // Check if followed by `/`
        let k = close + 1
        while k < n and chars.at(k) == " " { k += 1 }
        if k < n and chars.at(k) == "/" {
          k += 1
          while k < n and chars.at(k) == " " { k += 1 }
          if k < n and chars.at(k) == "(" {
            let close2 = _find_matching_paren(chars, k)
            if close2 != none {
              let den = _convert_typst_math_body(_slice_c(chars, k + 1, close2), depth: depth + 1)
              parts.push("\\frac{" + conv_inner + "}{" + den + "}")
              i = close2 + 1
              continue
            }
          }
        }
        parts.push("(" + conv_inner + ")")
        i = close + 1
        continue
      }
    }

    // Fraction `/` between two simple atoms (`a/b`)
    if c == "/" and parts.len() > 0 {
      let num = parts.pop()
      let k = i + 1
      while k < n and chars.at(k) == " " { k += 1 }
      if k < n and chars.at(k) == "(" {
        let close2 = _find_matching_paren(chars, k)
        if close2 != none {
          let den = _convert_typst_math_body(_slice_c(chars, k + 1, close2), depth: depth + 1)
          parts.push("\\frac{" + num + "}{" + den + "}")
          i = close2 + 1
          continue
        }
      }
      // Single identifier/number denominator
      let j = k
      while j < n and (_is_ascii_letter(chars.at(j)) or _is_ascii_digit(chars.at(j)) or chars.at(j) == ".") {
        j += 1
      }
      if j > k {
        let den = _convert_typst_math_body(_slice_c(chars, k, j), depth: depth + 1)
        parts.push("\\frac{" + num + "}{" + den + "}")
        i = j
        continue
      }
      parts.push(num)
      parts.push("/")
      i += 1
      continue
    }

    // Subscripts / superscripts (`_(...)` -> `_{...}`, `^(...)` -> `^{...}`)
    if c == "_" or c == "^" {
      let k = i + 1
      if k < n and chars.at(k) == "(" {
        let close = _find_matching_paren(chars, k)
        if close != none {
          let inner = _convert_typst_math_body(_slice_c(chars, k + 1, close), depth: depth + 1)
          let script = c + "{" + inner + "}"
          if parts.len() > 0 { parts.push(parts.pop() + script) } else { parts.push(script) }
          i = close + 1
          continue
        }
      }
      let j = k
      while j < n and (_is_ascii_letter(chars.at(j)) or _is_ascii_digit(chars.at(j)) or chars.at(j) == ".") {
        j += 1
      }
      if j > k {
        let atom = _convert_typst_math_body(_slice_c(chars, k, j), depth: depth + 1)
        let script = if atom.len() > 1 { c + "{" + atom + "}" } else { c + atom }
        if parts.len() > 0 { parts.push(parts.pop() + script) } else { parts.push(script) }
        i = j
        continue
      }
      parts.push(c)
      i += 1
      continue
    }

    // Identifiers & function calls (`sqrt(...)`, `mat(...)`, `alpha`, `dif x`, etc.)
    if _is_ascii_letter(c) {
      let j = i
      while j < n and (_is_ascii_letter(chars.at(j)) or chars.at(j) == ".") {
        j += 1
      }
      let ident = _slice_c(chars, i, j)

      // Differential `dif x` -> `dx`
      if ident == "dif" {
        let k = j
        while k < n and chars.at(k) == " " { k += 1 }
        if k < n and _is_ascii_letter(chars.at(k)) {
          parts.push("d" + chars.at(k))
          i = k + 1
          continue
        }
        parts.push("\\mathrm{d}")
        i = j
        continue
      }

      // Function call `ident(...)`
      if j < n and chars.at(j) == "(" {
        let close = _find_matching_paren(chars, j)
        if close != none {
          let arg_str = _slice_c(chars, j + 1, close)
          let args = _split_top_level(arg_str, ",")

          if ident == "sqrt" {
            parts.push("\\sqrt{" + _convert_typst_math_body(arg_str, depth: depth + 1) + "}")
            i = close + 1
            continue
          }
          if ident == "root" and args.len() == 2 {
            parts.push("\\sqrt[" + _convert_typst_math_body(args.at(0), depth: depth + 1) + "]{" + _convert_typst_math_body(args.at(1), depth: depth + 1) + "}")
            i = close + 1
            continue
          }
          if ident == "binom" and args.len() == 2 {
            parts.push("\\binom{" + _convert_typst_math_body(args.at(0), depth: depth + 1) + "}{" + _convert_typst_math_body(args.at(1), depth: depth + 1) + "}")
            i = close + 1
            continue
          }
          if ident == "overbrace" {
            let b = _convert_typst_math_body(args.at(0), depth: depth + 1)
            let ann = if args.len() >= 2 { "^{" + _convert_typst_math_body(args.at(1), depth: depth + 1) + "}" } else { "" }
            parts.push("\\overbrace{" + b + "}" + ann)
            i = close + 1
            continue
          }
          if ident == "underbrace" {
            let b = _convert_typst_math_body(args.at(0), depth: depth + 1)
            let ann = if args.len() >= 2 { "_{" + _convert_typst_math_body(args.at(1), depth: depth + 1) + "}" } else { "" }
            parts.push("\\underbrace{" + b + "}" + ann)
            i = close + 1
            continue
          }
          if ident == "op" {
            let name = args.at(0).trim().trim("\"")
            let has_lim = args.len() >= 2 and args.at(1).contains("true")
            parts.push((if has_lim { "\\operatorname*{" } else { "\\operatorname{" }) + name + "}")
            i = close + 1
            continue
          }
          if ident == "limits" {
            parts.push(_convert_typst_math_body(arg_str, depth: depth + 1) + "\\limits")
            i = close + 1
            continue
          }
          if ident == "scripts" {
            parts.push(_convert_typst_math_body(arg_str, depth: depth + 1) + "\\nolimits")
            i = close + 1
            continue
          }
          if ident == "mid" {
            let d = _convert_typst_math_body(arg_str, depth: depth + 1)
            parts.push("\\middle" + d)
            i = close + 1
            continue
          }
          if ident == "lr" {
            let inner_s = arg_str.trim()
            let ic = inner_s.clusters()
            if ic.len() >= 2 {
              let first_tok = ic.at(0)
              let last_tok = ic.last()
              if first_tok in ("(", "[", "|") and last_tok in (")", "]", "|") {
                let mid_body = _convert_typst_math_body(_slice_c(ic, 1, ic.len() - 1), depth: depth + 1)
                parts.push("\\left" + first_tok + " " + mid_body + " \\right" + last_tok)
                i = close + 1
                continue
              }
            }
            parts.push(_convert_typst_math_body(arg_str, depth: depth + 1))
            i = close + 1
            continue
          }
          if ident == "cases" {
            let row_args = args.filter(a => not a.starts-with("reverse:") and not a.starts-with("delim:"))
            let rows = row_args.map(r => _convert_typst_math_body(r, depth: depth + 1))
            parts.push("\\begin{cases} " + rows.join(" \\\\ ") + " \\end{cases}")
            i = close + 1
            continue
          }
          if ident == "mat" {
            let delim_env = "pmatrix"
            let raw_body = arg_str
            // Strip leading named args like `delim: "[", ` or `delim: #none, `
            let semi_rows = _split_top_level(raw_body, ";")
            if semi_rows.len() > 0 {
              let first_cells = _split_top_level(semi_rows.at(0), ",")
              let filtered_first = ()
              for fc in first_cells {
                if fc.starts-with("delim:") {
                  let dv = fc.slice(6).trim()
                  if dv == "\"[\"" { delim_env = "bmatrix" }
                  else if dv == "\"{\"" { delim_env = "Bmatrix" }
                  else if dv == "\"|\"" { delim_env = "vmatrix" }
                  else if dv == "bar.v.double" { delim_env = "Vmatrix" }
                  else if dv == "#none" or dv == "none" { delim_env = "matrix" }
                } else if fc.starts-with("augment:") or fc.starts-with("gap:") {
                  // skip Typst-only matrix options
                } else {
                  filtered_first.push(fc)
                }
              }
              let latex_rows = ()
              if filtered_first.len() > 0 {
                latex_rows.push(filtered_first.map(c => _convert_typst_math_body(c, depth: depth + 1)).join(" & "))
              }
              for ri in range(1, semi_rows.len()) {
                let cells = _split_top_level(semi_rows.at(ri), ",")
                latex_rows.push(cells.map(c => _convert_typst_math_body(c, depth: depth + 1)).join(" & "))
              }
              parts.push("\\begin{" + delim_env + "} " + latex_rows.join(" \\\\ ") + " \\end{" + delim_env + "}")
              i = close + 1
              continue
            }
          }

          let unary_map = (
            "bold": "\\mathbf",
            "upright": "\\mathrm",
            "italic": "\\mathit",
            "sans": "\\mathsf",
            "mono": "\\mathtt",
            "cal": "\\mathcal",
            "frak": "\\mathfrak",
            "bb": "\\mathbb",
            "hat": "\\hat",
            "tilde": "\\tilde",
            "overline": "\\overline",
            "underline": "\\underline",
            "arrow": "\\vec",
            "arrow.l": "\\overleftarrow",
            "dot": "\\dot",
            "dot.double": "\\ddot",
            "dot.triple": "\\dddot",
            "caron": "\\check",
            "breve": "\\breve",
            "acute": "\\acute",
            "grave": "\\grave",
            "cancel": "\\cancel",
            "std.hide": "\\phantom",
            "hide": "\\phantom",
          )
          if ident in unary_map {
            let trimmed_arg = arg_str.trim()
            let inner = if trimmed_arg.starts-with("\"") and trimmed_arg.ends-with("\"") and trimmed_arg.len() >= 2 {
              trimmed_arg.slice(1, trimmed_arg.len() - 1)
            } else {
              _convert_typst_math_body(arg_str, depth: depth + 1)
            }
            parts.push(unary_map.at(ident) + "{" + inner + "}")
            i = close + 1
            continue
          }
        }
      }

      // Direct reverse symbol lookup
      let lsym = _TYPST_TO_LATEX_SYMS.at(ident, default: none)
      if lsym != none {
        parts.push(lsym)
      } else {
        parts.push(ident)
      }
      i = j
      continue
    }

    // Numbers & remaining punctuation
    parts.push(c)
    i += 1
  }

  _join_parts(parts)
}

#let convert_typst_to_latex(raw) = {
  let t = raw.trim()
  if t == "" { return raw }
  if t.starts-with("$") and t.ends-with("$") and t.len() > 2 {
    let inner = t.slice(1, t.len() - 1)
    if not inner.contains("$") {
      let is_block = inner.starts-with(" ") or inner.starts-with("\n") or inner.ends-with(" ") or inner.ends-with("\n")
      let conv = _convert_typst_math_body(inner)
      return if is_block { "$$" + conv + "$$" } else { "$" + conv + "$" }
    }
  }
  _convert_typst_math_body(t)
}

// ─── Settings & smart cursor-target helpers ──────────────────────────────────

#let _get_setting(ctx, key, fallback) = {
  if type(ctx) == dictionary and "settings" in ctx and type(ctx.settings) == dictionary and key in ctx.settings {
    ctx.settings.at(key)
  } else {
    fallback
  }
}

/// Convert balanced `(num)/(den)` fractions into `frac(num, den)` when the user
/// selects `fraction_style = "frac"`.
#let _slash_fracs_to_func(s, depth: 0) = {
  if depth > 12 or not s.contains(")/(") { return s }
  let chars = s.clusters()
  let n = chars.len()
  let out = ""
  let i = 0
  while i < n {
    if chars.at(i) == "(" {
      let close1 = _find_matching_paren(chars, i)
      if close1 != none and close1 + 2 < n and chars.at(close1 + 1) == "/" and chars.at(close1 + 2) == "(" {
        let close2 = _find_matching_paren(chars, close1 + 2)
        if close2 != none {
          let num = _slash_fracs_to_func(_slice_c(chars, i + 1, close1), depth: depth + 1)
          let den = _slash_fracs_to_func(_slice_c(chars, close1 + 3, close2), depth: depth + 1)
          out += "frac(" + num + ", " + den + ")"
          i = close2 + 1
          continue
        }
      }
    }
    out += chars.at(i)
    i += 1
  }
  out
}

#let _apply_style_prefs(converted, ctx) = {
  let out = converted
  let frac_style = _get_setting(ctx, "fraction_style", "slash")
  if frac_style == "frac" {
    out = _slash_fracs_to_func(out)
  }
  let diff_style = _get_setting(ctx, "differential_style", "dif")
  if diff_style == "d" {
    out = out.replace(regex("\\bdif ([A-Za-z])"), m => "d " + m.captures.at(0))
  }
  out
}

/// Public API helper for peer extensions (`@ext/latex-math:0.1.0`) so callers
/// automatically respect the user's `fraction_style` and `differential_style`.
#let convert_latex_with_settings(raw, settings: (:), cursor_context: "unknown", wrap_bare_in_prose: false) = {
  let converted = convert_latex(raw, cursor_context: cursor_context, wrap_bare_in_prose: wrap_bare_in_prose)
  _apply_style_prefs(converted, (settings: settings))
}

/// When the user invokes a convert command with no selection, find the enclosing
/// equation (`$$...$$`, `\[...\]`, `\(...\)`, or `$...$`) around the cursor —
/// or, for LaTeX -> Typst, the current line if it looks like LaTeX.
#let _find_target_range(ctx, direction) = {
  let sel = ctx.selection
  if sel.text.trim() != "" {
    return (from: sel.from, to: sel.to, text: sel.text, auto_detected: false)
  }
  if "text" not in ctx or type(ctx.text) != str or ctx.text == "" {
    return none
  }
  let doc = ctx.text
  let pos = sel.from

  let patterns = if direction == "to-typst" {
    (
      regex("\\$\\$[^$]+\\$\\$"),
      regex("\\\\\\[[\\s\\S]*?\\\\\\]"),
      regex("\\\\\\([\\s\\S]*?\\\\\\)"),
      regex("\\$[^$\\n]+\\$"),
    )
  } else {
    (regex("\\$[^$]+\\$"),)
  }

  for pat in patterns {
    for m in doc.matches(pat) {
      if m.start <= pos and pos <= m.end {
        return (from: m.start, to: m.end, text: m.text, auto_detected: true)
      }
    }
  }

  // For LaTeX -> Typst, also check the current line when not wrapped in `$...$`.
  if direction == "to-typst" {
    let line_start = 0
    for m in doc.matches("\n") {
      if m.end <= pos {
        line_start = m.end
      } else {
        break
      }
    }
    let line_end = doc.len()
    for m in doc.matches("\n") {
      if m.start >= pos {
        line_end = m.start
        break
      }
    }
    if line_end > line_start {
      let line_text = doc.slice(line_start, line_end)
      if _looks_like_latex(line_text) {
        return (from: line_start, to: line_end, text: line_text, auto_detected: true)
      }
    }
  }

  none
}

// ─── Extension command & paste handlers ──────────────────────────────────────

#let on_convert(ctx) = {
  let target = _find_target_range(ctx, "to-typst")
  if target == none {
    return (
      handled: true,
      toast: (level: "warning", message: "Place the cursor in an equation or select LaTeX math to convert."),
    )
  }
  let cursor_ctx = if "cursor_context" in ctx and ctx.cursor_context != none {
    str(ctx.cursor_context)
  } else {
    "unknown"
  }
  // If we auto-expanded to an enclosing `$...$` / `$$...$$`, treat outer context
  // as prose so the converted equation keeps its Typst `$...$` delimiters.
  let effective_ctx = if target.auto_detected { "prose" } else { cursor_ctx }
  let converted = convert_latex(
    target.text,
    cursor_context: effective_ctx,
    wrap_bare_in_prose: true,
  )
  converted = _apply_style_prefs(converted, ctx)
  if converted == target.text {
    return (
      handled: true,
      toast: (level: "info", message: "Equation is already valid Typst math."),
    )
  }
  (
    handled: true,
    edits: ((
      from: target.from,
      to: target.to,
      insert: converted,
    ),),
    toast: (level: "success", message: "Converted LaTeX math to Typst"),
  )
}

#let on_convert_to_latex(ctx) = {
  let target = _find_target_range(ctx, "to-latex")
  if target == none {
    return (
      handled: true,
      toast: (level: "warning", message: "Place the cursor in a Typst equation or select math to convert to LaTeX."),
    )
  }
  let converted = convert_typst_to_latex(target.text)
  if converted == target.text {
    return (
      handled: true,
      toast: (level: "info", message: "Selection did not require LaTeX conversion."),
    )
  }
  (
    handled: true,
    edits: ((
      from: target.from,
      to: target.to,
      insert: converted,
    ),),
    toast: (level: "success", message: "Converted Typst math to LaTeX"),
  )
}

#let on_paste(ctx) = {
  if not _get_setting(ctx, "auto_paste", true) {
    return (handled: false)
  }
  let cursor_ctx = if "cursor_context" in ctx and ctx.cursor_context != none {
    str(ctx.cursor_context)
  } else {
    "unknown"
  }
  // Never transform LaTeX pasted into raw code blocks, comments, or string literals.
  if cursor_ctx in ("raw", "comment", "string") {
    return (handled: false)
  }
  let pasted = ctx.paste_text
  if not _looks_like_latex(pasted) {
    return (handled: false)
  }
  let converted = convert_latex(pasted, cursor_context: cursor_ctx, wrap_bare_in_prose: true)
  converted = _apply_style_prefs(converted, ctx)
  if converted == pasted.replace("\r\n", "\n").replace("\r", "\n") {
    return (handled: false)
  }
  (
    handled: true,
    edits: ((
      from: ctx.selection.from,
      to: ctx.selection.to,
      insert: converted,
    ),),
    toast: (level: "info", message: "Converted pasted LaTeX math to Typst"),
  )
}
