// Largely copied from Handmade Hero
// Road Toads: ported from Crunda's core/src/debug_events.rs; keep it close so changes port across. Differences are
// marked "Road Toads:". Timed blocks (timed_block!) and frame markers are pushed into a double-buffered table each
// frame; Analysis::tick turns last frame's into per-block timings (draw_analysis.rs shows them on F1, the
// perf_dump console command and --perf-log write them out).

use std::{fmt::Debug, mem::MaybeUninit, sync::atomic::{AtomicU32, Ordering}, time::Instant};

use crate::ring_buffer::RingBuffer;

#[derive(Debug, Clone, Copy)]
pub struct DebugEventWithMetadata {
    // Use built in rust Instant instead of QueryPerformanceCounter
    // Larger size but think it should be fine?
    pub instant: Instant,

    pub name: &'static str,
    pub guid: &'static str,

    // thread_id
    // core_index

    pub event: DebugEvent,
}

#[derive(Debug, Clone, Copy)]
pub enum DebugEvent {
    Unknown,

    FrameMarker{ seconds_since_init: f32 },

    ResetLevel,
    GotoLevel(&'static str),
    Custom(&'static str),

    BeginBlock{ block_id: &'static str },
    EndBlock{ block_id: &'static str },
}

// Road Toads: smaller than Crunda's 16*65536; Road Toads pushes far fewer events a frame.
const MAX_DEBUG_ELEMS: usize = 65536;

pub struct DebugTable {
    pub current_event_array_index: AtomicU32,
    pub other_event_array_count: AtomicU32,
    pub event_index: AtomicU32,

    pub events: [[MaybeUninit<DebugEventWithMetadata>; MAX_DEBUG_ELEMS]; 2],
}

static mut g_debugtable: DebugTable = DebugTable {
    current_event_array_index: AtomicU32::new(0),
    other_event_array_count: AtomicU32::new(0),
    event_index: AtomicU32::new(0),
    events: [
        [MaybeUninit::uninit(); MAX_DEBUG_ELEMS],
        [MaybeUninit::uninit(); MAX_DEBUG_ELEMS],
    ]
};

pub struct BlockInstrumentation {
    pub name: &'static str,
    //pub start_guid: &'static str,
    pub end_guid: &'static str,
    pub block_id: &'static str,
}

impl Drop for BlockInstrumentation {
    fn drop(&mut self) {
        push_event(DebugEvent::EndBlock { block_id: self.block_id }, self.end_guid, self.name);
    }
}

#[macro_export]
macro_rules! timed_block {
    ($name: expr) => {
        {
            let start_guid = concat!($name, "|BeginBlock|", file!(), "|", line!(), "|", column!());
            let end_guid = concat!($name, "|EndBlock|", file!(), "|", line!(), "|", column!());
            let block_id = concat!($name, "|BlockId|", file!(), "|", line!(), "|", column!());
            // Road Toads: $crate paths, so callers don't import debug_events.
            $crate::debug_events::push_event($crate::debug_events::DebugEvent::BeginBlock { block_id }, start_guid, $name);
            $crate::debug_events::BlockInstrumentation {
                name: $name,
                //start_guid,
                end_guid,
                block_id,
            }
        }
    };
}

#[macro_export]
macro_rules! push {
    ($e: expr, $name: expr) => {
        $crate::debug_events::push_event($e, concat!($name, "|", file!(), "|", line!(), "|", column!()), $name);
    };
}

pub fn push_event(event: DebugEvent, guid: &'static str, name: &'static str) {
    unsafe {
        // Loosen then memory constraints here
        let current_event_array_index = g_debugtable.current_event_array_index.load(Ordering::SeqCst);
        let event_index = g_debugtable.event_index.fetch_add(1, Ordering::SeqCst);

        let event_array = g_debugtable.events.as_mut_ptr().offset(current_event_array_index as isize);
        // Road Toads: a cast to the element pointer (Crunda's array as_mut_ptr on a raw pointer is unstable here).
        let to_write = (event_array as *mut MaybeUninit<DebugEventWithMetadata>).offset(event_index as isize);
        *to_write = MaybeUninit::new(DebugEventWithMetadata {
            instant: Instant::now(),
            guid,
            event,
            name,
        });

        //println!("Event {:#?}", to_write.as_ref().unwrap().assume_init_ref());
    }
}

pub fn finalize_frame() {
    unsafe {
        let cur = g_debugtable.current_event_array_index.load(Ordering::SeqCst);
        let new = if (cur == 0) {
            1
        }
        else {
            0
        };

        // Should never fail as noone else should be modifying this, only reading it.
        g_debugtable.current_event_array_index.compare_exchange(cur, new, Ordering::SeqCst, Ordering::SeqCst).unwrap();

        g_debugtable.other_event_array_count.store(g_debugtable.event_index.load(Ordering::SeqCst), Ordering::SeqCst);
        g_debugtable.event_index.store(0, Ordering::SeqCst);
    }
}

pub enum LabeledEventType {
    ResetLevel,
    GotoLevel(&'static str),
    Custom(&'static str),
}

pub struct LabeledEvent {
    pub t: i32,
    pub event_type: LabeledEventType,
}

pub struct SpikeInfo {
    pub frame_time_ms: f32,
    pub culprit_name: &'static str,
    pub culprit_time_ms: f32,
}

pub struct Analysis {
    pub t: i32,
    pub buckets: Vec<AnalysisBucket>,
    pub labeled_events: RingBuffer<LabeledEvent>,
    pub prev_seconds_since_init: f32,

    pub spike_threshold_ms: f32,
    pub last_spike: Option<SpikeInfo>,

    // Should the ux logic be here?
    pub t_for_fade: i32,
    pub selected: Option<usize>,
}

impl Default for Analysis {
    fn default() -> Self {
        Self::new()
    }
}

impl Analysis {
    pub fn new() -> Self {
        Self {
            t: 0,
            buckets: Vec::default(),
            prev_seconds_since_init: 0.0,
            labeled_events: RingBuffer::new(1024),

            spike_threshold_ms: 20.0,
            last_spike: None,

            t_for_fade: 0,
            selected: None,
        }
    }

    pub fn get_bucket_mut(&mut self, name: &'static str, guid: &'static str) -> &mut AnalysisBucket {
        // Hacks for lifetimes
        let mut id: Option<usize> = None;
        for (i, bucket) in self.buckets.iter().enumerate()
        {
            if (bucket.guid.eq_ignore_ascii_case(guid)) {
                id = Some(i);
            }
        }

        if (id.is_none())
        {
            self.buckets.push(AnalysisBucket::new(name, guid));
            id = Some(self.buckets.len() - 1);
        }

        &mut self.buckets[id.unwrap()]
    }

    pub fn tick(&mut self) {
        self.t += 1;

        unsafe {
            // Event aggregation.

            for bucket in self.buckets.iter_mut() {
                bucket.dirty = false;
            }

            let other_event_array_index = if g_debugtable.current_event_array_index.load(Ordering::SeqCst) == 0 {
                1
            }
            else {
                0
            };

            let events = &mut g_debugtable.events[other_event_array_index as usize];

            let mut block_starts : Vec<(&'static str, Instant)> = Vec::new();
            let mut block_timings_s : Vec<(&'static str, &'static str, f32)> = Vec::new();

            let count = g_debugtable.other_event_array_count.load(Ordering::SeqCst);
            for i in 0..count {
                let event = events.as_ptr().offset(i as isize).read().assume_init();

                match event.event {
                    DebugEvent::FrameMarker { seconds_since_init } => {
                        let delta = seconds_since_init - self.prev_seconds_since_init;
                        self.prev_seconds_since_init = seconds_since_init;
                        let bucket = self.get_bucket_mut(event.name, event.guid);
                        bucket.push(delta);
                    },
                    DebugEvent::ResetLevel => {
                        self.labeled_events.push(LabeledEvent {
                            t: self.t,
                            event_type: LabeledEventType::ResetLevel,
                        });
                    },
                    DebugEvent::GotoLevel(level) => {
                        self.labeled_events.push(LabeledEvent {
                            t: self.t,
                            event_type: LabeledEventType::GotoLevel(level),
                        });
                    },
                    DebugEvent::Custom(x) => {
                        self.labeled_events.push(LabeledEvent {
                            t: self.t,
                            event_type: LabeledEventType::Custom(x),
                        });
                    },
                    DebugEvent::BeginBlock { block_id } => {
                        block_starts.push((block_id, event.instant));
                    },
                    DebugEvent::EndBlock { block_id } => {
                        let mut block_starts_id = None;
                        let mut val : f32 = 0.0;
                        for (i, (block_id, start_instant)) in block_starts.iter().enumerate() {
                            if (block_id.eq_ignore_ascii_case(block_id)) {
                                block_starts_id = Some(i);
                                val = event.instant.duration_since(*start_instant).as_secs_f32();
                            }
                        }

                        if (block_starts_id.is_none())
                        {
                            panic!("Could not find a matching block start for {}", block_id);
                        }

                        block_starts.swap_remove(block_starts_id.unwrap());

                        block_timings_s.push((event.name, event.guid, val));

                        //let bucket = self.get_bucket_mut(event.name, event.guid);
                        //bucket.push(val);
                    },
                    DebugEvent::Unknown => {},
                }
            }


            {
                // Take blocks, extract means to place in analysis to ensure we have a single bucket
                // per block
                block_timings_s.sort_by_key(|(_, guid, _)| *guid);

                let mut prev_name: &'static str = "";
                let mut prev_guid: &'static str = "";
                let mut block_count = 0;
                let mut block_sum = 0.0;
                for (name, guid, val) in block_timings_s {
                    if (!guid.eq_ignore_ascii_case(prev_guid))
                    {
                        if (!prev_guid.is_empty())
                        {
                            let bucket = self.get_bucket_mut(prev_name, prev_guid);
                            bucket.push(block_sum / block_count as f32);

                            block_count = 0;
                            block_sum = 0.0;
                        }

                        prev_name = name;
                        prev_guid = guid;
                    }

                    block_count += 1;
                    block_sum += val;
                }

                if (!prev_guid.is_empty())
                {
                    let bucket = self.get_bucket_mut(prev_name, prev_guid);
                    bucket.push(block_sum / block_count as f32);
                }
            }

            for bucket in self.buckets.iter_mut() {
                if (bucket.dirty) {
                    continue;
                }

                bucket.push(0.0);
            }

            // Spike detection: check if the FrameMarker delta exceeds threshold
            self.last_spike = None;
            for bucket in self.buckets.iter() {
                if bucket.name == "FrameMarker" {
                    let frame_ms = bucket.last() * 1000.0;
                    if frame_ms > self.spike_threshold_ms {
                        // Find the culprit: the block with the highest last() value (excluding FrameMarker)
                        let mut culprit_name: &'static str = "unknown";
                        let mut culprit_time: f32 = 0.0;
                        for b in self.buckets.iter() {
                            if b.name != "FrameMarker" && b.last() > culprit_time {
                                culprit_time = b.last();
                                culprit_name = b.name;
                            }
                        }
                        self.last_spike = Some(SpikeInfo {
                            frame_time_ms: frame_ms,
                            culprit_name,
                            culprit_time_ms: culprit_time * 1000.0,
                        });
                    }
                    break;
                }
            }

            // Hack as f32 doesnt have ord
            self.buckets.sort_by_cached_key(|x| (x.mean_over(128) * -1_000_000.0) as i32);
        }
    }

    pub fn tick_ux(&mut self)
    {
        if (self.buckets.len() == 0) {
            return;
        }

        self.t_for_fade += 1;

        // Road Toads: PageUp/PageDown, Insert and Home (the arrows move a player).
        if (key_pressed(raylib_sys::KeyboardKey::KEY_PAGE_UP)) {
            self.t_for_fade = 0;
            if let Some(i) = self.selected {
                if (i == 0) {
                    self.selected = Some(self.buckets.len() - 1);
                }
                else {
                    self.selected = Some(i - 1);
                }
            }
            else {
                self.selected = Some(0);
            }
        }

        if (key_pressed(raylib_sys::KeyboardKey::KEY_PAGE_DOWN)) {
            self.t_for_fade = 0;
            if let Some(i) = self.selected {
                self.selected = Some((i + 1) % self.buckets.len());
            }
            else {
                self.selected = Some(0);
            }
        }

        if (key_pressed(raylib_sys::KeyboardKey::KEY_INSERT)) {
            if let Some(i) = self.selected {
                if (i < self.buckets.len()) {
                    self.buckets[i].visible = !self.buckets[i].visible;
                }
            }
        }

        if (key_pressed(raylib_sys::KeyboardKey::KEY_HOME)) {
            for i in 0..self.buckets.len() {
                self.buckets[i].visible = !self.buckets[i].visible;
            }
        }
    }
}

pub struct AnalysisBucket {
    pub name: &'static str,
    pub guid: &'static str,

    pub series: TimeSeries,
    pub dirty: bool,

    pub visible: bool,
}

impl AnalysisBucket {
    pub fn new(name: &'static str, guid: &'static str) -> Self
    {
        Self {
            name,
            guid,
            series: TimeSeries::new(),
            dirty: false,
            visible: true,
        }
    }

    pub fn push(&mut self, x: f32) {
        debug_assert!(!self.dirty, "Pushing when dirty {}", self.name);
        self.dirty = true;
        self.series.ring_buffer.push(x);
    }

    pub fn max(&self) -> f32 {
        let mut max: f32 = 0.0;
        for i in 0..self.series.ring_buffer.size() {
            max = max.max(*self.series.ring_buffer.get(-(i as i32)));
        }

        max
    }

    pub fn mean_over(&self, count: i32) -> f32 {
        let mut sum = 0.0;
        for i in 0..count {
            sum += self.series.ring_buffer.get(-i);
        }

        sum / count as f32
    }

    pub fn max_over(&self, count: i32) -> f32 {
        let mut max: f32 = 0.0;
        for i in 0..count {
            max = max.max(*self.series.ring_buffer.get(-i));
        }
        max
    }

    pub fn percentile_over(&self, count: i32, percentile: f32) -> f32 {
        let mut values: Vec<f32> = (0..count)
            .map(|i| *self.series.ring_buffer.get(-i))
            .collect();
        values.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let idx = ((percentile / 100.0) * (values.len() - 1) as f32) as usize;
        values[idx.min(values.len() - 1)]
    }

    pub fn last(&self) -> f32 {
        *self.series.ring_buffer.get(0)
    }
}

pub struct TimeSeries {
    pub ring_buffer: RingBuffer<f32>,
}

impl Default for TimeSeries {
    fn default() -> Self {
        Self::new()
    }
}

impl TimeSeries {
    pub fn new() -> Self {
        Self {
            ring_buffer: RingBuffer::new_with_value(1024, 0.0)
        }
    }
}

// Road Toads: the viewer's keys, read straight from raylib like the console's.
fn key_pressed(k: raylib_sys::KeyboardKey) -> bool {
    unsafe { raylib_sys::IsKeyPressed(k as i32) }
}
