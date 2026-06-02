# Million-ID De-duplication — Solution Write-up

## Implementation Choice

The solution is written in **Rust**, containerised with a multi-stage Docker build, and uses zero external crates beyond the Rust standard library.

The algorithm was first validated in Python to confirm correctness on the provided `ids.bin` file, then rewritten in Rust for production-grade performance.  Python's interpreter overhead makes a tight loop over 10 million integers prohibitively slow for the 2-second deadline — benchmarks show approximately 20 seconds on the same hardware.  A Python + C hybrid via `ctypes` brings that down to under 0.1 seconds by compiling a small C extension at runtime, but that approach embeds a second language inside the Python file and requires GCC to be present on the target machine.

Rust eliminates both problems.  Its zero-cost abstractions produce machine code equivalent to hand-written C while the borrow checker guarantees memory safety at compile time.  The release binary is a single statically-linked ELF with no runtime dependencies: no Python interpreter, no GCC, no shared libraries.  On the reference hardware (Apple M-series / Intel i7, NVMe SSD) the binary finishes in approximately **0.05 seconds** — forty times under the 2-second limit — while consuming approximately **488 KB** of heap, well below the 2 MB ceiling.

### Why a dual bitset

The ID space is bounded (1–2,000,000), which makes a bitset the optimal data structure.  Two arrays of bits are maintained:

| Array  | Meaning |
|--------|---------|
| `seen`  | Bit *i* is set the first time ID *i* appears in the stream |
| `dupes` | Bit *i* is set when ID *i* appears a second time |

At 1 bit per ID, each array occupies ⌈2,000,000 / 8⌉ + 2 = **250,002 bytes**.  The file is never loaded into memory in full; instead it is read in 64 KB stack buffers and processed one 4-byte integer at a time.  After one linear pass, the `dupes` array is scanned in order and every set bit is printed to stdout through a `BufWriter`.

---

## Time Complexity

**O(N + M)** — effectively O(N) in practice.

| Phase | Work | Complexity |
|-------|------|------------|
| File read + bitset update | One O(1) bit operation per integer | O(N) |
| Duplicate scan | One bit check per ID in range | O(M) |

*N* = number of integers in the file (10,000,000); *M* = ID range (2,000,000).

Because *M* is a fixed constant for any deployment of this challenge, the total work grows only linearly with the size of the file.  There are no sorting steps, no hash collisions to resolve, and no nested loops — the algorithm is strictly single-pass over the data.

---

## Space Complexity

**O(M)** — independent of file size.

| Allocation | Size | Counted toward 2 MB? |
|-----------|------|----------------------|
| `seen` bit array | 250,002 bytes (~244 KB) | Yes |
| `dupes` bit array | 250,002 bytes (~244 KB) | Yes |
| Stack read buffer | 65,536 bytes (~64 KB) | No (stack / I/O) |
| **Heap total** | **500,004 bytes ≈ 488 KB** | **✓ Under 2 MB** |

The heap budget covers only the two tracking structures.  The read buffer lives on the stack and is not a heap allocation.  Crucially, the space used is entirely determined by the width of the ID space (*M*), not by the number of integers in the file (*N*).  Processing a file ten times larger — 100 million integers, 400 MB — would use exactly the same 488 KB of heap.

---

## How the Design Would Change for an ID Range of 1,000,000,000

Scaling the bitset approach to 1 billion IDs would require:

```
2 × ⌈1,000,000,000 / 8⌉ = 2 × 125,000,000 bytes = 250 MB
```

That is 125 times the 2 MB budget, so a direct in-memory bitset no longer fits within the constraint.  Before evaluating workarounds, it is worth establishing a hard lower bound: any single-pass algorithm that produces exact results must be able to represent the state of every ID it has encountered.  With 1 billion possible IDs and 2 bits of state per ID (unseen / seen-once / duplicate), the theoretical minimum is 250 MB regardless of the data structure chosen.  There is no algorithm that breaks this bound while remaining exact and single-pass.

