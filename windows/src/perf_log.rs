// --perf-log <path>: the debug events' timings written out every PERF_LOG_EVERY frames, for automated runs (a
// long scene in test mode at one tick per frame) to show how frame time changes over a run. One line per value:
// frame,tick,name,value, where name is a timed block (value in ms, its mean over those frames) or count:<thing>
// (how many of it there are now). Dev only.

use std::io::Write;

use crate::debug_events::Analysis;

pub const PERF_LOG_EVERY: i64 = 60;

pub struct PerfLog {
    file: std::fs::File,
}

impl PerfLog {
    pub fn create(path: &str) -> Option<Self> {
        match std::fs::File::create(path) {
            Ok(mut file) => {
                let _ = writeln!(file, "frame,tick,name,value");
                Some(Self { file })
            }
            Err(e) => {
                err!("Could not create perf log '{}': {}", path, e);
                None
            }
        }
    }

    // Every PERF_LOG_EVERY frames: each block's mean over them, and the counts given.
    pub fn write(&mut self, frame: i64, tick: i64, analysis: &Analysis, counts: &[(&str, usize)]) {
        if frame % PERF_LOG_EVERY != 0 {
            return;
        }
        for bucket in analysis.buckets.iter() {
            let ms = bucket.mean_over(PERF_LOG_EVERY as i32) * 1000.0;
            let _ = writeln!(self.file, "{},{},{},{:.4}", frame, tick, bucket.name, ms);
        }
        for (name, count) in counts.iter() {
            let _ = writeln!(self.file, "{},{},count:{},{}", frame, tick, name, count);
        }
    }
}
