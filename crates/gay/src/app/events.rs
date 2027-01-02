//! Opening the window, crash screens, and winit's window and device events.

use gay_desktop::windowfx::WindowLooks;
use gay_desktop::pointer::{Pointer, only_moves, pointer};
use super::*;
use gay_core::packs;

/// Whether a window event by itself asks for a frame. The pointer moving
/// doesn't: a move that wakes the game draws through its update. Nor does
/// the OS repeating a held key in a game that ticks: the game sees a held
/// key at its next tick, which draws, and a frame for each repeat (25 or
/// more a second) on top of the ticks' own made the frames uneven. A game
/// without ticks (`tick-rate: 0`, the editor) still draws for each repeat.
fn event_redraws(pointer: bool, key_repeat: bool, ticks: bool) -> bool {
    !pointer && !(key_repeat && ticks)
}

/// How soon to look again for the answer of a hosted game that owes one.
const HOSTED_POLL: Duration = Duration::from_millis(2);

impl App {
    /// Open the window and set up the GPU, with readable errors.
    pub(crate) fn open_window(&mut self, el: &dyn ActiveEventLoop) -> Result<()> {
        let cfg = &self.game.config;
        let zoom = match el.primary_monitor().or_else(|| el.available_monitors().next()) {
            Some(m) if cfg.zoom_auto => {
                let (size, k) = (gay_desktop::desk::monitor_size(&m), m.scale_factor().max(0.01));
                auto_zoom((cfg.width, cfg.height), (size.width as f64 / k, size.height as f64 / k))
            }
            _ => cfg.zoom,
        };
        let attrs = gay_desktop::windowfx::attributes()
            .with_title(&cfg.title)
            .with_surface_size(winit::dpi::LogicalSize::new(cfg.width as f64 * zoom, cfg.height as f64 * zoom))
            .with_fullscreen(cfg.fullscreen.then_some(winit::monitor::Fullscreen::Borderless(None)))
            .with_window_icon(cfg.icon.as_ref().and_then(|n| gay_desktop::windowfx::window_icon(&self.game.dir.join("assets"), n)))
            .with_transparent(cfg.looks.transparent)
            .with_decorations(cfg.looks.decorations)
            .with_window_level(cfg.looks.level());
        self.cfg_fullscreen = cfg.fullscreen;
        let looks = cfg.looks;
        let window = Arc::<dyn Window>::from(el.create_window(attrs).context(NO_DISPLAY)?);
        // The rest of the looks are set; clicks are the one left.
        looks.apply(&gay_desktop::windowfx::Looks { click_through: false, ..looks }, &*window);
        let surface = self.instance.create_surface(window.clone()).context(NO_GPU)?;
        let (mut gpu, adapter) =
            pollster::block_on(gay_render::gpu::Gpu::new(&self.instance, Some(&surface), None, packs::GameAssets::of(&self.game.dir)))
                .context(NO_GPU)?;
        gpu.load_in_background();
        let info = adapter.get_info();
        gay_core::system::set_gpu(&info.name, format!("{} {}", info.driver, info.driver_info).trim(), &format!("{:?}", info.backend));
        let size = window.surface_size();
        let mut surface_config = surface
            .get_default_config(&adapter, size.width.max(1), size.height.max(1))
            .context("the graphics adapter can't draw to this window; updating the graphics drivers may help")?;
        surface_config.format = gpu.format;
        if looks.transparent {
            match gay_render::gpu::see_through_mode(&surface.get_capabilities(&adapter).alpha_modes) {
                Some(m) => {
                    surface_config.alpha_mode = m;
                    gpu.transparent = true;
                }
                None => gay_formats::note!("transparent: this graphics driver only draws opaque windows, so the window is opaque"),
            }
        }
        surface.configure(&gpu.device, &surface_config);
        self.clock.look(native_now());
        // init's meshes exist before the first frame draws the view that names them.
        for e in self.game.take_init_meshes() {
            gpu.made_effect(&e);
        }
        // Wayland can't tell or set where a window is.
        self.desk.moves = window.outer_position().is_ok();
        self.win = Some(Win { window, surface, surface_config, gpu, looks, adapter });
        self.update_screen();
        Ok(())
    }

    /// Go on in a new window in place of the last one, with the same GPU: a wallpaper whose screen
    /// went and came back.
    fn move_window(&mut self, el: &dyn ActiveEventLoop) -> Result<()> {
        let Some(w) = &mut self.win else { return Ok(()) };
        let window = Arc::<dyn Window>::from(el.create_window(Default::default()).context(NO_DISPLAY)?);
        w.surface = self.instance.create_surface(window.clone()).context(NO_GPU)?;
        w.window = window;
        let size = w.window.surface_size();
        self.on_window_event(el, WindowEvent::SurfaceResized(size));
        Ok(())
    }

