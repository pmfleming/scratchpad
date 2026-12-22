//! Versioned text fixtures shared by performance probes. Setup is outside timing.
use std::io::Write;
use std::path::{Path, PathBuf};

pub const REVISION: u64 = 2;
pub fn kind() -> &'static str {
    if std::env::var("SCRATCHPAD_FIXTURE_KIND").as_deref() == Ok("dedup") {
        "dedup"
    } else {
        "non_repeating"
    }
}

/// Exactly `bytes` of UTF-8: lines of a Unicode prefix and 100 digits from
/// a xorshift sequence seeded by `seed` (one repeated digit for `dedup`).
pub fn text(bytes: usize, seed: u64) -> String {
    let mut output = String::with_capacity(bytes);
    let mut state = seed.max(1);
    let dedup = kind() == "dedup";
    while output.len() < bytes {
        push_prefix(&mut output, bytes);
        push_digits(&mut output, bytes, &mut state, dedup);
        if output.len() < bytes {
            output.push('\n');
        }
    }
    output
}

/// As many of the line prefix's characters as fit in `bytes`.
#[inline]
fn push_prefix(output: &mut String, bytes: usize) {
    for ch in "café 東京 ".chars() {
        if output.len() + ch.len_utf8() > bytes {
            break;
        }
        output.push(ch);
    }
}

/// Up to 100 hexadecimal digits, advancing the xorshift state before each
/// unless the fixture is deduplicated.
#[inline]
fn push_digits(output: &mut String, bytes: usize, state: &mut u64, dedup: bool) {
    for _ in 0..100 {
        if output.len() == bytes {
            break;
        }
        if !dedup {
            *state ^= *state << 13;
            *state ^= *state >> 7;
            *state ^= *state << 17;
        }
        output.push(b"0123456789abcdef"[(*state & 15) as usize] as char);
    }
}

pub fn write(path: &Path, bytes: usize) -> std::io::Result<()> {
    let mut file = std::io::BufWriter::new(std::fs::File::create(path)?);
    let mut offset = 0;
    while offset < bytes {
        let count = (bytes - offset).min(1024 * 1024);
        let seed = if kind() == "dedup" {
            1
        } else {
            0x7192_a335 ^ offset as u64
        };
        file.write_all(text(count, seed).as_bytes())?;
        offset += count;
    }
    file.flush()
}

/// Whether a set of files has second names for the same file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileSet {
    /// Every path is its own file.
    Distinct,
    /// Every 50th path is a hard link to the file before it.
    HardLinked,
}

const HARD_LINK_EVERY: usize = 50;

/// Writes `count` files of `bytes` each, every one with its own text, to a
/// new directory `root` and returns their paths in order.
pub fn write_files(root: &Path, count: usize, bytes: usize, set: FileSet) -> Vec<PathBuf> {
    std::fs::create_dir_all(root).expect("create the file fixture directory");
    let paths: Vec<_> = (0..count)
        .map(|index| root.join(format!("file_{index:05}.txt")))
        .collect();
    for (index, path) in paths.iter().enumerate() {
        if set == FileSet::HardLinked && index % HARD_LINK_EVERY == HARD_LINK_EVERY - 1 {
            std::fs::hard_link(&paths[index - 1], path).expect("link a file fixture");
        } else {
            std::fs::write(path, text(bytes, 0x51f3_77a1 ^ index as u64))
                .expect("write a file fixture");
        }
    }
    paths
}

pub fn contract(backing: &str, production: bool, path: &str) -> serde_json::Value {
    serde_json::json!({"text_backing":backing,"production_path":production,"code_path":path,
        "fixture_kind":kind(),"fixture_revision":REVISION})
}

#[cfg(test)]
mod tests {
    #[test]
    fn exact_utf8_is_deterministic_and_distinct_across_store_chunks() {
        let text = super::text(1024 * 1024 + 17, 99);
        assert_eq!(text.len(), 1024 * 1024 + 17);
        assert_eq!(text, super::text(text.len(), 99));
        let chunks: std::collections::HashSet<_> = text.as_bytes().chunks(256 * 1024).collect();
        assert_eq!(chunks.len(), 5);
        assert!(text.contains("東京"));
        for bytes in 0..100 {
            assert_eq!(super::text(bytes, 99).len(), bytes);
        }
    }

    #[test]
    fn fixture_bytes_are_unchanged() {
        use sha2::{Digest, Sha256};
        // Probe reports carry fixture digests; any change to these bytes
        // makes old and new measurements incomparable.
        let digest = |bytes, seed| format!("{:x}", Sha256::digest(super::text(bytes, seed)));
        assert_eq!(
            digest(1024 * 1024 + 17, 99),
            "3634f70b16a3f2397c29a0098b82fe20494b6af5f5c7b6d85e2fb8d28c37c86a"
        );
        assert_eq!(
            digest(4093, 0x7192_a335),
            "b22638c6598e42f8a55df8bae8215a3e693f6cd9fcd91488e3de68eb70ea5233"
        );
    }
}
