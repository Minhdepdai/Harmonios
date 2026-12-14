//! Presenter worker: rendering the guest layer tree away from the main thread.
//!
//! Rendering a frame means calling into guest Objective-C, and the guest's
//! signal handlers will only touch guest state on a thread that has published a
//! recovery point and agrees on which image is loaded. In the C++ side those
//! are thread-local variables (`activeProbe`, `activeGuest`, `activeProcess`,
//! `guestBegin`, `guestEnd`) that only the guest main thread ever set, so any
//! other thread faulted the whole process - which is why the 80ms render had to
//! stay on the main thread.
//!
//! This module expresses that contract in the type system instead:
//!
//! * [`GuestThread`] can only be created by [`GuestThread::enter`], which
//!   publishes the recovery point for the calling thread.
//! * [`GuestThread`] is `!Send` and `!Sync`, so it cannot escape to another
//!   thread or be shared across threads.
//! * [`render`] takes `&GuestThread`, so calling it without a published
//!   recovery point is a compile error rather than a crash on the device.
//!
//! The C++ side still owns the actual CARenderer invocation; this module owns
//! the thread contract and the frame hand-off, which is the part that was
//! repeatedly gotten wrong by hand.

use std::marker::PhantomData;

/// Host callbacks the presenter needs. Implemented by the C++ side, which is
/// the only code that can reach the guest.
pub struct HostApi {
    /// Publish this thread's recovery point and image identity. Returns an
    /// opaque token the host restores on release.
    pub publish: unsafe extern "C" fn(context: *mut u8) -> *mut u8,
    /// Restore whatever `publish` replaced.
    pub release: unsafe extern "C" fn(context: *mut u8, token: *mut u8),
    /// Render the retained root layer into a texture. Returns null on failure.
    pub render: unsafe extern "C" fn(context: *mut u8, root: *mut u8) -> *mut u8,
    /// Read a rendered texture back into `out`. Returns false on failure.
    pub readback: unsafe extern "C" fn(texture: *mut u8, out: *mut u8, size: usize) -> bool,
    /// Release a texture taken by `render`.
    pub release_texture: unsafe extern "C" fn(texture: *mut u8),
    /// Present pixels. Returns false when the host refused the frame.
    pub present: unsafe extern "C" fn(
        context: *mut u8,
        pixels: *const u8,
        size: usize,
        width: u32,
        height: u32,
    ) -> bool,
}

/// A thread that has published a guest recovery point.
///
/// The `PhantomData<*const ()>` makes this `!Send` and `!Sync`: a recovery
/// point belongs to the thread that published it, and moving the token to
/// another thread would assert a guarantee that no longer holds. This is the
/// constraint the C++ side could only document.
pub struct GuestThread<'a> {
    context: *mut u8,
    token: *mut u8,
    api: &'a HostApi,
    _not_send: PhantomData<*const ()>,
}

impl<'a> GuestThread<'a> {
    /// Publish this thread's recovery point for as long as the returned guard
    /// lives. On a thread that already holds one this must not be called again:
    /// the host asserts that, because nesting recovery points silently breaks
    /// fault recovery.
    ///
    /// # Safety
    /// The caller guarantees it is running on the presenter thread and that the
    /// host context stays valid for the guard's lifetime.
    pub unsafe fn enter(context: *mut u8, api: &'a HostApi) -> GuestThread<'a> {
        let token = unsafe { (api.publish)(context) };
        GuestThread {
            context,
            token,
            api,
            _not_send: PhantomData,
        }
    }
}

impl Drop for GuestThread<'_> {
    fn drop(&mut self) {
        unsafe { (self.api.release)(self.context, self.token) };
    }
}

/// Why a frame produced no pixels.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RenderError {
    /// The guest faulted inside the render. The recovery point caught it, so the
    /// frame is lost but the thread and process survive.
    GuestFault,
    /// The renderer produced nothing for this layer tree.
    NoTexture,
    /// The texture could not be read back into host memory.
    Readback,
    /// The host refused the presented frame.
    Present,
}

