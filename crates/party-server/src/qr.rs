//! QR code SVG rendering for invitation URLs.

use qrcode::QrCode;
use qrcode::render::svg;

use crate::error::ServerError;

/// Renders `url` as a self-contained SVG QR code.
///
/// The SVG uses black modules on a white background with the standard 4-module quiet zone and
/// is at least 256 x 256 pixels. The output is deterministic for a given URL.
pub fn qr_svg(url: &str) -> Result<String, ServerError> {
    let code = QrCode::new(url.as_bytes()).map_err(|err| ServerError::Qr(err.to_string()))?;
    Ok(code
        .render::<svg::Color>()
        .quiet_zone(true)
        .dark_color(svg::Color("#000000"))
        .light_color(svg::Color("#ffffff"))
        .min_dimensions(256, 256)
        .build())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn svg_dimension(svg: &str, attribute: &str) -> u32 {
        let needle = format!("{attribute}=\"");
        svg.split(&needle)
            .nth(1)
            .and_then(|rest| rest.split('"').next())
            .and_then(|value| value.parse().ok())
            .expect("SVG dimension attribute")
    }

    fn first_dark_rect(svg: &str) -> (u32, u32, u32) {
        let path = svg
            .split("fill=\"#000000\" d=\"M")
            .nth(1)
            .expect("dark module path");
        let numbers: Vec<u32> = path
            .split(|ch: char| !ch.is_ascii_digit())
            .filter(|part| !part.is_empty())
            .take(3)
            .filter_map(|part| part.parse().ok())
            .collect();
        assert_eq!(numbers.len(), 3, "M<x> <y>h<w> expected");
        (numbers[0], numbers[1], numbers[2])
    }

    #[test]
    fn qr_svg_is_deterministic_svg_with_quiet_zone() {
        let url = "http://192.168.1.20:43123/join#0123456789abcdef0123456789abcdef";
        let first = qr_svg(url).expect("qr svg");
        let second = qr_svg(url).expect("qr svg");
        assert_eq!(first, second, "same URL must produce identical SVG");
        assert!(first.contains("<svg"), "SVG root element expected");
        assert!(first.contains("xmlns=\"http://www.w3.org/2000/svg\""));
        assert!(
            first.contains("fill=\"#ffffff\""),
            "light background / quiet zone"
        );
        assert!(first.contains("fill=\"#000000\""), "dark modules");

        let width = svg_dimension(&first, "width");
        let height = svg_dimension(&first, "height");
        assert_eq!(width, height);
        assert!(width >= 256, "SVG is scaled to a scannable size");

        // The quiet zone is 4 modules wide, so the first dark module starts at (4u, 4u) and the
        // total image is (module_count + 8) * u pixels wide.
        let (x, y, module_width) = first_dark_rect(&first);
        assert_eq!(x, y, "quiet zone is symmetric");
        assert_eq!(x % 4, 0, "quiet zone spans 4 modules");
        let unit = x / 4;
        assert!(unit >= 1);
        assert_eq!(module_width, unit);
        assert_eq!(width % unit, 0);
        let module_count = width / unit - 8;
        assert!(
            module_count >= 21,
            "a normal QR symbol has at least 21 modules"
        );
    }

    #[test]
    fn qr_svg_differs_for_different_urls() {
        let a = qr_svg("http://127.0.0.1:8080/join#aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa").expect("qr");
        let b = qr_svg("http://127.0.0.1:8080/join#bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb").expect("qr");
        assert_ne!(a, b);
    }
}
