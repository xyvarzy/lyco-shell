#![forbid(unsafe_code)]

pub mod layout;

pub use layout::{
    GridDirection, OVERVIEW_CELL_GAP_DIP, OVERVIEW_FALLBACK_ASPECT, OVERVIEW_INNER_PADDING_DIP,
    OVERVIEW_SEARCH_BAR_HEIGHT_DIP, OVERVIEW_SEARCH_BAR_WIDTH_DIP, OVERVIEW_TITLE_GAP_DIP,
    OVERVIEW_TITLE_HEIGHT_DIP, OVERVIEW_WORKSPACE_CORNER_RADIUS_DIP,
    OVERVIEW_WORKSPACE_MARGIN_BOTTOM_DIP, OVERVIEW_WORKSPACE_MARGIN_TOP_DIP,
    OVERVIEW_WORKSPACE_MARGIN_X_RATIO, OverviewGridConfig, OverviewGridSlot, RectF,
    compute_overview_grid, compute_overview_grid_dimensions, compute_overview_search_bar_rect,
    compute_overview_spread_layout, compute_overview_workspace_rect, hit_test_overview_grid,
    navigate_overview_grid, scale_rect_around_center,
};

/// Maximum allowed time step per frame (1/30 s) to keep numerical integration
/// stable during frame hitches or debugger pauses.
pub const MAX_DT_SECONDS: f32 = 1.0 / 30.0;

/// Internal maximum substep (1/240 s) so high-stiffness springs stay accurate
/// and frame-rate independent across 60Hz, 120Hz, 144Hz, and clamped lag frames.
const MAX_SUBSTEP_SECONDS: f32 = 1.0 / 240.0;

/// Physical parameters of a damped harmonic oscillator:
/// `m * x'' + c * x' + k * (x - target) = 0`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpringConfig {
    pub stiffness: f32,
    pub damping: f32,
    pub mass: f32,
}

impl SpringConfig {
    pub const fn new(stiffness: f32, damping: f32, mass: f32) -> Self {
        Self {
            stiffness,
            damping,
            mass,
        }
    }

    /// Creates a critically damped spring (`zeta = 1.0`, `c = 2 * sqrt(k * m)`)
    /// that reaches its target as fast as possible without oscillation.
    pub fn critically_damped(stiffness: f32, mass: f32) -> Self {
        let safe_k = stiffness.max(0.0);
        let safe_m = mass.max(1e-6);
        let damping = 2.0 * (safe_k * safe_m).sqrt();
        Self {
            stiffness: safe_k,
            damping,
            mass: safe_m,
        }
    }

    /// Tuned preset for the desktop overlay slide-in/slide-out motion:
    /// snappy initial response with smooth, non-bouncy macOS-like deceleration.
    pub fn overlay_slide() -> Self {
        Self::critically_damped(420.0, 1.0)
    }

    /// Tuned preset for per-card Dock Magnification (`emphasis: 0.0..=1.0`):
    /// responsive and nearly critically damped (`zeta ~ 0.98`) so cards lift smoothly
    /// without wild oscillation or DWM thumbnail desync.
    pub const fn dock_emphasis() -> Self {
        Self {
            stiffness: 520.0,
            damping: 44.5,
            mass: 1.0,
        }
    }

    /// Tuned preset for vertical smooth scrolling (`scroll_offset_dip`).
    pub fn smooth_scroll() -> Self {
        Self::critically_damped(460.0, 1.0)
    }
}

impl Default for SpringConfig {
    fn default() -> Self {
        Self::overlay_slide()
    }
}

/// Instantaneous kinematic state of a 1D spring.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpringState {
    pub position: f32,
    pub velocity: f32,
    pub target: f32,
}

impl SpringState {
    pub const fn new(initial_position: f32) -> Self {
        Self {
            position: initial_position,
            velocity: 0.0,
            target: initial_position,
        }
    }

    /// Updates the target while preserving current `position` and `velocity`
    /// so mid-flight interruptions reverse or redirect smoothly without jumps.
    pub fn set_target(&mut self, target: f32) {
        self.target = target;
    }

