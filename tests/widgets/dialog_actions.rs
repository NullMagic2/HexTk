//! Module: hex_toolkit::tests::dialog_actions
//! Purpose: Independently verify semantic ordering and checked dialog action geometry.
//! Created: 2026-10-05
//! Architecture: Caller-provided dimensions and response fixtures test owned policy
//! state. No native window, font measurement, keyboard activation or display is used.

use hex_toolkit::dialog_actions::{
    DialogAction, DialogActionError, DialogActionMetrics, DialogActionRole,
    DialogActions,
    DEFAULT_DIALOG_BUTTON_HEIGHT, DEFAULT_DIALOG_BUTTON_WIDTH,
};
use hex_toolkit::{PixelRect, ResponseId};

fn action(role: DialogActionRole, response: ResponseId, label: &str) -> DialogAction {
    DialogAction::new(role, response, label, 75, 23).unwrap()
}

fn responses(model: &DialogActions) -> Vec<ResponseId> {
    model.actions().iter().map(DialogAction::response).collect()
}

#[test]
fn yes_no_cancel_and_ok_cancel_apply_help_follow_windows_role_order() {
    {
        let model = DialogActions::new(vec![
            action(DialogActionRole::Cancel, ResponseId::CANCEL, "Cancel"),
            action(DialogActionRole::Positive, ResponseId::OK, "OK"),
        ]).unwrap();
        assert_eq!(responses(&model), [ResponseId::OK, ResponseId::CANCEL]);
        assert!(ResponseId::CANCEL.value() < ResponseId::OK.value());
        assert_eq!(model.cancel_response(), Some(ResponseId::CANCEL));
        assert_eq!(model.default_response(), None);
    }

    let question = DialogActions::new(vec![
        action(DialogActionRole::Cancel, ResponseId::CANCEL, "Cancel"),
        action(DialogActionRole::Negative, ResponseId::NO, "No"),
        action(DialogActionRole::Positive, ResponseId::YES, "Yes"),
    ]).unwrap();
    assert_eq!(responses(&question), [ResponseId::YES, ResponseId::NO, ResponseId::CANCEL]);
    let property = DialogActions::new(vec![
        action(DialogActionRole::Help, ResponseId::HELP, "Help"),
        action(DialogActionRole::Apply, ResponseId::APPLY, "Apply"),
        action(DialogActionRole::Cancel, ResponseId::CANCEL, "Cancel"),
        action(DialogActionRole::Positive, ResponseId::OK, "OK"),
    ]).unwrap();
    assert_eq!(responses(&property), [ResponseId::OK, ResponseId::CANCEL, ResponseId::APPLY, ResponseId::HELP]);
}

#[test]
fn custom_ids_unicode_labels_and_explicit_roles_are_preserved_and_stable() {
    let first = ResponseId::new(900);
    let second = ResponseId::new(-800);
    let custom = ResponseId::new(42);
    let mut owned_label = String::from("保存 / Save 🚀");
    let first_action = DialogAction::new(DialogActionRole::Positive, first, owned_label.clone(), 140, 32).unwrap();
    owned_label.clear();
    let model = DialogActions::new(vec![
        action(DialogActionRole::Custom, custom, "Inspect"),
        first_action,
        action(DialogActionRole::Close, second, "Dismiss"),
        action(DialogActionRole::Positive, ResponseId::ACCEPT, "Proceed"),
        action(DialogActionRole::Negative, ResponseId::REJECT, "Keep current"),
    ]).unwrap();
    assert_eq!(responses(&model), [first, second, ResponseId::ACCEPT, ResponseId::REJECT, custom]);
    assert_eq!(model.actions()[0].label(), "保存 / Save 🚀");
    assert_eq!(model.actions()[0].width(), 140);
    assert_eq!(model.actions()[0].height(), 32);
    assert_eq!(model.actions()[1].role(), DialogActionRole::Close);
    assert_eq!(model.cancel_response(), None);
}

