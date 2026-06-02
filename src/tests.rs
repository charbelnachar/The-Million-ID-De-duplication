//! Test suite for the de-duplication logic.
//!
//! Organised into four independent modules — one per logical concern — so each
//! test group can be run in isolation with `cargo test <module_name>`.
//! No mutable state is shared between tests; every test allocates its own
//! fresh bitsets and input data.

use super::*;

// ---------------------------------------------------------------------------
// Shared helper — used across all modules below
// ---------------------------------------------------------------------------

/// Pack a slice of `u32` values into their little-endian byte representation.
///
/// Used by multiple test modules to build binary input blobs inline without
/// touching the filesystem.
fn make_binary(ids: &[u32]) -> Vec<u8> {
    ids.iter().flat_map(|id| id.to_le_bytes()).collect()
}

// ---------------------------------------------------------------------------
// Module 1 — bit_array
// Tests the core bit set / bit check logic in isolation.
// ---------------------------------------------------------------------------

mod bit_array {
    use super::*;

    /// Convenience: allocate fresh seen + dupes arrays at full BIT_SIZE.
    fn fresh() -> (Vec<u8>, Vec<u8>) {
        (vec![0u8; BIT_SIZE], vec![0u8; BIT_SIZE])
    }

    /// A single ID processed once must set the corresponding bit in `seen`
    /// and leave `dupes` completely untouched.
    #[test]
    fn test_first_occurrence_sets_seen() {
        let (mut seen, mut dupes) = fresh();
        let data = make_binary(&[42]);
        process_chunk(&data, &mut seen, &mut dupes, MAX_ID);

        let byte_index = (42u32 >> 3) as usize;
        let bit_mask = 1u8 << (42u32 & 7);
        assert!(seen[byte_index] & bit_mask != 0, "seen bit must be set after first occurrence");
        assert_eq!(dupes[byte_index] & bit_mask, 0, "dupes bit must not be set after first occurrence");
    }

    /// The same ID processed twice must set the corresponding bit in `dupes`.
    #[test]
    fn test_second_occurrence_sets_dupes() {
        let (mut seen, mut dupes) = fresh();
        let data = make_binary(&[100, 100]);
        process_chunk(&data, &mut seen, &mut dupes, MAX_ID);

        let byte_index = (100u32 >> 3) as usize;
        let bit_mask = 1u8 << (100u32 & 7);
        assert!(dupes[byte_index] & bit_mask != 0, "dupes bit must be set after second occurrence");
    }

    /// A third (or later) occurrence must not alter the bits — duplicate status
    /// is idempotent once set.
    #[test]
    fn test_third_occurrence_does_not_change_dupes() {
        let (mut seen, mut dupes) = fresh();
        let data = make_binary(&[7, 7, 7]);
        process_chunk(&data, &mut seen, &mut dupes, MAX_ID);

        // After three occurrences both bits are set; a fourth pass must not
        // clear either of them.
        let snapshot_seen  = seen.clone();
        let snapshot_dupes = dupes.clone();
        let extra = make_binary(&[7]);
        process_chunk(&extra, &mut seen, &mut dupes, MAX_ID);

        assert_eq!(seen,  snapshot_seen,  "seen must not change after third occurrence");
        assert_eq!(dupes, snapshot_dupes, "dupes must not change after third occurrence");
    }

    /// ID 1 must map to byte 0, bit 1 (bit-mask 0x02) — verifies there is no
    /// off-by-one at the bottom of the ID space.
    #[test]
    fn test_boundary_id_1() {
        let (mut seen, mut dupes) = fresh();
        let data = make_binary(&[1]);
        process_chunk(&data, &mut seen, &mut dupes, MAX_ID);

        // id=1 → byte_index = 1>>3 = 0, bit_mask = 1<<(1&7) = 0x02
        assert!(seen[0] & 0x02 != 0, "ID 1 must set bit 1 of byte 0 in seen");
        assert_eq!(dupes[0] & 0x02, 0, "dupes must not be set for a single ID 1");
    }

