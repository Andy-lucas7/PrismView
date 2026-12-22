//! Arquivos de fonte de uma família: a busca é a da Nivra (pasta `fonts` ao lado do executável e
//! fontes instaladas), mais a pasta de fontes do PrismView.

use std::path::PathBuf;
use std::sync::Once;

/// Arquivos de `family` na pasta de fontes do app ou no sistema.
pub fn resolve_font_files(family: &str) -> Vec<PathBuf> {
    static APP_DIR: Once = Once::new();
    APP_DIR.call_once(|| {
        if let Some(appdata) = std::env::var_os("APPDATA") {
            nivra::system_fonts::add_app_font_dir(PathBuf::from(appdata).join("PrismView").join("fonts"));
        }
    });
    nivra::system_fonts::resolve_font_files(family)
}
