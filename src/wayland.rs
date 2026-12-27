use std::time::{Duration, Instant};

use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState, Region},
    delegate_compositor, delegate_layer, delegate_output, delegate_pointer, delegate_registry,
    delegate_seat, delegate_shm,
    output::{OutputHandler, OutputState},
    reexports::calloop::{
        timer::{TimeoutAction, Timer},
        EventLoop,
    },
    reexports::calloop_wayland_source::WaylandSource,
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::{
        pointer::{PointerEvent, PointerEventKind, PointerHandler},
        Capability, SeatHandler, SeatState,
    },
    shell::{
        wlr_layer::{
            Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface,
            LayerSurfaceConfigure,
        },
        WaylandSurface,
    },
    shm::{
        slot::{Buffer, SlotPool},
        Shm, ShmHandler,
    },
};
use wayland_client::{
    globals::registry_queue_init,
    protocol::{wl_output, wl_pointer, wl_seat, wl_shm, wl_surface},
    Connection, QueueHandle,
};

use crate::mascot::{Mascot, Rect, Rng};
use crate::pack::{CoatPack, PackCatalog};
use crate::render::{blit_sprite, clear_rect};

const BTN_LEFT: u32 = 0x110;
const BTN_RIGHT: u32 = 0x111;
const BTN_MIDDLE: u32 = 0x112;

struct App {
    registry_state: RegistryState,
    compositor_state: CompositorState,
    seat_state: SeatState,
    output_state: OutputState,
    shm: Shm,
    layer: LayerSurface,
    pointer: Option<wl_pointer::WlPointer>,

    pool: Option<SlotPool>,
    buffers: [Option<Buffer>; 2],
    buffer_rects: [Vec<Rect>; 2],
    buffer_full_clear: [bool; 2],
    next_buf: usize,

    width: u32,
    height: u32,
    configured: bool,
    exit: bool,

    catalog: PackCatalog,
    coat_index: usize,
    coat: CoatPack,
    scale: f32,
    count: usize,
    idle_frame_ms: u64,

    mascots: Vec<Mascot>,
    press_owner: Option<usize>,
    last_input_state: Option<(bool, Vec<Rect>)>,
    last_tick: Instant,
    last_motion: Instant,
    force_full_redraw: bool,
}

impl App {
    fn spawn_mascots(&mut self) {
        let w = self.coat.max_w as f32;
        let h = self.coat.max_h as f32;
        let bw = self.width as f32;
        let bh = self.height as f32;
        self.mascots.clear();
        for i in 0..self.count {
            let mut rng = Rng::from_clock(i as u64 + 1);
            let max_x = (bw - w).max(0.0);
            let start_x = if self.count == 1 {
                (bw * 0.72).clamp(0.0, max_x)
            } else {
                rng.range(0.0, max_x)
            };
            let start_y = (bh * rng.range(0.05, 0.25)).min((bh - h).max(0.0));
            let mut m = Mascot::new(start_x, start_y, w, h, rng);
            m.clamp(bw, bh);
            self.mascots.push(m);
        }
    }

    fn cycle_coat(&mut self) {
        if self.catalog.len() <= 1 {
            for m in &mut self.mascots {
                m.trigger_spin();
            }
            return;
        }
        let next = (self.coat_index + 1) % self.catalog.len();
        match self.catalog.load_coat(next, self.scale) {
            Ok(pack) => {
                self.coat_index = next;
                self.coat = pack;
                for m in &mut self.mascots {
                    m.w = self.coat.max_w as f32;
                    m.h = self.coat.max_h as f32;
                    m.clamp(self.width as f32, self.height as f32);
                }
                self.force_full_redraw = true;
            }
            Err(err) => {
                eprintln!("wl-pet: failed to switch coat: {err}");
            }
        }
    }

