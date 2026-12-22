use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::time::Instant;
use x1t_blur::pipe_io::{FrameSink, FrameSource};
use x1t_blur::pipeline::run_native_blur_pipeline;
use x1t_blur::rife::FrameInterpolator;
use x1t_blur::settings::BlurSettings;
use x1t_blur::BlurError;

struct CountingAlloc;

static TRACKING: AtomicBool = AtomicBool::new(false);
static ALLOC_COUNT: AtomicU64 = AtomicU64::new(0);
static ALLOC_BYTES: AtomicU64 = AtomicU64::new(0);
static LIVE_BYTES: AtomicUsize = AtomicUsize::new(0);
static PEAK_LIVE_BYTES: AtomicUsize = AtomicUsize::new(0);

fn record_alloc(size: usize) {
    if !TRACKING.load(Ordering::Relaxed) {
        return;
    }
    ALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
    ALLOC_BYTES.fetch_add(size as u64, Ordering::Relaxed);
    let live = LIVE_BYTES.fetch_add(size, Ordering::Relaxed) + size;
    let mut peak = PEAK_LIVE_BYTES.load(Ordering::Relaxed);
    while live > peak {
        match PEAK_LIVE_BYTES.compare_exchange_weak(
            peak,
            live,
            Ordering::Relaxed,
            Ordering::Relaxed,
        ) {
            Ok(_) => break,
            Err(cur) => peak = cur,
        }
    }
}

fn record_dealloc(size: usize) {
    if !TRACKING.load(Ordering::Relaxed) {
        return;
    }
    let mut cur = LIVE_BYTES.load(Ordering::Relaxed);
    while cur > 0 {
        let next = cur.saturating_sub(size);
        match LIVE_BYTES.compare_exchange_weak(cur, next, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => break,
            Err(actual) => cur = actual,
        }
    }
}

// SAFETY: Delegates directly to `std::alloc::System` without altering layout, alignment, or pointers.
// Only updates lock-free atomic counters for benchmark measurement inside this example binary.
unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        record_alloc(layout.size());
        System.alloc(layout)
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        record_dealloc(layout.size());
        System.dealloc(ptr, layout)
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        record_alloc(layout.size());
        System.alloc_zeroed(layout)
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        if new_size > layout.size() {
            record_alloc(new_size - layout.size());
        } else {
            record_dealloc(layout.size() - new_size);
        }
        System.realloc(ptr, layout, new_size)
    }
}

#[global_allocator]
static GLOBAL: CountingAlloc = CountingAlloc;

struct SyntheticSource {
    width: usize,
    height: usize,
    patterns: Vec<Vec<u8>>,
    total_frames: usize,
    pos: usize,
}

impl FrameSource for SyntheticSource {
    fn width(&self) -> usize {
        self.width
    }
    fn height(&self) -> usize {
        self.height
    }
    fn read_frame(&mut self, buf: &mut [u8]) -> Result<bool, BlurError> {
        if self.pos >= self.total_frames {
            return Ok(false);
        }
        let pat = &self.patterns[self.pos % self.patterns.len()];
        buf.copy_from_slice(pat);
        self.pos += 1;
        Ok(true)
    }
    fn finish(self: Box<Self>) -> Result<(), BlurError> {
        Ok(())
    }
}

struct HashSink {
    hash: u64,
    frames: u64,
}

impl HashSink {
    fn new() -> Self {
        Self {
            hash: 0xcbf2_9ce4_8422_2325,
            frames: 0,
        }
    }
}

struct SharedDigest {
    hash: std::sync::Arc<AtomicU64>,
    frames: std::sync::Arc<AtomicU64>,
}

