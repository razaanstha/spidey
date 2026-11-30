//! Response-time source. Native builds measure wall time. The non-threaded wasm build has no
//! monotonic clock, so the host reports each fetch's duration and the replay fetcher advances
//! a virtual clock by that amount; parsing time is not counted there.

#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
pub struct Stopwatch(std::time::Instant);

#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
impl Stopwatch {
    pub fn start() -> Self {
        Self(std::time::Instant::now())
    }
    pub fn elapsed_ms(&self) -> u64 {
        self.0.elapsed().as_millis().min(u128::from(u64::MAX)) as u64
    }
}

#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
thread_local! {
    static VIRTUAL_MS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
pub fn reset_virtual_clock() {
    VIRTUAL_MS.with(|ms| ms.set(0));
}

#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
pub fn advance_virtual_clock(ms: u64) {
    VIRTUAL_MS.with(|clock| clock.set(clock.get().saturating_add(ms)));
}

#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
pub struct Stopwatch(u64);

#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
impl Stopwatch {
    pub fn start() -> Self {
        Self(VIRTUAL_MS.with(std::cell::Cell::get))
    }
    pub fn elapsed_ms(&self) -> u64 {
        VIRTUAL_MS.with(std::cell::Cell::get).saturating_sub(self.0)
    }
}
