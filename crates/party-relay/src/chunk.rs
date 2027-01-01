//! Deterministic byte-range chunk planning and bounded-memory reassembly.
//!
//! Chunks may arrive out of order (for parallel lanes or retries), but every
//! chunk must be in bounds, non-empty, within the configured max size, and
//! must not duplicate a sequence or overlap an already received byte range.
//! Assembly always emits bytes in offset order and refuses incomplete data.

use std::collections::HashMap;
use std::fmt;

/// Default streaming chunk size (256 KiB).
pub const DEFAULT_CHUNK_SIZE: u64 = 256 * 1024;

/// Maximum accepted chunk size (1 MiB).
pub const MAX_CHUNK_SIZE: u64 = 1024 * 1024;

/// Inclusive byte range with its deterministic plan index.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ByteRange {
    pub start: u64,
    pub end_inclusive: u64,
    pub index: u32,
}

impl ByteRange {
    /// Number of bytes covered by the range (0 for an invalid empty range).
    pub fn byte_len(&self) -> u64 {
        if self.end_inclusive < self.start {
            0
        } else {
            (self.end_inclusive - self.start).saturating_add(1)
        }
    }
}

/// Chunk planning and validation errors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChunkError {
    PayloadTooLarge {
        size: u64,
        max: u64,
    },
    EmptyChunk,
    OutOfBounds {
        offset: u64,
        length: usize,
        total_size: u64,
    },
    DuplicateSequence(u32),
    Overlap,
    MissingChunks,
    RetryLimitExceeded,
}

impl fmt::Display for ChunkError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::PayloadTooLarge { size, max } => {
                write!(f, "payload size {size} exceeds maximum {max}")
            }
            Self::EmptyChunk => f.write_str("chunk data is empty"),
            Self::OutOfBounds {
                offset,
                length,
                total_size,
            } => write!(
                f,
                "chunk range at offset {offset} with length {length} exceeds total size {total_size}"
            ),
            Self::DuplicateSequence(sequence) => {
                write!(f, "chunk sequence {sequence} was already received")
            }
            Self::Overlap => f.write_str("chunk overlaps an already received byte range"),
            Self::MissingChunks => f.write_str("chunk assembly is incomplete"),
            Self::RetryLimitExceeded => f.write_str("chunk retry limit was exceeded"),
        }
    }
}

impl std::error::Error for ChunkError {}

/// Deterministic byte-range planner.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ChunkPlanner;

impl ChunkPlanner {
    /// Plan inclusive byte ranges covering `0..total_size`.
    ///
    /// A zero `chunk_size` selects [`DEFAULT_CHUNK_SIZE`]; sizes above
    /// [`MAX_CHUNK_SIZE`] are clamped. Indices start at zero and increase
    /// sequentially.
    pub fn plan_ranges(total_size: u64, chunk_size: u64) -> Vec<ByteRange> {
        let chunk_size = effective_chunk_size(chunk_size);
        if total_size == 0 {
            return Vec::new();
        }
        let mut ranges = Vec::new();
        let mut start = 0_u64;
        let mut index = 0_u32;
        while start < total_size {
            let remaining = total_size - start;
            let length = remaining.min(chunk_size);
            ranges.push(ByteRange {
                start,
                end_inclusive: start + length - 1,
                index,
            });
            start += length;
            index = index.saturating_add(1);
        }
        ranges
    }

    /// Plan a single whole-file range (no Range support fallback).
    pub fn plan_whole_file(total_size: u64) -> Vec<ByteRange> {
        if total_size == 0 {
            Vec::new()
        } else {
            vec![ByteRange {
                start: 0,
                end_inclusive: total_size - 1,
                index: 0,
            }]
        }
    }

