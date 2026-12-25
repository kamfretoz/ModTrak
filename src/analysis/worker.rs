use std::{
    collections::VecDeque,
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

use ringbuf::{HeapCons, traits::Consumer};

use crate::{
    analysis::analyzer::{Analyzer, BANDS, Levels, MinMax, RTA_BANDS},
    audio::output::TapBlock,
    concurrency::{TripleReader, TripleWriter, set_current_thread_nice, triple_buffer},
};

pub const DEMAND_LEVELS: u32 = 1 << 0;
pub const DEMAND_SPECTRUM: u32 = 1 << 1;
pub const DEMAND_WAVEFORM: u32 = 1 << 2;
pub const DEMAND_SPECTROGRAM: u32 = 1 << 3;
pub const DEMAND_XY: u32 = 1 << 4;
pub const DEMAND_FROZEN: u32 = 1 << 5;
pub const DEMAND_FREQUENCY: u32 = 1 << 6;

#[derive(Clone)]
pub struct VisualFrame {
    pub seq: u64,
    pub generation: u64,
    pub sample_rate: u32,
    pub discontinuity: u64,
    pub has_data: bool,
    pub levels: Levels,
    pub bands_db: [f32; BANDS],
    pub bands_lr_db: [[f32; BANDS]; 2],
    pub rta_db: [f32; RTA_BANDS],
    pub waveform: Vec<MinMax>,
    pub xy_stereo: Box<[[f32; 2]; 512]>,
    pub xy_len: usize,
    pub history: VecDeque<Option<[f32; BANDS]>>,
    pub history_seq: u64,
}

impl VisualFrame {
    fn new(sample_rate: u32) -> Self {
        Self {
            seq: 0,
            generation: 0,
            sample_rate,
            discontinuity: 0,
            has_data: false,
            levels: Levels::default(),
            bands_db: [-80.0; BANDS],
            bands_lr_db: [[-80.0; BANDS]; 2],
            rta_db: [-80.0; RTA_BANDS],
            waveform: Vec::with_capacity(512),
            xy_stereo: Box::new([[0.0; 2]; 512]),
            xy_len: 0,
            history: VecDeque::with_capacity(300),
            history_seq: 0,
        }
    }
}

struct WakeState {
    active: bool,
    quit: bool,
}

struct DspShared {
    demand: AtomicU32,
    interval_ms: AtomicU32,
    active_generation: AtomicU64,
    quit: AtomicBool,
    wake_state: Mutex<WakeState>,
    wake: Condvar,
}

pub struct DspWorker {
    shared: Arc<DspShared>,
    reader: TripleReader<VisualFrame>,
    thread: Option<JoinHandle<()>>,
}

impl DspWorker {
    pub fn spawn(
        tap: HeapCons<TapBlock>,
        sample_rate: u32,
        initial_generation: u64,
    ) -> Option<Self> {
        let shared = Arc::new(DspShared {
            demand: AtomicU32::new(DEMAND_LEVELS | DEMAND_FREQUENCY),
            interval_ms: AtomicU32::new(12),
            active_generation: AtomicU64::new(initial_generation),
            quit: AtomicBool::new(false),
            wake_state: Mutex::new(WakeState {
                active: false,
                quit: false,
            }),
            wake: Condvar::new(),
        });
        let (writer, reader) = triple_buffer(VisualFrame::new(sample_rate));

        let w_shared = Arc::clone(&shared);
        let handle = thread::Builder::new()
            .name("modtrak-dsp".to_owned())
            .spawn(move || run_dsp(tap, sample_rate, w_shared, writer))
            .ok()?;

        Some(Self {
            shared,
            reader,
            thread: Some(handle),
        })
    }

    pub fn set_demand(&self, flags: u32) {
        self.shared.demand.store(flags, Ordering::Relaxed);
    }

    pub fn set_interval_ms(&self, ms: u32) {
        self.shared
            .interval_ms
            .store(ms.clamp(12, 250), Ordering::Relaxed);
    }

    pub fn set_active(&self, active: bool) {
        if let Ok(mut state) = self.shared.wake_state.lock()
            && state.active != active
        {
            state.active = active;
            if active {
                self.shared.wake.notify_one();
            }
        }
    }

    pub fn set_generation(&self, generation: u64) {
        self.shared
            .active_generation
            .store(generation, Ordering::Release);
        self.shared.wake.notify_one();
    }

    /// Reads the latest `VisualFrame`, returning `(frame, is_new)`.
    pub fn read(&mut self) -> (&VisualFrame, bool) {
        let updated = self.reader.refresh();
        (self.reader.peek(), updated)
    }

    pub fn close(&mut self) {
        self.shared.quit.store(true, Ordering::Release);
        if let Ok(mut state) = self.shared.wake_state.lock() {
            state.quit = true;
            self.shared.wake.notify_one();
        }
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for DspWorker {
    fn drop(&mut self) {
        self.close();
    }
}

fn run_dsp(
    mut tap: HeapCons<TapBlock>,
    sample_rate: u32,
    shared: Arc<DspShared>,
    mut writer: TripleWriter<VisualFrame>,
) {
    set_current_thread_nice(10);
    let Ok(mut analyzer) = Analyzer::new(sample_rate) else {
        return;
    };
    let mut seq = 0_u64;

    while !shared.quit.load(Ordering::Acquire) {
        let flags = shared.demand.load(Ordering::Relaxed);
        let freq_enabled = (flags & DEMAND_FROZEN) == 0 && (flags & DEMAND_FREQUENCY) != 0;
        analyzer.set_frequency_enabled(freq_enabled);

        let target_gen = shared.active_generation.load(Ordering::Acquire);
        let mut drained_any = false;
        let mut blocks = 0usize;
        while blocks < 256 {
            let Some(block) = tap.try_pop() else {
                break;
            };
            blocks += 1;
            drained_any = true;
            let len = usize::from(block.len).min(block.samples.len());
            if block.generation.0 == target_gen && len > 0 {
                analyzer.ingest_batch(block.generation.0, block.first_frame, &block.samples[..len]);
            }
        }

        if drained_any {
            seq = seq.wrapping_add(1);
            let slot = writer.input_mut();
            slot.seq = seq;
            slot.generation = target_gen;
            slot.sample_rate = sample_rate;
            slot.discontinuity = analyzer.discontinuity();
            slot.levels = analyzer.levels();
            slot.bands_db = *analyzer.bands_db();
            slot.bands_lr_db = *analyzer.bands_lr_db();
            slot.rta_db = *analyzer.rta_bands_db();

            if (flags & DEMAND_WAVEFORM) != 0 {
                analyzer.fill_waveform(512, &mut slot.waveform);
                slot.has_data = !slot.waveform.is_empty();
            } else {
                slot.has_data =
                    analyzer.levels().peak.iter().any(|&v| v > 0.0) || analyzer.has_waveform_data();
            }

            if (flags & DEMAND_XY) != 0 {
                slot.xy_len = analyzer.fill_recent_stereo(&mut *slot.xy_stereo);
            } else {
                slot.xy_len = 0;
            }

            if (flags & DEMAND_SPECTROGRAM) != 0 {
                let h_seq = analyzer.history_seq();
                if slot.history_seq != h_seq || slot.history.len() != analyzer.history().len() {
                    slot.history.clear();
                    slot.history.extend(analyzer.history().iter().copied());
                    slot.history_seq = h_seq;
                }
            } else if !slot.history.is_empty() {
                slot.history.clear();
                slot.history_seq = 0;
            }

            writer.publish();
        } else if let Ok(guard) = shared.wake_state.lock()
            && !guard.quit
        {
            if guard.active {
                let wait_ms = u64::from(shared.interval_ms.load(Ordering::Relaxed));
                drop(
                    shared
                        .wake
                        .wait_timeout(guard, Duration::from_millis(wait_ms)),
                );
            } else {
                drop(shared.wake.wait_while(guard, |s| !s.active && !s.quit));
            }
        }
    }
}
