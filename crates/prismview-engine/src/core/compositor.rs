//! Compositor 2D: o da Nivra, mais o que a cena do PrismView guarda junto da lista de cada saída
//! (regiões tocáveis, lugar da camada 3D e subárvores com binding).

use std::ops::{Deref, DerefMut};

pub use nivra::compositor::*;

/// Caixa orientada da camada 3D nesta saída (px físicos), refeita junto com a lista. Usada para
/// dimensionar o viewport do `Scene3dRenderer` e mapear cliques/cursor para 0..1 da camada.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Scene3dPlacement {
    pub center: [f32; 2],
    pub half: [f32; 2],
    /// Colunas X/Y da afim (rotação·escala), como `QuadInstance`.
    pub basis: [f32; 4],
}

impl Scene3dPlacement {
    /// Tamanho em px do alvo de render (caixa sem rotação, com a escala da afim).
    pub fn pixel_size(&self) -> (u32, u32) {
        let sx = self.basis[0].hypot(self.basis[1]);
        let sy = self.basis[2].hypot(self.basis[3]);
        let w = (self.half[0] * 2.0 * sx).round();
        let h = (self.half[1] * 2.0 * sy).round();
        let clamp = |v: f32| if v.is_finite() { v.clamp(1.0, 8192.0) as u32 } else { 1 };
        (clamp(w), clamp(h))
    }

    /// Ponto `p` (px locais da saída) → coordenada normalizada 0..1 da camada (`None` = fora).
    pub fn to_local(&self, p: [f32; 2]) -> Option<[f32; 2]> {
        let [a, b, c, d] = self.basis; // colunas (a,b) e (c,d)
        let det = a * d - c * b;
        if !det.is_finite() || det.abs() < 1e-8 || self.half[0] <= 0.0 || self.half[1] <= 0.0 {
            return None;
        }
        let (dx, dy) = (p[0] - self.center[0], p[1] - self.center[1]);
        let lx = (d * dx - c * dy) / det;
        let ly = (-b * dx + a * dy) / det;
        let u = lx / (self.half[0] * 2.0) + 0.5;
        let v = ly / (self.half[1] * 2.0) + 0.5;
        ((0.0..=1.0).contains(&u) && (0.0..=1.0).contains(&v)).then_some([u, v])
    }
}

/// Lista de desenho de uma saída (monitor ou widget).
pub struct Canvas {
    list: nivra::compositor::Canvas,
    /// Regiões tocáveis (controles de mídia) desta saída, refeitas junto com a lista.
    pub hits: super::interaction::HitMap,
    /// Camada 3D desenhada nesta saída (a primeira visível da cena), se houver.
    pub scene3d: Option<Scene3dPlacement>,
    /// Subárvores com binding 2D (pós-ordem: filhos antes dos pais). O caminho rápido de
    /// `scene2d` reaplica só o delta afim nas instâncias, sem refazer a lista.
    pub bound: Vec<BoundSubtree>,
    /// Alguma camada com binding foi pulada no rebuild (invisível/opacidade ~0): sem caminho rápido.
    pub bound_skipped: bool,
    /// Geração dos deltas de binding aplicada a esta lista (controlada por `scene2d`).
    pub built_fx_gen: u64,
}

/// Camada com binding 2D gravada no rebuild (ver `Canvas::bound`).
#[derive(Clone, Debug)]
pub struct BoundSubtree {
    /// Id da camada (consulta ao `LayerBindingSolver`).
    pub key: std::sync::Arc<str>,
    /// `seq` dos itens da camada + descendentes.
    pub seq: std::ops::Range<u32>,
    /// Índices dos marcadores de vidro da subárvore em `GlassLayer::gpu`.
    pub markers: std::ops::Range<usize>,
    /// Índices das regiões tocáveis da subárvore.
    pub hits: std::ops::Range<usize>,
    /// Afim do pai (`m` coluna-maior, `t`).
    pub parent_m: [f32; 4],
    pub parent_t: [f32; 2],
    /// Centro no espaço do pai SEM o offset do binding (px), rotação (rad) e escala sem binding.
    pub center_base: [f32; 2],
    pub rot_base: f32,
    pub scale_base: f32,
    pub flip: [bool; 2],
    /// Escala de UI do rebuild (offset do binding é em px lógicos).
    pub ui: f32,
    /// Delta do binding usado no rebuild.
    pub fx0: super::bindings::LayerFx,
    /// Estado "animando" no rebuild (muda o desenho do texto → exige rebuild ao virar).
    pub moving0: bool,
    /// Contém vidro (marcador) ou a camada 3D: posição gravada fora das instâncias.
    pub rigid: bool,
}

impl Deref for Canvas {
    type Target = nivra::compositor::Canvas;

    fn deref(&self) -> &Self::Target {
        &self.list
    }
}

impl DerefMut for Canvas {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.list
    }
}

impl Canvas {
    pub fn new(list: nivra::compositor::Canvas) -> Self {
        Self {
            list,
            hits: super::interaction::HitMap::default(),
            scene3d: None,
            bound: Vec::new(),
            bound_skipped: false,
            built_fx_gen: u64::MAX,
        }
    }

    /// Começa uma lista nova.
    pub fn begin(&mut self, width: u32, height: u32) {
        self.list.begin(width, height);
        self.hits.clear();
        self.scene3d = None;
        self.bound.clear();
        self.bound_skipped = false;
    }

    /// Ordena e envia a lista. As regiões tocáveis viram a base dos deltas, como as instâncias.
    pub fn flush(&mut self, compositor: &Compositor2D, device: &wgpu::Device, queue: &wgpu::Queue) {
        self.list.flush(compositor, device, queue);
        self.hits.snapshot_base();
    }

    /// Volta instâncias e regiões tocáveis ao estado do último rebuild (base dos deltas).
    pub fn reset_to_base(&mut self) {
        self.list.reset_to_base();
        self.hits.reset_to_base();
    }

    /// Aplica `p' = lin·p + t` (espaço de tela) às instâncias com `seq` no intervalo e às regiões
    /// tocáveis. `false` se alguma instância tem recorte (clip) e `lin` não é identidade: o
    /// recorte é alinhado à tela e precisa do rebuild.
    pub fn transform_range(
        &mut self,
        seq: &std::ops::Range<u32>,
        hits: &std::ops::Range<usize>,
        lin: [f32; 4],
        t: [f32; 2],
    ) -> bool {
        if !self.list.transform_range(seq, lin, t) {
            return false;
        }
        self.hits.transform_range(hits.clone(), lin, t);
        true
    }
}
