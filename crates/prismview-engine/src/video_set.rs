//! Vídeos de uma cena (wallpaper ou widget): um `MfVideoDecoder` zero-copy por arquivo, com
//! pausa pelo governador e reabertura com backoff após erro.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use prism_core::schema::EngineIssue;

use crate::engine_core::gpu::GpuContext;
use crate::engine_core::scene2d::SceneRenderer;
use crate::native::push_issue;
use crate::platform::windows::{LoopProxy, MfVideoDecoder, VideoOutputOptions};
use crate::platform::HardwareVideoDecoder;

const VIDEO_RETRY_DELAYS: [Duration; 3] = [
    Duration::from_secs(1),
    Duration::from_secs(5),
    Duration::from_secs(30),
];

/// Decoder de um arquivo de vídeo da cena.
struct VideoSlot {
    path: PathBuf,
    /// Resolução/FPS pedidos ao decoder (mudou = reabre).
    options: VideoOutputOptions,
    decoder: MfVideoDecoder,
    paused: bool,
    /// Erro atual já registrado (log + status): não repetir a cada iteração.
    error_reported: bool,
    retries: usize,
    retry_at: Option<Instant>,
}

#[derive(Default)]
pub struct VideoSet {
    slots: Vec<VideoSlot>,
}

impl VideoSet {
    /// (Re)abre um decoder por vídeo da cena atual. Raro (troca de cena / device novo): aloca.
    /// `true` se os decoders foram trocados.
    pub fn refresh(
        &mut self,
        renderer: &mut SceneRenderer,
        gpu: &GpuContext,
        proxy: Option<LoopProxy>,
        auto_max_height: Option<u32>,
        issues: &mut Vec<EngineIssue>,
    ) -> bool {
        let wanted: Vec<(PathBuf, VideoOutputOptions)> = renderer
            .video_sources()
            .into_iter()
            .map(|(path, _background, playback)| {
                let options = VideoOutputOptions {
                    fps_limit: playback.fps_limit,
                    height: playback.height,
                    auto_max_height,
                };
                (path, options)
            })
            .collect();
        let same = wanted.len() == self.slots.len()
            && wanted
                .iter()
                .all(|(p, o)| self.slots.iter().any(|v| v.path == *p && v.options == *o));
        if same {
            return false;
        }
        self.close(Some(renderer));
        for (path, options) in wanted {
            if !path.is_file() {
                push_issue(issues, None, format!("Vídeo não encontrado: {}", path.display()));
                continue;
            }
            let mut decoder = MfVideoDecoder::new();
            if let Err(err) = decoder.bind_gpu(gpu.device()) {
                eprintln!("[prismview-engine] vídeo (gpu): {err}");
                continue;
            }
            decoder.set_looping(true);
            decoder.set_output_options(options);
            if let Some(proxy) = proxy {
                decoder.set_waker(Arc::new(move || {
                    proxy.wake();
                }));
            }
            // Não bloqueia o loop (vídeo 4K/HEVC pode levar segundos no MF): o anel é importado
            // no `advance()` quando o worker responder.
            match decoder.open_async(&path) {
                Ok(()) => self.slots.push(VideoSlot {
                    path,
                    options,
                    decoder,
                    paused: false,
                    error_reported: false,
                    retries: 0,
                    retry_at: None,
                }),
                Err(err) => push_issue(issues, None, format!("Vídeo não abriu: {} ({err})", path.display())),
            }
        }
        true
    }

    pub fn close(&mut self, renderer: Option<&mut SceneRenderer>) {
        for slot in &mut self.slots {
            slot.decoder.close();
        }
        self.slots.clear();
        if let Some(renderer) = renderer {
            renderer.clear_videos();
        }
    }

    /// Avança os decoders e registra frames novos no compositor. `paused` = sem decodificar.
    /// Devolve `(há quadro novo, quando acordar para o próximo)`.
    pub fn step(
        &mut self,
        mut renderer: Option<&mut SceneRenderer>,
        gpu: &GpuContext,
        paused: bool,
        now: Instant,
        min_interval: Duration,
        issues: &mut Vec<EngineIssue>,
    ) -> (bool, Option<Instant>) {
        let mut dirty = false;
        let mut next: Option<Duration> = None;
        let mut wake = |d: Duration| next = Some(next.map_or(d, |n| n.min(d)));
        for slot in &mut self.slots {
            if slot.paused != paused {
                slot.decoder.set_paused(paused);
                slot.paused = paused;
            }
            if paused {
                continue;
            }
            // Reabertura agendada após erro (backoff).
            if let Some(at) = slot.retry_at {
                if now < at {
                    wake(at - now);
                    continue;
                }
                slot.retry_at = None;
                slot.error_reported = false;
                if let Err(err) = slot.decoder.open_async(&slot.path) {
                    push_issue(issues, None, format!("Vídeo não reabriu: {} ({err})", slot.path.display()));
                    slot.error_reported = true;
                    continue;
                }
            }
            // Erro: 1 registro por ocorrência (sem log/alocação por quadro) e reabertura agendada.
            if slot.decoder.has_error() {
                if !slot.error_reported {
                    slot.error_reported = true;
                    let err = slot.decoder.last_error().unwrap_or_default();
                    push_issue(issues, None, format!("Erro no vídeo {}: {err}", slot.path.display()));
                    if let Some(delay) = VIDEO_RETRY_DELAYS.get(slot.retries) {
                        slot.retries += 1;
                        slot.retry_at = Some(now + *delay);
                        wake(*delay);
                    }
                }
                continue;
            }
            if slot.decoder.advance() {
                if let (Some(renderer), Some(frame)) = (renderer.as_deref_mut(), slot.decoder.current_gpu_frame()) {
                    dirty |= renderer.set_video_frame(gpu, &slot.path, &frame);
                }
            }
            if let Some(d) = slot.decoder.time_until_next_frame() {
                wake(d);
            }
        }
        (dirty, next.map(|d| now + d.max(Duration::from_millis(1)).max(min_interval)))
    }
}