    fn active_input_rects(&self) -> Vec<Rect> {
        let bw = self.width as i32;
        let bh = self.height as i32;
        self.mascots
            .iter()
            .filter_map(|m| m.rect().clamp_to(bw, bh))
            .collect()
    }

    fn sync_input_region(&mut self) {
        let expanded = self.press_owner.is_some() || self.mascots.iter().any(Mascot::is_dragging);
        let rects = if expanded {
            Vec::new()
        } else {
            self.active_input_rects()
        };

        let same = self
            .last_input_state
            .as_ref()
            .is_some_and(|(prev_exp, prev_rects)| *prev_exp == expanded && *prev_rects == rects);
        if same {
            return;
        }

        if expanded {
            // Capture the full layer surface while dragging so fast pointer motion
            // and release events are never missed.
            self.layer.wl_surface().set_input_region(None);
        } else if let Ok(region) = Region::new(&self.compositor_state) {
            for r in &rects {
                region.add(r.x, r.y, r.w, r.h);
            }
            self.layer
                .wl_surface()
                .set_input_region(Some(region.wl_region()));
        }

        self.last_input_state = Some((expanded, rects));
    }

    fn ensure_pool_and_buffers(&mut self) -> Result<(), String> {
        let stride = (self.width as usize)
            .checked_mul(4)
            .ok_or_else(|| "canvas stride overflow".to_string())?;
        let frame_bytes = stride
            .checked_mul(self.height as usize)
            .ok_or_else(|| "canvas byte size overflow".to_string())?;
        let pool_bytes = frame_bytes
            .checked_mul(2)
            .ok_or_else(|| "shm pool size overflow".to_string())?;

        let pool = match self.pool.take() {
            Some(mut p) => {
                if p.len() < pool_bytes {
                    p.resize(pool_bytes)
                        .map_err(|e| format!("failed to resize shm pool: {e}"))?;
                }
                p
            }
            None => SlotPool::new(pool_bytes, &self.shm)
                .map_err(|e| format!("failed to create shm pool: {e}"))?,
        };
        self.pool = Some(pool);
        Ok(())
    }

    fn tick(&mut self, _qh: &QueueHandle<Self>) {
        if !self.configured || self.width == 0 || self.height == 0 {
            return;
        }

        let now = Instant::now();
        let dt = now.duration_since(self.last_tick).as_secs_f32();
        self.last_tick = now;

        let bw = self.width as f32;
        let bh = self.height as f32;
        for m in &mut self.mascots {
            m.step(dt, bw, bh);
        }

        self.draw();
    }