    /// ID MAX_ID must map to the correct byte and bit without an out-of-bounds
    /// access — verifies there is no off-by-one at the top of the ID space.
    #[test]
    fn test_boundary_max_id() {
        let (mut seen, mut dupes) = fresh();
        let data = make_binary(&[MAX_ID]);
        process_chunk(&data, &mut seen, &mut dupes, MAX_ID);

        // id=2_000_000 → byte_index = 250_000, bit_mask = 1<<0 = 0x01
        let byte_index = (MAX_ID >> 3) as usize;
        let bit_mask   = 1u8 << (MAX_ID & 7);
        assert!(seen[byte_index] & bit_mask != 0, "ID MAX_ID must be recorded in seen");
        assert_eq!(dupes[byte_index] & bit_mask, 0, "dupes must not be set for a single MAX_ID");
    }

    /// ID 0 is explicitly out of range and must leave both arrays unchanged.
    #[test]
    fn test_id_zero_is_ignored() {
        let (mut seen, mut dupes) = fresh();
        let data = make_binary(&[0]);
        process_chunk(&data, &mut seen, &mut dupes, MAX_ID);

        assert!(seen.iter().all(|&b| b == 0),  "seen must remain all-zero for ID 0");
        assert!(dupes.iter().all(|&b| b == 0), "dupes must remain all-zero for ID 0");
    }

    /// An ID one above MAX_ID is out of range and must leave both arrays
    /// unchanged — verifies the upper-bound guard works correctly.
    #[test]
    fn test_id_above_max_is_ignored() {
        let (mut seen, mut dupes) = fresh();
        let data = make_binary(&[MAX_ID + 1]);
        process_chunk(&data, &mut seen, &mut dupes, MAX_ID);

        assert!(seen.iter().all(|&b| b == 0),  "seen must remain all-zero for ID > MAX_ID");
        assert!(dupes.iter().all(|&b| b == 0), "dupes must remain all-zero for ID > MAX_ID");
    }
}

// ---------------------------------------------------------------------------
// Module 2 — chunk_processing
// Tests process_chunk with various byte slice inputs.
// ---------------------------------------------------------------------------

mod chunk_processing {
    use super::*;

    fn fresh() -> (Vec<u8>, Vec<u8>) {
        (vec![0u8; BIT_SIZE], vec![0u8; BIT_SIZE])
    }

    /// An empty slice must not panic and must leave both arrays completely
    /// unchanged — guards against underflow in the iteration logic.
    #[test]
    fn test_empty_chunk() {
        let (mut seen, mut dupes) = fresh();
        process_chunk(&[], &mut seen, &mut dupes, MAX_ID);
        assert!(seen.iter().all(|&b| b == 0),  "seen must be untouched for empty chunk");
        assert!(dupes.iter().all(|&b| b == 0), "dupes must be untouched for empty chunk");
    }

    /// A chunk whose byte length is not a multiple of 4 must process all
    /// complete integers and silently discard the trailing bytes — verifies the
    /// partial-chunk guard in the iteration loop.
    #[test]
    fn test_partial_trailing_bytes() {
        let (mut seen, mut dupes) = fresh();
        // Build 2 complete integers followed by 3 junk bytes.
        let mut data = make_binary(&[10, 20]);
        data.extend_from_slice(&[0xAA, 0xBB, 0xCC]); // 3 trailing bytes — must be ignored

        process_chunk(&data, &mut seen, &mut dupes, MAX_ID);

        // IDs 10 and 20 should be seen; the partial bytes must not cause a panic
        // or corrupt the arrays.
        let byte10 = (10u32 >> 3) as usize;
        let mask10 = 1u8 << (10u32 & 7);
        assert!(seen[byte10] & mask10 != 0, "ID 10 must be seen despite trailing bytes");

        let byte20 = (20u32 >> 3) as usize;
        let mask20 = 1u8 << (20u32 & 7);
        assert!(seen[byte20] & mask20 != 0, "ID 20 must be seen despite trailing bytes");
    }

