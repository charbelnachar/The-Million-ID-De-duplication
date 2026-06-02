# The "Million ID" De-duplication

## Challenge

Build a utility that identifies duplicate IDs from a binary stream. You will be processing a large volume of data with a strict memory ceiling. You are provided with a binary file (`ids.bin`) containing unsigned 4-byte integers (32-bit).

**ID Range:** 1 to 2,000,000  
**File Format:** Raw binary (little-endian)

### Constraints

| Constraint | Limit |
|---|---|
| Memory | Strictly under 2 MB of RAM |
| Execution time | Under 2 seconds on a standard machine |
| External storage | Not allowed (no Redis, SQLite, etc.) |
| External libraries | Not allowed — standard library only |
| Language | Python, Go, Rust, or Node.js |

### Output

A list of unique duplicate IDs — each ID printed once, regardless of how many times it appears in the file.

---

## Solution

Implemented in **Rust** using a dual-bitset algorithm. Two bit arrays of ~244 KB each track which IDs have been seen and which are duplicates. The file is never loaded into memory — it is streamed in 64 KB chunks.

| Metric | Result |
|---|---|
| Heap used | ~488 KB |
| Execution time | ~0.17 s |
| Duplicate IDs found | 1,186,408 |
| Time complexity | O(N) |
| Space complexity | O(M/8) |

See [SOLUTION.md](SOLUTION.md) for the full write-up.

---

## How to Run

### Prerequisites

Make sure `ids.bin` is in the project root before running anything.

```
Million_ID/
├── ids.bin        ← required
├── src/
├── Cargo.toml
└── Dockerfile
```

---

### Option 1 — Cargo (local Rust)

**Step 1 — Install Rust** (skip if already installed)

```bash
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
source "$HOME/.cargo/env"
```

Requires Rust 1.65 or newer. Verify with:

```bash
rustc --version
```

**Step 2 — Build**

```bash
cargo build --release
```

The binary is placed at `target/release/million-id`.

**Step 3 — Run**

```bash
./target/release/million-id ids.bin
```

Expected output (stderr):
```
Processing 'ids.bin' …
Unique duplicate IDs: 1186408
```

Duplicate IDs are printed to stdout, one per line.

**Save to a file:**

```bash
./target/release/million-id ids.bin > output.txt
```

**Run the test suite:**

```bash
cargo test
```

Expected: 20 tests, all passing.

---

### Option 2 — Docker (no Rust required)

**Step 1 — Build the image**

```bash
docker build -t million-id .
```

This compiles the Rust binary inside the container. Takes 1–3 minutes on first build; subsequent builds are cached.

**Step 2 — Run**

```bash
docker run --rm -v $(pwd)/ids.bin:/data/ids.bin million-id /data/ids.bin
```

**Save to a file:**

```bash
docker run --rm -v $(pwd)/ids.bin:/data/ids.bin million-id /data/ids.bin > output.txt
```

---

### Verify the output

```bash
wc -l output.txt
# expected: 1186408

head -10 output.txt
# expected: 3 5 7 9 10 11 12 13 14 16
```

---

### Error: file not found

If `ids.bin` is missing the program exits immediately:

```
Error: file 'ids.bin' not found.
```

Place `ids.bin` in the project root and try again.

---

## File Structure

```
├── src/
│   ├── main.rs       — core logic (dual-bitset algorithm)
│   └── tests.rs      — 20 unit and integration tests
├── Cargo.toml        — zero external dependencies
├── Dockerfile        — multi-stage build (rust:alpine → alpine)
├── SOLUTION.md       — implementation write-up
└── README.md
```
