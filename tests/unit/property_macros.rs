use crate::signal::Signal;
use std::cell::RefCell;
use std::rc::Rc;

crate::define_property_enum! {
    pub enum SampleProp {
        Title => "title",
        Spacing => "spacing",
        @readonly
        ChildRevealed => "child-revealed",
    }
}

struct SampleInner {
    notify: Signal<SampleProp>,
}

struct SampleWidget {
    inner: Rc<SampleInner>,
}

impl SampleWidget {
    crate::signal_methods! {
        pub connect connect_prop(&SampleProp) => [inner.notify];
        pub connect_after connect_prop_after(&SampleProp) => [inner.notify];
        pub disconnect disconnect_prop => [inner.notify];
        pub block block_prop => [inner.notify];
        pub unblock unblock_prop => [inner.notify];
    }
}

#[test]
fn property_enum_and_signal_macros_preserve_ordering_and_blocking() {
    assert_eq!(SampleProp::ALL.len(), 3);
    assert_eq!(SampleProp::NAMES, &["title", "spacing", "child-revealed"]);
    assert_eq!(SampleProp::Spacing.name(), "spacing");
    assert_eq!(SampleProp::Spacing.as_str(), "spacing");
    assert_eq!(SampleProp::from_name("title"), Some(SampleProp::Title));
    assert_eq!(SampleProp::from_name("unknown"), None);
    assert!(SampleProp::Title.is_writable());
    assert!(!SampleProp::ChildRevealed.is_writable());

    let w = SampleWidget {
        inner: Rc::new(SampleInner {
            notify: Signal::new(),
        }),
    };
    let log = Rc::new(RefCell::new(Vec::new()));
    let log_after = Rc::clone(&log);
    let _after_id = w.connect_prop_after(move |p| {
        log_after.borrow_mut().push(("after", *p));
    });
    let log_norm = Rc::clone(&log);
    let norm_id = w.connect_prop(move |p| {
        log_norm.borrow_mut().push(("normal", *p));
    });

    w.inner.notify.emit(&SampleProp::Spacing);
    assert_eq!(
        *log.borrow(),
        vec![("normal", SampleProp::Spacing), ("after", SampleProp::Spacing)]
    );

    assert!(w.block_prop(norm_id));
    w.inner.notify.emit(&SampleProp::Title);
    assert_eq!(
        *log.borrow(),
        vec![
            ("normal", SampleProp::Spacing),
            ("after", SampleProp::Spacing),
            ("after", SampleProp::Title),
        ]
    );

    assert!(w.unblock_prop(norm_id));
    assert!(w.disconnect_prop(norm_id));
    w.inner.notify.emit(&SampleProp::ChildRevealed);
    assert_eq!(log.borrow().len(), 4);
}
