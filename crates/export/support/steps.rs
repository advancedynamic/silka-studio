//! Runs the steps of an event one after another.
//!
//! Saving a record or asking a question takes a while, and the window must keep
//! moving meanwhile. An event is therefore an `async fn`: at every `.await` the
//! window goes on, and the event continues when the answer is there. Everything
//! here happens on the thread of the window; slow work goes to another thread
//! through `Ui::background`.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::Arc;
use std::task::{Context, Poll, Wake, Waker};

type Steps = Pin<Box<dyn Future<Output = ()>>>;

thread_local! {
    static WAITING: RefCell<HashMap<u64, Steps>> = RefCell::new(HashMap::new());
    static NEXT: Cell<u64> = const { Cell::new(0) };
}

/// Starts the steps now and lets them continue by themselves.
pub fn start(steps: impl Future<Output = ()> + 'static) {
    let id = NEXT.get();
    NEXT.set(id + 1);
    WAITING.with(|waiting| waiting.borrow_mut().insert(id, Box::pin(steps)));
    go_on(id);
}

fn go_on(id: u64) {
    // Taken out while it runs, because a step may start another event.
    let Some(mut steps) = WAITING.with(|waiting| waiting.borrow_mut().remove(&id)) else {
        return;
    };
    let waker = Waker::from(Arc::new(GoOn(id)));
    if steps
        .as_mut()
        .poll(&mut Context::from_waker(&waker))
        .is_pending()
    {
        WAITING.with(|waiting| waiting.borrow_mut().insert(id, steps));
    }
}

struct GoOn(u64);

impl Wake for GoOn {
    fn wake(self: Arc<Self>) {
        go_on(self.0);
    }
}

struct Slot<T> {
    value: Option<T>,
    /// The other half is gone, so nothing will come any more.
    closed: bool,
    waker: Option<Waker>,
}

/// Gives an answer to the event that waits for it.
pub struct Reply<T>(Rc<RefCell<Slot<T>>>);

/// The answer to wait for; `None` when nobody is going to give one.
pub struct Answer<T>(Rc<RefCell<Slot<T>>>);

pub fn answer<T>() -> (Reply<T>, Answer<T>) {
    let slot = Rc::new(RefCell::new(Slot {
        value: None,
        closed: false,
        waker: None,
    }));
    (Reply(slot.clone()), Answer(slot))
}

impl<T> Reply<T> {
    pub fn send(self, value: T) {
        self.0.borrow_mut().value = Some(value);
        // Dropping it continues the event.
    }
}

impl<T> Drop for Reply<T> {
    fn drop(&mut self) {
        let waker = {
            let mut slot = self.0.borrow_mut();
            slot.closed = true;
            slot.waker.take()
        };
        if let Some(waker) = waker {
            waker.wake();
        }
    }
}

impl<T> Future for Answer<T> {
    type Output = Option<T>;

    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Option<T>> {
        let mut slot = self.0.borrow_mut();
        if slot.closed {
            return Poll::Ready(slot.value.take());
        }
        slot.waker = Some(context.waker().clone());
        Poll::Pending
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_wait_for_their_answers_in_order() {
        let log = Rc::new(RefCell::new(Vec::new()));
        let (first, first_answer) = answer();
        let (second, second_answer) = answer::<&str>();
        let out = log.clone();
        start(async move {
            out.borrow_mut().push("started");
            let first = first_answer.await.unwrap_or("nothing");
            out.borrow_mut().push(first);
            let second = second_answer.await.unwrap_or("nothing");
            out.borrow_mut().push(second);
        });
        assert_eq!(*log.borrow(), ["started"]);
        first.send("one");
        assert_eq!(*log.borrow(), ["started", "one"]);
        drop(second);
        assert_eq!(*log.borrow(), ["started", "one", "nothing"]);
    }
}