    fn draw(&mut self) {
        if !self.configured || self.width == 0 || self.height == 0 {
            return;
        }
        if self.ensure_pool_and_buffers().is_err() {
            return;
        }

        let w = self.width;
        let h = self.height;
        let stride = (w * 4) as i32;

        if self.force_full_redraw {
            self.buffer_full_clear = [true, true];
            self.force_full_redraw = false;
        }

        let pool = match self.pool.as_mut() {
            Some(p) => p,
            None => return,
        };

        // Pick a writable buffer slot (double-buffered).
        let mut slot = self.next_buf;
        let mut canvas_opt = None;
        for attempt in 0..2 {
            let idx = (self.next_buf + attempt) % 2;
            if let Some(buf) = self.buffers[idx].as_mut() {
                if pool.canvas(buf).is_some() {
                    slot = idx;
                    canvas_opt = Some(idx);
                    break;
                }
            } else {
                slot = idx;
                canvas_opt = Some(idx);
                break;
            }
        }

        let chosen = match canvas_opt {
            Some(idx) => idx,
            None => {
                // Both buffers are still held by the compositor; replace current slot.
                self.buffers[slot] = None;
                self.buffer_full_clear[slot] = true;
                slot
            }
        };

        let is_new_buffer = self.buffers[chosen].is_none();
        if is_new_buffer {
            match pool.create_buffer(w as i32, h as i32, stride, wl_shm::Format::Argb8888) {
                Ok((buf, _)) => {
                    self.buffers[chosen] = Some(buf);
                    self.buffer_full_clear[chosen] = true;
                    self.buffer_rects[chosen].clear();
                }
                Err(err) => {
                    eprintln!("wl-pet: failed to create shm buffer: {err}");
                    return;
                }
            }
        }

        let buf = self.buffers[chosen].as_ref().unwrap();
        let canvas = match pool.canvas(buf) {
            Some(c) => c,
            None => return,
        };

        let mut damage: Vec<Rect> = Vec::new();
        let full_clear = self.buffer_full_clear[chosen];
        if full_clear {
            canvas.fill(0);
            self.buffer_full_clear[chosen] = false;
            self.buffer_rects[chosen].clear();
        } else {
            for r in self.buffer_rects[chosen].drain(..) {
                clear_rect(canvas, w, h, r);
                damage.push(r);
            }
        }

        let mut drawn_rects = Vec::with_capacity(self.mascots.len());
        let cw = w as i32;
        let ch = h as i32;
        for m in &self.mascots {
            let sprite = self.coat.frame(m.anim(), m.frame_index());
            let dx = m.x.round() as i32;
            let dy = m.y.round() as i32;
            blit_sprite(canvas, w, h, sprite, dx, dy, m.flip_x());
            if let Some(r) = (Rect {
                x: dx,
                y: dy,
                w: sprite.width as i32,
                h: sprite.height as i32,
            })
            .clamp_to(cw, ch)
            {
                drawn_rects.push(r);
                damage.push(r);
            }
        }
        self.buffer_rects[chosen] = drawn_rects;

        let wl_surf = self.layer.wl_surface();
        if full_clear {
            wl_surf.damage_buffer(0, 0, cw, ch);
        } else {
            for r in &damage {
                if let Some(c) = r.clamp_to(cw, ch) {
                    wl_surf.damage_buffer(c.x, c.y, c.w, c.h);
                }
            }
        }

        if let Err(err) = buf.attach_to(wl_surf) {
            eprintln!("wl-pet: failed to attach shm buffer: {err}");
            return;
        }

        self.sync_input_region();
        self.layer.commit();
        self.next_buf = (chosen + 1) % 2;
    }

    fn next_frame_delay(&self) -> Duration {
        let fast = self.press_owner.is_some() || self.mascots.iter().any(Mascot::is_fast);
        if fast {
            Duration::from_millis(16)
        } else {
            Duration::from_millis(self.idle_frame_ms)
        }
    }

    fn cancel_active_drag(&mut self) {
        if let Some(idx) = self.press_owner.take() {
            if let Some(m) = self.mascots.get_mut(idx) {
                m.on_cancel_drag();
            }
        }
        for m in &mut self.mascots {
            m.on_cancel_drag();
        }
        self.sync_input_region();
        self.layer.commit();
    }
}

