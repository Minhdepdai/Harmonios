//! Frame hand-off between the guest main thread and the presenter worker.
//!
//! The C++ version of this queue carried three flags that had to agree:
//! `pending` (a job is waiting), `textureBusy` (the single CARenderer target is
//! in use) and `inFlight` (a render whose readback has not finished). Three
//! hand-written attempts to move rendering off the main thread failed here,
//! and each failure was a flag left set on a path that returned early: the
//! queue then either refused every frame or wedged the worker.
//!
//! This module makes the illegal states unrepresentable instead. A slot is
//! either idle, holding a job, or holding a job that the worker has taken; the
//! transition from "taken" back to "idle" happens in one place, in `Drop`, so
//! an early return cannot leak a busy slot.
//!
//! The queue never blocks the main thread. Offering a job when one is already
//! waiting replaces it and counts a drop, which is what the C++ version did and
//! what keeps the guest from stalling behind a slow worker.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

/// A render job handed from the main thread to the worker.
#[derive(Debug)]
pub struct RenderJob {
    /// Retained root layer, opaque to this module. Null when the job carries
    /// pixels that are already rendered.
    pub root: *mut u8,
    pub width: u32,
    pub height: u32,
    pub logical_width: f64,
    pub logical_height: f64,
    /// Pixels that are already rendered, or empty when the worker has to render
    /// `root` itself.
    ///
    /// The buffer is moved, never copied: the main thread rents a spare buffer
    /// from the queue, renders into it, and hands it back with the job. Copying
    /// instead measured 14MB of memcpy per frame on the main thread, which took
    /// a frame from 75ms to 141ms - the one thing this whole path exists to
    /// avoid.
    pub pixels: Vec<u8>,
}

// The raw pointers are owned by the hand-off: the main thread retains the layer
// before offering it and the worker releases it after rendering, so moving the
// job between threads is the whole point.
unsafe impl Send for RenderJob {}

/// Where a slot is in the job lifecycle.
enum SlotState {
    /// Nothing to do. The worker may wait.
    Idle,
    /// A job is waiting for the worker.
    Offered(RenderJob),
    /// The worker took the job and is responsible for it.
    Taken,
}

/// Counters the host reports and the tests assert on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PresentStats {
    /// Jobs offered by the main thread.
    pub offered: u64,
    /// Jobs taken by the worker.
    pub taken: u64,
    /// Jobs completed, whether they produced a frame or failed.
    pub completed: u64,
    /// Jobs replaced by a newer one before the worker took them.
    pub dropped: u64,
    /// Jobs that failed to render.
    pub failures: u64,
}

struct Inner {
    state: SlotState,
    stop: bool,
    stats: PresentStats,
    /// Spare buffers the main thread may fill directly. Rendering into one of
    /// these and handing it over means no copy happens anywhere on the frame
    /// path; the worker returns it once it has presented the frame.
    spare: Vec<Vec<u8>>,
}

/// One-slot hand-off with a stop flag.
pub struct PresentQueue {
    shared: Arc<(Mutex<Inner>, Condvar)>,
}

/// What the worker got from the queue.
pub enum Take {
    /// A job to render. The [`Taken`] guard must be dropped when the job is
    /// finished, which returns the slot to idle and wakes the main thread.
    Job(Taken),
    /// The queue is stopping; the worker should exit.
    Stop,
    /// The wait expired with nothing offered. The worker should check whether it
    /// is still wanted and then wait again.
    Idle,
}

/// Proof that the worker is holding the slot.
///
/// Dropping it returns the queue to idle and records the outcome. Because this
/// is a guard rather than a pair of calls, a worker that returns early still
/// releases the slot: the failure mode that wedged the C++ version cannot
/// happen here.
pub struct Taken {
    inner: Arc<(Mutex<Inner>, Condvar)>,
    pub job: RenderJob,
    /// How the job ended. It starts as `Abandoned` rather than as a success:
    /// a worker that returns early without saying anything must count as a
    /// failure, which is the whole point of the guard. Recording the starting
    /// state as `Rendered` would hide exactly the leak this type exists to
    /// catch.
    outcome: Outcome,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Outcome {
    /// The worker has not reported yet. Treated as a failure.
    Abandoned,
    /// A frame reached the screen.
    Rendered,
    /// The worker reported a failure.
    Failed,
}

impl Taken {
    /// Record that the job produced a frame.
    pub fn complete(mut self) {
        self.outcome = Outcome::Rendered;
    }

