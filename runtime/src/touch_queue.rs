//! Host-produced, guest-main-consumed touch events.
//!
//! Scene-source readiness and process wakeups remain in the C++ session bridge,
//! which serializes those operations with source registration.

use std::{
    collections::VecDeque,
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
};

const CAPACITY: usize = 64;

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TouchEvent {
    pub kind: i32,
    pub x: f64,
    pub y: f64,
    pub timestamp_ns: u64,
}

#[derive(Default)]
pub struct TouchQueue {
    events: Mutex<VecDeque<TouchEvent>>,
    pending: AtomicBool,
}

impl TouchQueue {
    pub fn push(&self, event: TouchEvent) {
        let mut events = self.events.lock().unwrap();
        if event.kind == 2 && events.back().is_some_and(|last| last.kind == 2) {
            *events.back_mut().unwrap() = event;
        } else {
            if events.len() == CAPACITY {
                events.pop_front();
            }
            events.push_back(event);
        }
        self.pending.store(true, Ordering::Release);
    }

    pub fn pop(&self) -> Option<TouchEvent> {
        let mut events = self.events.lock().unwrap();
        let event = events.pop_front();
        self.pending.store(!events.is_empty(), Ordering::Release);
        event
    }

    pub fn front(&self) -> Option<TouchEvent> {
        self.events.lock().unwrap().front().copied()
    }

    pub fn len(&self) -> usize {
        self.events.lock().unwrap().len()
    }

    pub fn clear(&self) {
        self.events.lock().unwrap().clear();
        self.pending.store(false, Ordering::Release);
    }

    pub fn has_pending(&self) -> bool {
        self.pending.load(Ordering::Acquire)
    }
}

#[no_mangle]
pub extern "C" fn hm_touch_queue_create() -> *mut TouchQueue {
    Box::into_raw(Box::new(TouchQueue::default()))
}

/// # Safety
/// `queue` must be a live pointer returned by `hm_touch_queue_create`. The
/// owner must stop producers and consumers before destroying it.
#[no_mangle]
pub unsafe extern "C" fn hm_touch_queue_destroy(queue: *mut TouchQueue) {
    if !queue.is_null() {
        drop(Box::from_raw(queue));
    }
}

/// # Safety
/// `queue` must remain alive for this call.
#[no_mangle]
pub unsafe extern "C" fn hm_touch_queue_push(queue: *mut TouchQueue, event: TouchEvent) {
    if let Some(queue) = queue.as_ref() {
        queue.push(event);
    }
}

/// # Safety
/// `queue` must remain alive and `event` must be writable.
#[no_mangle]
pub unsafe extern "C" fn hm_touch_queue_pop(
    queue: *mut TouchQueue,
    event: *mut TouchEvent,
) -> bool {
    let (Some(queue), Some(event)) = (queue.as_ref(), event.as_mut()) else {
        return false;
    };
    let Some(value) = queue.pop() else {
        return false;
    };
    *event = value;
    true
}

/// # Safety
/// `queue` must remain alive and `event` must be writable.
#[no_mangle]
pub unsafe extern "C" fn hm_touch_queue_front(
    queue: *mut TouchQueue,
    event: *mut TouchEvent,
) -> bool {
    let (Some(queue), Some(event)) = (queue.as_ref(), event.as_mut()) else {
        return false;
    };
    let Some(value) = queue.front() else {
        return false;
    };
    *event = value;
    true
}

/// # Safety
/// `queue` must remain alive for this call.
#[no_mangle]
pub unsafe extern "C" fn hm_touch_queue_clear(queue: *mut TouchQueue) {
    if let Some(queue) = queue.as_ref() {
        queue.clear();
    }
}

/// # Safety
/// `queue` must remain alive for this call.
#[no_mangle]
pub unsafe extern "C" fn hm_touch_queue_has_pending(queue: *const TouchQueue) -> bool {
    queue.as_ref().is_some_and(TouchQueue::has_pending)
}

/// # Safety
/// `queue` must remain alive for this call.
#[no_mangle]
pub unsafe extern "C" fn hm_touch_queue_len(queue: *const TouchQueue) -> usize {
    queue.as_ref().map_or(0, TouchQueue::len)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(kind: i32, timestamp_ns: u64) -> TouchEvent {
        TouchEvent {
            kind,
            x: 10.0,
            y: 20.0,
            timestamp_ns,
        }
    }

    #[test]
    fn preserves_fifo_and_pending_state() {
        let queue = TouchQueue::default();
        assert!(!queue.has_pending());
        assert_eq!(queue.pop(), None);
        queue.push(event(0, 1));
        queue.push(event(3, 2));
        assert_eq!(queue.pop(), Some(event(0, 1)));
        assert!(queue.has_pending());
        assert_eq!(queue.pop(), Some(event(3, 2)));
        assert!(!queue.has_pending());
    }

    #[test]
    fn coalesces_only_consecutive_moved_events() {
        let queue = TouchQueue::default();
        queue.push(event(2, 1));
        queue.push(event(2, 2));
        queue.push(event(0, 3));
        queue.push(event(2, 4));
        assert_eq!(queue.pop().unwrap().timestamp_ns, 2);
        assert_eq!(queue.pop().unwrap().timestamp_ns, 3);
        assert_eq!(queue.pop().unwrap().timestamp_ns, 4);
    }

    #[test]
    fn bounded_queue_drops_oldest_and_peek_does_not_consume() {
        let queue = TouchQueue::default();
        for timestamp in 0..65 {
            queue.push(event(0, timestamp));
        }
        assert_eq!(queue.front(), Some(event(0, 1)));
        assert_eq!(queue.len(), CAPACITY);
        assert_eq!(queue.pop(), Some(event(0, 1)));
        queue.clear();
        assert!(!queue.has_pending());
        assert_eq!(queue.front(), None);
    }
}
