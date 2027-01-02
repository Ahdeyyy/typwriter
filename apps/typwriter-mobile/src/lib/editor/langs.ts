// Keep language/extension parity with apps/typwriter-desktop/src/lib/codemirror/langs.ts:
// every tag and extension resolves to the same CodeMirror language, but each
// grammar is dynamically imported on first use via `LanguageDescription` so the
// ~60 unused languages stay out of the initial Android WebView startup bundle.

import type { Extension } from "@codemirror/state";
import {
  Language,
  LanguageDescription,
  LanguageSupport,
  StreamLanguage,
  type StreamParser,
} from "@codemirror/language";

type AsyncLoader = () => Promise<LanguageSupport>;

/** Normalize `@codemirror/lang-*` return types across bun's nested `.d.ts`
 *  copies (Vite's `resolve.dedupe` guarantees one runtime instance). */
function lezer(load: () => Promise<unknown>): AsyncLoader {
  return load as AsyncLoader;
}

function legacy(loadParser: () => Promise<StreamParser<unknown>>): AsyncLoader {
  return async () => new LanguageSupport(StreamLanguage.define(await loadParser()));
}

const LANGUAGES: [AsyncLoader, string[]][] = [
  // Lezer grammars
  [lezer(() => import("@codemirror/lang-javascript").then((m) => m.javascript())), ["js", "javascript", "mjs", "cjs", "node"]],
  [lezer(() => import("@codemirror/lang-javascript").then((m) => m.javascript({ jsx: true }))), ["jsx"]],
  [lezer(() => import("@codemirror/lang-javascript").then((m) => m.javascript({ typescript: true }))), ["ts", "typescript", "mts", "cts"]],
  [lezer(() => import("@codemirror/lang-javascript").then((m) => m.javascript({ typescript: true, jsx: true }))), ["tsx"]],
  [lezer(() => import("@codemirror/lang-python").then((m) => m.python())), ["py", "python", "pyw"]],
  [lezer(() => import("@codemirror/lang-php").then((m) => m.php())), ["php", "php3", "php4", "php5", "php7", "phtml"]],
  [lezer(() => import("@codemirror/lang-cpp").then((m) => m.cpp())), ["cpp", "c", "h", "hpp", "cc", "hh", "cxx", "hxx", "c++", "cplusplus", "ino"]],
  [lezer(() => import("@codemirror/lang-java").then((m) => m.java())), ["java"]],
  [lezer(() => import("@codemirror/lang-rust").then((m) => m.rust())), ["rs", "rust"]],
  [lezer(() => import("@codemirror/lang-go").then((m) => m.go())), ["go", "golang"]],
  // .svelte gets the HTML grammar as a best-effort approximation (script/style
  // blocks highlight correctly; template syntax stays plain).
  [lezer(() => import("@codemirror/lang-html").then((m) => m.html())), ["html", "htm", "xhtml", "markup", "svelte"]],
  [lezer(() => import("@codemirror/lang-css").then((m) => m.css())), ["css"]],
  [lezer(() => import("@codemirror/lang-sass").then((m) => m.sass())), ["scss"]],
  [lezer(() => import("@codemirror/lang-sass").then((m) => m.sass({ indented: true }))), ["sass"]],
  [lezer(() => import("@codemirror/lang-less").then((m) => m.less())), ["less"]],
  [lezer(() => import("@codemirror/lang-json").then((m) => m.json())), ["json", "jsonc", "json5", "jsonld"]],
  [lezer(() => import("@codemirror/lang-xml").then((m) => m.xml())), ["xml", "xsd", "xsl", "xslt", "plist", "rss", "svg"]],
  [lezer(() => import("@codemirror/lang-yaml").then((m) => m.yaml())), ["yaml", "yml"]],
  [lezer(() => import("@codemirror/lang-vue").then((m) => m.vue())), ["vue"]],
  [lezer(() => import("@codemirror/lang-markdown").then((m) => m.markdown())), ["md", "markdown", "mkd"]],
  [lezer(() => import("@codemirror/lang-sql").then((m) => m.sql())), ["sql"]],
  [lezer(() => import("@codemirror/lang-sql").then((m) => m.sql({ dialect: m.MySQL }))), ["mysql"]],
  [lezer(() => import("@codemirror/lang-sql").then((m) => m.sql({ dialect: m.MariaSQL }))), ["mariadb"]],
  [lezer(() => import("@codemirror/lang-sql").then((m) => m.sql({ dialect: m.PostgreSQL }))), ["pgsql", "postgres", "postgresql"]],
  [lezer(() => import("@codemirror/lang-sql").then((m) => m.sql({ dialect: m.SQLite }))), ["sqlite"]],
  [lezer(() => import("@codemirror/lang-sql").then((m) => m.sql({ dialect: m.MSSQL }))), ["mssql", "tsql"]],
  [lezer(() => import("@codemirror/lang-sql").then((m) => m.sql({ dialect: m.Cassandra }))), ["cql", "cassandra"]],
  [lezer(() => import("@codemirror/lang-sql").then((m) => m.sql({ dialect: m.PLSQL }))), ["plsql"]],

  // Stream-parser modes
  [legacy(() => import("@codemirror/legacy-modes/mode/shell").then((m) => m.shell)), ["sh", "bash", "zsh", "fish", "shell", "console", "shellsession"]],
  [legacy(() => import("@codemirror/legacy-modes/mode/powershell").then((m) => m.powerShell)), ["ps1", "psm1", "psd1", "powershell", "pwsh"]],
  [legacy(() => import("@codemirror/legacy-modes/mode/toml").then((m) => m.toml)), ["toml"]],
  [legacy(() => import("@codemirror/legacy-modes/mode/lua").then((m) => m.lua)), ["lua"]],
  [legacy(() => import("@codemirror/legacy-modes/mode/perl").then((m) => m.perl)), ["pl", "pm", "perl"]],
  [legacy(() => import("@codemirror/legacy-modes/mode/ruby").then((m) => m.ruby)), ["rb", "ruby"]],
  [legacy(() => import("@codemirror/legacy-modes/mode/swift").then((m) => m.swift)), ["swift"]],
  [legacy(() => import("@codemirror/legacy-modes/mode/clike").then((m) => m.csharp)), ["cs", "csharp", "c#"]],
  [legacy(() => import("@codemirror/legacy-modes/mode/clike").then((m) => m.kotlin)), ["kt", "kts", "kotlin"]],
  [legacy(() => import("@codemirror/legacy-modes/mode/clike").then((m) => m.scala)), ["scala", "sc"]],
  [legacy(() => import("@codemirror/legacy-modes/mode/clike").then((m) => m.dart)), ["dart"]],
  [legacy(() => import("@codemirror/legacy-modes/mode/clike").then((m) => m.objectiveC)), ["objectivec", "objective-c", "objc"]],
  [legacy(() => import("@codemirror/legacy-modes/mode/clike").then((m) => m.objectiveCpp)), ["mm", "objective-c++", "objectivecpp"]],
  [legacy(() => import("@codemirror/legacy-modes/mode/haskell").then((m) => m.haskell)), ["hs", "haskell"]],
  [legacy(() => import("@codemirror/legacy-modes/mode/mllike").then((m) => m.oCaml)), ["ml", "mli", "ocaml"]],
  [legacy(() => import("@codemirror/legacy-modes/mode/mllike").then((m) => m.fSharp)), ["fs", "fsx", "fsi", "fsharp", "f#"]],
  [legacy(() => import("@codemirror/legacy-modes/mode/mllike").then((m) => m.sml)), ["sml"]],
  [legacy(() => import("@codemirror/legacy-modes/mode/clojure").then((m) => m.clojure)), ["clj", "cljs", "cljc", "edn", "clojure", "clojurescript"]],
  [legacy(() => import("@codemirror/legacy-modes/mode/erlang").then((m) => m.erlang)), ["erl", "hrl", "erlang"]],
  [legacy(() => import("@codemirror/legacy-modes/mode/elm").then((m) => m.elm)), ["elm"]],
  [legacy(() => import("@codemirror/legacy-modes/mode/julia").then((m) => m.julia)), ["jl", "julia"]],
  [legacy(() => import("@codemirror/legacy-modes/mode/r").then((m) => m.r)), ["r"]],
  [legacy(() => import("@codemirror/legacy-modes/mode/fortran").then((m) => m.fortran)), ["f", "f77", "f90", "f95", "for", "fortran"]],
  [legacy(() => import("@codemirror/legacy-modes/mode/pascal").then((m) => m.pascal)), ["pas", "pascal"]],
  [legacy(() => import("@codemirror/legacy-modes/mode/crystal").then((m) => m.crystal)), ["cr", "crystal"]],
  [legacy(() => import("@codemirror/legacy-modes/mode/d").then((m) => m.d)), ["d", "dlang"]],
  [legacy(() => import("@codemirror/legacy-modes/mode/diff").then((m) => m.diff)), ["diff", "patch"]],
  [legacy(() => import("@codemirror/legacy-modes/mode/dockerfile").then((m) => m.dockerFile)), ["dockerfile", "docker", "containerfile"]],
  [legacy(() => import("@codemirror/legacy-modes/mode/cmake").then((m) => m.cmake)), ["cmake"]],
  [legacy(() => import("@codemirror/legacy-modes/mode/groovy").then((m) => m.groovy)), ["groovy", "gradle"]],
  [legacy(() => import("@codemirror/legacy-modes/mode/nginx").then((m) => m.nginx)), ["nginx"]],
  [legacy(() => import("@codemirror/legacy-modes/mode/properties").then((m) => m.properties)), ["properties", "ini", "cfg", "conf", "env", "dotenv", "editorconfig"]],
  [legacy(() => import("@codemirror/legacy-modes/mode/protobuf").then((m) => m.protobuf)), ["proto", "protobuf"]],
  [legacy(() => import("@codemirror/legacy-modes/mode/octave").then((m) => m.octave)), ["m", "octave", "matlab"]],
  [legacy(() => import("@codemirror/legacy-modes/mode/scheme").then((m) => m.scheme)), ["scm", "ss", "scheme", "racket", "rkt"]],
  [legacy(() => import("@codemirror/legacy-modes/mode/commonlisp").then((m) => m.commonLisp)), ["lisp", "cl", "commonlisp", "common-lisp", "el", "elisp", "emacs-lisp"]],
  [legacy(() => import("@codemirror/legacy-modes/mode/smalltalk").then((m) => m.smalltalk)), ["st", "smalltalk"]],
  [legacy(() => import("@codemirror/legacy-modes/mode/stylus").then((m) => m.stylus)), ["styl", "stylus"]],
  [legacy(() => import("@codemirror/legacy-modes/mode/tcl").then((m) => m.tcl)), ["tcl"]],
  [legacy(() => import("@codemirror/legacy-modes/mode/verilog").then((m) => m.verilog)), ["v", "sv", "svh", "verilog", "systemverilog"]],
  [legacy(() => import("@codemirror/legacy-modes/mode/vhdl").then((m) => m.vhdl)), ["vhd", "vhdl"]],
  [legacy(() => import("@codemirror/legacy-modes/mode/vb").then((m) => m.vb)), ["vb", "visualbasic", "visual-basic", "vbnet", "vb.net"]],
  [legacy(() => import("@codemirror/legacy-modes/mode/vbscript").then((m) => m.vbScript)), ["vbs", "vbscript"]],
  [legacy(() => import("@codemirror/legacy-modes/mode/stex").then((m) => m.stex)), ["tex", "latex", "sty", "cls", "bib"]],
  [legacy(() => import("@codemirror/legacy-modes/mode/coffeescript").then((m) => m.coffeeScript)), ["coffee", "coffeescript"]],
  [legacy(() => import("@codemirror/legacy-modes/mode/jinja2").then((m) => m.jinja2)), ["jinja", "jinja2", "j2"]],
  [legacy(() => import("@codemirror/legacy-modes/mode/pug").then((m) => m.pug)), ["pug", "jade"]],
  [legacy(() => import("@codemirror/legacy-modes/mode/gas").then((m) => m.gas)), ["s", "asm", "assembly", "gas"]],
];