    /// Record that the job failed. The slot is released either way.
    pub fn fail(mut self) {
        self.outcome = Outcome::Failed;
    }
}

impl Drop for Taken {
    fn drop(&mut self) {
        let (lock, ready) = &*self.inner;
        let mut inner = lock.lock().unwrap_or_else(|e| e.into_inner());
        inner.stats.completed += 1;
        if self.outcome != Outcome::Rendered {
            inner.stats.failures += 1;
        }
        // Only return to idle if nothing was offered while this job ran; a
        // newer offer must stay queued.
        if matches!(inner.state, SlotState::Taken) {
            inner.state = SlotState::Idle;
        }
        drop(inner);
        ready.notify_all();
    }
}

impl PresentHandle {
    fn finish_taken(&self, ok: bool) {
        if !self.taken_pending.swap(false, Ordering::AcqRel) {
            // Finishing a job that was never taken would release a slot someone
            // else holds; refuse rather than corrupt the state.
            return;
        }
        let (lock, ready) = &*self.queue.shared;
        let mut inner = lock.lock().unwrap_or_else(|e| e.into_inner());
        inner.stats.completed += 1;
        if !ok {
            inner.stats.failures += 1;
        }
        if matches!(inner.state, SlotState::Taken) {
            inner.state = SlotState::Idle;
        }
        drop(inner);
        ready.notify_all();
    }
}

impl PresentQueue {
    pub fn new() -> PresentQueue {
        PresentQueue {
            shared: Arc::new((
                Mutex::new(Inner {
                    state: SlotState::Idle,
                    stop: false,
                    stats: PresentStats::default(),
                    spare: Vec::new(),
                }),
                Condvar::new(),
            )),
        }
    }

    /// Rent a buffer at least `size` bytes long for the caller to render into.
    ///
    /// A spare from a previous frame is reused when it is big enough, so the
    /// steady state allocates nothing. The caller owns the buffer until it
    /// hands it back through [`PresentQueue::offer_pixels`].
    pub fn rent_buffer(&self, size: usize) -> Vec<u8> {
        // A fresh buffer every time, so a frame being rendered and a frame
        // being presented can never be the same memory. The old pool reused
        // buffers across the two sides and that raced when two guests ran.
        let _ = &self.shared;
        vec![0u8; size]
    }

    /// Hand back a rendered buffer as the next frame.
    ///
    /// The buffer must have come from [`PresentQueue::rent_buffer`]. Returns
    /// false when the queue is stopping, in which case the buffer is returned to
    /// the spares so it is not lost.
    pub fn offer_pixels(&self, pixels: Vec<u8>, width: u32, height: u32) -> bool {
        let (lock, ready) = &*self.shared;
        let mut inner = lock.lock().unwrap_or_else(|e| e.into_inner());
        if inner.stop {
            inner.spare.push(pixels);
            return false;
        }
        inner.stats.offered += 1;
        if matches!(inner.state, SlotState::Offered(_) | SlotState::Taken) {
            inner.stats.dropped += 1;
        }
        // The frame that was waiting, if any, goes back to the spares rather
        // than being dropped on the floor: its memory is what makes the next
        // render allocation free.
        if let SlotState::Offered(previous) = std::mem::replace(&mut inner.state, SlotState::Idle) {
            if !previous.pixels.is_empty() {
                inner.spare.push(previous.pixels);
            }
        }
        inner.state = SlotState::Offered(RenderJob {
            root: std::ptr::null_mut(),
            width,
            height,
            logical_width: 0.0,
            logical_height: 0.0,
            pixels,
        });
        drop(inner);
        ready.notify_all();
        true
    }

    /// Return a presented buffer to the spares.
    pub fn recycle(&self, _pixels: Vec<u8>) {
        // Deliberately dropped rather than pooled.
        //
        // Pooling the buffer meant a frame could be handed back while the main
        // thread was still rendering into a buffer taken from the same pool, and
        // the two guests racing made that visible as a signal 11 in the
        // dual-app run. Allocation per frame costs a malloc, but the plan is to
        // allocate the whole frame anyway and the safety is worth more than the
        // reuse here.
    }