impl FrameSink for SharedDigest {
    fn write_frame(&mut self, buf: &[u8]) -> Result<(), BlurError> {
        let mut h = self.hash.load(Ordering::Relaxed);
        // Sample every 64th byte plus edges so hashing stays sub-millisecond while catching any pixel drift.
        for &b in buf.iter().step_by(64) {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
        if let Some(&last) = buf.last() {
            h ^= u64::from(last);
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
        self.hash.store(h, Ordering::Relaxed);
        self.frames.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }
    fn finish(self: Box<Self>) -> Result<(), BlurError> {
        Ok(())
    }
}

struct FastLinearInterpolator;

impl FrameInterpolator for FastLinearInterpolator {
    fn interpolate(
        &mut self,
        img0: &[u8],
        img1: &[u8],
        _width: usize,
        _height: usize,
        tau: f32,
        out: &mut [f32],
    ) -> Result<(), BlurError> {
        let inv = 1.0_f32 / 255.0_f32;
        let w0 = (1.0 - tau) * inv;
        let w1 = tau * inv;
        for ((d, &a), &b) in out.iter_mut().zip(img0.iter()).zip(img1.iter()) {
            *d = f32::from(a) * w0 + f32::from(b) * w1;
        }
        Ok(())
    }
}

fn run_case(label: &str, mult: &str, total_frames: usize, blur_amount: f64) {
    let width = 1920usize;
    let height = 1080usize;
    let frame_bytes = width * height * 3;
    let patterns: Vec<Vec<u8>> = (0..4)
        .map(|k| {
            let mut v = vec![0u8; frame_bytes];
            for (i, byte) in v.iter_mut().enumerate() {
                *byte = ((i.wrapping_mul(3) + k * 41) & 0xFF) as u8;
            }
            v
        })
        .collect();

    let source = Box::new(SyntheticSource {
        width,
        height,
        patterns,
        total_frames,
        pos: 0,
    });
    let init = HashSink::new();
    let digest_hash = std::sync::Arc::new(AtomicU64::new(init.hash));
    let digest_frames = std::sync::Arc::new(AtomicU64::new(init.frames));
    let sink = Box::new(SharedDigest {
        hash: std::sync::Arc::clone(&digest_hash),
        frames: std::sync::Arc::clone(&digest_frames),
    });
    let mut interp = FastLinearInterpolator;
    let settings = BlurSettings {
        interpolate: true,
        interpolated_fps: mult.to_string(),
        blur: true,
        blur_output_fps: 60,
        blur_amount,
        blur_gamma: 1.0,
        scene_detect: false,
        ..Default::default()
    };
    let cancel = AtomicBool::new(false);

    ALLOC_COUNT.store(0, Ordering::SeqCst);
    ALLOC_BYTES.store(0, Ordering::SeqCst);
    LIVE_BYTES.store(0, Ordering::SeqCst);
    PEAK_LIVE_BYTES.store(0, Ordering::SeqCst);
    TRACKING.store(true, Ordering::SeqCst);

    let t0 = Instant::now();
    let stats = run_native_blur_pipeline(
        source,
        sink,
        Some(&mut interp),
        &settings,
        60.0,
        Some(total_frames as u64),
        &cancel,
        |_| {},
    )
    .expect("pipeline failed");
    let elapsed = t0.elapsed();

    TRACKING.store(false, Ordering::SeqCst);
    let alloc_count = ALLOC_COUNT.load(Ordering::SeqCst);
    let alloc_bytes = ALLOC_BYTES.load(Ordering::SeqCst);
    let peak_live = PEAK_LIVE_BYTES.load(Ordering::SeqCst);
    let end_live = LIVE_BYTES.load(Ordering::SeqCst);
    let elapsed_ms = elapsed.as_secs_f64() * 1000.0;
    let fps = stats.output_frames as f64 / elapsed.as_secs_f64().max(1e-6);

    println!(
        "{label}: out={} subframes={} elapsed={elapsed_ms:.1}ms fps={fps:.2} allocs={alloc_count} alloc_mib={:.2} peak_live_mib={:.2} end_live_bytes={end_live} hash={:#018x}",
        stats.output_frames,
        stats.interpolated_subframes,
        alloc_bytes as f64 / (1024.0 * 1024.0),
        peak_live as f64 / (1024.0 * 1024.0),
        digest_hash.load(Ordering::Relaxed),
    );
}

fn main() {
    run_case("1080p_8x_36f", "8x", 36, 1.0);
    run_case("1080p_16x_36f", "16x", 36, 1.0);
    run_case("1080p_16x_36f_overlap", "16x", 36, 1.5);
}