#[test]
fn duplicate_responses_are_rejected_but_duplicate_roles_remain_stable() {
    assert_eq!(DialogActions::new(vec![
        action(DialogActionRole::Positive, ResponseId::OK, "OK"),
        action(DialogActionRole::Cancel, ResponseId::OK, "Ambiguous"),
    ]), Err(DialogActionError::DuplicateResponse));
    let model = DialogActions::new(vec![
        action(DialogActionRole::Cancel, ResponseId::new(30), "Discard changes"),
        action(DialogActionRole::Positive, ResponseId::new(20), "Save"),
        action(DialogActionRole::Cancel, ResponseId::new(10), "Return"),
    ]).unwrap();
    assert_eq!(responses(&model), [ResponseId::new(20), ResponseId::new(30), ResponseId::new(10)]);
    assert_eq!(model.cancel_response(), None);
}

#[test]
fn default_model_owns_ok_cancel_and_requires_explicit_default_activation_choice() {
    let mut model = DialogActions::default();
    assert_eq!(responses(&model), [ResponseId::OK, ResponseId::CANCEL]);
    assert_eq!(model.actions()[0].label(), "OK");
    assert_eq!(model.actions()[1].label(), "Cancel");
    assert_eq!(model.actions()[0].width(), DEFAULT_DIALOG_BUTTON_WIDTH);
    assert_eq!(model.actions()[0].height(), DEFAULT_DIALOG_BUTTON_HEIGHT);
    assert_eq!(model.default_response(), None);
    assert_eq!(model.cancel_response(), Some(ResponseId::CANCEL));
    model.set_default_response(Some(ResponseId::CANCEL)).unwrap();
    assert_eq!(model.default_response(), Some(ResponseId::CANCEL));
    let unchanged = model.clone();
    assert_eq!(model.set_default_response(Some(ResponseId::new(999))), Err(DialogActionError::UnknownResponse));
    assert_eq!(model, unchanged);
    model.set_default_response(None).unwrap();
    assert_eq!(model.default_response(), None);
    assert_eq!(unchanged.default_response(), Some(ResponseId::CANCEL));
}

#[test]
fn default_layout_places_ok_then_cancel_at_the_bottom_right() {
    let model = DialogActions::default();
    let metrics = DialogActionMetrics::default();
    let placed = model.layout(PixelRect::new(0, 0, 800, 600).unwrap(), metrics).unwrap();
    assert_eq!(placed[0].action.response(), ResponseId::OK);
    assert_eq!(placed[0].bounds, PixelRect::new(632, 565, 75, 23).unwrap());
    assert_eq!(placed[1].action.response(), ResponseId::CANCEL);
    assert_eq!(placed[1].bounds, PixelRect::new(713, 565, 75, 23).unwrap());
    assert_eq!(placed[1].bounds.right(), 788);
    assert_eq!(placed[1].bounds.bottom(), 588);
    assert_eq!(placed[0].bounds.intersection(placed[1].bounds), None);
}

#[test]
fn single_close_button_and_nonzero_origin_keep_right_and_bottom_insets() {
    let model = DialogActions::new(vec![action(DialogActionRole::Close, ResponseId::CLOSE, "Close")]).unwrap();
    let placed = model.layout(PixelRect::new(-100, 200, 400, 300).unwrap(), DialogActionMetrics::default()).unwrap();
    assert_eq!(placed.len(), 1);
    assert_eq!(placed[0].bounds, PixelRect::new(213, 465, 75, 23).unwrap());
    assert_eq!(placed[0].action.label(), "Close");
    assert_eq!(model.default_response(), None);
    assert_eq!(model.cancel_response(), None);
}

