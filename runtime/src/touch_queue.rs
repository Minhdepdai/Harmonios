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

const CAPACITY: usize = 256;

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TouchEvent {
    pub kind: i32,
    pub pointer_id: i32,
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
        let mut events = self.events.lock().unwrap_or_else(|e| e.into_inner());
        if event.kind == 2 {
            // Coalesce consecutive Move events for the same pointer even when
            // interleaved with other fingers' events, stopping if a phase
            // transition (Down/Up/Cancel) for this pointer lies ahead.
            let mut replaced = false;
            for existing in events.iter_mut().rev() {
                if existing.pointer_id == event.pointer_id {
                    if existing.kind == 2 {
                        *existing = event;
                        replaced = true;
                    }
                    break;
                }
            }
            if !replaced {
                if events.len() == CAPACITY {
                    if let Some(pos) = events.iter().position(|e| e.kind == 2) {
                        events.remove(pos);
                    } else {
                        events.pop_front();
                    }
                }
                events.push_back(event);
            }
        } else {
            if events.len() == CAPACITY {
                // Never drop Down/Up/Cancel if an expendable Move can be evicted.
                if let Some(pos) = events.iter().position(|e| e.kind == 2) {
                    events.remove(pos);
                } else {
                    events.pop_front();
                }
            }
            events.push_back(event);
        }
        self.pending.store(true, Ordering::Release);
    }

    pub fn pop(&self) -> Option<TouchEvent> {
        let mut events = self.events.lock().unwrap_or_else(|e| e.into_inner());
        let event = events.pop_front();
        self.pending.store(!events.is_empty(), Ordering::Release);
        event
    }

    pub fn front(&self) -> Option<TouchEvent> {
        self.events
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .front()
            .copied()
    }

    pub fn len(&self) -> usize {
        self.events.lock().unwrap_or_else(|e| e.into_inner()).len()
    }

    pub fn is_empty(&self) -> bool {
        self.events
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_empty()
    }

    pub fn clear(&self) {
        let mut events = self.events.lock().unwrap_or_else(|e| e.into_inner());
        events.clear();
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
        event_with_id(kind, 0, timestamp_ns)
    }

    fn event_with_id(kind: i32, pointer_id: i32, timestamp_ns: u64) -> TouchEvent {
        TouchEvent {
            kind,
            pointer_id,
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
    fn coalesces_interleaved_multitouch_moves_per_pointer_without_dropping_up() {
        let queue = TouchQueue::default();
        queue.push(event_with_id(0, 0, 1));
        queue.push(event_with_id(2, 0, 2));
        queue.push(event_with_id(0, 1, 3));
        queue.push(event_with_id(2, 1, 4));
        queue.push(event_with_id(2, 0, 5));
        queue.push(event_with_id(2, 1, 6));
        queue.push(event_with_id(1, 0, 7));
        assert_eq!(queue.pop(), Some(event_with_id(0, 0, 1)));
        assert_eq!(queue.pop(), Some(event_with_id(2, 0, 5)));
        assert_eq!(queue.pop(), Some(event_with_id(0, 1, 3)));
        assert_eq!(queue.pop(), Some(event_with_id(2, 1, 6)));
        assert_eq!(queue.pop(), Some(event_with_id(1, 0, 7)));
        assert_eq!(queue.pop(), None);
    }

    #[test]
    fn bounded_queue_drops_oldest_and_peek_does_not_consume() {
        let queue = TouchQueue::default();
        for timestamp in 0..=(CAPACITY as u64) {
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
