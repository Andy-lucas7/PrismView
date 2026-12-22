//! Núcleo independente de SO do motor: cena 2D e 3D, sinais, áudio e bindings. O desenho 2D (GPU,
//! compositor, texto, vidro, governador) vem da lib Nivra.
//! Regra: nada aqui importa `windows`/Win32; só fala com a plataforma via handles brutos
//! (`raw-window-handle`) e traits de `platform/mod.rs`.

pub mod assets;
pub mod audio;
pub mod bindings;
pub mod compositor;
pub mod espectro;
pub mod interaction;
pub mod scene2d;
pub mod scene3d;
pub mod signals;
pub mod stem_text;
pub mod text;

// GPU, vidro e governador de energia são os da Nivra.
pub use nivra::{glass, governor, gpu};
