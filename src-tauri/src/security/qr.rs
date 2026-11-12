//! Local SVG QR code generation for the MintDeck LAN dashboard URL.
//!
//! Security rules:
//! - Generated 100% locally via `qrcode` (no external QR API or network call).
//! - Encodes **only** the plain dashboard URL (`http://<IP>:<PORT>/dashboard`).
//! - Never embeds tokens, `claim_secret`, device IDs, roles, or query params.

use qrcode::render::svg;
use qrcode::{EcLevel, QrCode};

use crate::error::{AppError, AppResult};

/// Validates that `url` is a clean `http://<IP>:<PORT>/dashboard` URL with no
/// query parameters, fragments, credentials, or secrets, and renders it as SVG.
pub fn generate_dashboard_qr_svg(url: &str) -> AppResult<String> {
    if !url.starts_with("http://") || !url.ends_with("/dashboard") {
        return Err(AppError::Validation(
            "QR URL must have format http://<IP>:<PORT>/dashboard".to_string(),
        ));
    }
    if url.contains('?') || url.contains('#') || url.contains('@') {
        return Err(AppError::Security(
            "QR URL must not contain query parameters, fragments, or credentials".to_string(),
        ));
    }

    let code = QrCode::with_error_correction_level(url.as_bytes(), EcLevel::M)
        .map_err(|err| AppError::Runtime(format!("failed to encode QR code: {err}")))?;

    let svg_markup = code
        .render::<svg::Color>()
        .min_dimensions(220, 220)
        .dark_color(svg::Color("#11161c"))
        .light_color(svg::Color("#ffffff"))
        .quiet_zone(true)
        .build();

    Ok(svg_markup)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_svg_for_valid_dashboard_url_and_rejects_secrets_or_queries() {
        let svg = generate_dashboard_qr_svg("http://192.168.1.35:8765/dashboard")
            .expect("valid dashboard URL");
        assert!(svg.contains("<svg"));
        assert!(svg.contains("</svg>"));

        assert!(
            generate_dashboard_qr_svg("http://192.168.1.35:8765/dashboard?token=abc").is_err(),
            "must reject query parameters in QR URL"
        );
        assert!(
            generate_dashboard_qr_svg("https://192.168.1.35:8765/dashboard").is_err(),
            "must reject non-http URL"
        );
    }
}