const TABLE = new Map<string, LanguageDescription>();
for (const [load, keys] of LANGUAGES) {
  const desc = LanguageDescription.of({ name: keys[0]!, alias: keys, load });
  for (const key of keys) TABLE.set(key, desc);
}

/// Tags / extensions that mean "no highlighting" — kept explicit so plain-text
/// formats never accidentally pick up a language mode.
const PLAIN_TAGS = new Set(["text", "plaintext", "plain", "txt", "log", "csv", "tsv"]);

/// Resolve a language tag / file extension to its lazy `LanguageDescription`.
/// Returns `null` for unknown or plain-text tags.
export function langDescription(tag: string): LanguageDescription | null {
  const key = tag.trim().toLowerCase();
  if (!key || PLAIN_TAGS.has(key)) return null;
  return TABLE.get(key) ?? null;
}

/// Resolve a file path to its lazy `LanguageDescription`, keyed on extension.
/// `.typ` / `.md` are handled separately so they enable nested code-block
/// highlighting, so they return `null` here.
export function langDescriptionForPath(relPath: string): LanguageDescription | null {
  const dot = relPath.lastIndexOf(".");
  if (dot < 0) return null;
  const ext = relPath.slice(dot + 1).toLowerCase();
  if (ext === "typ" || ext === "md" || ext === "markdown") return null;
  return langDescription(ext);
}