#[test]
fn resizing_translates_the_whole_group_and_preserves_order_sizes_and_gap() {
    let model = DialogActions::default();
    let metrics = DialogActionMetrics::default();
    let small = model.layout(PixelRect::new(40, 50, 300, 200).unwrap(), metrics).unwrap();
    let large = model.layout(PixelRect::new(40, 50, 500, 350).unwrap(), metrics).unwrap();
    for (before, after) in small.iter().zip(&large) {
        assert_eq!(after.action, before.action);
        assert_eq!(after.bounds, before.bounds.translated(200, 150).unwrap());
    }
    assert_eq!(large[1].bounds.x() - large[0].bounds.right(), 6);
}

#[test]
fn measured_variable_button_sizes_share_bottom_edge_with_custom_padding() {
    let model = DialogActions::new(vec![
        DialogAction::new(DialogActionRole::Positive, ResponseId::OK, "Long affirmative", 110, 31).unwrap(),
        DialogAction::new(DialogActionRole::Cancel, ResponseId::CANCEL, "Cancel", 60, 19).unwrap(),
    ]).unwrap();
    let metrics = DialogActionMetrics { left_padding: 7, right_padding: 13, top_padding: 11, bottom_padding: 17, gap: 9 };
    let placed = model.layout(PixelRect::new(20, 30, 300, 100).unwrap(), metrics).unwrap();
    assert_eq!(placed[0].bounds, PixelRect::new(128, 82, 110, 31).unwrap());
    assert_eq!(placed[1].bounds, PixelRect::new(247, 94, 60, 19).unwrap());
    assert_eq!(placed[0].bounds.bottom(), placed[1].bounds.bottom());
    assert_eq!(placed[0].bounds.intersection(placed[1].bounds), None);
}

#[test]
fn exact_fit_is_valid_and_one_unit_short_fails_without_changing_the_model() {
    let model = DialogActions::default();
    let before = model.clone();
    let metrics = DialogActionMetrics::default();
    let exact = model.layout(PixelRect::new(0, 0, 180, 47).unwrap(), metrics).unwrap();
    assert_eq!(exact[0].bounds, PixelRect::new(12, 12, 75, 23).unwrap());
    assert_eq!(exact[1].bounds, PixelRect::new(93, 12, 75, 23).unwrap());
    assert_eq!(model.layout(PixelRect::new(0, 0, 179, 47).unwrap(), metrics), Err(DialogActionError::InsufficientSpace));
    assert_eq!(model.layout(PixelRect::new(0, 0, 180, 46).unwrap(), metrics), Err(DialogActionError::InsufficientSpace));
    assert_eq!(model, before);
    assert_eq!(model.layout(PixelRect::new(0, 0, 180, 47).unwrap(), metrics).unwrap(), exact);
}

#[test]
fn zero_gap_allows_touching_half_open_buttons_without_overlap() {
    let metrics = DialogActionMetrics { left_padding: 0, right_padding: 0, top_padding: 0, bottom_padding: 0, gap: 0 };
    let model = DialogActions::default();
    let placed = model.layout(PixelRect::new(0, 0, 150, 23).unwrap(), metrics).unwrap();
    assert_eq!(placed[0].bounds.right(), placed[1].bounds.x());
    assert_eq!(placed[0].bounds.intersection(placed[1].bounds), None);
    assert_eq!(placed[1].bounds.right(), 150);
    assert_eq!(placed[1].bounds.bottom(), 23);
}

#[test]
fn empty_models_return_no_placements_and_zero_button_sizes_are_rejected() {
    assert_eq!(DialogAction::new(DialogActionRole::Positive, ResponseId::OK, "OK", 0, 23), Err(DialogActionError::EmptyActionSize));
    assert_eq!(DialogAction::new(DialogActionRole::Positive, ResponseId::OK, "OK", 75, 0), Err(DialogActionError::EmptyActionSize));
    let mut empty = DialogActions::new(Vec::new()).unwrap();
    assert_eq!(empty.layout(PixelRect::new(0, 0, 0, 0).unwrap(), DialogActionMetrics::default()).unwrap(), []);
    assert_eq!(empty.default_response(), None);
    assert_eq!(empty.cancel_response(), None);
    assert_eq!(empty.set_default_response(Some(ResponseId::OK)), Err(DialogActionError::UnknownResponse));
    empty.set_default_response(None).unwrap();
}