    /// A 4-byte chunk containing a single valid ID must mark it in `seen` and
    /// leave `dupes` empty — basic single-integer smoke test.
    #[test]
    fn test_single_valid_id() {
        let (mut seen, mut dupes) = fresh();
        let data = make_binary(&[500]);
        process_chunk(&data, &mut seen, &mut dupes, MAX_ID);

        let byte_index = (500u32 >> 3) as usize;
        let bit_mask   = 1u8 << (500u32 & 7);
        assert!(seen[byte_index] & bit_mask != 0, "ID 500 must be recorded in seen");
        assert!(dupes.iter().all(|&b| b == 0), "dupes must remain empty for a single unique ID");
    }

    /// Five distinct IDs processed once each must produce an all-zero `dupes`
    /// array — confirms that unique IDs are never mistakenly flagged.
    #[test]
    fn test_distinct_ids_no_duplicates() {
        let (mut seen, mut dupes) = fresh();
        let data = make_binary(&[1, 999, 12345, 99999, 1_500_000]);
        process_chunk(&data, &mut seen, &mut dupes, MAX_ID);
        assert!(dupes.iter().all(|&b| b == 0), "no duplicates expected for five distinct IDs");
    }

    /// Two IDs, each repeated exactly twice, must both appear in `dupes` while
    /// all other bits remain zero — confirms that the seen/dup transition fires
    /// at the correct occurrence count.
    #[test]
    fn test_repeated_ids_produce_dupes() {
        let (mut seen, mut dupes) = fresh();
        let data = make_binary(&[111, 222, 111, 222]);
        process_chunk(&data, &mut seen, &mut dupes, MAX_ID);

        for &id in &[111u32, 222u32] {
            let byte_index = (id >> 3) as usize;
            let bit_mask   = 1u8 << (id & 7);
            assert!(dupes[byte_index] & bit_mask != 0, "ID {id} must be in dupes after two occurrences");
        }
    }
}

// ---------------------------------------------------------------------------
// Module 3 — output_streaming
// Tests stream_duplicates by capturing output into a Vec<u8>.
// ---------------------------------------------------------------------------

mod output_streaming {
    use super::*;

    /// An all-zero `dupes` array must produce no output and return a count of 0
    /// — verifies the base case where no duplicates exist.
    #[test]
    fn test_empty_dupes_produces_no_output() {
        let dupes = vec![0u8; BIT_SIZE];
        let mut buf = Vec::new();
        let count = stream_duplicates(&dupes, MAX_ID, &mut buf);
        assert_eq!(count, 0, "count must be 0 for an empty dupes array");
        assert!(buf.is_empty(), "output must be empty for an empty dupes array");
    }

    /// A single set bit in `dupes` must produce exactly one line containing the
    /// correct ID — verifies that the byte/bit addressing round-trips correctly
    /// through the output phase.
    #[test]
    fn test_single_duplicate_correct_output() {
        let mut dupes = vec![0u8; BIT_SIZE];
        // Manually mark ID 42 as a duplicate.
        let byte_index = (42u32 >> 3) as usize;
        let bit_mask   = 1u8 << (42u32 & 7);
        dupes[byte_index] |= bit_mask;

        let mut buf = Vec::new();
        let count = stream_duplicates(&dupes, MAX_ID, &mut buf);

        assert_eq!(count, 1, "exactly one duplicate expected");
        assert_eq!(String::from_utf8(buf).unwrap().trim(), "[42", "output must be '[42'");
    }

    /// Multiple set bits must be emitted in ascending ID order — verifies that
    /// the linear scan through the bitset produces naturally sorted output.
    #[test]
    fn test_output_is_ascending_order() {
        let mut dupes = vec![0u8; BIT_SIZE];
        // Mark IDs 300, 100, 200 in non-ascending order.
        for &id in &[300u32, 100u32, 200u32] {
            dupes[(id >> 3) as usize] |= 1u8 << (id & 7);
        }

        let mut buf = Vec::new();
        stream_duplicates(&dupes, MAX_ID, &mut buf);

        let output = String::from_utf8(buf).unwrap();
        let ids: Vec<&str> = output
            .trim()
            .trim_start_matches('[')
            .split(", ")
            .collect();
        assert_eq!(ids, vec!["100", "200", "300"], "output must be in ascending order");
    }