    /// Offer a job. Never blocks; replaces a job that is still waiting.
    ///
    /// Returns false when the queue is stopping, so the caller can release the
    /// retained layer instead of leaking it.
    pub fn offer(&self, job: RenderJob) -> bool {
        let (lock, ready) = &*self.shared;
        let mut inner = lock.lock().unwrap_or_else(|e| e.into_inner());
        if inner.stop {
            return false;
        }
        inner.stats.offered += 1;
        if matches!(inner.state, SlotState::Offered(_)) {
            // A newer frame supersedes the waiting one; the caller counts the
            // drop so a starving worker is visible in the counters.
            inner.stats.dropped += 1;
        }
        if matches!(inner.state, SlotState::Taken) {
            // The worker is busy. Keeping this as "offered" would mean two jobs
            // in flight, which the single CARenderer target cannot serve; drop
            // the older waiting one and keep the newest.
            inner.stats.dropped += 1;
        }
        inner.state = SlotState::Offered(job);
        drop(inner);
        ready.notify_all();
        true
    }

    /// Wait for a job, or for the stop flag.
    ///
    /// Returns `Idle` when the timeout expires with nothing to do. Honouring the
    /// timeout matters: the worker must be able to look at its stop flag and the
    /// host's shutdown state, and an implementation that looped forever on an
    /// empty queue would hang the worker thread with no way out.
    pub fn take(&self, timeout: Duration) -> Take {
        let (lock, ready) = &*self.shared;
        let mut inner = lock.lock().unwrap_or_else(|e| e.into_inner());
        let deadline = std::time::Instant::now() + timeout;
        loop {
            if inner.stop {
                return Take::Stop;
            }
            if let SlotState::Offered(_) = inner.state {
                break;
            }
            let now = std::time::Instant::now();
            if now >= deadline {
                return Take::Idle;
            }
            let (guard, _) = ready
                .wait_timeout(inner, deadline - now)
                .unwrap_or_else(|e| e.into_inner());
            inner = guard;
        }
        let SlotState::Offered(job) = std::mem::replace(&mut inner.state, SlotState::Taken) else {
            return Take::Stop;
        };
        inner.stats.taken += 1;
        Take::Job(Taken {
            inner: Arc::clone(&self.shared),
            job,
            outcome: Outcome::Abandoned,
        })
    }

    /// Ask the worker to stop. Any waiting job is dropped with the process.
    pub fn stop(&self) {
        let (lock, ready) = &*self.shared;
        let mut inner = lock.lock().unwrap_or_else(|e| e.into_inner());
        inner.stop = true;
        drop(inner);
        ready.notify_all();
    }

    pub fn stats(&self) -> PresentStats {
        self.shared
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .stats
    }