/// Render one frame into `pixels`.
///
/// Takes `&GuestThread` so that calling this without a published recovery point
/// does not compile: that is the failure the device kept producing when the
/// worker rendered without one.
///
/// # Safety
/// `root` and `thread.context` must be valid pointers for `thread.api` callbacks,
/// and `pixels` must remain valid for the duration of readback and present.
pub unsafe fn render(
    thread: &GuestThread<'_>,
    root: *mut u8,
    pixels: &mut [u8],
    width: u32,
    height: u32,
) -> Result<(), RenderError> {
    let api = thread.api;
    let texture = unsafe { (api.render)(thread.context, root) };
    if texture.is_null() {
        return Err(RenderError::NoTexture);
    }
    let read = unsafe { (api.readback)(texture, pixels.as_mut_ptr(), pixels.len()) };
    unsafe { (api.release_texture)(texture) };
    if !read {
        return Err(RenderError::Readback);
    }
    let ok = unsafe { (api.present)(thread.context, pixels.as_ptr(), pixels.len(), width, height) };
    if ok {
        Ok(())
    } else {
        Err(RenderError::Present)
    }
}

// ---- C ABI for the C++ presenter worker -------------------------------
//
// The worker cannot name a Rust type, so it passes an opaque context pointer
// that carries the render job. Everything the C++ side supplies is a plain
// function pointer, which keeps the guest access where it has to live.

/// Host callbacks as supplied by the C++ side.
#[repr(C)]
pub struct HostApiTable {
    pub publish: unsafe extern "C" fn(context: *mut u8) -> *mut u8,
    pub release: unsafe extern "C" fn(context: *mut u8, token: *mut u8),
    pub render: unsafe extern "C" fn(context: *mut u8, root: *mut u8) -> *mut u8,
    pub readback: unsafe extern "C" fn(texture: *mut u8, out: *mut u8, size: usize) -> bool,
    pub release_texture: unsafe extern "C" fn(texture: *mut u8),
    pub present: unsafe extern "C" fn(
        context: *mut u8,
        pixels: *const u8,
        size: usize,
        width: u32,
        height: u32,
    ) -> bool,
}

impl HostApiTable {
    fn as_api(&self) -> HostApi {
        HostApi {
            publish: self.publish,
            release: self.release,
            render: self.render,
            readback: self.readback,
            release_texture: self.release_texture,
            present: self.present,
        }
    }
}

