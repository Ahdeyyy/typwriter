# Typwriter Extension Templates

## 1. Command Extension

`extension.toml`:
```toml
id = "my-command"
name = "My Command"
version = "0.1.0"
api_version = 1
description = "Describe what this command does."
author = "Your Name"
entry = "main.typ"
permissions = ["editor.edit"]

[[commands]]
id = "run"
title = "My Command: Transform selection"
description = "Transform the active selection."
keywords = ["my-command"]
when = "typst-editor"
handler = "on_run"
```

`main.typ`:
```typst
#import "@typwriter/ext:0.1.0": replace-selection, toast

#let on_run(ctx) = {
  let sel = ctx.selection.text
  if sel.trim() == "" {
    return (handled: true, toast: toast("Select some text first.", level: "warning"))
  }
  replace-selection(ctx, upper(sel), toast: toast("Done", level: "success"))
}
```

## 2. Paste Hook Extension

`extension.toml`:
```toml
id = "my-paste"
name = "My Paste Transform"
version = "0.1.0"
api_version = 1
description = "Transform matching plain-text clipboard pastes."
author = "Your Name"
entry = "main.typ"
permissions = ["editor.edit", "paste.transform"]

[[settings]]
key = "auto_paste"
title = "Transform on paste"
type = "bool"
default = true

[hooks]
on_paste = "on_paste"
```

`main.typ`:
```typst
#import "@typwriter/ext:0.1.0": pass, replace-selection, setting, toast

#let on_paste(ctx) = {
  if not setting(ctx, "auto_paste", default: true) {
    return pass()
  }
  if ctx.cursor_context in ("raw", "comment", "string", "code") {
    return pass()
  }
  let text = ctx.paste_text
  if not text.contains("**") {
    return pass()
  }
  replace-selection(
    ctx,
    text.replace("**", "*"),
    toast: toast("Converted pasted text", level: "info"),
  )
}
```

## 3. Presentation Extension

`extension.toml`:
```toml
id = "my-slides"
name = "My Slide Transitions"
version = "0.1.0"
api_version = 1
description = "Custom slide transitions and speaker notes."
author = "Your Name"
entry = "main.typ"
permissions = ["presentation.animate", "preview.svg"]
requires_renderer = "svg"

[[settings]]
key = "duration_ms"
title = "Transition duration (ms)"
type = "number"
default = 380
min = 100
max = 2000
step = 20

[hooks]
slide_plan = "slide_plan"
transition = "transition"
animate_element = "animate_element"

[presentation]
metadata_labels = ["my-slides"]
```

`main.typ`:
```typst
#import "@typwriter/ext:0.1.0": setting, track, transition-spec

#let slide_plan(deck) = {
  let slides = deck.slides.map(s => (
    page: s.page,
    notes: none,
    steps: 0,
    hidden_initially: (),
    step_targets: (),
    transition: "fade",
  ))
  (requires_svg: true, slides: slides)
}

#let transition(req) = {
  let dur = setting(req, "duration_ms", default: 380)
  transition-spec(
    outgoing: track(((opacity: 1), (opacity: 0)), duration: dur),
    incoming: track(((opacity: 0), (opacity: 1)), duration: dur),
  )
}

#let animate_element(req) = ()
```

## 4. GitHub Repository `README.md` Starter

```markdown
# <Extension Name>

<One-sentence summary of what the extension does for Typwriter.>

## Features

- ...

## Installation

### In Typwriter (recommended)

1. Open **Settings → Extensions** and click **Install from GitHub…**.
2. Paste `https://github.com/<owner>/<repo>` (or the `/tree/<branch>/<subdir>` URL).
3. Choose **Global (all projects)** or **Workspace (`.typwriter`)**, then click **Install**.

### Manual

1. In Typwriter, open **Settings → Extensions → Open folder**.
2. Clone this repository into a folder named `<id>`:

   ```bash
   git clone https://github.com/<owner>/<repo>.git <id>
   ```

3. Click **Reload** in **Settings → Extensions**.

## Permissions

- `editor.edit` — <why it is needed>

## Settings

| Setting | Type | Default | Description |
|---|---|---|---|
| `...` | `bool` | `true` | ... |

## License

MIT
```
