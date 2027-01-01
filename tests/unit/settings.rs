use super::*;

#[test]
fn builtin_light_and_dark_themes_parse_cleanly() {
    let light = crate::css::CssStylesheet::parse(builtin_theme_css(None), STYLE_PROVIDER_PRIORITY_THEME).expect("valid built-in light CSS");
    let dark = crate::css::CssStylesheet::parse(builtin_theme_css(Some("dark")), STYLE_PROVIDER_PRIORITY_THEME).expect("valid built-in dark CSS");
    assert!(light.rule_count() > 0);
    assert!(dark.rule_count() > 0);
}