pub fn run(
    catalog: PackCatalog,
    coat_index: usize,
    scale: f32,
    count: usize,
    fps: u32,
) -> Result<(), String> {
    let coat = catalog.load_coat(coat_index, scale)?;

    let conn = Connection::connect_to_env()
        .map_err(|e| format!("failed to connect to Wayland display: {e}"))?;
    let (globals, event_queue) = registry_queue_init(&conn)
        .map_err(|e| format!("failed to initialize Wayland registry: {e}"))?;
    let qh = event_queue.handle();

    let mut event_loop: EventLoop<App> =
        EventLoop::try_new().map_err(|e| format!("failed to create event loop: {e}"))?;
    let loop_handle = event_loop.handle();
    WaylandSource::new(conn.clone(), event_queue)
        .insert(loop_handle.clone())
        .map_err(|e| format!("failed to attach Wayland source: {e}"))?;

    let compositor_state = CompositorState::bind(&globals, &qh)
        .map_err(|_| "compositor does not expose wl_compositor".to_string())?;
    let layer_shell = LayerShell::bind(&globals, &qh)
        .map_err(|_| "compositor does not support wlr-layer-shell".to_string())?;
    let shm = Shm::bind(&globals, &qh)
        .map_err(|_| "compositor does not expose wl_shm".to_string())?;

    let surface = compositor_state.create_surface(&qh);
    let layer =
        layer_shell.create_layer_surface(&qh, surface, Layer::Top, Some("wl-pet"), None);

    // Single full-output transparent Top-layer canvas (no wl_subsurface).
    // Lives in front of workspace windows and automatically behind Overlay & fullscreen apps.
    layer.set_anchor(Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT);
    layer.set_size(0, 0);
    layer.set_exclusive_zone(0);
    layer.set_keyboard_interactivity(KeyboardInteractivity::None);

    // Start click-through until configure finishes and mascots are placed.
    if let Ok(empty) = Region::new(&compositor_state) {
        layer.wl_surface().set_input_region(Some(empty.wl_region()));
    }
    layer.commit();

    let idle_frame_ms = (1000 / fps.clamp(10, 120)).max(8) as u64;
    let now = Instant::now();
    let mut app = App {
        registry_state: RegistryState::new(&globals),
        compositor_state,
        seat_state: SeatState::new(&globals, &qh),
        output_state: OutputState::new(&globals, &qh),
        shm,
        layer,
        pointer: None,
        pool: None,
        buffers: [None, None],
        buffer_rects: [Vec::new(), Vec::new()],
        buffer_full_clear: [true, true],
        next_buf: 0,
        width: 0,
        height: 0,
        configured: false,
        exit: false,
        catalog,
        coat_index,
        coat,
        scale,
        count,
        idle_frame_ms,
        mascots: Vec::new(),
        press_owner: None,
        last_input_state: None,
        last_tick: now,
        last_motion: now,
        force_full_redraw: true,
    };

    let timer = Timer::from_duration(Duration::from_millis(idle_frame_ms));
    loop_handle
        .insert_source(timer, move |_, _, state: &mut App| {
            state.tick(&qh);
            TimeoutAction::ToDuration(state.next_frame_delay())
        })
        .map_err(|e| format!("failed to install animation timer: {e}"))?;

    while !app.exit {
        if let Err(err) = event_loop.dispatch(None, &mut app) {
            return Err(format!("event loop error: {err}"));
        }
    }

    Ok(())
}

impl CompositorHandler for App {
    fn scale_factor_changed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _new_factor: i32,
    ) {
    }

    fn transform_changed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _new_transform: wl_output::Transform,
    ) {
    }

    fn frame(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _time: u32,
    ) {
    }

    fn surface_enter(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _output: &wl_output::WlOutput,
    ) {
    }

    fn surface_leave(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _output: &wl_output::WlOutput,
    ) {
    }
}

impl OutputHandler for App {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }

    fn new_output(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _output: wl_output::WlOutput,
    ) {
    }

    fn update_output(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _output: wl_output::WlOutput,
    ) {
    }

    fn output_destroyed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _output: wl_output::WlOutput,
    ) {
    }
}

impl ShmHandler for App {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl SeatHandler for App {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seat_state
    }

    fn new_seat(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, _seat: wl_seat::WlSeat) {}

    fn new_capability(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        seat: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Pointer && self.pointer.is_none() {
            if let Ok(pointer) = self.seat_state.get_pointer(qh, &seat) {
                self.pointer = Some(pointer);
            }
        }
    }

    fn remove_capability(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _seat: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Pointer {
            if let Some(pointer) = self.pointer.take() {
                pointer.release();
            }
            self.cancel_active_drag();
        }
    }

    fn remove_seat(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, _seat: wl_seat::WlSeat) {}
}

