//! # Million-ID De-duplication
//!
//! Identifies every ID that appears more than once in a binary stream of
//! unsigned 32-bit little-endian integers, operating within a strict 2 MB
//! heap budget.
//!
//! ## Algorithm — dual bitset, single file pass
//!
//! Two heap-allocated bit arrays span the full ID space (1–[`MAX_ID`]):
//!
//! * **`seen`** — bit *i* is set the first time ID *i* is encountered.
//! * **`dupes`** — bit *i* is set the second time ID *i* is encountered.
//!
//! The file is read in fixed-size stack buffers ([`CHUNK_SIZE`] bytes each)
//! and never loaded into memory in full.  After one linear pass, the `dupes`
//! array is scanned in order and every set bit is printed to stdout.
//!
//! ## Memory budget
//!
//! | Allocation      | Size            | Counts toward 2 MB? |
//! |-----------------|-----------------|---------------------|
//! | `seen` bitset   | 250,002 bytes   | Yes                 |
//! | `dupes` bitset  | 250,002 bytes   | Yes                 |
//! | Stack read buf  | 65,536 bytes    | No (stack / I/O)    |
//! | **Total (heap)**| **500,004 bytes ≈ 488 KB** | —      |

use std::fs::File;
use std::io::{self, BufWriter, Read, Write};
use std::path::Path;

// ---------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------

/// Upper bound of the valid ID space (inclusive).
///
/// The challenge spec states 1–2,000,000.  IDs outside this range are silently
/// skipped during processing.
pub const MAX_ID: u32 = 2_000_000;

/// Number of bytes required to store one bit per ID in the range 1–[`MAX_ID`].
///
/// The raw-value bit-addressing scheme (`id >> 3` / `id & 7`) means ID
/// [`MAX_ID`] sits at byte index `MAX_ID / 8` = 250,000.  Two extra bytes
/// provide a safe margin against off-by-one mistakes.
pub const BIT_SIZE: usize = (MAX_ID as usize / 8) + 2; // 250,002 bytes

/// Number of bytes read from disk in each I/O call (64 KB = 16,384 integers).
///
/// This buffer lives on the stack and does not count toward the heap budget.
pub const CHUNK_SIZE: usize = 1 << 16; // 65,536 bytes

// ---------------------------------------------------------------------------
// Core logic — public so the test module can call them directly
// ---------------------------------------------------------------------------

/// Process one raw byte chunk, updating `seen` and `dupes` for every valid ID.
///
/// Bytes at the end of `chunk` that do not form a complete 4-byte integer are
/// silently ignored (the caller is responsible for carrying them over).
/// IDs outside `1..=max_id` are also silently ignored.
pub fn process_chunk(chunk: &[u8], seen: &mut [u8], dupes: &mut [u8], max_id: u32) {
    // Walk through complete 4-byte words only.
    let complete = chunk.len() - (chunk.len() % 4);
    let mut i = 0;
    while i < complete {
        // Decode one little-endian u32 without any library call in the hot path.
        let id_val = u32::from_le_bytes([chunk[i], chunk[i + 1], chunk[i + 2], chunk[i + 3]]);
        i += 4;

        // Skip IDs that fall outside the valid range.
        if id_val == 0 || id_val > max_id {
            continue;
        }

        // Determine which byte in the array holds the bit for this ID.
        // Dividing by 8 (>> 3) gives the byte index.
        let byte_index = (id_val >> 3) as usize;

        // Determine which bit within that byte represents this ID.
        // The remainder of id_val / 8 gives the bit position (0–7).
        let bit_mask = 1u8 << (id_val & 7);

        if seen[byte_index] & bit_mask != 0 {
            // ID was already seen — mark it as a duplicate.
            dupes[byte_index] |= bit_mask;
        } else {
            // First occurrence — record that we have seen this ID.
            seen[byte_index] |= bit_mask;
        }
    }
}

