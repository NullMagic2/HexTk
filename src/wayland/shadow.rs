//! GTK's window shadow and border on Wayland: four click-through subsurfaces around a window
//! that draws its own title bar. The compositor clips nothing and counts none of it as window.

#![allow(unsafe_code)]

use super::ffi::{WaylandClientLib, WlArgument, WlProxy};
use super::shm::ShmSurface;
use crate::effects::{
    CompositorShadowSupport, EffectSettings, ShadowSurfaceRole, current_effect_settings,
    effect_generation,
};
use crate::surface::RgbaPixel;
use std::ptr;

/// Logical reach of the shadow, and the corner radius it follows on restored windows.
const REACH: i32 = 34;
const RADIUS: i32 = 20;
/// Base window decoration rules: offset, spread, blur and opacity, then border opacity.
/// Matches Gemini Neon Classic Light (#171524 at 32%, offset 0/12, blur 26, spread -7).
const ACTIVE: [f64; 5] = [12.0, -7.0, 26.0, 0.32, 0.14];
const BACKDROP: [f64; 5] = [8.0, -7.0, 18.0, 0.16, 0.10];
const SHADOW_RGB: (u8, u8, u8) = (0x17, 0x15, 0x24);

struct Side {
    surface: *mut WlProxy,
    subsurface: *mut WlProxy,
    shm: ShmSurface,
}

/// The logical window size, buffer scale and focus that the shadow was drawn for.
type Drawn = (i32, i32, i32, bool);

pub(super) struct Shadow {
    sides: Vec<Side>,
    drawn: Option<(Drawn, u64)>,
}

pub(super) struct Globals {
    pub compositor: *mut WlProxy,
    pub subcompositor: *mut WlProxy,
    pub shm: *mut WlProxy,
}

/// Resolved client-side Wayland shadow/rim parameters, or `None` when both shadow and rim are Off
/// or owned by the compositor (`FX16`, `FX18`, `FX19`).
#[derive(Clone, Copy, Debug, PartialEq)]
struct WaylandShadowPlan {
    offset_x: f64,
    offset_y: f64,
    spread: f64,
    blur: f64,
    shade: f64,
    border: f64,
    top_radius: f64,
}

fn resolve_shadow_plan(
    settings: &EffectSettings,
    compositor: CompositorShadowSupport,
    active: bool,
) -> Option<WaylandShadowPlan> {
    let [base_offset, spread, base_blur, base_shade, base_border] =
        if active { ACTIVE } else { BACKDROP };
    let shadow_fx = settings.effective_shadows();
    let rim_fx = settings.effective_border_highlights();
    let corners_fx = settings.effective_corners();

    let draw_shadow =
        shadow_fx.should_draw_client_shadow(ShadowSurfaceRole::WindowFrame, compositor);
    let draw_rim = rim_fx.needs_rim_pass();
    if !draw_shadow && !draw_rim {
        return None;
    }

    let (offset_x, offset_y, blur, shade) = if draw_shadow {
        let radius_scale = f64::from(shadow_fx.effective_radius_px()) / 18.0;
        let strength_scale = f64::from(shadow_fx.effective_strength()) / 0.50;
        let (ox, oy) = shadow_fx.effective_offset();
        let oy_scale = f64::from(oy) / 3.0;
        (
            f64::from(ox),
            base_offset * oy_scale,
            (base_blur * radius_scale).max(0.5),
            (base_shade * strength_scale).clamp(0.0, 1.0),
        )
    } else {
        (0.0, 0.0, 1.0, 0.0)
    };

    let border = if draw_rim {
        let rim_scale = f64::from(rim_fx.effective_brightness()) / 0.73;
        (base_border * rim_scale).clamp(0.0, 1.0)
    } else {
        0.0
    };

    let top_radius = if corners_fx.enabled {
        f64::from(corners_fx.resolve_logical_radius(RADIUS as f32)).min(f64::from(RADIUS))
    } else {
        0.0
    };

    Some(WaylandShadowPlan {
        offset_x,
        offset_y,
        spread,
        blur,
        shade,
        border,
        top_radius,
    })
}

impl Shadow {
    pub(super) fn new(wl: &WaylandClientLib, globals: &Globals, parent: *mut WlProxy) -> Self {
        let sides = (0..4).filter_map(|_| side(wl, globals, parent)).collect();
        Self { sides, drawn: None }
    }

