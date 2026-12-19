//! Controller display available before the retail assets have been imported.

use std::{path::PathBuf, rc::Rc, sync::Arc, time::{Duration, Instant}};

use anyhow::Result;
use gilrs::Button;
use ui::{egui, overlay::EguiOverlay};
use winit::{
    application::ApplicationHandler,
    event::WindowEvent,
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    platform::android::{activity::AndroidApp, EventLoopBuilderExtAndroid},
    window::{Window, WindowId},
};

use super::openxr::{OpenXr, TouchSample};

pub(super) fn run(app: AndroidApp, xr: Rc<OpenXr>, data: PathBuf) -> Result<()> {
    let loop_ = EventLoop::builder().with_android_app(app).build()?;
    loop_.set_control_flow(ControlFlow::Poll);
    loop_.run_app(&mut Check { window: None, output: None, xr, data })?;
    Ok(())
}

struct Check {
    window: Option<Arc<Window>>,
    output: Option<(render::Renderer, EguiOverlay)>,
    xr: Rc<OpenXr>,
    data: PathBuf,
}

impl Check {
    fn resume(&mut self, loop_: &ActiveEventLoop) -> Result<()> {
        if self.window.is_none() {
            self.window = Some(Arc::new(loop_.create_window(Window::default_attributes())?));
        }
        let window = self.window.as_ref().expect("window created above");
        if let Some((renderer, _)) = &mut self.output {
            renderer.resume_surface()?;
        } else {
            let renderer = self.xr.renderer(window.clone())?;
            let (width, height) = renderer.size();
            let mut overlay = EguiOverlay::new(window, renderer.device(), renderer.surface_format());
            overlay.set_surface_size([width, height]);
            self.output = Some((renderer, overlay));
        }
        loop_.set_control_flow(ControlFlow::Poll);
        window.request_redraw();
        Ok(())
    }

    fn draw(&mut self, window: &Window) -> Result<()> {
        let Some((renderer, overlay)) = &mut self.output else { return Ok(()) };
        if renderer.surface_suspended() { return Ok(()); }
        let Some((frame, sample)) = self.xr.begin()? else {
            std::thread::sleep(Duration::from_millis(12));
            return Ok(());
        };
        if frame.visible {
            let paint = overlay.begin(window, |ctx| draw_controls(ctx, sample, &self.data));
            renderer.render_frame(&render::Camera::default(), &[], &[], [0.019, 0.026, 0.043, 1.0],
                Some(&mut |dev, q, enc, view, size| overlay.paint(&paint, dev, q, enc, view, size)))?;
        }
        Ok(())
    }
}

impl ApplicationHandler for Check {
    fn resumed(&mut self, loop_: &ActiveEventLoop) {
        if let Err(error) = self.resume(loop_) {
            super::log(&format!("Touch display: {error:#}"));
            loop_.exit();
        }
    }

    fn suspended(&mut self, loop_: &ActiveEventLoop) {
        if let Some((renderer, _)) = &mut self.output { renderer.suspend_surface(); }
        loop_.set_control_flow(ControlFlow::WaitUntil(Instant::now() + Duration::from_millis(40)));
    }

    fn about_to_wait(&mut self, loop_: &ActiveEventLoop) {
        if self.xr.poll().is_err() {
            loop_.exit();
        } else if self.output.as_ref().is_some_and(|(renderer, _)| renderer.surface_suspended()) {
            loop_.set_control_flow(ControlFlow::WaitUntil(Instant::now() + Duration::from_millis(40)));
        }
    }

    fn window_event(&mut self, loop_: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::RedrawRequested => {
                let Some(window) = self.window.clone() else { return };
                if let Err(error) = self.draw(&window) {
                    super::log(&format!("Touch display: {error:#}"));
                    loop_.exit();
                } else if self.output.as_ref().is_some_and(|(renderer, _)| !renderer.surface_suspended()) {
                    window.request_redraw();
                }
            }
            WindowEvent::CloseRequested => loop_.exit(),
            _ => (),
        }
    }
}

fn draw_controls(ctx: &egui::Context, sample: TouchSample, data: &std::path::Path) {
    egui::CentralPanel::default().show(ctx, |ui| {
        ui.add_space(12.0);
        ui.heading("OpenBF · Quest Touch");
        ui.label("Move both sticks and press the buttons. Live input is highlighted below.");
        if sample.focused == 0 { ui.label("Waiting for OpenXR focus"); }
        ui.add_space(16.0);
        ui.horizontal(|ui| {
            stick(ui, "Left stick", [sample.axes[0], sample.axes[1]]);
            stick(ui, "Right stick", [sample.axes[2], sample.axes[3]]);
        });
        ui.add_space(10.0);
        ui.horizontal_wrapped(|ui| {
            for (label, button) in [
                ("A", Button::South), ("B", Button::East), ("X", Button::West), ("Y", Button::North),
                ("Left trigger", Button::LeftTrigger2), ("Right trigger", Button::RightTrigger2),
                ("Left grip", Button::LeftTrigger), ("Right grip", Button::RightTrigger),
                ("L3", Button::LeftThumb), ("R3", Button::RightThumb), ("Menu", Button::Start),
            ] {
                let text = egui::RichText::new(label).strong();
                ui.label(if sample.pressed(button) { text.color(egui::Color32::LIGHT_GREEN) } else { text });
            }
        });
        ui.add_space(16.0);
        ui.label("For the game, copy openbf.pak or assets_baked and missions to this folder and reopen OpenBF.");
        ui.monospace(data.display().to_string());
    });
}

fn stick(ui: &mut egui::Ui, name: &str, axes: [f32; 2]) {
    let [x, y] = axes.map(|axis| axis.clamp(-1.0, 1.0));
    ui.vertical(|ui| {
        ui.label(name);
        let (rect, _) = ui.allocate_exact_size(egui::vec2(88.0, 88.0), egui::Sense::hover());
        let center = rect.center();
        ui.painter().circle_stroke(center, 37.0, egui::Stroke::new(1.0_f32, egui::Color32::GRAY));
        ui.painter().circle_filled(center + egui::vec2(x, -y) * 35.0, 5.0, egui::Color32::LIGHT_GREEN);
        ui.monospace(format!("{x:+.2} {y:+.2}"));
    });
}
