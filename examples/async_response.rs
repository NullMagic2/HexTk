//! Module: hex_toolkit.examples.async_response
//! Purpose: Demonstrate callbacks and async responses sharing one local context.
//! Created: 2026-10-05
//! Architecture: Uses public Rust APIs only. This console demonstration does
//! not create a window and does not claim native GUI integration.

use hex_toolkit::{Dialog, DialogOutcome, MainContext, ResponseId};
use std::cell::Cell;
use std::rc::Rc;

fn main() {
    let context = MainContext::new();
    let dialog = Dialog::new();
    dialog.connect_response(|response| println!("Callback response: {}", response.value()));
    let response = dialog.response_async(true).expect("register response operation");
    let completed = Rc::new(Cell::new(false));
    let observed = completed.clone();
    context.spawn_local(async move {
        let outcome = response.await;
        assert_eq!(outcome, DialogOutcome::Response(ResponseId::OK));
        println!("Async outcome: {outcome:?}");
        observed.set(true);
    });
    context.post(|| println!("Unrelated callback runs while response is pending"));
    context.iteration().expect("poll first turn");
    assert!(!completed.get());
    dialog.respond(ResponseId::OK).expect("deliver response");
    context.iteration().expect("poll completed response");
    assert!(completed.get());
}
