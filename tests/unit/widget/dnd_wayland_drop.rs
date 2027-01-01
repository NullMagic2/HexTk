use super::WaylandDropQueue;
use crate::context::MainContext;
use crate::wayland::{WL_DND_ACTION_COPY, WaylandDndEvent};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[test]
fn wayland_drop_queue_wakes_main_context_in_fifo_order() {
    let context = MainContext::new();
    let queue = WaylandDropQueue::new();
    let received = Rc::new(RefCell::new(Vec::new()));
    let finished = Rc::new(std::cell::Cell::new(false));

    let rx_queue = Arc::clone(&queue);
    let rx_seen = Rc::clone(&received);
    let rx_done = Rc::clone(&finished);
    context.spawn_local(async move {
        while let Some(ev) = rx_queue.next().await {
            rx_seen.borrow_mut().push(ev);
        }
        rx_done.set(true);
    });

    let _ = context.iteration();
    assert!(received.borrow().is_empty());

    let expected = vec![
        WaylandDndEvent::Enter {
            window_id: 11,
            serial: 42,
            x: 15.5,
            y: 25.0,
            mimes: vec!["text/uri-list".to_owned()],
            source_actions: WL_DND_ACTION_COPY,
            selected_action: WL_DND_ACTION_COPY,
        },
        WaylandDndEvent::Motion {
            window_id: 11,
            time_ms: 500,
            x: 18.0,
            y: 29.5,
        },
        WaylandDndEvent::Drop { window_id: 11 },
        WaylandDndEvent::Leave { window_id: 11 },
    ];
    let tx_queue = Arc::clone(&queue);
    let tx_events = expected.clone();
    let producer = std::thread::spawn(move || {
        for ev in tx_events {
            tx_queue.push(ev);
        }
        tx_queue.close();
    });

    let deadline = Instant::now() + Duration::from_secs(2);
    while !finished.get() && Instant::now() < deadline {
        let _ = context.iteration();
        if !finished.get() {
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    producer.join().expect("producer thread");
    assert!(finished.get(), "consumer should exit cleanly on close");
    assert_eq!(*received.borrow(), expected);
}
