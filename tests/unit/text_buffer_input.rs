use super::*;

#[test]
fn replacing_tag_ranges_is_atomic_and_skips_equivalent_styles() {
    let buffer = TextBuffer::new();
    buffer.set_text("éabc").unwrap();
    let tag = buffer.create_tag(Some("code"), Default::default()).unwrap().admission().unwrap();
    let span = |start, end| TextTagRange { tag, range: TextSelection { start, end } };
    let revision = buffer.revision();
    buffer.set_tag_ranges(vec![span(2, 4), span(0, 2)]).unwrap();
    buffer.set_tag_ranges(vec![span(0, 4)]).unwrap();
    assert!(buffer.set_tag_ranges(vec![span(0, 1), span(2, 5)]).is_err());
    assert_eq!(buffer.revision(), revision + 1);
    assert_eq!(buffer.snapshot().tag_intervals(), &[span(0, 4)]);
    buffer.set_tag_ranges(Vec::new()).unwrap();
    assert!(buffer.snapshot().tag_intervals().is_empty());
}