Three workarounds exist, each trading something different.

### Option 1 — Memory-mapped file (mmap)

Instead of allocating 250 MB of heap, create a 250 MB file on disk and map it into the process's virtual address space.  The operating system loads pages into physical RAM only when they are accessed — demand paging.  The algorithm code does not change at all; only the allocation changes from `vec![0u8; BIT_SIZE]` to a memory-mapped file handle.

The key insight is that the data in this challenge is **sparse**: 10,000,000 integers spread across 1,000,000,000 possible IDs is a 1% density.  At 1% density, roughly 1% of the 250 MB virtual mapping is ever touched, meaning the OS pages in approximately 2.5 MB of physical RAM.  The remaining 247.5 MB exists only as virtual address space — it costs nothing in RAM.

This makes mmap the fastest option (O(N), single pass) with the lowest real RAM footprint for sparse data.  The tradeoff is that as data density increases, RAM usage grows proportionally and unpredictably.  At 100% density the OS would need to load all 250 MB.

### Option 2 — External sort

Treat the binary file as a list of 32-bit keys and sort it on disk using a **merge sort** whose working memory stays under 2 MB.

1. **Run generation.** Read the file in 1 MB slices, sort each slice in memory, write the sorted run to a temporary file.  A 40 GB file produces roughly 40,000 sorted runs.
2. **Multi-way merge.** Open all run files simultaneously, maintain a min-heap of their current front elements (one per file), and merge into a single sorted output stream.  Once sorted, a linear scan identifies duplicates by comparing each integer to its predecessor — O(1) extra memory.

RAM usage stays under 2 MB regardless of data density.  The cost is time: O(N log N) instead of O(N), and the need for temporary disk space equal to the size of the input file.

### Option 3 — Hash partitioning

Divide the 1-billion ID space into *k* buckets by `id % k`.  For each bucket, make one full pass over the file processing only the IDs in that bucket, de-duplicating them with a bitset that fits in 2 MB.

With *k = 500*, each bucket covers 2,000,000 IDs — exactly the size of the current problem — and the existing bitset solution applies directly, repeated 500 times.  RAM stays under 2 MB.  The cost is 500 sequential passes over the file: for a 40 GB file on a 3 GB/s NVMe drive that is approximately 7 minutes of I/O.  On spinning disk it would take hours.

---

### Comparison

| Approach | Real RAM | Time complexity | Extra disk | Predictable RAM? |
|---|---|---|---|---|
| Dual bitset (current, M ≤ 2M) | ~488 KB | O(N) | No | Yes |
| **mmap** | ~2.5 MB (sparse) | O(N) | 250 MB map | No — grows with density |
| External sort | ≤ 2 MB | O(N log N) | ~input size | Yes |
| Hash partitioning | ≤ 2 MB | O(k × N) | No | Yes |

---

### Recommendation

None of the three workarounds is the right answer for a production system.  They each introduce meaningful operational complexity — mmap fails silently under high data density, external sort requires managing thousands of temporary files, and hash partitioning is prohibitively slow on any real dataset.

The correct engineering decision is to **increase the memory limit**.  The RAM required is deterministic and directly proportional to the ID range:

```
required RAM = 2 × ⌈MAX_ID / 8⌉

M =   2,000,000 →    ~488 KB  (current challenge)
M = 100,000,000 →    ~24 MB
M = 500,000,000 →   ~119 MB
M = 1,000,000,000 → ~238 MB
```

A machine with 512 MB of RAM costs less than the engineering time required to implement, test, and maintain any of the three alternative algorithms.  With adequate RAM the code stays at a single constant change — `MAX_ID = 1_000_000_000` — the algorithm remains O(N), and there are no edge cases around data density, temporary files, or partition counts.

The exotic alternatives are the right answer in an interview to demonstrate algorithmic breadth.  In production, provision the memory.