    /// The engine panicked while handling an event (the panic hook has
    /// written the crash log): stop the game and show the crash screen, or end a wallpaper.
    pub(crate) fn crash(&mut self, el: &dyn ActiveEventLoop, payload: Box<dyn std::any::Any + Send>) {
        let msg = gay_desktop::crash::payload_text(&*payload);
        let log = gay_desktop::crash::last().map(|(_, p)| p);
        if let Some(t) = self.take.as_ref().filter(|_| self.crashed.is_none()) {
            // The panic may have left the game in any state.
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| t.report(&self.game, &format!("the engine crashed: {msg}"))));
        }
        self.crashed = Some(gay_desktop::crash::screen_text(&msg, log.as_deref()));
        self.crash_frames = 5;
        self.fatal = Some(anyhow::anyhow!("the engine crashed: {msg}"));
        self.audio = Audio::silent();
        match &self.win {
            Some(w) if !self.wallpaper => w.window.request_redraw(),
            _ => el.exit(),
        }
    }

    /// Events after a crash: only closing, Esc, resizing and drawing the
    /// crash screen. A crash screen that can't be drawn ends the run.
    pub(crate) fn crashed_event(&mut self, el: &dyn ActiveEventLoop, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => el.exit(),
            WindowEvent::KeyboardInput { event, .. }
                if event.physical_key == PhysicalKey::Code(KeyCode::Escape) && event.state == ElementState::Pressed =>
            {
                el.exit()
            }
            WindowEvent::SurfaceResized(size) => {
                if let Some(w) = &mut self.win {
                    w.surface_config.width = size.width.max(1);
                    w.surface_config.height = size.height.max(1);
                    w.surface.configure(&w.gpu.device, &w.surface_config);
                    w.window.request_redraw();
                }
            }
            WindowEvent::RedrawRequested => {
                self.crash_frames = self.crash_frames.saturating_sub(1);
                self.draw_crash_screen();
            }
            _ => {}
        }
    }

    pub(crate) fn draw_crash_screen(&mut self) {
        let logical = self.logical();
        let (Some(w), Some(text)) = (&mut self.win, &self.crashed) else { return };
        let frame = match w.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(t) | wgpu::CurrentSurfaceTexture::Suboptimal(t) => t,
            _ => {
                w.surface.configure(&w.gpu.device, &w.surface_config);
                return;
            }
        };
        let view = frame.texture.create_view(&Default::default());
        let size = (w.surface_config.width, w.surface_config.height);
        w.gpu.hud.clear();
        w.gpu.render(&view, size, logical, [0.03, 0.03, 0.05, 1.0], &[] as &[Value], Some(text));
        w.gpu.queue.present(frame);
    }

    /// An event of one of the game's extra windows (`id`): its own size,
    /// place, focus and closing, and the mouse over it in its canvas's
    /// pixels; keys, buttons and the wheel go to the game as from the main window.
    pub(crate) fn on_extra_event(&mut self, el: &dyn ActiveEventLoop, id: &str, event: WindowEvent) {
        match event {
            // Touches are the main window's.
            _ if matches!(pointer(&event), Some(Pointer::Touch { .. } | Pointer::TouchGone(_))) => {}
            WindowEvent::CloseRequested | WindowEvent::Destroyed => {
                self.desk.close(id);
                self.dirty = true;
            }
            WindowEvent::SurfaceResized(size) => {
                if let Some(w) = &self.win {
                    self.desk.resized(id, &w.gpu, size.width, size.height);
                }
                self.dirty = true;
            }
            WindowEvent::Moved(_) => {
                if let Some(w) = &self.win {
                    self.desk.moved(id, &*w.window);
                }
                self.dirty = true;
            }
            WindowEvent::Focused(_) | WindowEvent::ScaleFactorChanged { .. } => {
                self.desk.changed = true;
                self.dirty = true;
            }
            WindowEvent::RedrawRequested => self.dirty = true,
            WindowEvent::PointerLeft { .. } | WindowEvent::PointerMoved { .. } | WindowEvent::PointerEntered { .. } => {
                let position = match pointer(&event) {
                    Some(Pointer::Moved(p)) => p,
                    Some(Pointer::Left) => return self.input.mouse_left(),
                    _ => return, // a finger coming in
                };
                let (Some(x), Some(w)) = (self.desk.extras.get(id), &self.win) else { return };
                if self.desk.mouse_in.as_deref() != Some(id) {
                    self.input.mouse_left();
                    self.desk.mouse_in = Some(id.to_string());
                }
                // The canvas is stretched over the window.
                let px = x.window.surface_size();
                let (cw, ch) = w.gpu.canvas_size(&x.canvas).unwrap_or((px.width.max(1), px.height.max(1)));
                let mx = position.x as f32 * cw as f32 / px.width.max(1) as f32;
                let my = position.y as f32 * ch as f32 / px.height.max(1) as f32;
                self.input.move_mouse(mx, my);
            }
            e @ (WindowEvent::KeyboardInput { .. }
            | WindowEvent::ModifiersChanged(_)
            | WindowEvent::PointerButton { .. }
            | WindowEvent::MouseWheel { .. }
            | WindowEvent::Ime(_)) => self.on_window_event(el, e),
            _ => {}
        }
    }

    pub(crate) fn on_window_event(&mut self, el: &dyn ActiveEventLoop, event: WindowEvent) {
        // Anything but the pointer moving may change the picture (a resize,
        // a dev-tools key, focus): draw the next frame. A mouse move that
        // wakes the game draws through its update.
        let moves = only_moves(&event) || matches!(event, WindowEvent::RedrawRequested);
        let key_repeat = matches!(&event, WindowEvent::KeyboardInput { event, .. } if event.repeat);
        if event_redraws(moves, key_repeat, self.game.config.tick_rate > 0) {
            self.dirty = true;
        }
        if let Some(p) = pointer(&event) {
            return self.on_pointer(p);
        }
        match event {
            WindowEvent::CloseRequested => {
                if self.asks_before_close() {
                    // The game decides: it may ask about unsaved work, then
                    // quit with a `quit` effect.
                    self.close_asked = true;
                } else {
                    self.closing = true;
                    el.exit();
                }
            }
            WindowEvent::SurfaceResized(size) => {
                // A resize arriving while the window goes away (or a
                // minimized, zero-size one) must not reconfigure the surface.
                if let Some(w) = &mut self.win
                    && !self.closing
                    && size.width > 0
                    && size.height > 0 {
                    w.surface_config.width = size.width;
                    w.surface_config.height = size.height;
                    // The window may be gone already (destroyed from outside,
                    // which sends no CloseRequested): a surface that can't be
                    // configured ends the run instead of panicking.
                    let scope = w.gpu.device.push_error_scope(wgpu::ErrorFilter::Validation);
                    w.surface.configure(&w.gpu.device, &w.surface_config);
                    if pollster::block_on(scope.pop()).is_some() {
                        self.closing = true;
                        return el.exit();
                    }
                }
                self.update_screen();
            }
            WindowEvent::Destroyed => {
                self.closing = true;
                el.exit();
            }
            WindowEvent::ScaleFactorChanged { .. } => self.update_screen(),
            WindowEvent::ModifiersChanged(m) => self.mods = m.state(),
            // Alt+Tab and friends: the key ups go to the other window.
            WindowEvent::Focused(false) => {
                self.input.release_all();
                self.mods = Default::default();
                if let Some(w) = &self.win {
                    self.cursors.focus(&*w.window, false);
                }
                self.input.set_locked(self.cursors.locked());
            }
            WindowEvent::Focused(true) => {
                if let Some(w) = &self.win {
                    self.cursors.focus(&*w.window, true);
                }
                self.input.set_locked(self.cursors.locked());
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if let PhysicalKey::Code(code) = event.physical_key {
                    // F11 or Alt+Enter toggles fullscreen; the game never sees it.
                    let alt_enter = code == KeyCode::Enter && self.mods.alt_key();
                    if code == KeyCode::F11 || alt_enter {
                        if let (Some(w), ElementState::Pressed, false) = (&self.win, event.state, event.repeat) {
                            set_fullscreen(&*w.window, w.window.fullscreen().is_none());
                        }
                        return;
                    }
                    // Pausing or rewinding one machine would break lockstep.
                    if self.net.is_some() && code == KeyCode::F2 {
                        return;
                    }
                    if self.dev_key(code, event.state, event.repeat) {
                        return;
                    }
                }
                if event.state == ElementState::Pressed {
                    // Ctrl, Alt or Cmd with a letter is a shortcut, not typing (#505).
                    let m = self.mods;
                    let types = Input::types_with(m.control_key(), m.alt_key(), m.meta_key(), cfg!(target_os = "macos"));
                    if let (Some(t), true) = (&event.text, types) {
                        self.input.type_text(t);
                    }
                    let paste_key = event.physical_key == PhysicalKey::Code(KeyCode::KeyV);
                    if paste_key && !event.repeat && (self.mods.control_key() || self.mods.meta_key()) {
                        self.input.paste += &self.clipboard.paste();
                    }
                }
                if let Some(k) = match event.physical_key {
                    PhysicalKey::Code(code) => gay_desktop::keys::key_name(code),
                    _ => None,
                } {
                    match event.state {
                        ElementState::Pressed => {
                            self.input.key_press(k, event.repeat, self.game.config.tick_rate == 0, native_now())
                        }
                        ElementState::Released => self.input.key(k, false, native_now()),
                    }
                }
            }
            WindowEvent::Ime(ime) => match ime {
                winit::event::Ime::Commit(t) => self.input.ime_commit(&t),
                winit::event::Ime::Preedit(t, c) => self.input.ime_preedit(&t, c),
                winit::event::Ime::Disabled => self.input.ime_preedit("", None),
                _ => {}
            },
            WindowEvent::Moved(_) => self.desk.changed = true,
            WindowEvent::MouseWheel { delta, .. } if !self.dev.paused => {
                // In lines, +y down. Touchpads report pixels: ~20 per line.
                let (x, y) = match delta {
                    MouseScrollDelta::LineDelta(x, y) => (x, -y),
                    MouseScrollDelta::PixelDelta(p) => (p.x as f32 / 20.0, -p.y as f32 / 20.0),
                    _ => return,
                };
                self.input.scroll(x, y);
            }
            // The game steps in about_to_wait; a frame only draws.
            WindowEvent::RedrawRequested => {
                self.dirty = false;
                self.redraw();
            }
            _ => {}
        }
    }

    /// The mouse or a finger over the main window. While the dev tools have
    /// the game paused, presses are not its own.
    fn on_pointer(&mut self, p: Pointer) {
        match p {
            Pointer::Moved(position) => {
                if self.desk.mouse_in.as_deref() != Some(gay_desktop::desk::MAIN) {
                    // Back from another window: the jump is not motion.
                    self.input.mouse_left();
                    self.desk.mouse_in = Some(gay_desktop::desk::MAIN.to_string());
                }
                if let Some((x, y)) = self.to_canvas(position) {
                    self.input.move_mouse(x, y);
                }
            }
            Pointer::Left => self.input.mouse_left(),
            Pointer::Button(name, down) => {
                if !self.dev.paused {
                    self.input.mouse_button(name, down, native_now());
                }
            }
            Pointer::Touch { id, phase, at } => {
                if let (false, Some((x, y))) = (phase == "start" && self.dev.paused, self.to_canvas(at)) {
                    self.input.touch(id, phase, x, y, native_now());
                }
            }
            Pointer::TouchGone(id) => self.input.touch_gone(id, native_now()),
        }
    }

    /// Whether to draw a frame now: after anything that may have changed the
    /// picture, and always while the dev tools, online play or the crash
    /// screen show things that change on their own (#471, #492). A hosted
    /// game's new picture marks the frame dirty in `about_to_wait`.
    pub(crate) fn wants_frame(&self) -> bool {
        self.dirty
            || self.dev.overlay
            || self.dev.paused
            || self.net.is_some()
            || (self.crashed.is_some() && self.crash_frames > 0)
    }

    /// When the loop should look again: the next tick of a game that ticks,
    /// a pending `update-again` or `wake-in`, else after IDLE_POLL.
    pub(crate) fn next_wake(&self) -> Instant {
        let now = Instant::now();
        // The accumulator's next tick: offline, online and in a replay
        // (which plays a turn-based recording at 4 inputs a second).
        let per = match self.game.config.tick_rate {
            0 if self.replay.is_some() => 0.25,
            0 => 0.0,
            r => 1.0 / r as f64,
        };
        if self.dev.paused {
            return now + IDLE_POLL;
        }
        if per > 0.0 {
            return now + self.clock.wait(per, native_now()).min(IDLE_POLL);
        }
        now + self.clock.wait_turn(native_now())
    }
}