    /// Plan ranges while enforcing a maximum payload size.
    pub fn plan_ranges_bounded(
        total_size: u64,
        chunk_size: u64,
        max_size: u64,
    ) -> Result<Vec<ByteRange>, ChunkError> {
        if total_size > max_size {
            return Err(ChunkError::PayloadTooLarge {
                size: total_size,
                max: max_size,
            });
        }
        Ok(Self::plan_ranges(total_size, chunk_size))
    }

    /// Plan a whole-file range while enforcing a maximum payload size.
    pub fn plan_whole_file_bounded(
        total_size: u64,
        max_size: u64,
    ) -> Result<Vec<ByteRange>, ChunkError> {
        if total_size > max_size {
            return Err(ChunkError::PayloadTooLarge {
                size: total_size,
                max: max_size,
            });
        }
        Ok(Self::plan_whole_file(total_size))
    }
}

fn effective_chunk_size(chunk_size: u64) -> u64 {
    if chunk_size == 0 {
        DEFAULT_CHUNK_SIZE
    } else {
        chunk_size.min(MAX_CHUNK_SIZE)
    }
}

#[derive(Debug, Clone)]
struct StoredChunk {
    sequence: u32,
    offset: u64,
    data: Vec<u8>,
}

/// Reassembles uploaded chunks into the original byte sequence.
#[derive(Debug, Clone)]
pub struct ChunkAssembler {
    total_size: u64,
    max_size: u64,
    chunks: Vec<StoredChunk>,
    received_bytes: u64,
    failures: HashMap<u32, u32>,
}

impl ChunkAssembler {
    /// Create an assembler for a payload of `total_size` bytes, rejecting
    /// payloads larger than `max_size`.
    pub fn new(total_size: u64, max_size: u64) -> Result<Self, ChunkError> {
        if total_size > max_size {
            return Err(ChunkError::PayloadTooLarge {
                size: total_size,
                max: max_size,
            });
        }
        Ok(Self {
            total_size,
            max_size,
            chunks: Vec::new(),
            received_bytes: 0,
            failures: HashMap::new(),
        })
    }

    pub fn total_size(&self) -> u64 {
        self.total_size
    }

    pub fn max_size(&self) -> u64 {
        self.max_size
    }

    pub fn received_bytes(&self) -> u64 {
        self.received_bytes
    }

    pub fn chunk_count(&self) -> usize {
        self.chunks.len()
    }

    /// Add a chunk at an absolute payload offset. Arrival order is free;
    /// duplicate sequences and overlapping ranges are rejected.
    pub fn add_chunk(
        &mut self,
        sequence: u32,
        offset: u64,
        data: Vec<u8>,
    ) -> Result<(), ChunkError> {
        if data.is_empty() {
            return Err(ChunkError::EmptyChunk);
        }
        let length = u64::try_from(data.len()).map_err(|_| ChunkError::OutOfBounds {
            offset,
            length: data.len(),
            total_size: self.total_size,
        })?;
        let end = offset.checked_add(length).ok_or(ChunkError::OutOfBounds {
            offset,
            length: data.len(),
            total_size: self.total_size,
        })?;
        if end > self.total_size {
            return Err(ChunkError::OutOfBounds {
                offset,
                length: data.len(),
                total_size: self.total_size,
            });
        }
        if self.chunks.iter().any(|chunk| chunk.sequence == sequence) {
            return Err(ChunkError::DuplicateSequence(sequence));
        }
        for existing in &self.chunks {
            let existing_length = u64::try_from(existing.data.len()).unwrap_or(u64::MAX);
            let existing_end = existing.offset.saturating_add(existing_length);
            if offset < existing_end && existing.offset < end {
                return Err(ChunkError::Overlap);
            }
        }
        let position = self
            .chunks
            .iter()
            .position(|chunk| chunk.offset > offset)
            .unwrap_or(self.chunks.len());
        self.chunks.insert(
            position,
            StoredChunk {
                sequence,
                offset,
                data,
            },
        );
        self.received_bytes = self.received_bytes.saturating_add(length);
        self.failures.remove(&sequence);
        Ok(())
    }