    /// Follows the window. The change shows together with the window's next frame.
    pub(super) fn draw(&mut self, wl: &WaylandClientLib, globals: &Globals, next: Drawn) {
        let generation = effect_generation();
        if self.drawn == Some((next, generation)) {
            return;
        }
        self.drawn = Some((next, generation));
        let (width, height, scale, active) = next;
        let settings = current_effect_settings();
        let Some(plan) =
            resolve_shadow_plan(&settings, CompositorShadowSupport::ClientSideOnly, active)
        else {
            // Unmap shadow subsurfaces and release SHM backing when shadow & rim passes are Off.
            for side in &mut self.sides {
                side.shm.destroy_slots(wl);
                unsafe {
                    wl.call(
                        side.surface,
                        1,
                        &mut [
                            WlArgument::obj(ptr::null_mut()),
                            WlArgument::int(0),
                            WlArgument::int(0),
                        ],
                    );
                    wl.call(side.surface, 6, &mut []);
                }
            }
            return;
        };
        for (side, [x, y, w, h]) in self.sides.iter_mut().zip(strips(width, height)) {
            let pixels = pixels_with_plan([x, y, w, h], [width, height], scale, plan);
            let size = [w, h].map(|edge| (edge * scale) as u32);
            unsafe {
                wl.call(
                    side.subsurface,
                    1,
                    &mut [WlArgument::int(x), WlArgument::int(y)],
                )
            };
            let _ = side.shm.present_rect(
                wl,
                globals.shm,
                side.surface,
                size[0],
                size[1],
                scale,
                true,
                false,
                false,
                &pixels,
                size[0],
                size[1],
                0,
                0,
            );
        }
    }

    pub(super) fn retry(&mut self, wl: &WaylandClientLib, shm: *mut WlProxy) -> bool {
        let scale = self.drawn.map_or(1, |(drawn, _)| drawn.2);
        let mut committed = false;
        for side in &mut self.sides {
            if side.shm.retry_pending(wl, shm, side.surface, scale).unwrap_or(false) {
                committed = true;
            }
        }
        committed
    }

    pub(super) fn destroy(mut self, wl: &WaylandClientLib) {
        for side in &mut self.sides {
            side.shm.destroy_slots(wl);
            unsafe {
                wl.call_destroy(side.subsurface, 0);
                wl.call_destroy(side.surface, 0);
            }
        }
    }
}

fn side(wl: &WaylandClientLib, globals: &Globals, parent: *mut WlProxy) -> Option<Side> {
    unsafe {
        let mut args = [WlArgument::new_id()];
        let surface = wl.create(globals.compositor, 0, wl.wl_surface_interface, &mut args);
        if surface.is_null() {
            return None;
        }
        let mut args = [
            WlArgument::new_id(),
            WlArgument::obj(surface.cast()),
            WlArgument::obj(parent.cast()),
        ];
        let subsurface =
            wl.create(globals.subcompositor, 1, wl.wl_subsurface_interface, &mut args);
        if subsurface.is_null() {
            wl.call_destroy(surface, 0);
            return None;
        }
        wl.call(subsurface, 3, &mut [WlArgument::obj(parent.cast())]);
        // An empty input region lets clicks through to what is below.
        let mut args = [WlArgument::new_id()];
        let region = wl.create(globals.compositor, 1, wl.wl_region_interface, &mut args);
        if !region.is_null() {
            wl.call(surface, 5, &mut [WlArgument::obj(region.cast())]);
            wl.call_destroy(region, 0);
        }
        Some(Side {
            surface,
            subsurface,
            shm: ShmSurface::default(),
        })
    }
}

/// Top, bottom, left and right in logical window coordinates. Top and bottom strips overlap the
/// rounded corner bands so shadow and rim wrap all four corners seamlessly.
fn strips(width: i32, height: i32) -> [[i32; 4]; 4] {
    let full = width + 2 * REACH;
    let middle = (height - 2 * RADIUS).max(1);
    [
        [-REACH, -REACH, full, REACH + RADIUS],
        [-REACH, height - RADIUS, full, REACH + RADIUS],
        [-REACH, RADIUS, REACH, middle],
        [width, RADIUS, REACH, middle],
    ]
}

#[cfg(test)]
fn pixels([x, y, w, h]: [i32; 4], window: [i32; 2], scale: i32, active: bool) -> Vec<RgbaPixel> {
    let plan = resolve_shadow_plan(
        &EffectSettings::full(),
        CompositorShadowSupport::ClientSideOnly,
        active,
    )
    .expect("default full shadow plan");
    pixels_with_plan([x, y, w, h], window, scale, plan)
}

