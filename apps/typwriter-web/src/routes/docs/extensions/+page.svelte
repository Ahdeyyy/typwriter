<script lang="ts">
	import Navbar from '#lib/components/Navbar.svelte';
	import Footer from '#lib/components/Footer.svelte';
	import { Badge } from '#lib/components/ui/badge/index.ts';
	import { Separator } from '#lib/components/ui/separator/index.ts';
	import { GITHUB_URL } from '#lib/links.ts';

	const SECTIONS = [
		{ id: 'overview', label: 'How they work' },
		{ id: 'install', label: 'Install from GitHub' },
		{ id: 'create', label: 'Create an extension' },
		{ id: 'examples', label: 'Examples' },
		{ id: 'manifest', label: 'Manifest & SDK' },
		{ id: 'distribute', label: 'Distribute on GitHub' },
		{ id: 'ai-skill', label: 'Author with AI agents' }
	] as const;

	const PERMISSIONS = [
		{
			name: 'editor.edit',
			desc: 'Insert, replace, or format text in the active editor.'
		},
		{
			name: 'paste.transform',
			desc: 'Inspect and transform plain-text clipboard pastes (paired with editor.edit).'
		},
		{
			name: 'presentation.animate',
			desc: 'Drive slide transitions, SVG element builds, and speaker notes.'
		},
		{
			name: 'preview.svg',
			desc: 'Request vector SVG rendering during presentations (with requires_renderer = "svg").'
		}
	] as const;

	const SDK_HELPERS = [
		{ fn: 'pass()', desc: 'Return unhandled from on_paste to fall through to normal paste.' },
		{ fn: 'edit(from, to, insert)', desc: 'Build an edit dictionary using UTF-8 byte offsets.' },
		{ fn: 'toast(message, level: "info")', desc: 'Build an info, success, warning, or error toast.' },
		{ fn: 'replace-selection(ctx, text, toast: none, cursor: none)', desc: 'Replace the current selection cleanly.' },
		{ fn: 'insert-at-cursor(ctx, text, toast: none, cursor: none)', desc: 'Insert at the caret / end of selection.' },
		{ fn: 'wrap-selection(ctx, before, after, toast: none)', desc: 'Wrap selection, or place caret between delimiters when empty.' },
		{ fn: 'setting(ctx, key, default: none)', desc: 'Safely read a value from ctx.settings.' },
		{ fn: 'css-num(n)', desc: 'Format signed numbers with ASCII - for CSS transforms.' },
		{ fn: 'track(keyframes, duration: 350, delay: 0, easing: ..., fill: "both")', desc: 'Build a validated WAAPI animation track.' },
		{ fn: 'transition-spec(outgoing: none, incoming: none, morph: (), ...)', desc: 'Build a slide-to-slide transition return value.' },
		{ fn: 'element-anim(target, keyframes, mode: "enter", ...)', desc: 'Build an animate_element entry.' },
		{ fn: 'pdfpc-note(val) / pdfpc-overlay(slide)', desc: 'Read Touying / Polylux <pdfpc> speaker notes and overlays.' }
	] as const;

	const commandToml = `id = "shout"
name = "Shout Selection"
version = "0.1.0"
api_version = 1
description = "Uppercase the selected text."
permissions = ["editor.edit"]

[[commands]]
id = "uppercase"
title = "Shout: Uppercase selection"
when = "typst-editor"
handler = "on_uppercase"`;

	const commandTyp = `#import "@typwriter/ext:0.1.0": replace-selection, toast

#let on_uppercase(ctx) = {
  if ctx.selection.text.trim() == "" {
    return (handled: true, toast: toast("Select some text first.", level: "warning"))
  }
  replace-selection(
    ctx,
    upper(ctx.selection.text),
    toast: toast("Done!", level: "success"),
  )
}`;

	const pasteTyp = `#import "@typwriter/ext:0.1.0": pass, replace-selection, setting, toast

#let on_paste(ctx) = {
  if not setting(ctx, "auto_paste", default: true) {
    return pass()
  }
  if ctx.cursor_context in ("raw", "comment", "string", "code") {
    return pass()
  }
  if not ctx.paste_text.contains("**") {
    return pass()
  }
  replace-selection(
    ctx,
    ctx.paste_text.replace("**", "*"),
    toast: toast("Converted Markdown bold", level: "info"),
  )
}`;

	const presentationTyp = `#import "@typwriter/ext:0.1.0": css-num, setting, track, transition-spec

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
  let dur = setting(req, "duration_ms", default: 320)
  let dx = if req.direction == "prev" { css-num(-12) } else { css-num(12) }
  transition-spec(
    outgoing: track(((opacity: 1), (opacity: 0)), duration: dur),
    incoming: track(
      (
        (opacity: 0, transform: "translateX(" + dx + "px)"),
        (opacity: 1, transform: "translateX(0px)"),
      ),
      duration: dur,
    ),
  )
}

#let animate_element(req) = ()`;

	const repoLayout = `https://github.com/<owner>/<repo>
├── extension.toml    # Required static manifest
├── main.typ          # Required entry module
├── helpers.typ       # Optional local modules
├── README.md         # Recommended usage & settings guide
└── LICENSE           # Recommended (e.g. MIT)`;
</script>