impl PointerHandler for App {
    fn pointer_frame(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _pointer: &wl_pointer::WlPointer,
        events: &[PointerEvent],
    ) {
        let mut need_draw = false;
        let bw = self.width as f32;
        let bh = self.height as f32;

        for event in events {
            if &event.surface != self.layer.wl_surface() {
                continue;
            }
            let px = event.position.0 as f32;
            let py = event.position.1 as f32;

            match event.kind {
                PointerEventKind::Enter { .. } => {}
                PointerEventKind::Leave { .. } => {
                    // Safety latch: never leave input region stuck fullscreen on focus loss.
                    if self.press_owner.is_some() || self.mascots.iter().any(Mascot::is_dragging) {
                        self.cancel_active_drag();
                        need_draw = true;
                    }
                }
                PointerEventKind::Motion { .. } => {
                    let now = Instant::now();
                    let dt = now.duration_since(self.last_motion).as_secs_f32();
                    self.last_motion = now;
                    if let Some(idx) = self.press_owner {
                        if let Some(m) = self.mascots.get_mut(idx) {
                            if m.on_motion(px, py, dt, bw, bh) {
                                need_draw = true;
                            }
                        }
                    }
                }
                PointerEventKind::Press { button, .. } => match button {
                    BTN_LEFT => {
                        if let Some(idx) = (0..self.mascots.len())
                            .rev()
                            .find(|&i| self.mascots[i].hit_test(px, py))
                        {
                            self.press_owner = Some(idx);
                            self.last_motion = Instant::now();
                            self.mascots[idx].on_press_left(px, py);
                            // Expand input region right away so fast flicks don't escape.
                            self.sync_input_region();
                            self.layer.commit();
                        }
                    }
                    BTN_RIGHT => {
                        if self.mascots.iter().any(|m| m.hit_test(px, py)) {
                            self.cycle_coat();
                            need_draw = true;
                        }
                    }
                    BTN_MIDDLE => {
                        if let Some(idx) = (0..self.mascots.len())
                            .rev()
                            .find(|&i| self.mascots[i].hit_test(px, py))
                        {
                            self.mascots[idx].on_middle_click();
                            need_draw = true;
                        }
                    }
                    _ => {}
                },
                PointerEventKind::Release { button, .. } => {
                    if button == BTN_LEFT {
                        if let Some(idx) = self.press_owner.take() {
                            if let Some(m) = self.mascots.get_mut(idx) {
                                m.on_release_left(bw, bh);
                            }
                        }
                        self.sync_input_region();
                        need_draw = true;
                    }
                }
                PointerEventKind::Axis { .. } => {}
            }
        }

        if need_draw {
            self.draw();
        }
    }
}

impl LayerShellHandler for App {
    fn closed(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, _layer: &LayerSurface) {
        self.exit = true;
    }

    fn configure(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _layer: &LayerSurface,
        configure: LayerSurfaceConfigure,
        _serial: u32,
    ) {
        let new_w = configure.new_size.0;
        let new_h = configure.new_size.1;
        if new_w == 0 || new_h == 0 {
            return;
        }

        let size_changed = new_w != self.width || new_h != self.height;
        self.width = new_w;
        self.height = new_h;

        if size_changed {
            self.buffers = [None, None];
            self.buffer_rects = [Vec::new(), Vec::new()];
            self.buffer_full_clear = [true, true];
            self.force_full_redraw = true;
            self.last_input_state = None;
        }

        if !self.configured {
            self.configured = true;
            self.spawn_mascots();
        } else {
            let bw = self.width as f32;
            let bh = self.height as f32;
            for m in &mut self.mascots {
                m.clamp(bw, bh);
            }
        }

        self.draw();
    }
}

impl ProvidesRegistryState for App {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry_state
    }
    registry_handlers![OutputState, SeatState];
}

delegate_compositor!(App);
delegate_output!(App);
delegate_shm!(App);
delegate_seat!(App);
delegate_pointer!(App);
delegate_layer!(App);
delegate_registry!(App);