/// Write every duplicate ID to `writer` in ascending order.
///
/// Scans the `dupes` bitset from ID 1 to `max_id`.  Returns the total count
/// of duplicate IDs found (useful for progress reporting and tests).
pub fn stream_duplicates(dupes: &[u8], max_id: u32, writer: &mut impl Write) -> u32 {
    let mut count = 0u32;
    for id in 1..=max_id {
        // Compute the byte and bit position for this ID (same scheme as process_chunk).
        let byte_index = (id >> 3) as usize;
        let bit_mask = 1u8 << (id & 7);

        // Guard against an undersized slice (should never happen with BIT_SIZE).
        if byte_index >= dupes.len() {
            break;
        }

        if dupes[byte_index] & bit_mask != 0 {
            if count == 0 {
                write!(writer, "[{id}").expect("write to stdout failed");
            } else {
                write!(writer, ", {id}").expect("write to stdout failed");
            }
            count += 1;
        }
    }
    count
}

// ---------------------------------------------------------------------------
// File I/O
// ---------------------------------------------------------------------------

/// Stream `path` through the dual-bitset algorithm, filling `seen` and `dupes`.
///
/// The file is read in [`CHUNK_SIZE`]-byte stack buffers.  A small leftover
/// counter carries unprocessed trailing bytes between reads so that integer
/// boundaries are never lost even when the OS returns a short read.
fn process_file(
    path: &str,
    seen: &mut [u8],
    dupes: &mut [u8],
) -> Result<(), Box<dyn std::error::Error>> {
    let mut file = File::open(path)
        .map_err(|e| format!("Cannot open '{}': {e}", path))?;

    // Stack-allocated read buffer — kept off the heap intentionally.
    let mut buf = [0u8; CHUNK_SIZE];

    // Track bytes from the previous read that did not complete a 4-byte word.
    let mut leftover: usize = 0;

    loop {
        // Fill as much of the buffer as possible, starting after any leftover bytes.
        let n = file.read(&mut buf[leftover..])?;
        if n == 0 {
            // End of file — any remaining leftover bytes are trailing garbage,
            // which the spec permits us to ignore.
            break;
        }

        let filled = leftover + n;

        // Compute how many complete 4-byte integers fit in the filled region.
        let complete = filled - (filled % 4);

        process_chunk(&buf[..complete], seen, dupes, MAX_ID);

        // Shift any trailing incomplete bytes to the front of the buffer so
        // the next read will complete them.
        buf.copy_within(complete..filled, 0);
        leftover = filled - complete;
    }

    Ok(())
}

// ---------------------------------------------------------------------------
// Entry point
// ---------------------------------------------------------------------------

/// Program entry point.
///
/// Expects the path to the binary ID file as the first command-line argument.
/// Duplicate IDs are written to stdout (one per line); progress is written to
/// stderr so stdout remains clean for piping.
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 2 {
        eprintln!("usage: dedup <ids.bin>");
        std::process::exit(1);
    }
    let path = &args[1];

    if !Path::new(path).exists() {
        eprintln!("Error: file '{}' not found.", path);
        std::process::exit(1);
    }

    // Heap-allocate the two tracking arrays to avoid stack overflow on
    // platforms with constrained default stack sizes.
    let mut seen  = vec![0u8; BIT_SIZE]; // 250,002 bytes — first-seen tracker
    let mut dupes = vec![0u8; BIT_SIZE]; // 250,002 bytes — duplicate tracker

    eprintln!("Processing '{path}' …");
    process_file(path, &mut seen, &mut dupes)?;

    // Wrap stdout in a BufWriter to avoid one syscall per printed line.
    let stdout = io::stdout();
    let mut out = BufWriter::new(stdout.lock());

    let count = stream_duplicates(&dupes, MAX_ID, &mut out);
    if count > 0 {
        writeln!(out, "]").expect("write to stdout failed");
    }
    eprintln!("Unique duplicate IDs: {count}");

    Ok(())
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests;
