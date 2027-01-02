// Renders a single typst `Page` to raw PNG bytes at the given scale factor.
//
// Uses ultra-fast PNG compression (`Compression::Fast` = fdeflate + Sub filter)
// and emits 3-byte RGB instead of 4-byte RGBA whenever the page background is
// opaque (99%+ of documents), cutting pixel bandwidth by 25% across filtering,
// deflate, disk cache I/O, and Chromium decode.

use std::sync::LazyLock;

use png::{BitDepth, ColorType, Compression, Encoder, Filter};
use regex::Regex;
use typst::foundations::Smart;
use typst::utils::Scalar;
use typst::visualize::Paint;
use typst_layout::Page;
use typst_render::RenderOptions;
use typst_svg::SvgOptions;

/// True when the rendered page's background guarantees alpha == 255 on every
/// pixel (`Smart::Auto` paints opaque white; an opaque solid fill does too).
fn page_is_opaque(page: &Page) -> bool {
    match &page.fill {
        Smart::Auto => true,
        Smart::Custom(Some(Paint::Solid(color))) => color.alpha().is_some_and(|a| a >= 1.0),
        _ => false,
    }
}

/// Render a single page to PNG bytes using fast compression.
///
/// `scale` is the number of device pixels per typst "point" (pt).
/// A scale of `1.0` gives 72 dpi; `2.0` gives 144 dpi (retina-equivalent).
pub fn render_page(page: &Page, scale: f32) -> Result<Vec<u8>, String> {
    let opts = RenderOptions {
        pixel_per_pt: Scalar::new(scale as f64),
        ..Default::default()
    };
    let pixmap = typst_render::render(page, &opts);
    let width = pixmap.width();
    let height = pixmap.height();
    let data = pixmap.data();

    // Typical rendered page PNG is ~2–6% of raw RGBA size. Sizing realistically
    // avoids allocating 2–8 MB per page (which used to stay pinned as unused
    // slack capacity in the 512-entry LRU cache).
    let initial_cap = (data.len() / 32).clamp(32 * 1024, 512 * 1024);
    let mut buf = Vec::with_capacity(initial_cap);
    {
        let mut encoder = Encoder::new(&mut buf, width, height);
        encoder.set_depth(BitDepth::Eight);
        encoder.set_compression(Compression::Fast);
        encoder.set_filter(Filter::Sub);

        if page_is_opaque(page) {
            encoder.set_color(ColorType::Rgb);
            let mut rgb = Vec::with_capacity((data.len() / 4) * 3);
            for px in data.chunks_exact(4) {
                rgb.extend_from_slice(&px[..3]);
            }
            let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
            writer.write_image_data(&rgb).map_err(|e| e.to_string())?;
        } else {
            encoder.set_color(ColorType::Rgba);
            // `tiny_skia::Pixmap` stores premultiplied RGBA, while PNG requires
            // straight (unpremultiplied) RGBA.
            let mut rgba = Vec::with_capacity(data.len());
            for px in pixmap.pixels() {
                let c = px.demultiply();
                rgba.extend_from_slice(&[c.red(), c.green(), c.blue(), c.alpha()]);
            }
            let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
            writer.write_image_data(&rgba).map_err(|e| e.to_string())?;
        }
    }
    Ok(buf)
}

/// Render a single page to a self-contained SVG string.
///
/// `typst-svg` automatically preserves `data-typst-label` attributes on `<g>`
/// elements for labeled `#block` and `#box` containers, which presentation
/// extensions can target for element-level animations without a custom renderer.
pub fn render_page_svg(page: &Page) -> String {
    typst_svg::svg(page, &SvgOptions::default())
}

/// Combined single-pass regex matching SVG `id="..."`, `href="#..."`,
/// `xlink:href="#..."`, and `url(#...)` references.
static SVG_REF_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r##"(\s(?:id="|(?:xlink:)?href="#))([^"]+")|(url\(#)([^)]+\))"##)
        .expect("valid SVG ref regex")
});

struct PrefixReplacer<'a>(&'a str);

impl regex::Replacer for PrefixReplacer<'_> {
    fn replace_append(&mut self, caps: &regex::Captures<'_>, dst: &mut String) {
        let (head, tail) = match (caps.get(1), caps.get(2)) {
            (Some(h), Some(t)) => (h.as_str(), t.as_str()),
            _ => (&caps[3], &caps[4]),
        };
        dst.push_str(head);
        dst.push_str(self.0);
        dst.push_str(tail);
    }
}

/// Prefix all internal `<defs>` identifiers (`id`, `href`, `xlink:href`, and
/// `url(#...)`) in an SVG document so two inline SVGs mounted simultaneously
/// (e.g. outgoing and incoming slides during a transition) never collide.
pub fn namespace_svg_ids(svg: &str, prefix: &str) -> String {
    // Sanitize prefix so callers cannot break XML attribute syntax.
    let safe_prefix: String = prefix
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(32)
        .collect();
    if safe_prefix.is_empty() {
        return svg.to_string();
    }
    SVG_REF_RE
        .replace_all(svg, PrefixReplacer(&safe_prefix))
        .into_owned()
}

#[cfg(test)]
mod tests {
    use super::namespace_svg_ids;

    #[test]
    fn namespace_svg_ids_prefixes_defs_and_references_without_touching_labels_or_data_id() {
        let input = r##"<svg><defs><path id="gA1" d="M0 0"/><clipPath id="cB2"/></defs><g data-id="keep-me" data-href="#keep-href" data-typst-label="hero" clip-path="url(#cB2)"><use href="#gA1"/><use xlink:href="#gA1"/></g></svg>"##;
        let out = namespace_svg_ids(input, "s0-");
        assert!(out.contains(r#"id="s0-gA1""#));
        assert!(out.contains(r#"id="s0-cB2""#));
        assert!(out.contains(r#"clip-path="url(#s0-cB2)""#));
        assert!(out.contains(r##"href="#s0-gA1""##));
        assert!(out.contains(r##"xlink:href="#s0-gA1""##));
        assert!(out.contains(r#"data-typst-label="hero""#));
        assert!(out.contains(r#"data-id="keep-me""#));
        assert!(out.contains(r##"data-href="#keep-href""##));
    }
}