    /// Advances the spring simulation by `dt` seconds using 4th-order Runge-Kutta (RK4)
    /// with `dt` clamped to [`MAX_DT_SECONDS`] for lag stability.
    pub fn step(&mut self, config: &SpringConfig, dt: f32) {
        if !dt.is_finite() || dt <= 0.0 {
            return;
        }

        let clamped_dt = dt.min(MAX_DT_SECONDS);
        let steps = ((clamped_dt / MAX_SUBSTEP_SECONDS).ceil() as usize).max(1);
        let h = clamped_dt / (steps as f32);

        let k = config.stiffness.max(0.0);
        let c = config.damping.max(0.0);
        let inv_mass = 1.0 / config.mass.max(1e-6);
        let target = self.target;

        let accel = |pos: f32, vel: f32| -> f32 { (-k * (pos - target) - c * vel) * inv_mass };

        for _ in 0..steps {
            let x0 = self.position;
            let v0 = self.velocity;

            let k1_x = v0;
            let k1_v = accel(x0, v0);

            let x1 = x0 + 0.5 * h * k1_x;
            let v1 = v0 + 0.5 * h * k1_v;
            let k2_x = v1;
            let k2_v = accel(x1, v1);

            let x2 = x0 + 0.5 * h * k2_x;
            let v2 = v0 + 0.5 * h * k2_v;
            let k3_x = v2;
            let k3_v = accel(x2, v2);

            let x3 = x0 + h * k3_x;
            let v3 = v0 + h * k3_v;
            let k4_x = v3;
            let k4_v = accel(x3, v3);

            self.position = x0 + (h / 6.0) * (k1_x + 2.0 * k2_x + 2.0 * k3_x + k4_x);
            self.velocity = v0 + (h / 6.0) * (k1_v + 2.0 * k2_v + 2.0 * k3_v + k4_v);
        }
    }

    /// Returns `true` when both position error and velocity magnitude fall within
    /// the given thresholds, indicating the animation can stop rendering.
    pub fn is_settled(&self, pos_eps: f32, vel_eps: f32) -> bool {
        (self.position - self.target).abs() <= pos_eps.abs()
            && self.velocity.abs() <= vel_eps.abs()
    }

    /// Snaps `position` directly to `target` and zeroes `velocity`.
    pub fn snap_to_target(&mut self) {
        self.position = self.target;
        self.velocity = 0.0;
    }
}

impl Default for SpringState {
    fn default() -> Self {
        Self::new(0.0)
    }
}

/// Convenience solver pairing [`SpringConfig`] and [`SpringState`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spring {
    pub config: SpringConfig,
    pub state: SpringState,
}

impl Spring {
    pub const fn new(config: SpringConfig, initial_position: f32) -> Self {
        Self {
            config,
            state: SpringState::new(initial_position),
        }
    }

    pub fn set_target(&mut self, target: f32) {
        self.state.set_target(target);
    }

    pub fn step(&mut self, dt: f32) {
        self.state.step(&self.config, dt);
    }

    pub fn is_settled(&self, pos_eps: f32, vel_eps: f32) -> bool {
        self.state.is_settled(pos_eps, vel_eps)
    }

    pub fn snap_to_target(&mut self) {
        self.state.snap_to_target();
    }

    pub const fn position(&self) -> f32 {
        self.state.position
    }

    pub const fn velocity(&self) -> f32 {
        self.state.velocity
    }

