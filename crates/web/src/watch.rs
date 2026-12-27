//! The active dialog may watch one query on its host's existing connection.
//! Reconnect replays only the current read. Mutations never enter this channel.
use serde_json::{Value, json};
use std::cell::RefCell;
use std::rc::Rc;

struct Watch {
    frame: Value,
    receive: Rc<dyn Fn(Value)>,
    cleanup: Box<dyn FnOnce()>,
}
type Sender = Box<dyn Fn(&Value)>;
thread_local! {
    static NEXT:std::cell::Cell<u64>=const {std::cell::Cell::new(0)};
    static CURRENT:RefCell<Option<Watch>>=const{RefCell::new(None)};
    static SEND:RefCell<Option<Sender>>=const{RefCell::new(None)};
}
fn send(frame: &Value) {
    SEND.with_borrow(|slot| {
        if let Some(f) = slot {
            f(frame)
        }
    });
}
pub fn connect(send_frame: impl Fn(&Value) + 'static) {
    SEND.set(Some(Box::new(send_frame)));
    CURRENT.with_borrow(|slot| {
        if let Some(watch) = slot {
            send(&watch.frame)
        }
    });
}
pub fn live(query: &str, args: Value, render: impl Fn(Value, &str) + 'static) {
    subscribe(
        query,
        args,
        move |mut result| {
            render(
                result["data"].take(),
                crate::forms::text(&result["errors"][0], "message"),
            )
        },
        || {},
    )
}
pub fn subscribe(
    query: &str,
    args: Value,
    receive: impl Fn(Value) + 'static,
    cleanup: impl FnOnce() + 'static,
) {
    close();
    // A new filter in the same form also supersedes any in-flight result.
    let id = NEXT.get().wrapping_add(1);
    NEXT.set(id);
    let frame = json!({"type":"subscribe","requestId":format!("panel-{id}"),"query":query,"variables":args});
    CURRENT.set(Some(Watch {
        frame: frame.clone(),
        receive: Rc::new(receive),
        cleanup: Box::new(cleanup),
    }));
    send(&frame)
}
pub fn close() {
    if let Some(watch) = CURRENT.take() {
        send(&json!({"type":"unsubscribe","requestId":watch.frame["requestId"]}));
        (watch.cleanup)();
    }
}
pub fn receive(event: &mut Value) -> bool {
    let callback = CURRENT.with_borrow(|slot| {
        slot.as_ref()
            .filter(|watch| event["requestId"] == watch.frame["requestId"])
            .map(|watch| watch.receive.clone())
    });
    if let Some(update) = callback {
        update(event["result"].take());
        return true;
    }
    false
}