/// Return the already-loaded `Extension` for a file path, or `null` if it needs
/// lazy loading via `langDescriptionForPath(relPath)?.load()`.
export function langExtensionForPath(relPath: string): Extension | null {
  return langDescriptionForPath(relPath)?.support ?? null;
}

/// Fence-tag overrides that differ from the file-extension mapping. A ```php
/// fence is almost always bare PHP without an `<?php` open tag; the default
/// grammar treats such input as HTML text (no highlighting), so fences parse
/// in `plain` mode. Real `.php` files keep the default HTML-embedded grammar.
const FENCE_OVERRIDES = new Map<string, LanguageDescription>([
  [
    "php",
    LanguageDescription.of({
      name: "php-plain",
      load: lezer(() => import("@codemirror/lang-php").then((m) => m.php({ plain: true }))),
    }),
  ],
]);

/// Resolve a raw-block language tag to a `Language` (when already loaded) or a
/// lazy `LanguageDescription` for nested parsing inside Typst / Markdown code
/// fences. Pass this as `codeLanguages` to `typst()` / `markdown()`.
export function resolveCodeLanguage(info: string): Language | LanguageDescription | null {
  const key = info.trim().toLowerCase();
  if (!key || PLAIN_TAGS.has(key)) return null;
  const desc = FENCE_OVERRIDES.get(key) ?? TABLE.get(key) ?? null;
  if (!desc) return null;
  return desc.support ? desc.support.language : desc;
}
