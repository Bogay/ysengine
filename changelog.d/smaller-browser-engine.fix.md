**The browser engine is 5% smaller to download** (8.04 MB gzipped, from 8.46). A change in the Rust
compiler had copied the memory allocator into every place that frees memory.
