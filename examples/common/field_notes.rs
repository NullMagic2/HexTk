//! Shared Field notes actions for the HeaderBar and ApplicationWindow captures.
use hex_toolkit::{Button, HeaderBar, OwnedWidget, geometry::PixelDimensions, image::Image, svg::SvgDocument};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

pub fn icon(path: &str, dark: bool) -> Result<Image> {
    let ink = if dark { "#edf0f6" } else { "#202631" };
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 20 20"><path d="{path}" stroke="{ink}" stroke-width="1.5" stroke-linejoin="round" stroke-linecap="round" fill="none"/></svg>"#
    );
    let pixels = SvgDocument::parse(svg.as_bytes())?.render(40, 40, None)?;
    let image = Image::new_from_scaled_pixels(std::sync::Arc::new(pixels), PixelDimensions::new(20, 20)?)?;
    image.widget().set_visible(true)?;
    Ok(image)
}

pub fn add_actions(bar: &HeaderBar, dark: bool) -> Result<()> {
    let action = |path| -> Result<OwnedWidget> {
        let b = Button::new_empty();
        b.set_image(Some(&icon(path, dark)?))?;
        b.widget().set_visible(true)?;
        Ok(OwnedWidget::new(b))
    };
    bar.pack_start(&action("M2 3H18V17H2Z M8 3V17")?)?;
    bar.pack_start(&action("M15 6V5L11 1H3V19H15V16 M11 1V5H15 M9 13L16 6L18.5 8.5L11.5 15.5L8 16.5Z")?)?;
    bar.pack_end(&action("M14 8A6 6 0 1 1 2 8A6 6 0 1 1 14 8 M12.5 12.5L18 18")?)?;
    Ok(())
}