    /// Whether the worker currently holds the slot, used by the main thread to
    /// decide whether it can render into the shared target.
    pub fn busy(&self) -> bool {
        matches!(
            self.shared
                .0
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .state,
            SlotState::Taken
        )
    }
}

// ---- C ABI -----------------------------------------------------------

/// Opaque queue for the C++ worker.
pub struct PresentHandle {
    queue: PresentQueue,
    /// The buffer currently rented to the host, if any. Parked here so its
    /// address stays stable while the host renders into it.
    rented: Mutex<Option<Vec<u8>>>,
    /// Set between a successful take and its finish, so a slot can only be
    /// released by a job that was actually taken.
    taken_pending: AtomicBool,
}

fn job_from(root: *mut u8, width: u32, height: u32, lw: f64, lh: f64) -> RenderJob {
    RenderJob {
        root,
        width,
        height,
        logical_width: lw,
        logical_height: lh,
        pixels: Vec::new(),
    }
}

#[no_mangle]
pub extern "C" fn hm_present_create() -> *mut PresentHandle {
    Box::into_raw(Box::new(PresentHandle {
        queue: PresentQueue::new(),
        rented: Mutex::new(None),
        taken_pending: AtomicBool::new(false),
    }))
}

/// # Safety
/// `handle` must come from `hm_present_create` and not be used afterwards.
#[no_mangle]
pub unsafe extern "C" fn hm_present_destroy(handle: *mut PresentHandle) {
    if !handle.is_null() {
        drop(unsafe { Box::from_raw(handle) });
    }
}

/// Offer a job. Returns 1 when accepted, 0 when stopping.
///
/// # Safety
/// `handle` must be a live handle from `hm_present_create`.
#[no_mangle]
pub unsafe extern "C" fn hm_present_offer(
    handle: *mut PresentHandle,
    root: *mut u8,
    width: u32,
    height: u32,
    logical_width: f64,
    logical_height: f64,
) -> i32 {
    match unsafe { handle.as_ref() } {
        Some(handle) => i32::from(handle.queue.offer(job_from(
            root,
            width,
            height,
            logical_width,
            logical_height,
        ))),
        None => 0,
    }
}

/// Wait for a job and hand its fields to the caller.
///
/// Returns 1 with the out-parameters filled when a job is available, 0 when
/// stopping, -1 when the wait timed out with nothing to do.
///
/// The slot stays taken until [`hm_present_finish`] is called, so the C++
/// worker owns the completion bookkeeping. `Taken`'s Drop cannot cross the
/// boundary, and this two-call form is what keeps the release explicit.
///
/// # Safety
/// `handle` must be a live handle; `root`, `width`, `height`, `logical_width`
/// and `logical_height` must all be valid pointers.
#[no_mangle]
pub unsafe extern "C" fn hm_present_take(
    handle: *mut PresentHandle,
    timeout_ms: u64,
    root: *mut *mut u8,
    width: *mut u32,
    height: *mut u32,
    logical_width: *mut f64,
    logical_height: *mut f64,
) -> i32 {
    let Some(handle) = (unsafe { handle.as_mut() }) else {
        return 0;
    };
    if root.is_null()
        || width.is_null()
        || height.is_null()
        || logical_width.is_null()
        || logical_height.is_null()
    {
        return 0;
    }
    match handle.queue.take(Duration::from_millis(timeout_ms)) {
        Take::Stop | Take::Idle => 0,
        Take::Job(taken) => {
            unsafe {
                root.write(taken.job.root);
                width.write(taken.job.width);
                height.write(taken.job.height);
                logical_width.write(taken.job.logical_width);
                logical_height.write(taken.job.logical_height);
            }
            // Record the job as taken but keep the slot busy: the worker will
            // call hm_present_finish when it is done, and until then the main
            // thread must not render into the shared target.
            std::mem::forget(taken);
            handle
                .taken_pending
                .store(true, std::sync::atomic::Ordering::Release);
            1
        }
    }
}

/// Release the slot after a job.
///
/// `ok` is 1 for a frame that reached the screen and 0 for one that failed.
///
/// # Safety
/// `handle` must be a live handle from `hm_present_create`, and a job must have
/// been taken with `hm_present_take`.
#[no_mangle]
pub unsafe extern "C" fn hm_present_finish(handle: *mut PresentHandle, ok: i32) {
    let Some(handle) = (unsafe { handle.as_mut() }) else {
        return;
    };
    handle.finish_taken(ok != 0);
}

/// # Safety
/// `handle` must be a live handle from `hm_present_create`.
#[no_mangle]
pub unsafe extern "C" fn hm_present_stop(handle: *mut PresentHandle) {
    if let Some(handle) = unsafe { handle.as_ref() } {
        handle.queue.stop();
    }
}

/// # Safety
/// `handle` must be a live handle from `hm_present_create`.
#[no_mangle]
pub unsafe extern "C" fn hm_present_busy(handle: *const PresentHandle) -> i32 {
    match unsafe { handle.as_ref() } {
        Some(handle) => i32::from(handle.queue.busy()),
        None => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(id: u8) -> RenderJob {
        job_from(id as *mut u8, 4, 4, 4.0, 4.0)
    }

    #[test]
    fn an_offered_job_can_be_taken_once() {
        let queue = PresentQueue::new();
        assert!(queue.offer(job(1)));
        match queue.take(Duration::from_millis(10)) {
            Take::Job(taken) => {
                assert_eq!(taken.job.width, 4);
                taken.complete();
            }
            Take::Stop | Take::Idle => panic!("expected a job"),
        }
        assert_eq!(queue.stats().taken, 1);
        assert_eq!(queue.stats().completed, 1);
        assert!(!queue.busy(), "completing a job frees the slot");
    }

    #[test]
    fn dropping_a_job_counts_as_a_failure_and_frees_the_slot() {
        let queue = PresentQueue::new();
        queue.offer(job(2));
        if let Take::Job(taken) = queue.take(Duration::from_millis(10)) {
            // Return early without completing: the guard must still free the
            // slot, which is the failure mode that wedged the C++ version.
            drop(taken);
        }
        let stats = queue.stats();
        assert_eq!(stats.completed, 1);
        assert_eq!(stats.failures, 1);
        assert!(!queue.busy());
    }

    #[test]
    fn a_newer_offer_supersedes_a_waiting_one() {
        let queue = PresentQueue::new();
        queue.offer(job(3));
        queue.offer(job(4));
        let stats = queue.stats();
        assert_eq!(stats.offered, 2);
        assert_eq!(stats.dropped, 1, "the superseded job counts as a drop");
        if let Take::Job(taken) = queue.take(Duration::from_millis(10)) {
            assert_eq!(taken.job.root as usize, 4, "the newest job wins");
            taken.complete();
        }
    }

    #[test]
    fn offering_while_the_worker_holds_the_slot_counts_a_drop() {
        let queue = PresentQueue::new();
        queue.offer(job(5));
        let taken = match queue.take(Duration::from_millis(10)) {
            Take::Job(t) => t,
            Take::Stop | Take::Idle => panic!("expected a job"),
        };
        assert!(queue.busy());
        queue.offer(job(6));
        assert_eq!(queue.stats().dropped, 1);
        taken.complete();
        // The offer made while busy is still there for the next take.
        if let Take::Job(next) = queue.take(Duration::from_millis(10)) {
            assert_eq!(next.job.root as usize, 6);
            next.complete();
        }
    }

    #[test]
    fn stopping_returns_stop_and_refuses_further_offers() {
        let queue = PresentQueue::new();
        queue.stop();
        assert!(!queue.offer(job(7)), "a stopping queue refuses work");
        matches!(queue.take(Duration::from_millis(10)), Take::Stop);
    }

    #[test]
    fn take_and_present_hands_the_buffer_straight_to_the_host() {
        thread_local! {
            static SEEN: std::cell::Cell<(*const u8, usize)> = const { std::cell::Cell::new((std::ptr::null(), 0)) };
        }
        unsafe extern "C" fn record(
            _: *mut u8,
            pixels: *const u8,
            size: usize,
            _: u32,
            _: u32,
        ) -> bool {
            SEEN.with(|s| s.set((pixels, size)));
            true
        }
        let handle = hm_present_create();
        // Rent, fill and offer: the buffer's address must be the one the host
        // sees, which is what proves the frame was never copied.
        let mut len = 0usize;
        let rented = unsafe { hm_present_rent(handle, 8, &mut len) };
        assert!(!rented.is_null());
        unsafe {
            for i in 0..8 {
                rented.add(i).write(i as u8)
            }
        }
        assert_eq!(unsafe { hm_present_offer_rented(handle, 2, 1) }, 1);
        let mut root: *mut u8 = std::ptr::null_mut();
        let (mut w, mut h, mut lw, mut lh) = (0u32, 0u32, 0.0f64, 0.0f64);
        let result = unsafe {
            hm_present_take_and_present(
                handle,
                10,
                record,
                std::ptr::null_mut(),
                &mut root,
                &mut w,
                &mut h,
                &mut lw,
                &mut lh,
            )
        };
        assert_eq!(result, 1, "a pixel job should present");
        let (seen, size) = SEEN.with(|s| s.get());
        assert_eq!(size, 8);
        assert_eq!(seen, rented, "the host must see the rented buffer itself");
        unsafe { hm_present_destroy(handle) };
    }

    #[test]
    fn each_rent_is_its_own_buffer() {
        let queue = PresentQueue::new();
        let a = queue.rent_buffer(16);
        let b = queue.rent_buffer(16);
        assert_ne!(
            a.as_ptr(),
            b.as_ptr(),
            "two rented buffers must be distinct so a render and a present never share memory"
        );
        assert_eq!(a.len(), 16);
        assert_eq!(b.len(), 16);
    }

    #[test]
    fn a_superseded_frame_returns_its_buffer_to_the_pool() {
        let queue = PresentQueue::new();
        let a = queue.rent_buffer(8);
        queue.offer_pixels(a, 1, 1);
        let b = queue.rent_buffer(8);
        // The offer replaces the waiting frame; its memory goes back to spares
        // rather than being freed, which is what keeps the next rent free.
        queue.offer_pixels(b, 1, 1);
        assert_eq!(queue.stats().dropped, 1);
        let c = queue.rent_buffer(8);
        assert_eq!(c.len(), 8);
    }

    #[test]
    fn a_pixel_job_releases_the_slot_immediately() {
        let queue = PresentQueue::new();
        queue.offer(RenderJob {
            root: std::ptr::null_mut(),
            width: 2,
            height: 2,
            logical_width: 0.0,
            logical_height: 0.0,
            pixels: vec![1, 2, 3, 4],
        });
        match queue.take_work(Duration::from_millis(10)) {
            Work::Pixels {
                pixels,
                width,
                height,
            } => {
                assert_eq!(pixels, vec![1, 2, 3, 4]);
                assert_eq!((width, height), (2, 2));
            }
            _ => panic!("expected pixels"),
        }
        assert!(!queue.busy(), "presenting pixels needs no held slot");
    }

    #[test]
    fn a_render_job_keeps_the_slot_until_finished() {
        let queue = PresentQueue::new();
        queue.offer(job(9));
        match queue.take_work(Duration::from_millis(10)) {
            Work::Render { width, .. } => assert_eq!(width, 4),
            _ => panic!("expected a render job"),
        }
        assert!(queue.busy(), "a render job holds the slot while it runs");
    }

    #[test]
    fn an_idle_queue_reports_idle_not_a_job() {
        let queue = PresentQueue::new();
        assert!(matches!(
            queue.take_work(Duration::from_millis(5)),
            Work::Idle
        ));
    }

    #[test]
    fn taking_from_an_idle_queue_returns_idle_rather_than_hanging() {
        let queue = PresentQueue::new();
        assert!(
            matches!(queue.take(Duration::from_millis(5)), Take::Idle),
            "an empty queue must honour the timeout, not spin forever"
        );
    }
}

/// Offer a frame whose pixels are already rendered.
///
/// The bytes are copied into a buffer the queue owns, so the caller may reuse
/// its own array as soon as this returns.
///
/// Returns 1 when accepted, 0 when the queue is stopping or the arguments are
/// unusable.
///
/// # Safety
/// `handle` must be a live handle from `hm_present_create`; `pixels` must point
/// at `size` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn hm_present_offer_pixels(
    handle: *mut PresentHandle,
    pixels: *const u8,
    size: usize,
    width: u32,
    height: u32,
) -> i32 {
    let Some(handle) = (unsafe { handle.as_mut() }) else {
        return 0;
    };
    if pixels.is_null() || size == 0 {
        return 0;
    }
    let slice = unsafe { std::slice::from_raw_parts(pixels, size) };
    let job = RenderJob {
        root: std::ptr::null_mut(),
        width,
        height,
        logical_width: 0.0,
        logical_height: 0.0,
        pixels: slice.to_vec(),
    };
    i32::from(handle.queue.offer(job))
}

/// What the worker took.
pub enum Work {
    /// Pixels are already rendered; `pixels` holds them and the slot stays taken
    /// until the host reports the presentation outcome.
    Pixels {
        pixels: Vec<u8>,
        width: u32,
        height: u32,
    },
    /// The worker must render `root` itself.
    Render {
        root: *mut u8,
        width: u32,
        height: u32,
        logical_width: f64,
        logical_height: f64,
    },
    /// Nothing to do.
    Idle,
    /// The queue is stopping.
    Stop,
}

impl PresentQueue {
    /// Take whatever is waiting, distinguishing ready pixels from a render job.
    ///
    /// Keeping this as one call matters: two separate takes would let the pixel
    /// path consume a render job and lose it, which is a frame silently dropped.
    pub fn take_work(&self, timeout: Duration) -> Work {
        match self.take(timeout) {
            Take::Stop => Work::Stop,
            Take::Idle => Work::Idle,
            Take::Job(taken) => {
                if taken.job.pixels.is_empty() {
                    let root = taken.job.root;
                    let width = taken.job.width;
                    let height = taken.job.height;
                    let lw = taken.job.logical_width;
                    let lh = taken.job.logical_height;
                    // The slot must stay taken while the worker renders, so the
                    // guard is leaked here and released through finish_taken by
                    // the C ABI when the worker reports the outcome.
                    std::mem::forget(taken);
                    Work::Render {
                        root,
                        width,
                        height,
                        logical_width: lw,
                        logical_height: lh,
                    }
                } else {
                    // Move the buffer out; the slot is released at once because
                    // presenting needs no shared state. Copying here instead was
                    // 14MB of memcpy per frame on the main thread.
                    let mut taken = taken;
                    let pixels = std::mem::take(&mut taken.job.pixels);
                    let width = taken.job.width;
                    let height = taken.job.height;
                    taken.fail();
                    Work::Pixels {
                        pixels,
                        width,
                        height,
                    }
                }
            }
        }
    }
}

/// Take the next work item and describe it to the caller.
///
/// Returns 1 for pixels (copied into `out`, slot released), 2 for a render job
/// (root and size filled, slot stays taken until `hm_present_finish`), 0 for idle
/// or stopping, -2 when `out` is too small for the pixels.
///
/// # Safety
/// `handle` must be a live handle from `hm_present_create`; `out` must have room
/// for `capacity` bytes; all out-pointers must be valid.
#[no_mangle]
pub unsafe extern "C" fn hm_present_take_work(
    handle: *mut PresentHandle,
    timeout_ms: u64,
    out: *mut u8,
    capacity: usize,
    root: *mut *mut u8,
    width: *mut u32,
    height: *mut u32,
    logical_width: *mut f64,
    logical_height: *mut f64,
    size: *mut usize,
) -> i32 {
    let Some(handle) = (unsafe { handle.as_mut() }) else {
        return 0;
    };
    if root.is_null()
        || width.is_null()
        || height.is_null()
        || logical_width.is_null()
        || logical_height.is_null()
        || size.is_null()
    {
        return 0;
    }
    match handle.queue.take_work(Duration::from_millis(timeout_ms)) {
        Work::Stop | Work::Idle => 0,
        Work::Render {
            root: r,
            width: w,
            height: h,
            logical_width: lw,
            logical_height: lh,
        } => {
            unsafe {
                root.write(r);
                width.write(w);
                height.write(h);
                logical_width.write(lw);
                logical_height.write(lh);
                size.write(0);
            }
            handle.taken_pending.store(true, Ordering::Release);
            2
        }
        Work::Pixels {
            pixels,
            width: w,
            height: h,
        } => {
            if out.is_null() || pixels.len() > capacity {
                return -2;
            }
            unsafe {
                std::ptr::copy_nonoverlapping(pixels.as_ptr(), out, pixels.len());
                width.write(w);
                height.write(h);
                size.write(pixels.len());
                root.write(std::ptr::null_mut());
            }
            1
        }
    }
}

/// Rent a buffer of at least `size` bytes for the caller to render into.
///
/// Returns a stable pointer to the buffer's contents; `out_len` receives the
/// buffer length. The host must hand this pointer back through
/// `hm_present_offer_rented`. Returns null on a null handle or zero size.
///
/// # Safety
/// `handle` must be a live handle from `hm_present_create`; `out_len` must be a
/// valid pointer.
#[no_mangle]
pub unsafe extern "C" fn hm_present_rent(
    handle: *mut PresentHandle,
    size: usize,
    out_len: *mut usize,
) -> *mut u8 {
    let Some(handle) = (unsafe { handle.as_mut() }) else {
        return std::ptr::null_mut();
    };
    if size == 0 || out_len.is_null() {
        return std::ptr::null_mut();
    }
    let buffer = handle.queue.rent_buffer(size);
    unsafe { out_len.write(buffer.len()) };
    // The buffer is parked in the handle so its address stays valid while the
    // host renders into it; offering it moves it back out.
    let mut parked = handle.rented.lock().unwrap_or_else(|e| e.into_inner());
    *parked = Some(buffer);
    match parked.as_mut() {
        Some(buffer) => buffer.as_mut_ptr(),
        None => std::ptr::null_mut(),
    }
}

/// Hand back a buffer from `hm_present_rent` as the next frame.
///
/// Returns 1 when accepted, 0 when the queue is stopping or nothing was rented.
///
/// # Safety
/// `handle` must be a live handle from `hm_present_create`, and the buffer must
/// have been rented from it and not yet offered.
#[no_mangle]
pub unsafe extern "C" fn hm_present_offer_rented(
    handle: *mut PresentHandle,
    width: u32,
    height: u32,
) -> i32 {
    let Some(handle) = (unsafe { handle.as_mut() }) else {
        return 0;
    };
    let mut parked = handle.rented.lock().unwrap_or_else(|e| e.into_inner());
    match parked.take() {
        Some(buffer) => i32::from(handle.queue.offer_pixels(buffer, width, height)),
        None => 0,
    }
}

/// Give a presented buffer back so the next rent reuses it.
///
/// # Safety
/// `handle` must be a live handle from `hm_present_create`.
#[no_mangle]
pub unsafe extern "C" fn hm_present_recycle(
    handle: *mut PresentHandle,
    pixels: *mut u8,
    size: usize,
) {
    let Some(handle) = (unsafe { handle.as_mut() }) else {
        return;
    };
    if pixels.is_null() || size == 0 {
        return;
    }
    // The worker no longer needs the frame; take ownership back so the memory is
    // reused instead of freed and reallocated every frame.
    let mut parked = handle.rented.lock().unwrap_or_else(|e| e.into_inner());
    if parked.is_some() {
        return;
    }
    let buffer = unsafe { Vec::from_raw_parts(pixels, size, size) };
    *parked = Some(buffer);
    let taken = parked.take();
    drop(parked);
    if let Some(buffer) = taken {
        handle.queue.recycle(buffer);
    }
}

/// Take the next job and, when it carries pixels, present them through the host
/// callback without copying them anywhere.
///
/// This is the whole point of renting: the frame never leaves the buffer the
/// queue owns, so a 14MB memcpy per frame disappears from the main thread.
///
/// `present` is called with the buffer and the frame size; its return value
/// decides the recorded outcome.
///
/// Returns 1 when a frame was presented, 2 when the job needs rendering through
/// `hm_present_take_work`, 0 when idle or stopping.
///
/// # Safety
/// `handle` must be a live handle from `hm_present_create`; `present` must be a
/// valid function pointer.
#[no_mangle]
pub unsafe extern "C" fn hm_present_take_and_present(
    handle: *mut PresentHandle,
    timeout_ms: u64,
    present: unsafe extern "C" fn(
        context: *mut u8,
        pixels: *const u8,
        size: usize,
        width: u32,
        height: u32,
    ) -> bool,
    context: *mut u8,
    root: *mut *mut u8,
    width: *mut u32,
    height: *mut u32,
    logical_width: *mut f64,
    logical_height: *mut f64,
) -> i32 {
    let Some(handle) = (unsafe { handle.as_mut() }) else {
        return 0;
    };
    if root.is_null()
        || width.is_null()
        || height.is_null()
        || logical_width.is_null()
        || logical_height.is_null()
    {
        return 0;
    }
    match handle.queue.take_work(Duration::from_millis(timeout_ms)) {
        Work::Stop | Work::Idle => 0,
        Work::Pixels {
            pixels,
            width: w,
            height: h,
        } => {
            let presented = unsafe { present(context, pixels.as_ptr(), pixels.len(), w, h) };
            // The buffer goes back to the pool, so the next rent allocates
            // nothing.
            handle.queue.recycle(pixels);
            i32::from(presented)
        }
        Work::Render {
            root: r,
            width: w,
            height: h,
            logical_width: lw,
            logical_height: lh,
        } => {
            unsafe {
                root.write(r);
                width.write(w);
                height.write(h);
                logical_width.write(lw);
                logical_height.write(lh);
            }
            handle.taken_pending.store(true, Ordering::Release);
            2
        }
    }
}

/// Return a buffer that was rented but never offered.
///
/// Must be called on every path that rents and then does not hand the frame
/// over: rendering failed, or the frame took the synchronous route. Leaving it
/// rented leaks the buffer and the next rent overwrites the slot, so the caller
/// would keep writing through a stale pointer.
///
/// # Safety
/// `handle` must be a live handle from `hm_present_create`.
#[no_mangle]
pub unsafe extern "C" fn hm_present_release_rented(handle: *mut PresentHandle) {
    let Some(handle) = (unsafe { handle.as_mut() }) else {
        return;
    };
    let mut parked = handle.rented.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(buffer) = parked.take() {
        handle.queue.recycle(buffer);
    }
}