/// Render one frame through the host callbacks.
///
/// Returns 0 on success, and 1 guest-fault, 2 no-texture, 3 readback, 4 present.
/// The caller passes a context, the host table, the pixels to fill and the
/// frame size; the recovery point is published for the duration of the call and
/// is guaranteed to be released on both the success and the failure path.
///
/// # Safety
/// `context`, `root`, `pixels` and `api` must be valid for the call, and the
/// caller must be on the presenter thread.
#[no_mangle]
pub unsafe extern "C" fn hm_presenter_render_frame(
    context: *mut u8,
    api: *const HostApiTable,
    root: *mut u8,
    pixels: *mut u8,
    size: usize,
    width: u32,
    height: u32,
) -> i32 {
    let Some(api) = api.as_ref() else { return 2 };
    if pixels.is_null() || size == 0 {
        return 2;
    }
    let host = api.as_api();
    let buffer = unsafe { std::slice::from_raw_parts_mut(pixels, size) };
    let thread = unsafe { GuestThread::enter(context, &host) };
    match render(&thread, root, buffer, width, height) {
        Ok(()) => 0,
        Err(RenderError::GuestFault) => 1,
        Err(RenderError::NoTexture) => 2,
        Err(RenderError::Readback) => 3,
        Err(RenderError::Present) => 4,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    thread_local! {
        static PUBLISHED: Cell<bool> = const { Cell::new(false) };
    }

    unsafe extern "C" fn publish(_: *mut u8) -> *mut u8 {
        PUBLISHED.with(|p| {
            assert!(!p.get(), "recovery point published twice on one thread");
            p.set(true);
        });
        std::ptr::null_mut()
    }
    unsafe extern "C" fn release(_: *mut u8, _: *mut u8) {
        PUBLISHED.with(|p| p.set(false));
    }
    unsafe extern "C" fn render_ok(_: *mut u8, _: *mut u8) -> *mut u8 {
        std::ptr::dangling_mut::<u8>()
    }
    unsafe extern "C" fn render_none(_: *mut u8, _: *mut u8) -> *mut u8 {
        std::ptr::null_mut()
    }
    unsafe extern "C" fn readback_ok(_: *mut u8, _: *mut u8, _: usize) -> bool {
        true
    }
    unsafe extern "C" fn readback_bad(_: *mut u8, _: *mut u8, _: usize) -> bool {
        false
    }
    unsafe extern "C" fn release_texture(_: *mut u8) {}
    unsafe extern "C" fn present_ok(_: *mut u8, _: *const u8, _: usize, _: u32, _: u32) -> bool {
        true
    }
    unsafe extern "C" fn present_bad(_: *mut u8, _: *const u8, _: usize, _: u32, _: u32) -> bool {
        false
    }

    fn api(render: unsafe extern "C" fn(*mut u8, *mut u8) -> *mut u8) -> HostApi {
        HostApi {
            publish,
            release,
            render,
            readback: readback_ok,
            release_texture,
            present: present_ok,
        }
    }

    #[test]
    fn entering_publishes_and_leaving_restores() {
        let api = api(render_ok);
        unsafe {
            let thread = GuestThread::enter(std::ptr::null_mut(), &api);
            assert!(PUBLISHED.with(|p| p.get()), "guard must publish on entry");
            drop(thread);
        }
        assert!(!PUBLISHED.with(|p| p.get()), "guard must restore on drop");
    }

    #[test]
    fn render_reports_a_missing_texture() {
        let api = api(render_none);
        let mut pixels = [0u8; 4];
        unsafe {
            let thread = GuestThread::enter(std::ptr::null_mut(), &api);
            assert_eq!(
                render(&thread, std::ptr::null_mut(), &mut pixels, 1, 1),
                Err(RenderError::NoTexture)
            );
        }
    }

    #[test]
    fn render_reports_a_failed_readback() {
        let mut api = api(render_ok);
        api.readback = readback_bad;
        let mut pixels = [0u8; 4];
        unsafe {
            let thread = GuestThread::enter(std::ptr::null_mut(), &api);
            assert_eq!(
                render(&thread, std::ptr::null_mut(), &mut pixels, 1, 1),
                Err(RenderError::Readback)
            );
        }
    }

    #[test]
    fn render_reports_a_refused_present() {
        let mut api = api(render_ok);
        api.present = present_bad;
        let mut pixels = [0u8; 4];
        unsafe {
            let thread = GuestThread::enter(std::ptr::null_mut(), &api);
            assert_eq!(
                render(&thread, std::ptr::null_mut(), &mut pixels, 1, 1),
                Err(RenderError::Present)
            );
        }
    }

    #[test]
    fn render_succeeds_and_releases_the_texture() {
        thread_local! {
            static RELEASED: Cell<u32> = const { Cell::new(0) };
        }
        unsafe extern "C" fn count_release(_: *mut u8) {
            RELEASED.with(|c| c.set(c.get() + 1));
        }
        let mut api = api(render_ok);
        api.release_texture = count_release;
        let mut pixels = [0u8; 4];
        unsafe {
            let thread = GuestThread::enter(std::ptr::null_mut(), &api);
            assert_eq!(
                render(&thread, std::ptr::null_mut(), &mut pixels, 1, 1),
                Ok(())
            );
        }
        assert_eq!(
            RELEASED.with(|c| c.get()),
            1,
            "texture must be released once"
        );
    }
}