impl ApplicationHandler for App {
    fn can_create_surfaces(&mut self, el: &dyn ActiveEventLoop) {
        if self.crashed.is_some() || self.fatal.is_some() {
            return;
        }
        let open = if self.win.is_some() { Self::move_window } else { Self::open_window };
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| open(self, el))) {
            Ok(Ok(())) => {}
            Ok(Err(e)) => {
                self.fatal = Some(e);
                el.exit();
            }
            Err(p) => self.crash(el, p),
        }
    }

    fn window_event(&mut self, el: &dyn ActiveEventLoop, id: WindowId, event: WindowEvent) {
        if self.crashed.is_some() {
            if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.crashed_event(el, event))).is_err() {
                el.exit();
            }
            return;
        }
        // A bundled game stopped by an error: Esc quits, as the screen says.
        if let (true, Some(_), WindowEvent::KeyboardInput { event: k, .. }) = (self.bundled, &self.player_error, &event)
            && k.physical_key == PhysicalKey::Code(KeyCode::Escape) && k.state == ElementState::Pressed {
            return el.exit();
        }
        let extra = self.desk.id_of(id).map(str::to_string);
        // An extra window that has just closed still sends its last events
        // (`Destroyed`, focus): taken as the main window's, they'd end the game.
        if extra.is_none() && self.win.as_ref().is_some_and(|w| w.window.id() != id) {
            return;
        }
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match extra {
            Some(x) => self.on_extra_event(el, &x, event),
            None => self.on_window_event(el, event),
        }));
        if let Err(p) = r {
            self.crash(el, p);
        }
    }

    fn device_event(&mut self, _el: &dyn ActiveEventLoop, _id: Option<winit::event::DeviceId>, event: winit::event::DeviceEvent) {
        // A locked pointer's motion (raw, so it goes on at the window's edge),
        // in canvas pixels.
        if let winit::event::DeviceEvent::PointerMotion { delta } = event
            && self.input.locked
            && !self.dev.paused
            && let Some(w) = &self.win {
            let logical = self.logical();
            let size = (w.surface_config.width, w.surface_config.height);
            let [_, _, vw, vh] = gay_render::gpu::viewport(size, logical, self.game.config.scale);
            if vw > 0.0 && vh > 0.0 {
                self.input.move_locked(delta.0 as f32 * logical.0 as f32 / vw, delta.1 as f32 * logical.1 as f32 / vh);
            }
        }
    }

    fn about_to_wait(&mut self, el: &dyn ActiveEventLoop) {
        if self.closing {
            return el.exit();
        }
        // An image cursor the last update asked for (it needs the event loop).
        if let Some(w) = &self.win {
            self.cursors.flush(el, &*w.window);
        }
        // Step the game here, not when a frame draws, so a frame is drawn
        // only when the picture may have changed (#471, #492). After its
        // first few frames, the crash screen is drawn when the window asks
        // (resize, expose).
        if self.crashed.is_none() && self.win.is_some() {
            if let Err(p) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.step())) {
                return self.crash(el, p);
            }
            if self.closing {
                return el.exit();
            }
        }
        if self.desk.has_queued()
            && let Some(w) = &mut self.win
        {
            self.desk.flush(el, &*w.window, &self.instance, &w.adapter, &mut w.gpu);
            self.dirty = true;
        }
        // A hosted game's picture comes from its own process, whenever it
        // is ready: draw when one came, and look again soon while one is
        // awaited, so it shows without waiting out the idle poll. A host
        // whose games sent nothing new draws nothing (the editor, untouched,
        // drew as fast as the window let it).
        let mut wake = self.next_wake();
        if self.hosts.used {
            self.dirty |= self.hosts.take_fresh();
            if self.hosts.any_busy() {
                wake = wake.min(Instant::now() + HOSTED_POLL);
            }
        }
        if self.agent_wants_update() {
            wake = wake.min(Instant::now() + HOSTED_POLL);
        }
        if let Some(w) = &self.win
            && self.wants_frame() {
            w.window.request_redraw();
        }
        el.set_control_flow(ControlFlow::WaitUntil(wake));
    }
}

//--------------------------------------------------------------- recording

#[cfg(test)]
mod tests {
    use super::event_redraws;

    #[test]
    fn a_repeated_key_draws_no_extra_frame_in_a_game_that_ticks() {
        // A first press, a release, a click or a resize: a frame.
        assert!(event_redraws(false, false, true));
        assert!(event_redraws(false, false, false));
        // The OS repeating a held key: no frame beside the ticks' own.
        assert!(!event_redraws(false, true, true));
        // Without ticks (the editor) each repeat is an update and a frame.
        assert!(event_redraws(false, true, false));
        // The pointer moving never asks by itself.
        assert!(!event_redraws(true, false, true));
        assert!(!event_redraws(true, false, false));
    }
}
