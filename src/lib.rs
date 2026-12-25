#![cfg_attr(debug_assertions, deny(warnings))]

pub mod analysis;
pub mod app;
pub mod audio;
pub mod cli;
pub mod concurrency;
pub mod files;
pub mod input;
pub mod keymap;
pub mod library;
pub mod persistence;
pub mod platform;
pub mod queue;
pub mod ui;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Generation(pub u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct EntryId(pub u64);

pub const PCM_BLOCK_FRAMES: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    pub generation: Generation,
    pub song_frame: u64,
    pub left: f32,
    pub right: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PcmBlock {
    pub generation: Generation,
    pub start_song_frame: u64,
    pub len: u16,
    pub samples: [[f32; 2]; PCM_BLOCK_FRAMES],
}

impl PcmBlock {
    pub const fn empty(generation: Generation, start_song_frame: u64) -> Self {
        Self {
            generation,
            start_song_frame,
            len: 0,
            samples: [[0.0; 2]; PCM_BLOCK_FRAMES],
        }
    }

    pub fn single(frame: Frame) -> Self {
        let mut block = Self::empty(frame.generation, frame.song_frame);
        block.len = 1;
        block.samples[0] = [frame.left, frame.right];
        block
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct End {
    pub generation: Generation,
    pub end_sequence: u64,
    pub total_frames: u64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
#[allow(clippy::large_enum_variant)]
pub enum PcmChunk {
    Block(PcmBlock),
    End(End),
}

impl PcmChunk {
    pub fn single_frame(generation: Generation, song_frame: u64, left: f32, right: f32) -> Self {
        Self::Block(PcmBlock::single(Frame {
            generation,
            song_frame,
            left,
            right,
        }))
    }

    pub const fn end(generation: Generation, total_frames: u64, end_sequence: u64) -> Self {
        Self::End(End {
            generation,
            end_sequence,
            total_frames,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DrainAck {
    pub generation: Generation,
    pub end_sequence: u64,
    pub consumed_frames: u64,
}

/// Panic-free `Duration` from seconds: NaN, infinite, negative, or overflowing input yields zero.
pub fn secs_to_duration(secs: f64) -> std::time::Duration {
    std::time::Duration::try_from_secs_f64(secs).unwrap_or_default()
}
