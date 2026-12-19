//! Acquire and present a display frame or a headless capture target.

use crate::{RenderError, Renderer, Target};

pub(super) struct PresentTarget {
    surface: Option<wgpu::SurfaceTexture>,
    pub(super) view: wgpu::TextureView,
}

impl PresentTarget {
    pub(super) fn from_texture(view: wgpu::TextureView) -> Self {
        Self {
            surface: None,
            view,
        }
    }
}

impl Renderer {
    pub(super) fn acquire_presentation(&mut self) -> Result<Option<PresentTarget>, RenderError> {
        let acquire = std::time::Instant::now();
        let target = match &self.target {
            Target::Window { surface: None, .. } => return Ok(None),
            Target::Window {
                surface: Some(surface),
                ..
            } => match surface.get_current_texture() {
                Ok(frame) => PresentTarget {
                    view: frame
                        .texture
                        .create_view(&wgpu::TextureViewDescriptor::default()),
                    surface: Some(frame),
                },
                Err(wgpu::SurfaceError::Outdated | wgpu::SurfaceError::Lost) => {
                    let window = self.window_size().unwrap_or((0, 0));
                    if let Some((w, h)) = crate::device::outdated_surface_size(window) {
                        self.reconfigure_window(w, h);
                    }
                    return Ok(None);
                }
                Err(wgpu::SurfaceError::Timeout) => return Ok(None),
                Err(error) => return Err(RenderError::Surface(error.to_string())),
            },
            Target::Headless { view, .. } => PresentTarget::from_texture(view.clone()),
        };
        self.acquire_ms = acquire.elapsed().as_secs_f64() * 1000.0;
        Ok(Some(target))
    }

    pub(super) fn present(&mut self, target: PresentTarget) {
        if let Some(frame) = target.surface {
            let suboptimal = frame.suboptimal;
            frame.present();
            // Rebuild a stale surface at the window size after presenting
            // (#142). On X11 reading that size costs a server round trip.
            if suboptimal {
                let window = self.window_size().unwrap_or((0, 0));
                let config = self.presentation_size();
                if let Some((w, h)) =
                    crate::device::suboptimal_rebuild_size(suboptimal, window, config)
                {
                    self.reconfigure_window(w, h);
                }
            }
        }
    }
}