    /// Whether every byte in `0..total_size` has been received.
    pub fn is_complete(&self) -> bool {
        self.received_bytes == self.total_size
    }

    /// Byte ranges still missing, ordered by offset. The returned `index` is
    /// the gap ordinal (not a chunk plan index).
    pub fn missing_ranges(&self) -> Vec<ByteRange> {
        let mut missing = Vec::new();
        let mut cursor = 0_u64;
        let mut gap_index = 0_u32;
        for chunk in &self.chunks {
            if chunk.offset > cursor {
                missing.push(ByteRange {
                    start: cursor,
                    end_inclusive: chunk.offset - 1,
                    index: gap_index,
                });
                gap_index = gap_index.saturating_add(1);
            }
            let length = u64::try_from(chunk.data.len()).unwrap_or(u64::MAX);
            let end = chunk.offset.saturating_add(length);
            if end > cursor {
                cursor = end;
            }
        }
        if cursor < self.total_size {
            missing.push(ByteRange {
                start: cursor,
                end_inclusive: self.total_size - 1,
                index: gap_index,
            });
        }
        missing
    }

    /// Assemble all received chunks in byte order.
    pub fn assemble(&self) -> Result<Vec<u8>, ChunkError> {
        if !self.is_complete() {
            return Err(ChunkError::MissingChunks);
        }
        let capacity =
            usize::try_from(self.total_size).map_err(|_| ChunkError::PayloadTooLarge {
                size: self.total_size,
                max: self.max_size,
            })?;
        let mut output = Vec::with_capacity(capacity);
        for chunk in &self.chunks {
            output.extend_from_slice(&chunk.data);
        }
        if output.len() != capacity {
            return Err(ChunkError::MissingChunks);
        }
        Ok(output)
    }

    /// Record a failed attempt for a sequence and return the failure count.
    pub fn record_failure(&mut self, sequence: u32) -> u32 {
        let failures = self.failures.entry(sequence).or_insert(0);
        *failures = failures.saturating_add(1);
        *failures
    }

    /// Number of recorded failures for a sequence.
    pub fn failure_count(&self, sequence: u32) -> u32 {
        self.failures.get(&sequence).copied().unwrap_or(0)
    }

    /// Whether another retry is allowed under `max_retries`.
    pub fn can_retry(&self, sequence: u32, max_retries: u32) -> bool {
        self.failure_count(sequence) < max_retries
    }

    /// Record a retry attempt, failing once the failure count exceeds
    /// `max_retries`.
    pub fn retry_chunk(&mut self, sequence: u32, max_retries: u32) -> Result<u32, ChunkError> {
        let failures = self.record_failure(sequence);
        if failures > max_retries {
            Err(ChunkError::RetryLimitExceeded)
        } else {
            Ok(failures)
        }
    }