fn pixels_with_plan(
    [x, y, w, h]: [i32; 4],
    window: [i32; 2],
    scale: i32,
    plan: WaylandShadowPlan,
) -> Vec<RgbaPixel> {
    let [width, height] = window.map(f64::from);
    let at = |start: i32, count: i32| {
        (0..count * scale)
            .map(move |step| f64::from(start) + (f64::from(step) + 0.5) / f64::from(scale))
    };
    let (across, down) = if plan.shade > 0.0 {
        let along = |start, count, from: f64, to: f64| -> Vec<f64> {
            at(start, count)
                .map(|point| edge(point - from, plan.blur) - edge(point - to, plan.blur))
                .collect()
        };
        (
            along(
                x,
                w,
                plan.offset_x - plan.spread,
                width + plan.offset_x + plan.spread,
            ),
            along(
                y,
                h,
                plan.offset_y - plan.spread,
                height + plan.offset_y + plan.spread,
            ),
        )
    } else {
        (
            vec![0.0; (w * scale) as usize],
            vec![0.0; (h * scale) as usize],
        )
    };
    let mut result = Vec::with_capacity(across.len() * down.len());
    for (py, down) in at(y, h).zip(&down) {
        for (px, across) in at(x, w).zip(&across) {
            let line = if plan.border > 0.0 {
                ((1.0 - distance([px, py], [width, height], plan.top_radius))
                    * f64::from(scale)
                    + 0.5)
                    .clamp(0.0, 1.0)
            } else {
                0.0
            };
            let alpha = 1.0 - (1.0 - plan.shade * across * down) * (1.0 - plan.border * line);
            result.push(RgbaPixel::new(
                SHADOW_RGB.0,
                SHADOW_RGB.1,
                SHADOW_RGB.2,
                (alpha * 255.0).round() as u8,
            ));
        }
    }
    result
}

/// How much of a blurred edge has passed at this distance behind it; the logistic curve is
/// within one percent of the Gaussian that CSS asks for, whose deviation is half the blur.
fn edge(distance: f64, blur: f64) -> f64 {
    1.0 / (1.0 + (-1.702 * distance / (blur / 2.0)).exp())
}

/// Distance outside the window, whose four corners follow `radius`.
fn distance([x, y]: [f64; 2], [width, height]: [f64; 2], radius: f64) -> f64 {
    if radius > 0.0 {
        let side = (radius - x).max(x - (width - radius));
        let vert = (radius - y).max(y - (height - radius));
        if side > 0.0 && vert > 0.0 {
            return side.hypot(vert) - radius;
        }
    }
    (-x).max(x - width).max(-y).max(y - height)
}

#[test]
fn shadow_fades_outward_and_has_a_border() {
    let window = [140, 100];
    let strips = strips(window[0], window[1]);
    let left = pixels(strips[2], window, 1, true);
    let reach = REACH as usize;
    let row = &left[20 * reach..21 * reach];
    assert!(row.windows(2).all(|pair| pair[0].alpha <= pair[1].alpha));
    assert!(row[0].alpha <= 4);
    // The border pixel is clearly darker than the shadow beside it.
    assert!(row[reach - 1].alpha > row[reach - 2].alpha + 20);
    let below = pixels(strips[1], window, 1, true);
    let above = pixels(strips[0], window, 1, true);
    let width = strips[0][2] as usize;
    // The shadow falls downward.
    assert!(
        below[(RADIUS as usize + 8) * width + width / 2].alpha
            > above[(REACH as usize - 8) * width + width / 2].alpha
    );
    // The backdrop shadow is lighter.
    let backdrop = pixels(strips[2], window, 1, false);
    assert!(backdrop[20 * reach + (reach - 4)].alpha < row[reach - 4].alpha);
}

#[test]
fn shadow_plan_skips_pass_when_off_or_server_owned() {
    // Master Off or both shadow & rim Off completely unmaps client shadow subsurfaces.
    assert!(
        resolve_shadow_plan(
            &EffectSettings::off(),
            CompositorShadowSupport::ClientSideOnly,
            true
        )
        .is_none()
    );
    let no_shadow_no_rim = EffectSettings::minimal();
    assert!(
        resolve_shadow_plan(
            &no_shadow_no_rim,
            CompositorShadowSupport::ClientSideOnly,
            true
        )
        .is_none()
    );

    // Server-owned shadows suppress client shadow shade so shadows are never double-drawn.
    let server_plan = resolve_shadow_plan(
        &EffectSettings::full(),
        CompositorShadowSupport::ServerSideFramesOnly,
        true,
    )
    .expect("rim remains when only frame shadow is server-owned");
    assert_eq!(server_plan.shade, 0.0);
}
