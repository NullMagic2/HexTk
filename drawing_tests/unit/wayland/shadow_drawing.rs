use super::*;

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