    /// Clear failure tracking for a sequence (for example after aborting).
    pub fn clear_failures(&mut self, sequence: u32) {
        self.failures.remove(&sequence);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn planner_plans_inclusive_ranges() {
        assert_eq!(
            ChunkPlanner::plan_ranges(1000, 256),
            vec![
                ByteRange {
                    start: 0,
                    end_inclusive: 255,
                    index: 0,
                },
                ByteRange {
                    start: 256,
                    end_inclusive: 511,
                    index: 1,
                },
                ByteRange {
                    start: 512,
                    end_inclusive: 767,
                    index: 2,
                },
                ByteRange {
                    start: 768,
                    end_inclusive: 999,
                    index: 3,
                },
            ]
        );
        assert_eq!(
            ChunkPlanner::plan_ranges(1024, 256)
                .iter()
                .map(ByteRange::byte_len)
                .collect::<Vec<_>>(),
            vec![256, 256, 256, 256]
        );
        assert!(ChunkPlanner::plan_ranges(0, 256).is_empty());
        assert_eq!(
            ChunkPlanner::plan_ranges(1, 256),
            vec![ByteRange {
                start: 0,
                end_inclusive: 0,
                index: 0,
            }]
        );
    }

    #[test]
    fn planner_defaults_zero_chunk_size_and_clamps_oversized_chunks() {
        let default_ranges = ChunkPlanner::plan_ranges(DEFAULT_CHUNK_SIZE * 2 + 1, 0);
        assert_eq!(default_ranges.len(), 3);
        assert_eq!(default_ranges[0].byte_len(), DEFAULT_CHUNK_SIZE);
        assert_eq!(default_ranges[2].byte_len(), 1);

        let clamped = ChunkPlanner::plan_ranges(MAX_CHUNK_SIZE * 2 + 5, MAX_CHUNK_SIZE * 4);
        assert_eq!(clamped.len(), 3);
        assert_eq!(clamped[0].byte_len(), MAX_CHUNK_SIZE);
        assert_eq!(clamped[1].byte_len(), MAX_CHUNK_SIZE);
        assert_eq!(clamped[2].byte_len(), 5);
    }

    #[test]
    fn planner_whole_file_and_bounds() {
        assert_eq!(
            ChunkPlanner::plan_whole_file(1234),
            vec![ByteRange {
                start: 0,
                end_inclusive: 1233,
                index: 0,
            }]
        );
        assert!(ChunkPlanner::plan_whole_file(0).is_empty());
        assert_eq!(
            ChunkPlanner::plan_ranges_bounded(100, 30, 100)
                .expect("within max")
                .len(),
            4
        );
        assert!(matches!(
            ChunkPlanner::plan_ranges_bounded(101, 30, 100),
            Err(ChunkError::PayloadTooLarge {
                size: 101,
                max: 100
            })
        ));
        assert!(matches!(
            ChunkPlanner::plan_whole_file_bounded(101, 100),
            Err(ChunkError::PayloadTooLarge {
                size: 101,
                max: 100
            })
        ));
        assert_eq!(
            ChunkPlanner::plan_whole_file_bounded(100, 100)
                .expect("within max")
                .len(),
            1
        );
    }

    #[test]
    fn assembler_accepts_out_of_order_chunks_and_reports_progress() {
        let mut assembler = ChunkAssembler::new(10, 100).expect("assembler");
        assert!(!assembler.is_complete());
        assert_eq!(
            assembler.missing_ranges(),
            vec![ByteRange {
                start: 0,
                end_inclusive: 9,
                index: 0,
            }]
        );
        assert!(matches!(
            assembler.assemble(),
            Err(ChunkError::MissingChunks)
        ));

        assembler
            .add_chunk(1, 4, vec![4, 5, 6, 7])
            .expect("chunk 1");
        assert_eq!(
            assembler.missing_ranges(),
            vec![
                ByteRange {
                    start: 0,
                    end_inclusive: 3,
                    index: 0,
                },
                ByteRange {
                    start: 8,
                    end_inclusive: 9,
                    index: 1,
                },
            ]
        );
        assert_eq!(assembler.received_bytes(), 4);
        assert_eq!(assembler.chunk_count(), 1);

        assembler.add_chunk(2, 8, vec![8, 9]).expect("chunk 2");
        assembler
            .add_chunk(0, 0, vec![0, 1, 2, 3])
            .expect("chunk 0");
        assert!(assembler.is_complete());
        assert!(assembler.missing_ranges().is_empty());
        assert_eq!(assembler.received_bytes(), 10);
        assert_eq!(assembler.chunk_count(), 3);
        assert_eq!(
            assembler.assemble().expect("assemble"),
            vec![0, 1, 2, 3, 4, 5, 6, 7, 8, 9]
        );
    }

    #[test]
    fn assembler_rejects_duplicate_sequences_and_overlaps() {
        let mut assembler = ChunkAssembler::new(10, 100).expect("assembler");
        assembler
            .add_chunk(0, 0, vec![0, 1, 2, 3])
            .expect("first chunk");

        assert!(matches!(
            assembler.add_chunk(0, 0, vec![0, 1, 2, 3]),
            Err(ChunkError::DuplicateSequence(0))
        ));
        assert!(matches!(
            assembler.add_chunk(0, 4, vec![4, 5]),
            Err(ChunkError::DuplicateSequence(0))
        ));
        assert!(matches!(
            assembler.add_chunk(1, 2, vec![2, 3, 4, 5]),
            Err(ChunkError::Overlap)
        ));
        assert!(matches!(
            assembler.add_chunk(1, 0, vec![9]),
            Err(ChunkError::Overlap)
        ));
        assert_eq!(assembler.chunk_count(), 1);
        assert_eq!(assembler.received_bytes(), 4);

        // Adjacent non-overlapping chunk succeeds and can be appended out of order.
        assembler.add_chunk(2, 4, vec![4]).expect("adjacent chunk");
        assert_eq!(assembler.chunk_count(), 2);
        assert_eq!(assembler.received_bytes(), 5);
    }

    #[test]
    fn assembler_validates_bounds_empty_data_and_max_size() {
        assert!(matches!(
            ChunkAssembler::new(101, 100),
            Err(ChunkError::PayloadTooLarge {
                size: 101,
                max: 100
            })
        ));
        let mut assembler = ChunkAssembler::new(10, 10).expect("assembler");
        assert!(matches!(
            assembler.add_chunk(0, 0, Vec::new()),
            Err(ChunkError::EmptyChunk)
        ));
        assert!(matches!(
            assembler.add_chunk(0, 8, vec![1, 2, 3, 4]),
            Err(ChunkError::OutOfBounds { .. })
        ));
        assert!(matches!(
            assembler.add_chunk(0, 10, vec![1]),
            Err(ChunkError::OutOfBounds { .. })
        ));
        assert!(matches!(
            assembler.add_chunk(0, u64::MAX, vec![1]),
            Err(ChunkError::OutOfBounds { .. })
        ));
        assert_eq!(assembler.chunk_count(), 0);

        let zero = ChunkAssembler::new(0, 0).expect("empty assembler");
        assert!(zero.is_complete());
        assert!(zero.missing_ranges().is_empty());
        assert_eq!(zero.assemble().expect("empty assemble"), Vec::<u8>::new());
    }

    #[test]
    fn missing_ranges_and_gap_repair() {
        let mut assembler = ChunkAssembler::new(20, 100).expect("assembler");
        assembler.add_chunk(0, 0, vec![0, 1, 2, 3]).expect("start");
        assembler
            .add_chunk(1, 8, vec![8, 9, 10, 11])
            .expect("middle");
        assembler
            .add_chunk(2, 16, vec![16, 17, 18, 19])
            .expect("end");
        assert!(!assembler.is_complete());
        assert_eq!(
            assembler.missing_ranges(),
            vec![
                ByteRange {
                    start: 4,
                    end_inclusive: 7,
                    index: 0,
                },
                ByteRange {
                    start: 12,
                    end_inclusive: 15,
                    index: 1,
                },
            ]
        );
        assert!(matches!(
            assembler.assemble(),
            Err(ChunkError::MissingChunks)
        ));

        // Repair the gaps with fresh sequence ids; assembly stays offset-ordered.
        assembler
            .add_chunk(7, 4, vec![4, 5, 6, 7])
            .expect("repair first gap");
        assembler
            .add_chunk(3, 12, vec![12, 13, 14, 15])
            .expect("repair second gap");
        assert!(assembler.is_complete());
        assert_eq!(
            assembler.assemble().expect("assembled"),
            (0_u8..20).collect::<Vec<u8>>()
        );
    }

    #[test]
    fn retry_tracking_is_bounded_and_cleared_by_success() {
        let mut assembler = ChunkAssembler::new(10, 100).expect("assembler");
        assert_eq!(assembler.failure_count(1), 0);
        assert!(assembler.can_retry(1, 2));
        assert_eq!(assembler.retry_chunk(1, 2).expect("first retry"), 1);
        assert_eq!(assembler.failure_count(1), 1);
        assert!(assembler.can_retry(1, 2));
        assert_eq!(assembler.retry_chunk(1, 2).expect("second retry"), 2);
        assert_eq!(assembler.failure_count(1), 2);
        assert!(!assembler.can_retry(1, 2));
        assert!(matches!(
            assembler.retry_chunk(1, 2),
            Err(ChunkError::RetryLimitExceeded)
        ));
        assert_eq!(assembler.failure_count(1), 3);

        assembler
            .add_chunk(1, 0, vec![0, 1, 2, 3])
            .expect("successful retry chunk");
        assert_eq!(assembler.failure_count(1), 0);
        assert!(assembler.can_retry(1, 1));
        assert!(!assembler.can_retry(1, 0));

        assembler.record_failure(9);
        assembler.record_failure(9);
        assert_eq!(assembler.failure_count(9), 2);
        assembler.clear_failures(9);
        assert_eq!(assembler.failure_count(9), 0);
    }

    #[test]
    fn planner_and_assembler_survive_varied_sizes_and_permutations() {
        let totals = [1_u64, 2, 7, 255, 256, 257, 1000, 1025];
        let chunk_sizes = [1_u64, 2, 7, 64, 256, 1000, 4096];
        for total in totals {
            for chunk_size in chunk_sizes {
                let ranges = ChunkPlanner::plan_ranges(total, chunk_size);
                assert!(!ranges.is_empty());
                let effective = chunk_size.min(MAX_CHUNK_SIZE);
                let total_usize = usize::try_from(total).expect("test total fits usize");
                let mut expected = vec![0_u8; total_usize];
                let mut next_start = 0_u64;
                for (position, range) in ranges.iter().enumerate() {
                    assert_eq!(range.start, next_start);
                    assert_eq!(
                        range.index,
                        u32::try_from(position).expect("test index fits u32")
                    );
                    assert_eq!(range.end_inclusive, range.start + range.byte_len() - 1);
                    assert!(range.byte_len() >= 1);
                    assert!(range.byte_len() <= effective);
                    let value = u8::try_from((position * 31 + 7) % 251).expect("byte value");
                    let start = usize::try_from(range.start).expect("start fits usize");
                    let end = usize::try_from(range.end_inclusive).expect("end fits usize");
                    expected[start..=end].fill(value);
                    next_start = range.end_inclusive + 1;
                }
                assert_eq!(next_start, total);

                for pattern in 0..3 {
                    let mut assembler = ChunkAssembler::new(total, total + 16).expect("assembler");
                    let order: Vec<usize> = match pattern {
                        0 => (0..ranges.len()).collect(),
                        1 => (0..ranges.len()).rev().collect(),
                        _ => (0..ranges.len())
                            .filter(|index| *index % 2 == 0)
                            .chain((0..ranges.len()).filter(|index| *index % 2 == 1))
                            .collect(),
                    };
                    for position in order {
                        let range = ranges[position];
                        let value = u8::try_from((position * 31 + 7) % 251).expect("byte value");
                        let length =
                            usize::try_from(range.byte_len()).expect("range length fits usize");
                        assembler
                            .add_chunk(range.index, range.start, vec![value; length])
                            .expect("add planned chunk");
                        if assembler.is_complete() {
                            assert!(assembler.missing_ranges().is_empty());
                        } else {
                            assert!(!assembler.missing_ranges().is_empty());
                        }
                    }
                    assert!(assembler.is_complete());
                    assert!(assembler.missing_ranges().is_empty());
                    assert_eq!(assembler.assemble().expect("assemble"), expected);
                }
            }
        }
    }
}
