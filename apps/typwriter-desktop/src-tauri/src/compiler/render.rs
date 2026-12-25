// Renders a single typst `Page` to raw PNG bytes at the given scale factor.
//
// Uses ultra-fast PNG compression (`Compression::Fast` = fdeflate + Sub filter)
// and emits 3-byte RGB instead of 4-byte RGBA whenever the page background is
// opaque (99%+ of documents), cutting pixel bandwidth by 25% across filtering,
// deflate, disk cache I/O, and Chromium decode.

use png::{BitDepth, ColorType, Compression, Encoder, Filter};
use typst::foundations::Smart;
use typst::utils::Scalar;
use typst::visualize::Paint;
use typst_layout::Page;
use typst_render::RenderOptions;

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
            let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
            writer.write_image_data(data).map_err(|e| e.to_string())?;
        }
    }
    Ok(buf)
}