    pub const fn target(&self) -> f32 {
        self.state.target
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DT_60HZ: f32 = 1.0 / 60.0;
    const POS_EPS: f32 = 1e-3;
    const VEL_EPS: f32 = 1e-3;

    #[test]
    fn converges_from_zero_to_one() {
        let mut spring = Spring::new(SpringConfig::overlay_slide(), 0.0);
        spring.set_target(1.0);

        assert!(!spring.is_settled(POS_EPS, VEL_EPS));

        let mut settled_at_frame = None;
        for frame in 1..=180 {
            spring.step(DT_60HZ);
            assert!(spring.position().is_finite());
            assert!(spring.velocity().is_finite());

            if spring.is_settled(POS_EPS, VEL_EPS) {
                settled_at_frame = Some(frame);
                break;
            }
        }

        let frames = settled_at_frame.expect("spring failed to settle 0.0 -> 1.0 within 3 seconds");
        assert!(frames < 120, "spring took too many frames to settle: {frames}");
        assert!((spring.position() - 1.0).abs() <= POS_EPS);
        assert!(spring.velocity().abs() <= VEL_EPS);
    }

    #[test]
    fn converges_from_one_to_zero() {
        let mut spring = Spring::new(SpringConfig::overlay_slide(), 1.0);
        spring.set_target(0.0);

        assert!(!spring.is_settled(POS_EPS, VEL_EPS));

        let mut settled = false;
        for _ in 0..180 {
            spring.step(DT_60HZ);
            if spring.is_settled(POS_EPS, VEL_EPS) {
                settled = true;
                break;
            }
        }

        assert!(settled, "spring failed to settle 1.0 -> 0.0");
        assert!(spring.position().abs() <= POS_EPS);
        assert!(spring.velocity().abs() <= VEL_EPS);
    }

    #[test]
    fn interruptible_mid_animation_preserves_velocity_without_jump() {
        let mut spring = Spring::new(SpringConfig::overlay_slide(), 0.0);
        spring.set_target(1.0);

        // Step a few frames until the panel is moving briskly midway toward 1.0.
        for _ in 0..4 {
            spring.step(DT_60HZ);
        }

        let pos_at_interrupt = spring.position();
        let vel_at_interrupt = spring.velocity();
        assert!(
            pos_at_interrupt > 0.15 && pos_at_interrupt < 0.85,
            "expected mid-flight position, got {pos_at_interrupt}"
        );
        assert!(
            vel_at_interrupt > 1.0,
            "expected positive forward velocity at interrupt, got {vel_at_interrupt}"
        );

        // Reverse target back to 0.0 mid-flight.
        spring.set_target(0.0);

        // Changing target alone must NOT cause any instantaneous jump in position or velocity.
        assert_eq!(spring.position(), pos_at_interrupt);
        assert_eq!(spring.velocity(), vel_at_interrupt);
        assert_eq!(spring.target(), 0.0);

        // On a fine 144Hz frame right after reversal, forward momentum is smoothly braked
        // rather than teleporting backward.
        let fine_dt = 1.0 / 144.0;
        spring.step(fine_dt);
        let pos_after_first_step = spring.position();
        let vel_after_first_step = spring.velocity();

        assert!(
            (pos_after_first_step - pos_at_interrupt).abs() < 0.1,
            "discontinuous jump after target change: {pos_at_interrupt} -> {pos_after_first_step}"
        );
        assert!(
            vel_after_first_step < vel_at_interrupt,
            "spring should decelerate after target reversal"
        );

        // Continue stepping and ensure it reverses smoothly and settles back at 0.0.
        let mut saw_negative_velocity = vel_after_first_step < 0.0;
        let mut settled = false;
        for _ in 0..240 {
            spring.step(DT_60HZ);
            if spring.velocity() < 0.0 {
                saw_negative_velocity = true;
            }
            if spring.is_settled(POS_EPS, VEL_EPS) {
                settled = true;
                break;
            }
        }

        assert!(saw_negative_velocity, "spring never reversed velocity toward 0.0");
        assert!(settled, "interrupted spring failed to settle back at 0.0");
        assert!(spring.position().abs() <= POS_EPS);
    }

    #[test]
    fn remains_stable_under_large_and_degenerate_dt() {
        let stiff_config = SpringConfig::new(900.0, 60.0, 1.0);
        let mut spring = Spring::new(stiff_config, 0.0);
        spring.set_target(1.0);

        // Degenerate dt values must be ignored safely.
        spring.step(0.0);
        assert_eq!(spring.position(), 0.0);
        spring.step(-0.5);
        assert_eq!(spring.position(), 0.0);
        spring.step(f32::NAN);
        assert_eq!(spring.position(), 0.0);

        // Huge lag spikes (0.5s, 2.0s, 10.0s) must clamp to MAX_DT_SECONDS and never diverge.
        spring.step(10.0);
        let expected_single_clamped = {
            let mut ref_spring = Spring::new(stiff_config, 0.0);
            ref_spring.set_target(1.0);
            ref_spring.step(MAX_DT_SECONDS);
            ref_spring
        };
        assert!((spring.position() - expected_single_clamped.position()).abs() < 1e-6);
        assert!((spring.velocity() - expected_single_clamped.velocity()).abs() < 1e-6);

        for _ in 0..60 {
            spring.step(1.5);
            assert!(spring.position().is_finite());
            assert!(spring.velocity().is_finite());
            assert!(
                spring.position() >= -0.05 && spring.position() <= 1.25,
                "spring diverged under large dt: pos={}",
                spring.position()
            );
        }

        assert!(
            spring.is_settled(POS_EPS, VEL_EPS),
            "spring did not settle under repeated clamped large-dt steps: pos={}, vel={}",
            spring.position(),
            spring.velocity()
        );
    }
}