#[test]
fn oversized_padding_gap_and_group_width_report_insufficient_space() {
    let model = DialogActions::default();
    let before = model.clone();
    let maximum_bounds = PixelRect::new(0, 0, u32::MAX, u32::MAX).unwrap();
    for metrics in [
        DialogActionMetrics { left_padding: u32::MAX, ..DialogActionMetrics::default() },
        DialogActionMetrics { right_padding: u32::MAX, ..DialogActionMetrics::default() },
        DialogActionMetrics { top_padding: u32::MAX, ..DialogActionMetrics::default() },
        DialogActionMetrics { bottom_padding: u32::MAX, ..DialogActionMetrics::default() },
        DialogActionMetrics { gap: u32::MAX, ..DialogActionMetrics::default() },
    ] {
        assert_eq!(model.layout(maximum_bounds, metrics), Err(DialogActionError::InsufficientSpace));
        assert_eq!(model, before);
    }
    let three = DialogActions::new(vec![
        action(DialogActionRole::Positive, ResponseId::YES, "Yes"),
        action(DialogActionRole::Negative, ResponseId::NO, "No"),
        action(DialogActionRole::Cancel, ResponseId::CANCEL, "Cancel"),
    ]).unwrap();
    assert_eq!(three.layout(maximum_bounds, DialogActionMetrics { gap: u32::MAX / 2 + 1, ..DialogActionMetrics::default() }), Err(DialogActionError::InsufficientSpace));
    let too_wide = DialogActions::new(vec![
        DialogAction::new(DialogActionRole::Positive, ResponseId::OK, "Large", u32::MAX, 1).unwrap(),
        action(DialogActionRole::Cancel, ResponseId::CANCEL, "Cancel"),
    ]).unwrap();
    assert_eq!(too_wide.layout(maximum_bounds, DialogActionMetrics::default()), Err(DialogActionError::InsufficientSpace));
}

#[test]
fn near_signed_coordinate_extremes_stay_inside_validated_bounds() {
    let model = DialogActions::default();
    let metrics = DialogActionMetrics::default();
    for bounds in [
        PixelRect::new(i64::MIN, i64::MIN, 400, 300).unwrap(),
        PixelRect::new(i64::MAX - 400, i64::MAX - 300, 400, 300).unwrap(),
    ] {
        let placed = model.layout(bounds, metrics).unwrap();
        assert_eq!(placed[1].bounds.right(), bounds.right() - 12);
        assert_eq!(placed[1].bounds.bottom(), bounds.bottom() - 12);
        for placement in &placed {
            assert_eq!(placement.bounds.intersection(bounds), Some(placement.bounds));
        }
        assert_eq!(placed[0].bounds.intersection(placed[1].bounds), None);
    }
}

#[test]
fn layout_snapshots_survive_model_drop_without_response_or_label_changes() {
    let snapshot = {
        let custom = DialogActions::new(vec![
            DialogAction::new(DialogActionRole::Positive, ResponseId::new(1234), "Deploy carefully", 125, 28).unwrap(),
            action(DialogActionRole::Cancel, ResponseId::CANCEL, "Go back"),
        ]).unwrap();
        custom.layout(PixelRect::new(0, 0, 400, 200).unwrap(), DialogActionMetrics::default()).unwrap()
    };
    assert_eq!(snapshot[0].action.response(), ResponseId::new(1234));
    assert_eq!(snapshot[0].action.label(), "Deploy carefully");
    assert_eq!(snapshot[0].bounds.width(), 125);
    assert_eq!(snapshot[1].action.response(), ResponseId::CANCEL);
    assert_eq!(snapshot[1].action.label(), "Go back");
}
