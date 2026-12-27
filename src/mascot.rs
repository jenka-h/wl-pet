use std::time::{SystemTime, UNIX_EPOCH};

use crate::pack::AnimKind;

const GRAVITY: f32 = 1600.0;
const AIR_DRAG: f32 = 0.992;
const WALL_BOUNCE: f32 = 0.5;
const DRAG_THRESHOLD_PX: f32 = 6.0;
const MAX_THROW_VX: f32 = 1400.0;
const MAX_THROW_VY_UP: f32 = -1400.0;
const MAX_THROW_VY_DOWN: f32 = 1000.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub fn clamp_to(self, bounds_w: i32, bounds_h: i32) -> Option<Rect> {
        let x0 = self.x.max(0);
        let y0 = self.y.max(0);
        let x1 = (self.x + self.w).min(bounds_w);
        let y1 = (self.y + self.h).min(bounds_h);
        if x1 > x0 && y1 > y0 {
            Some(Rect {
                x: x0,
                y: y0,
                w: x1 - x0,
                h: y1 - y0,
            })
        } else {
            None
        }
    }
}

#[derive(Debug, Clone)]
pub struct Rng {
    state: u64,
}

impl Rng {
    pub fn from_clock(salt: u64) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0x9e37_79b9_7f4a_7c15, |d| d.as_nanos() as u64);
        let mut seed = nanos ^ salt.wrapping_mul(0xbf58_476d_1ce4_e5b9);
        if seed == 0 {
            seed = 0xdead_beef_cafe_babe;
        }
        Self { state: seed }
    }

    #[cfg(test)]
    pub fn seeded(seed: u64) -> Self {
        Self {
            state: if seed == 0 { 1 } else { seed },
        }
    }

    pub fn next_u64(&mut self) -> u64 {
        let mut x = self.state;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.state = x;
        x
    }

    pub fn next_f32(&mut self) -> f32 {
        ((self.next_u64() >> 40) as f32) / ((1u64 << 24) as f32)
    }

    pub fn range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.next_f32()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MascotState {
    Stand,
    Walk,
    Run,
    Dash,
    Sit,
    Pet,
    Spin,
    Sprawl,
    ClimbWall { left: bool },
    GrabWall { left: bool },
    ClimbCeiling,
    GrabCeiling,
    Fall,
    Bounce,
    Dragged,
}

