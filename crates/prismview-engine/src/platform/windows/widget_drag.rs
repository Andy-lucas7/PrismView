//! Geometria do arrasto de um widget: encaixe em bordas e redimensionamento pelo canto.
//! Só contas (sem Win32), para testar.

/// Distância (px físicos a 100% de DPI) em que uma borda "puxa".
pub const SNAP_DISTANCE: i32 = 12;
/// Lado do canto inferior direito que redimensiona (px a 100% de DPI).
pub const RESIZE_GRIP: i32 = 18;
/// Menor lado ao redimensionar (px).
pub const MIN_SIDE: i32 = 48;
/// Linhas de encaixe por eixo (bordas de monitores e de outros widgets).
pub const MAX_GUIDES: usize = 64;

/// Linhas de um eixo, sem alocação.
#[derive(Debug, Clone, Copy)]
pub struct Guides {
    at: [i32; MAX_GUIDES],
    len: usize,
}

impl Default for Guides {
    fn default() -> Self {
        Self { at: [0; MAX_GUIDES], len: 0 }
    }
}

impl Guides {
    pub fn push(&mut self, value: i32) {
        if self.len < MAX_GUIDES {
            self.at[self.len] = value;
            self.len += 1;
        }
    }

    /// Ajuste mínimo que leva uma das bordas (`pos` ou `pos + len`) até uma linha.
    fn correction(&self, edges: [i32; 2], distance: i32) -> Option<i32> {
        self.at[..self.len]
            .iter()
            .flat_map(|g| edges.map(|e| g - e))
            .filter(|d| d.abs() <= distance)
            .min_by_key(|d| d.abs())
    }

    pub fn snap(&self, pos: i32, len: i32, distance: i32) -> i32 {
        pos + self.correction([pos, pos + len], distance).unwrap_or(0)
    }
}

/// Novo tamanho ao puxar o canto. `keep_aspect` preserva a proporção inicial (o conteúdo do
/// widget escala inteiro, sem sobras).
pub fn resize(start: (i32, i32), delta: (i32, i32), keep_aspect: bool) -> (i32, i32) {
    let (w, h) = (start.0.max(1), start.1.max(1));
    if !keep_aspect {
        return ((w + delta.0).max(MIN_SIDE), (h + delta.1).max(MIN_SIDE));
    }
    // Segue o eixo que o mouse mais puxou, em proporção ao tamanho.
    let (sx, sy) = ((w + delta.0) as f32 / w as f32, (h + delta.1) as f32 / h as f32);
    let wanted = if (sx - 1.0).abs() > (sy - 1.0).abs() { sx } else { sy };
    let scale = wanted.max(MIN_SIDE as f32 / w.min(h) as f32);
    ((w as f32 * scale).round() as i32, (h as f32 * scale).round() as i32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snaps_nearest_edge_within_distance() {
        let mut g = Guides::default();
        g.push(0);
        g.push(1920);
        assert_eq!(g.snap(7, 300, 12), 0);
        assert_eq!(g.snap(1612, 300, 12), 1620);
        assert_eq!(g.snap(500, 300, 12), 500);
    }

    #[test]
    fn resize_keeps_aspect_and_minimum() {
        assert_eq!(resize((400, 200), (100, 0), true), (500, 250));
        assert_eq!(resize((400, 200), (-1000, -1000), true), (96, 48));
        assert_eq!(resize((400, 200), (100, -50), false), (500, 150));
    }
}