<svelte:head>
	<title>Extensions — Typwriter Docs</title>
	<meta
		name="description"
		content="Learn how Typwriter extensions work, how to install them from GitHub URLs, and how to build your own in pure Typst."
	/>
</svelte:head>

<div class="min-h-screen text-foreground">
	<Navbar />

	<main class="mx-auto max-w-5xl px-4 py-14 sm:px-6">
		<div class="grid gap-10 lg:grid-cols-[200px_1fr]">
			<!-- Sidebar TOC -->
			<aside class="hidden lg:block">
				<nav class="sticky top-22 flex flex-col gap-1 text-sm" aria-label="On this page">
					<p class="mb-2 text-xs font-medium tracking-wide text-muted-foreground uppercase">
						Extensions
					</p>
					{#each SECTIONS as section (section.id)}
						<a
							href="#{section.id}"
							class="rounded-sm px-2 py-1 text-muted-foreground transition-colors hover:bg-muted/50 hover:text-foreground"
						>
							{section.label}
						</a>
					{/each}
					<Separator class="my-3" />
					<a
						href="{GITHUB_URL}/tree/master/docs/extensions"
						target="_blank"
						rel="noopener noreferrer"
						class="px-2 py-1 text-xs text-muted-foreground transition-colors hover:text-foreground"
					>
						Full Markdown docs ↗
					</a>
					<a
						href="{GITHUB_URL}/blob/master/docs/extensions/extension.schema.json"
						target="_blank"
						rel="noopener noreferrer"
						class="px-2 py-1 text-xs text-muted-foreground transition-colors hover:text-foreground"
					>
						extension.schema.json ↗
					</a>
				</nav>
			</aside>

			<!-- Main Content -->
			<article class="min-w-0 max-w-3xl space-y-12">
				<header>
					<div class="flex flex-wrap items-center gap-2">
						<Badge variant="secondary" class="font-mono text-[11px]">API v1</Badge>
						<Badge variant="outline" class="font-mono text-[11px]">@typwriter/ext:0.1.0</Badge>
					</div>
					<h1 class="mt-3 font-heading text-3xl font-bold tracking-tight sm:text-4xl">
						Typwriter Extensions
					</h1>
					<p class="mt-3 text-base leading-relaxed text-muted-foreground">
						Pure-functional <strong class="font-medium text-foreground">Typst scripts</strong> paired
						with a static <code class="font-mono text-sm">extension.toml</code> manifest. Extensions run
						inside an isolated sandbox with no filesystem escape, no network access, no WebAssembly
						plugins, and strict timeouts.
					</p>
				</header>

				<!-- How they work -->
				<section id="overview" class="scroll-mt-22 space-y-4">
					<h2 class="font-heading text-2xl font-semibold tracking-tight">How extensions work</h2>
					<p class="text-sm leading-relaxed text-muted-foreground">
						Metadata, permissions, commands, hooks, and declarative settings are declared statically in
						<code class="font-mono">extension.toml</code>, so Typwriter can list extensions and display
						their permissions without evaluating any code at startup.
					</p>

					<div class="overflow-x-auto rounded-lg border border-border">
						<table class="w-full text-left text-xs sm:text-sm">
							<thead class="border-b border-border bg-muted/40 text-muted-foreground">
								<tr>
									<th class="px-3.5 py-2.5 font-medium">Scope</th>
									<th class="px-3.5 py-2.5 font-medium">Location</th>
									<th class="px-3.5 py-2.5 font-medium">Trust</th>
								</tr>
							</thead>
							<tbody class="divide-y divide-border/70">
								<tr>
									<td class="px-3.5 py-2.5 font-medium">Built-in</td>
									<td class="px-3.5 py-2.5 font-mono text-xs text-muted-foreground">powertyp, latex-math, markdown-typst</td>
									<td class="px-3.5 py-2.5 text-muted-foreground">Always trusted</td>
								</tr>
								<tr>
									<td class="px-3.5 py-2.5 font-medium">Global (User)</td>
									<td class="px-3.5 py-2.5 font-mono text-xs text-muted-foreground">&lt;app_data_dir&gt;/extensions/&lt;id&gt;/</td>
									<td class="px-3.5 py-2.5 text-muted-foreground">Always trusted</td>
								</tr>
								<tr>
									<td class="px-3.5 py-2.5 font-medium">Workspace</td>
									<td class="px-3.5 py-2.5 font-mono text-xs text-muted-foreground">&lt;workspace&gt;/.typwriter/extensions/&lt;id&gt;/</td>
									<td class="px-3.5 py-2.5 text-muted-foreground">One-click Trust (SHA-256 pinned)</td>
								</tr>
							</tbody>
						</table>
					</div>

					<ul class="list-disc space-y-1.5 pl-5 text-sm leading-relaxed text-muted-foreground">
						<li>
							<strong class="font-medium text-foreground">Precedence:</strong> Workspace overrides Global
							(User), which overrides Built-in with the same <code class="font-mono">id</code>.
						</li>
						<li>
							<strong class="font-medium text-foreground">Sandbox:</strong> Only files inside the
							extension folder, <code class="font-mono">@typwriter/ext:0.1.0</code>, and explicitly
							declared peer extensions (<code class="font-mono">uses = ["id"]</code> →
							<code class="font-mono">@ext/&lt;id&gt;:0.1.0</code>, exposing only
							<code class="font-mono">[api].exports</code> when active &amp; trusted) can be imported.
							<code class="font-mono">@preview/*</code> packages and WASM plugins are blocked.
						</li>
						<li>
							<strong class="font-medium text-foreground">Timeouts &amp; quarantine:</strong> Passive hooks
							(<code class="font-mono">on_paste</code>, <code class="font-mono">transition</code>,
							<code class="font-mono">animate_element</code>) have a 350 ms limit; commands and
							<code class="font-mono">slide_plan</code> have 2000 ms. Three consecutive timeouts quarantine
							the extension until reloaded.
						</li>
						<li>
							<strong class="font-medium text-foreground">UTF-8 byte offsets:</strong> Selection and edit
							indices match Typst's native <code class="font-mono">str.len()</code> and
							<code class="font-mono">str.slice()</code>; Typwriter translates to/from CodeMirror UTF-16
							automatically.
						</li>
					</ul>
				</section>

				<Separator />

				<!-- Install from GitHub -->
				<section id="install" class="scroll-mt-22 space-y-4">
					<h2 class="font-heading text-2xl font-semibold tracking-tight">
						Install from a GitHub URL
					</h2>
					<p class="text-sm leading-relaxed text-muted-foreground">
						You can install public GitHub-hosted extensions directly inside Typwriter Desktop:
					</p>
					<ol class="list-decimal space-y-2 pl-5 text-sm leading-relaxed text-muted-foreground">
						<li>
							Open <strong class="font-medium text-foreground">Settings → Extensions</strong> and click
							<strong class="font-medium text-foreground">Install from GitHub…</strong>.
						</li>
						<li>
							Paste a GitHub URL pointing to the extension — repo root
							(<code class="font-mono text-xs">https://github.com/owner/repo</code>), a subdirectory
							(<code class="font-mono text-xs">/tree/branch/subdir</code>), or a direct link to
							<code class="font-mono text-xs">extension.toml</code>.
						</li>
						<li>
							Choose where to install it:
							<strong class="font-medium text-foreground">Global (all projects)</strong> puts it in
							<code class="font-mono text-xs">&lt;app_data_dir&gt;/extensions/&lt;id&gt;/</code>;
							<strong class="font-medium text-foreground">Workspace (.typwriter)</strong> puts it in
							<code class="font-mono text-xs">&lt;workspace&gt;/.typwriter/extensions/&lt;id&gt;/</code>
							and prompts for one-click Trust.
						</li>
						<li>
							Click <strong class="font-medium text-foreground">Install</strong>. Typwriter validates
							<code class="font-mono text-xs">extension.toml</code>, downloads the bundle safely, and
							reloads automatically.
						</li>
					</ol>
					<p class="text-xs text-muted-foreground">
						To update an existing installation, check
						<em>Replace existing extension if the same ID is installed</em> in the dialog.
					</p>
				</section>

				<Separator />

				<!-- Create -->
				<section id="create" class="scroll-mt-22 space-y-4">
					<h2 class="font-heading text-2xl font-semibold tracking-tight">Create an extension</h2>
					<p class="text-sm leading-relaxed text-muted-foreground">
						In <strong class="font-medium text-foreground">Settings → Extensions</strong>, click
						<strong class="font-medium text-foreground">New extension…</strong> and pick a template
						(<em>Command</em>, <em>Paste hook</em>, or <em>Presentation</em>). Global user extensions
						re-read <code class="font-mono">main.typ</code> on every run, so you only need to click
						<strong class="font-medium text-foreground">Reload</strong> after editing
						<code class="font-mono">extension.toml</code>.
					</p>
					<p class="text-sm leading-relaxed text-muted-foreground">
						You can also open <strong class="font-medium text-foreground">PowerTyp</strong>,
						<strong class="font-medium text-foreground">LaTeX Math &lt;-&gt; Typst</strong>, or
						<strong class="font-medium text-foreground">Markdown -&gt; Typst</strong> in Settings
						and click <strong class="font-medium text-foreground">View source</strong> or
						<strong class="font-medium text-foreground">Fork to user</strong> to study and customize the
						built-in extensions.
					</p>
				</section>

				<Separator />

				<!-- Examples -->
				<section id="examples" class="scroll-mt-22 space-y-6">
					<h2 class="font-heading text-2xl font-semibold tracking-tight">Examples</h2>

					<div class="space-y-2.5">
						<h3 class="font-heading text-lg font-medium">1. Editor command</h3>
						<p class="text-xs text-muted-foreground">
							<code class="font-mono">extension.toml</code>
						</p>
						<pre class="overflow-x-auto rounded-lg border border-border bg-muted/30 p-4 font-mono text-xs leading-relaxed"><code>{commandToml}</code></pre>
						<p class="text-xs text-muted-foreground">
							<code class="font-mono">main.typ</code>
						</p>
						<pre class="overflow-x-auto rounded-lg border border-border bg-muted/30 p-4 font-mono text-xs leading-relaxed"><code>{commandTyp}</code></pre>
					</div>

					<div class="space-y-2.5">
						<h3 class="font-heading text-lg font-medium">2. Context-aware paste hook</h3>
						<p class="text-sm text-muted-foreground">
							Requires <code class="font-mono">permissions = ["editor.edit", "paste.transform"]</code>
							and <code class="font-mono">[hooks] on_paste = "on_paste"</code>. Multiple active paste
							hooks run in a composable pipeline (configurable in Settings → Extensions; optional
							<code class="font-mono">paste_priority</code> sets the default order). Return
							<code class="font-mono">pass()</code> to leave text unchanged, or include
							<code class="font-mono">stop: true</code> to skip downstream hooks.
						</p>
						<pre class="overflow-x-auto rounded-lg border border-border bg-muted/30 p-4 font-mono text-xs leading-relaxed"><code>{pasteTyp}</code></pre>
					</div>

					<div class="space-y-2.5">
						<h3 class="font-heading text-lg font-medium">3. Presentation transitions</h3>
						<p class="text-sm text-muted-foreground">
							Requires <code class="font-mono">permissions = ["presentation.animate", "preview.svg"]</code>
							and <code class="font-mono">requires_renderer = "svg"</code>. Only compositor-safe WAAPI
							properties (<code class="font-mono">opacity</code>, <code class="font-mono">transform</code>,
							<code class="font-mono">clipPath</code>, <code class="font-mono">filter</code>,
							<code class="font-mono">transformOrigin</code>) are accepted.
						</p>
						<pre class="overflow-x-auto rounded-lg border border-border bg-muted/30 p-4 font-mono text-xs leading-relaxed"><code>{presentationTyp}</code></pre>
					</div>
				</section>

				<Separator />

				<!-- Manifest & SDK -->
				<section id="manifest" class="scroll-mt-22 space-y-6">
					<h2 class="font-heading text-2xl font-semibold tracking-tight">Manifest &amp; SDK</h2>

					<div class="space-y-3">
						<h3 class="font-heading text-lg font-medium">Permissions</h3>
						<div class="grid gap-2.5 sm:grid-cols-2">
							{#each PERMISSIONS as perm (perm.name)}
								<div class="rounded-lg border border-border bg-card/50 p-3.5">
									<code class="font-mono text-xs font-medium">{perm.name}</code>
									<p class="mt-1 text-xs leading-relaxed text-muted-foreground">{perm.desc}</p>
								</div>
							{/each}
						</div>
					</div>

					<div class="space-y-3">
						<h3 class="font-heading text-lg font-medium">
							Built-in SDK (<code class="font-mono text-base">@typwriter/ext:0.1.0</code>)
						</h3>
						<div class="overflow-x-auto rounded-lg border border-border">
							<table class="w-full text-left text-xs">
								<thead class="border-b border-border bg-muted/40 text-muted-foreground">
									<tr>
										<th class="px-3.5 py-2 font-medium">Helper</th>
										<th class="px-3.5 py-2 font-medium">Purpose</th>
									</tr>
								</thead>
								<tbody class="divide-y divide-border/70">
									{#each SDK_HELPERS as item (item.fn)}
										<tr>
											<td class="px-3.5 py-2 font-mono text-foreground">{item.fn}</td>
											<td class="px-3.5 py-2 text-muted-foreground">{item.desc}</td>
										</tr>
									{/each}
								</tbody>
							</table>
						</div>
					</div>
				</section>

				<Separator />

				<!-- Distribute -->
				<section id="distribute" class="scroll-mt-22 space-y-4">
					<h2 class="font-heading text-2xl font-semibold tracking-tight">Distribute on GitHub</h2>
					<p class="text-sm leading-relaxed text-muted-foreground">
						Place <code class="font-mono">extension.toml</code> and <code class="font-mono">main.typ</code>
						at the root of a public GitHub repository (or inside a dedicated subfolder for a monorepo) so
						users can paste your URL straight into
						<strong class="font-medium text-foreground">Install from GitHub…</strong>:
					</p>
					<pre class="overflow-x-auto rounded-lg border border-border bg-muted/30 p-4 font-mono text-xs leading-relaxed"><code>{repoLayout}</code></pre>
					<ul class="list-disc space-y-1.5 pl-5 text-sm leading-relaxed text-muted-foreground">
						<li>Keep <code class="font-mono">version</code> as valid SemVer and tag matching releases on GitHub.</li>
						<li>Never include <code class="font-mono">.wasm</code> binaries or <code class="font-mono">@preview/*</code> imports.</li>
						<li>Keep each bundle under 8 MiB / 256 files (2 MiB max per file, max depth 8).</li>
						<li>Add the <code class="font-mono">typwriter-extension</code> topic to help users discover your repo.</li>
					</ul>
				</section>

				<Separator />

				<!-- AI Skill -->
				<section id="ai-skill" class="scroll-mt-22 space-y-3">
					<h2 class="font-heading text-2xl font-semibold tracking-tight">Author with AI agents</h2>
					<p class="text-sm leading-relaxed text-muted-foreground">
						Typwriter includes a ready-to-use Agent Skill (<code class="font-mono">typwriter-extension-author</code>)
						with the manifest schema, SDK reference, sandbox rules, Typst gotchas, and starter templates so
						you can build extensions with AI coding agents.
					</p>
					<p class="text-sm">
						<a
							href="{GITHUB_URL}/tree/master/.agents/skills/typwriter-extension-author"
							target="_blank"
							rel="noopener noreferrer"
							class="font-medium underline underline-offset-4 transition-colors hover:text-muted-foreground"
						>
							View the typwriter-extension-author skill on GitHub ↗
						</a>
					</p>
				</section>
			</article>
		</div>
	</main>

	<Footer />
</div>
