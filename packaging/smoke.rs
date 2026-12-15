use hex_toolkit::{audio::AudioOutput, tree_view::TreeView};

fn main() {
    let tree = TreeView::new().unwrap();
    assert!(tree.get_show_expanders());
    assert!(tree.get_enable_tree_lines());
    let mut sound = AudioOutput::default();
    sound.set_gain(0.75);
    assert_eq!(sound.gain(), 0.75);
    println!("HexTk tree and audio checks passed");
}