impl MascotState {
    pub fn anim(self) -> AnimKind {
        match self {
            MascotState::Stand => AnimKind::Stand,
            MascotState::Walk => AnimKind::Walk,
            MascotState::Run => AnimKind::Run,
            MascotState::Dash => AnimKind::Dash,
            MascotState::Sit => AnimKind::Sit,
            MascotState::Pet => AnimKind::Pet,
            MascotState::Spin => AnimKind::Spin,
            MascotState::Sprawl => AnimKind::Sprawl,
            MascotState::ClimbWall { .. } => AnimKind::ClimbWall,
            MascotState::GrabWall { .. } => AnimKind::GrabWall,
            MascotState::ClimbCeiling => AnimKind::ClimbCeiling,
            MascotState::GrabCeiling => AnimKind::GrabCeiling,
            MascotState::Fall => AnimKind::Fall,
            MascotState::Bounce => AnimKind::Bounce,
            MascotState::Dragged => AnimKind::Dragged,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Mascot {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub vx: f32,
    pub vy: f32,
    pub facing_right: bool,
    pub state: MascotState,
    state_timer: f32,
    anim_timer: f32,
    frame_idx: usize,
    // Pointer drag tracking
    press_active: bool,
    press_start_x: f32,
    press_start_y: f32,
    grab_ox: f32,
    grab_oy: f32,
    last_pointer_x: f32,
    last_pointer_y: f32,
    drag_frame: usize,
    rng: Rng,
}

impl Mascot {
    pub fn new(x: f32, y: f32, w: f32, h: f32, rng: Rng) -> Self {
        Self {
            x,
            y,
            w,
            h,
            vx: 0.0,
            vy: 0.0,
            facing_right: false,
            state: MascotState::Fall,
            state_timer: 10.0,
            anim_timer: 0.0,
            frame_idx: 0,
            press_active: false,
            press_start_x: 0.0,
            press_start_y: 0.0,
            grab_ox: w * 0.5,
            grab_oy: h * 0.35,
            last_pointer_x: x,
            last_pointer_y: y,
            drag_frame: 3,
            rng,
        }
    }

    pub fn rect(&self) -> Rect {
        Rect {
            x: self.x.round() as i32,
            y: self.y.round() as i32,
            w: self.w.ceil() as i32,
            h: self.h.ceil() as i32,
        }
    }

    pub fn is_dragging(&self) -> bool {
        self.state == MascotState::Dragged
    }

    pub fn is_fast(&self) -> bool {
        matches!(
            self.state,
            MascotState::Dragged | MascotState::Fall | MascotState::Dash | MascotState::Run
        )
    }

    pub fn anim(&self) -> AnimKind {
        self.state.anim()
    }

    pub fn frame_index(&self) -> usize {
        if self.state == MascotState::Dragged {
            self.drag_frame
        } else {
            self.frame_idx
        }
    }

    /// Shimeji-EE sprites face left by default, so flip horizontally when
    /// facing right. For wall climbing, left wall keeps default orientation
    /// and right wall flips so paws face the wall.
    pub fn flip_x(&self) -> bool {
        match self.state {
            MascotState::ClimbWall { left } | MascotState::GrabWall { left } => !left,
            MascotState::Dragged => false,
            _ => self.facing_right,
        }
    }

    pub fn hit_test(&self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.x + self.w && py >= self.y && py <= self.y + self.h
    }

    pub fn clamp(&mut self, bounds_w: f32, bounds_h: f32) {
        let max_x = (bounds_w - self.w).max(0.0);
        let max_y = (bounds_h - self.h).max(0.0);
        self.x = self.x.clamp(0.0, max_x);
        self.y = self.y.clamp(0.0, max_y);
    }

    pub fn on_press_left(&mut self, px: f32, py: f32) {
        self.press_active = true;
        self.press_start_x = px;
        self.press_start_y = py;
        self.last_pointer_x = px;
        self.last_pointer_y = py;
        self.grab_ox = (px - self.x).clamp(0.0, self.w);
        self.grab_oy = (py - self.y).clamp(0.0, self.h);
        self.vx = 0.0;
        self.vy = 0.0;
    }

    /// Returns `true` if the mascot is actively being dragged.
    pub fn on_motion(&mut self, px: f32, py: f32, dt: f32, bounds_w: f32, bounds_h: f32) -> bool {
        if !self.press_active {
            return false;
        }
        let dt = dt.clamp(0.004, 0.1);
        if self.state != MascotState::Dragged {
            let dx = px - self.press_start_x;
            let dy = py - self.press_start_y;
            if dx * dx + dy * dy >= DRAG_THRESHOLD_PX * DRAG_THRESHOLD_PX {
                self.set_state(MascotState::Dragged, 999.0);
            } else {
                self.last_pointer_x = px;
                self.last_pointer_y = py;
                return false;
            }
        }

        let raw_vx = (px - self.last_pointer_x) / dt;
        let raw_vy = (py - self.last_pointer_y) / dt;
        // Exponential smoothing for natural throws.
        self.vx = self.vx * 0.55 + raw_vx * 0.45;
        self.vy = self.vy * 0.55 + raw_vy * 0.45;

        // Map horizontal drag velocity to classic Shimeji dangle swing frames (0..=6).
        self.drag_frame = if self.vx > 650.0 {
            0
        } else if self.vx > 320.0 {
            1
        } else if self.vx > 110.0 {
            2
        } else if self.vx < -650.0 {
            6
        } else if self.vx < -320.0 {
            5
        } else if self.vx < -110.0 {
            4
        } else {
            3
        };

        self.x = px - self.grab_ox;
        self.y = py - self.grab_oy;
        self.clamp(bounds_w, bounds_h);

        self.last_pointer_x = px;
        self.last_pointer_y = py;
        true
    }

    pub fn on_release_left(&mut self, bounds_w: f32, bounds_h: f32) {
        if !self.press_active {
            return;
        }
        self.press_active = false;
        if self.state == MascotState::Dragged {
            self.vx = self.vx.clamp(-MAX_THROW_VX, MAX_THROW_VX);
            self.vy = self.vy.clamp(MAX_THROW_VY_UP, MAX_THROW_VY_DOWN);
            self.set_state(MascotState::Fall, 30.0);
            self.clamp(bounds_w, bounds_h);
        } else if self.y >= (bounds_h - self.h - 2.0).max(0.0) {
            self.set_state(MascotState::Pet, 1.6);
        } else {
            self.set_state(MascotState::Spin, 0.9);
        }
    }

    pub fn on_cancel_drag(&mut self) {
        self.press_active = false;
        if self.state == MascotState::Dragged {
            self.vx = 0.0;
            self.vy = 0.0;
            self.set_state(MascotState::Fall, 30.0);
        }
    }

    pub fn on_middle_click(&mut self) {
        if self.state == MascotState::Sit || self.state == MascotState::Sprawl {
            self.set_state(MascotState::Stand, 2.0);
        } else if self.state != MascotState::Dragged && self.state != MascotState::Fall {
            self.vx = 0.0;
            self.vy = 0.0;
            self.set_state(MascotState::Sit, 8.0);
        }
    }

    pub fn trigger_spin(&mut self) {
        if self.state != MascotState::Dragged && self.state != MascotState::Fall {
            self.vx = 0.0;
            self.vy = 0.0;
            self.set_state(MascotState::Spin, 1.2);
        }
    }

    pub fn step(&mut self, dt: f32, bounds_w: f32, bounds_h: f32) {
        let dt = dt.clamp(0.0, 0.08);
        let max_x = (bounds_w - self.w).max(0.0);
        let max_y = (bounds_h - self.h).max(0.0);

        if self.state == MascotState::Dragged {
            // Mildly relax velocity while held still so releasing from a pause drops softly.
            self.vx *= 0.85;
            self.vy *= 0.85;
            self.clamp(bounds_w, bounds_h);
            return;
        }

        // Advance animation clock.
        let frame_dur = match self.state {
            MascotState::Dash => 0.09,
            MascotState::Run | MascotState::Spin | MascotState::Pet => 0.11,
            MascotState::Walk | MascotState::ClimbWall { .. } | MascotState::ClimbCeiling => 0.18,
            MascotState::Bounce => 0.12,
            MascotState::Stand | MascotState::Sit | MascotState::Sprawl => 0.45,
            MascotState::GrabWall { .. } | MascotState::GrabCeiling => 0.55,
            MascotState::Fall | MascotState::Dragged => 0.2,
        };
        self.anim_timer += dt;
        if self.anim_timer >= frame_dur {
            self.anim_timer -= frame_dur;
            self.frame_idx = self.frame_idx.wrapping_add(1);
        }

        self.state_timer -= dt;

        match self.state {
            MascotState::Fall => {
                self.vy += GRAVITY * dt;
                self.vx *= AIR_DRAG;
                self.x += self.vx * dt;
                self.y += self.vy * dt;

                if self.x <= 0.0 {
                    self.x = 0.0;
                    self.vx = -self.vx * WALL_BOUNCE;
                    if self.vx.abs() > 260.0 && self.y < max_y - 40.0 && self.rng.next_f32() < 0.3 {
                        self.vx = 0.0;
                        self.vy = 0.0;
                        let dur = self.rng.range(1.2, 2.5);
                        self.set_state(MascotState::GrabWall { left: true }, dur);
                    }
                } else if self.x >= max_x {
                    self.x = max_x;
                    self.vx = -self.vx * WALL_BOUNCE;
                    if self.vx.abs() > 260.0 && self.y < max_y - 40.0 && self.rng.next_f32() < 0.3 {
                        self.vx = 0.0;
                        self.vy = 0.0;
                        let dur = self.rng.range(1.2, 2.5);
                        self.set_state(MascotState::GrabWall { left: false }, dur);
                    }
                }

                if self.y <= 0.0 {
                    self.y = 0.0;
                    if self.vy < -220.0 && self.rng.next_f32() < 0.35 {
                        self.vx = 0.0;
                        self.vy = 0.0;
                        let dur = self.rng.range(1.5, 3.0);
                        self.set_state(MascotState::GrabCeiling, dur);
                    } else {
                        self.vy = -self.vy * 0.35;
                    }
                } else if self.y >= max_y {
                    self.y = max_y;
                    self.vx = 0.0;
                    self.vy = 0.0;
                    self.set_state(MascotState::Bounce, 0.24);
                }
            }
            MascotState::Bounce => {
                self.y = max_y;
                if self.state_timer <= 0.0 {
                    self.pick_floor_state(max_x);
                }
            }
            MascotState::Walk | MascotState::Run | MascotState::Dash => {
                self.y = max_y;
                let dir = if self.facing_right { 1.0 } else { -1.0 };
                let speed = match self.state {
                    MascotState::Walk => 65.0,
                    MascotState::Run => 165.0,
                    MascotState::Dash => 255.0,
                    _ => 0.0,
                };
                self.x += dir * speed * dt;

                if self.x <= 0.0 {
                    self.x = 0.0;
                    if self.rng.next_f32() < 0.45 && max_y > 100.0 {
                        let dur = self.rng.range(3.0, 6.5);
                        self.set_state(MascotState::ClimbWall { left: true }, dur);
                    } else {
                        self.facing_right = true;
                    }
                } else if self.x >= max_x {
                    self.x = max_x;
                    if self.rng.next_f32() < 0.45 && max_y > 100.0 {
                        let dur = self.rng.range(3.0, 6.5);
                        self.set_state(MascotState::ClimbWall { left: false }, dur);
                    } else {
                        self.facing_right = false;
                    }
                } else if self.state_timer <= 0.0 {
                    self.pick_floor_state(max_x);
                }
            }
            MascotState::Stand
            | MascotState::Sit
            | MascotState::Pet
            | MascotState::Spin
            | MascotState::Sprawl => {
                self.y = max_y;
                if self.state_timer <= 0.0 {
                    self.pick_floor_state(max_x);
                }
            }
            MascotState::ClimbWall { left } => {
                self.x = if left { 0.0 } else { max_x };
                self.y -= 62.0 * dt;
                if self.y <= 0.0 {
                    self.y = 0.0;
                    self.facing_right = left;
                    let dur = self.rng.range(3.5, 7.0);
                    self.set_state(MascotState::ClimbCeiling, dur);
                } else if self.state_timer <= 0.0 {
                    if self.rng.next_f32() < 0.55 {
                        let dur = self.rng.range(1.5, 3.0);
                        self.set_state(MascotState::GrabWall { left }, dur);
                    } else {
                        self.set_state(MascotState::Fall, 30.0);
                    }
                }
            }
            MascotState::GrabWall { left } => {
                self.x = if left { 0.0 } else { max_x };
                if self.state_timer <= 0.0 {
                    if self.rng.next_f32() < 0.5 {
                        let dur = self.rng.range(2.5, 5.5);
                        self.set_state(MascotState::ClimbWall { left }, dur);
                    } else {
                        self.vx = if left { 90.0 } else { -90.0 };
                        self.vy = -120.0;
                        self.set_state(MascotState::Fall, 30.0);
                    }
                }
            }
            MascotState::ClimbCeiling => {
                self.y = 0.0;
                let dir = if self.facing_right { 1.0 } else { -1.0 };
                self.x += dir * 50.0 * dt;
                if self.x <= 0.0 {
                    self.x = 0.0;
                    self.facing_right = true;
                    if self.rng.next_f32() < 0.5 {
                        let dur = self.rng.range(1.0, 2.0);
                        self.set_state(MascotState::GrabWall { left: true }, dur);
                    }
                } else if self.x >= max_x {
                    self.x = max_x;
                    self.facing_right = false;
                    if self.rng.next_f32() < 0.5 {
                        let dur = self.rng.range(1.0, 2.0);
                        self.set_state(MascotState::GrabWall { left: false }, dur);
                    }
                } else if self.state_timer <= 0.0 {
                    if self.rng.next_f32() < 0.55 {
                        let dur = self.rng.range(1.5, 3.5);
                        self.set_state(MascotState::GrabCeiling, dur);
                    } else {
                        self.set_state(MascotState::Fall, 30.0);
                    }
                }
            }
            MascotState::GrabCeiling => {
                self.y = 0.0;
                if self.state_timer <= 0.0 {
                    if self.rng.next_f32() < 0.45 {
                        self.facing_right = self.rng.next_f32() < 0.5;
                        let dur = self.rng.range(3.0, 6.0);
                        self.set_state(MascotState::ClimbCeiling, dur);
                    } else {
                        self.set_state(MascotState::Fall, 30.0);
                    }
                }
            }
            MascotState::Dragged => unreachable!(),
        }

        self.clamp(bounds_w, bounds_h);
    }

    fn set_state(&mut self, state: MascotState, duration: f32) {
        self.state = state;
        self.state_timer = duration;
        self.anim_timer = 0.0;
        self.frame_idx = 0;
    }

    fn set_state_rand(&mut self, state: MascotState, lo: f32, hi: f32) {
        let dur = self.rng.range(lo, hi);
        self.set_state(state, dur);
    }

    fn pick_floor_state(&mut self, max_x: f32) {
        let r = self.rng.next_f32();
        if r < 0.34 {
            self.choose_walk_direction(max_x);
            self.set_state_rand(MascotState::Walk, 3.0, 7.0);
        } else if r < 0.48 {
            self.choose_walk_direction(max_x);
            self.set_state_rand(MascotState::Run, 1.8, 3.6);
        } else if r < 0.55 {
            self.choose_walk_direction(max_x);
            self.set_state_rand(MascotState::Dash, 1.0, 2.2);
        } else if r < 0.71 {
            self.set_state_rand(MascotState::Stand, 1.8, 4.0);
        } else if r < 0.87 {
            self.set_state_rand(MascotState::Sit, 3.5, 8.0);
        } else if r < 0.94 {
            self.set_state_rand(MascotState::Sprawl, 3.0, 6.5);
        } else {
            self.set_state_rand(MascotState::Spin, 1.2, 2.0);
        }
    }

    fn choose_walk_direction(&mut self, max_x: f32) {
        if self.x <= 8.0 {
            self.facing_right = true;
        } else if self.x >= (max_x - 8.0).max(0.0) {
            self.facing_right = false;
        } else {
            self.facing_right = self.rng.next_f32() < 0.5;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamps_to_all_four_edges() {
        let mut m = Mascot::new(-50.0, -50.0, 128.0, 128.0, Rng::seeded(42));
        m.clamp(800.0, 600.0);
        assert_eq!((m.x, m.y), (0.0, 0.0));

        m.x = 5000.0;
        m.y = 5000.0;
        m.clamp(800.0, 600.0);
        assert_eq!((m.x, m.y), (672.0, 472.0));
    }

    #[test]
    fn short_click_triggers_pet_on_floor() {
        let mut m = Mascot::new(100.0, 472.0, 128.0, 128.0, Rng::seeded(7));
        m.state = MascotState::Stand;
        m.on_press_left(140.0, 520.0);
        assert!(!m.on_motion(142.0, 521.0, 0.016, 800.0, 600.0));
        m.on_release_left(800.0, 600.0);
        assert_eq!(m.state, MascotState::Pet);
    }

    #[test]
    fn drag_and_release_throws_and_bounces_on_floor() {
        let mut m = Mascot::new(200.0, 200.0, 128.0, 128.0, Rng::seeded(9));
        m.on_press_left(240.0, 240.0);
        assert!(m.on_motion(320.0, 260.0, 0.02, 800.0, 600.0));
        assert_eq!(m.state, MascotState::Dragged);
        m.on_release_left(800.0, 600.0);
        assert_eq!(m.state, MascotState::Fall);
        assert!(m.vx > 0.0);

        // Simulate falling until floor impact.
        for _ in 0..120 {
            m.step(0.016, 800.0, 600.0);
            if m.state == MascotState::Bounce {
                break;
            }
        }
        assert_eq!(m.state, MascotState::Bounce);
        assert_eq!(m.y, 472.0);
    }

    #[test]
    fn cancel_drag_releases_safely() {
        let mut m = Mascot::new(200.0, 200.0, 128.0, 128.0, Rng::seeded(11));
        m.on_press_left(250.0, 250.0);
        assert!(m.on_motion(300.0, 250.0, 0.016, 800.0, 600.0));
        m.on_cancel_drag();
        assert_eq!(m.state, MascotState::Fall);
        assert_eq!(m.vx, 0.0);
        assert_eq!(m.vy, 0.0);
    }
}