    /// The u32 returned by `stream_duplicates` must equal the number of newlines
    /// in the written output — verifies the count is not an off-by-one.
    #[test]
    fn test_returned_count_matches_lines() {
        let mut dupes = vec![0u8; BIT_SIZE];
        let ids_to_mark = [5u32, 50, 500, 5000, 50_000];
        for &id in &ids_to_mark {
            dupes[(id >> 3) as usize] |= 1u8 << (id & 7);
        }

        let mut buf = Vec::new();
        let count = stream_duplicates(&dupes, MAX_ID, &mut buf);

        let output = String::from_utf8(buf).unwrap();
        let item_count = if output.trim().is_empty() {
            0
        } else {
            output.trim().trim_start_matches('[').split(", ").count() as u32
        };
        assert_eq!(count, item_count, "returned count must equal the number of items in the list");
        assert_eq!(count, ids_to_mark.len() as u32, "count must equal the number of marked IDs");
    }
}

// ---------------------------------------------------------------------------
// Module 4 — integration
// End-to-end tests: raw bytes → process_chunk → stream_duplicates → output.
// ---------------------------------------------------------------------------

mod integration {
    use super::*;

    /// Run the full pipeline on a raw byte blob and return the output as a
    /// sorted Vec<u32> (sorted only for assertion convenience — the real output
    /// is already ascending, this just makes the assert readable).
    fn run(ids: &[u32]) -> Vec<u32> {
        let data = make_binary(ids);
        let mut seen  = vec![0u8; BIT_SIZE];
        let mut dupes = vec![0u8; BIT_SIZE];
        process_chunk(&data, &mut seen, &mut dupes, MAX_ID);

        let mut buf = Vec::new();
        stream_duplicates(&dupes, MAX_ID, &mut buf);

        let output = String::from_utf8(buf).unwrap();
        let trimmed = output.trim();
        if trimmed.is_empty() {
            return vec![];
        }
        trimmed
            .trim_start_matches('[')
            .split(", ")
            .filter(|s| !s.is_empty())
            .map(|s| s.parse::<u32>().unwrap())
            .collect()
    }

    /// A known 10-ID input with exactly 2 duplicates must produce exactly those
    /// 2 IDs — end-to-end correctness check with a manually verified expected
    /// output.
    #[test]
    fn test_known_input_known_output() {
        // IDs 3 and 7 appear twice; the others appear once.
        let result = run(&[1, 2, 3, 4, 5, 6, 7, 3, 7, 8]);
        assert_eq!(result, vec![3, 7], "only IDs 3 and 7 should appear in output");
    }

    /// N distinct IDs processed once each must produce empty output — the
    /// pipeline must never emit a false positive.
    #[test]
    fn test_all_unique_ids() {
        let ids: Vec<u32> = (1..=1000).collect();
        let result = run(&ids);
        assert!(result.is_empty(), "no duplicates expected for 1000 distinct IDs");
    }

    /// Every ID duplicated exactly once must produce a full output list —
    /// verifies both that the pipeline scales and that no ID is accidentally
    /// omitted when every slot in the bitset is populated.
    #[test]
    fn test_all_ids_appear_twice() {
        // Use a small range (1–500) so the test runs fast.
        let ids: Vec<u32> = (1u32..=500).chain(1u32..=500).collect();
        let result = run(&ids);
        let expected: Vec<u32> = (1..=500).collect();
        assert_eq!(result, expected, "all 500 IDs must appear in output when each is duplicated");
    }

    /// IDs at the very top of the ID space must be handled without out-of-bounds
    /// access or silent truncation — verifies that BIT_SIZE is large enough for
    /// MAX_ID.
    #[test]
    fn test_large_id_values_near_boundary() {
        // Duplicate IDs 1_999_998, 1_999_999, and 2_000_000.
        let result = run(&[
            1_999_998, 1_999_999, MAX_ID,
            1_999_998, 1_999_999, MAX_ID,
        ]);
        assert_eq!(
            result,
            vec![1_999_998, 1_999_999, MAX_ID],
            "boundary IDs near MAX_ID must be correctly identified as duplicates",
        );
    }
}
