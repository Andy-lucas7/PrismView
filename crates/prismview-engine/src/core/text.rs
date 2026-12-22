//! Texto: o da Nivra, com o alongamento por haste do PrismView (`stem_text`) já instalado.

pub use nivra::text::*;

/// Sistema de texto do motor.
pub fn text_system(device: &wgpu::Device, queue: &wgpu::Queue) -> TextSystem {
    let mut text = TextSystem::new(device, queue);
    text.set_stretcher(Box::new(super::stem_text::StemStretcher::default()));
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use cosmic_text::{fontdb, FontSystem};

    fn empty_font_system() -> FontSystem {
        FontSystem::new_with_locale_and_db("en-US".to_string(), fontdb::Database::new())
    }

    // ── Paridade de caixa Estúdio × motor (casos em `prism-core/src/text_layout_cases.json`) ──

    #[derive(Debug, Clone, Default, serde::Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct CaseFields {
        name: Option<String>,
        text: Option<String>,
        font_family: Option<String>,
        weight: Option<u16>,
        letter_spacing_em: Option<f32>,
        align: Option<String>,
        size_px: Option<f32>,
        max_width_em: Option<f32>,
        expect_lines: Option<usize>,
        min_lines: Option<usize>,
        max_lines: Option<usize>,
        box_at_least_max: Option<bool>,
        box_at_least_natural: Option<bool>,
    }

    #[derive(Debug, serde::Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct ScaleInvariance {
        text: String,
        sizes_px: Vec<f32>,
        tolerance: f32,
    }

    #[derive(Debug, serde::Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct CasesFile {
        defaults: CaseFields,
        cases: Vec<CaseFields>,
        scale_invariance: ScaleInvariance,
    }

    const LAYOUT_CASES_JSON: &str = include_str!("../../../prism-core/src/text_layout_cases.json");

    /// Sistema de fontes só com as famílias embutidas no Estúdio (resultado igual em qualquer PC).
    fn bundled_font_system() -> FontSystem {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../apps/prismview-studio/src-tauri/fonts");
        let mut fs = empty_font_system();
        let mut loaded = 0;
        for entry in std::fs::read_dir(&dir).expect("pasta src-tauri/fonts") {
            let path = entry.expect("entrada").path();
            if path.extension().and_then(|e| e.to_str()) == Some("ttf") {
                fs.db_mut().load_font_file(&path).expect("fonte embutida legível");
                loaded += 1;
            }
        }
        assert!(loaded > 0, "nenhuma fonte embutida em {}", dir.display());
        fs
    }

    /// Caixa `(largura, altura, nº de linhas)` pelo mesmo caminho de `TextSystem::update`, sem GPU.
    #[allow(clippy::too_many_arguments)]
    fn shape_case(
        fs: &mut FontSystem,
        family: &str,
        weight: u16,
        text: &str,
        size: f32,
        letter_spacing_em: f32,
        align: TextAlignment,
        wrap_width: Option<f32>,
    ) -> (f32, f32, usize) {
        measure_unscaled(
            fs,
            &TextSpec {
                text,
                font_id: family,
                size_px: size,
                weight,
                line_spacing: 0.0,
                letter_spacing_em,
                align,
                max_width_px: wrap_width.unwrap_or(0.0),
                stretch: 1.0,
                stem_compensation: 1.0,
            },
        )
    }

    fn parse_align(s: &str) -> TextAlignment {
        match s {
            "left" | "start" => TextAlignment::Start,
            "right" | "end" => TextAlignment::End,
            _ => TextAlignment::Center,
        }
    }

    #[test]
    fn studio_and_engine_text_boxes_stay_in_parity() {
        let file: CasesFile = serde_json::from_str(LAYOUT_CASES_JSON).expect("JSON de casos válido");
        let mut fs = bundled_font_system();
        let d = &file.defaults;
        for c in &file.cases {
            let name = c.name.as_deref().unwrap_or("?");
            let text = c.text.as_deref().expect("text");
            let family = c.font_family.as_deref().or(d.font_family.as_deref()).expect("fontFamily");
            let weight = c.weight.or(d.weight).expect("weight");
            let ls = c.letter_spacing_em.or(d.letter_spacing_em).unwrap_or(0.0);
            let size = c.size_px.or(d.size_px).expect("sizePx");
            let align = parse_align(c.align.as_deref().or(d.align.as_deref()).unwrap_or("center"));
            let max_px = c.max_width_em.map(|em| em * size);

            let (natural_w, _, _) = shape_case(&mut fs, family, weight, text, size, ls, align, None);
            let (w, _, lines) = shape_case(&mut fs, family, weight, text, size, ls, align, max_px);

            if let Some(n) = c.expect_lines {
                assert_eq!(lines, n, "[{name}] linhas");
            }
            if let Some(n) = c.min_lines {
                assert!(lines >= n, "[{name}] {lines} linhas < mínimo {n}");
            }
            if let Some(n) = c.max_lines {
                assert!(lines <= n, "[{name}] {lines} linhas > máximo {n}");
            }
            if c.box_at_least_max == Some(true) {
                let m = max_px.expect("boxAtLeastMax exige maxWidthEm");
                assert!(w >= m - 0.5, "[{name}] caixa {w} menor que maxWidth {m}");
            }
            if c.box_at_least_natural == Some(true) {
                assert!(
                    w >= natural_w * 0.99,
                    "[{name}] caixa {w} não comporta o texto natural {natural_w}"
                );
            }
        }
    }

    /// O Estúdio usa `lineHeight: 1.06` (`UnifiedCompositor.tsx`) e só quebra em espaços.
    #[test]
    fn line_height_and_word_wrap_match_the_studio() {
        let file: CasesFile = serde_json::from_str(LAYOUT_CASES_JSON).expect("JSON de casos válido");
        let family = file.defaults.font_family.as_deref().expect("fontFamily");
        let mut fs = bundled_font_system();
        let size = 100.0;
        let mut case = |text: &str, wrap: Option<f32>| shape_case(&mut fs, family, 400, text, size, 0.0, TextAlignment::Center, wrap);
        let (natural, height, _) = case("00:06", None);
        assert!((height - 1.06 * size).abs() < 0.5, "entrelinha {height}");
        let (_, _, lines) = case("00:06", Some(natural * 0.5));
        assert_eq!(lines, 1, "quebrou no meio de 00:06");
        let (_, height, lines) = case("bom dia", Some(natural * 0.5));
        assert_eq!(lines, 2);
        assert!((height - 2.12 * size).abs() < 1.0, "entrelinha de 2 linhas {height}");
    }

    #[test]
    fn engine_text_width_scales_linearly_with_font_size() {
        let file: CasesFile = serde_json::from_str(LAYOUT_CASES_JSON).expect("JSON de casos válido");
        let s = &file.scale_invariance;
        let d = &file.defaults;
        let mut fs = bundled_font_system();
        let family = d.font_family.as_deref().expect("fontFamily");
        let weight = d.weight.expect("weight");
        let ratios: Vec<f32> = s
            .sizes_px
            .iter()
            .map(|&size| {
                let (w, _, _) =
                    shape_case(&mut fs, family, weight, &s.text, size, 0.0, TextAlignment::Center, None);
                w / size
            })
            .collect();
        let (lo, hi) = ratios
            .iter()
            .fold((f32::MAX, f32::MIN), |(lo, hi), &r| (lo.min(r), hi.max(r)));
        assert!(
            (hi - lo) / hi <= s.tolerance,
            "largura/tamanho não é constante: {ratios:?} (tolerância {})",
            s.tolerance
        );
    }

    #[test]
    #[cfg(target_os = "windows")]
    fn bundled_numeric_weight_fonts_shape_with_real_faces() {
        for family in ["Inter", "Outfit", "JetBrains Mono"] {
            let paths = crate::platform::windows::resolve_font_files(family);
            if paths.is_empty() {
                continue;
            }
            let mut fs = empty_font_system();
            for p in crate::platform::windows::resolve_font_files("Segoe UI").iter().chain(&paths) {
                let _ = fs.db_mut().load_font_file(p);
            }
            for weight in [300u16, 400, 500, 600, 700] {
                let spec = TextSpec {
                    text: "PrismView 12:34",
                    font_id: family,
                    size_px: 64.0,
                    weight,
                    line_spacing: 0.0,
                    letter_spacing_em: 0.0,
                    align: TextAlignment::Start,
                    max_width_px: 0.0,
                    stretch: 1.0,
                    stem_compensation: 1.0,
                };
                let used = faces_used(&mut fs, &spec);
                assert!(!used.is_empty());
                let face = fs.db().face(used[0]).expect("face usada");
                assert!(
                    face.families.iter().any(|(n, _)| n.starts_with(family)),
                    "esperava {family} (peso {weight}), veio {:?}",
                    face.families
                );
            }
        }
    }
}
