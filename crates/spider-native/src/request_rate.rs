use spider_engine::fetch::{FetchReply, Fetcher};
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

#[derive(Default)]
struct Window {
    buckets: [(u64, u64); 10],
    total: u64,
}
impl Window {
    fn record(&mut self, elapsed: Duration) {
        let second = elapsed.as_secs();
        let bucket = &mut self.buckets[(second % 10) as usize];
        if bucket.0 != second {
            *bucket = (second, 0);
        }
        bucket.1 += 1;
        self.total += 1;
    }
    fn rate(&self, elapsed: Duration) -> f64 {
        let second = elapsed.as_secs();
        let count: u64 = self
            .buckets
            .iter()
            .filter(|(stamp, _)| *stamp <= second && second - *stamp < 10)
            .map(|(_, count)| count)
            .sum();
        count as f64 / elapsed.as_secs_f64().clamp(1.0, 10.0)
    }
}
pub struct RequestMeter {
    started: Instant,
    window: Mutex<Window>,
}
impl RequestMeter {
    pub fn new() -> Self {
        Self {
            started: Instant::now(),
            window: Mutex::new(Window::default()),
        }
    }
    pub fn snapshot(&self) -> (f64, u64) {
        let window = self
            .window
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        (window.rate(self.started.elapsed()), window.total)
    }
}
pub struct MeteredFetcher<F> {
    pub inner: F,
    pub meter: Arc<RequestMeter>,
}
impl<F: Fetcher> Fetcher for MeteredFetcher<F> {
    fn get(
        &mut self,
        url: &str,
        max_bytes: usize,
        metadata_only_non_html: bool,
    ) -> Result<FetchReply, String> {
        self.meter
            .window
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .record(self.meter.started.elapsed());
        self.inner.get(url, max_bytes, metadata_only_non_html)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rolling_rate_expires_idle_requests_and_keeps_constant_storage() {
        let mut window = Window::default();
        window.record(Duration::from_millis(100));
        window.record(Duration::from_millis(200));
        assert_eq!(window.rate(Duration::from_secs(1)), 2.0);
        assert_eq!(window.rate(Duration::from_secs(5)), 0.4);
        assert_eq!(window.rate(Duration::from_secs(10)), 0.0);
        for second in 10..100 {
            window.record(Duration::from_secs(second));
        }
        assert_eq!(window.rate(Duration::from_secs(99)), 1.0);
        assert_eq!(window.total, 92);
    }
    #[test]
    fn failed_attempts_are_counted_before_network_completion() {
        struct Failed;
        impl Fetcher for Failed {
            fn get(&mut self, _: &str, _: usize, _: bool) -> Result<FetchReply, String> {
                Err("network error".into())
            }
        }
        let meter = Arc::new(RequestMeter::new());
        let mut fetcher = MeteredFetcher {
            inner: Failed,
            meter: meter.clone(),
        };
        assert!(
            fetcher
                .get("https://example.test/", usize::MAX, false)
                .is_err()
        );
        assert_eq!(meter.snapshot().1, 1);
    }
}
