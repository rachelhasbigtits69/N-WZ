//! Byte-range splitting of documents. `parts`: `<name>.001`, `.002` and so on as `Part` entries over the original; no
//! part file is written.

use rmlx_types::{FileEntry, Part, StepId};

pub(super) fn parts(entry: &FileEntry, total: u64, chunk: u64) -> Vec<FileEntry> {
    let chunk = chunk.max(1);
    (0..total.div_ceil(chunk))
        .map(|i| {
            let offset = i * chunk;
            let len = chunk.min(total - offset);
            let mut path = entry.path.clone().into_os_string();
            path.push(format!(".{:03}", i + 1));
            FileEntry {
                path: path.into(),
                size: len,
                kind: entry.kind,
                origin_step: Some(StepId::Split),
                part: Some(Part { source: entry.path.clone(), offset, len }),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use rmlx_types::{FileEntry, FileKind};

    use super::parts;
    use crate::transcode::split::chunk;

    const GIB: u64 = 1 << 30;
    const MIB: u64 = 1 << 20;

    fn layout(equal: bool) -> Vec<(String, u64, u64)> {
        let (size, split) = (5 * GIB, 2000 * MIB);
        let entry = FileEntry::new("d/a.bin", size, FileKind::Other);
        parts(&entry, size, chunk(size, split, equal))
            .into_iter()
            .map(|p| {
                let range = p.part.unwrap();
                assert_eq!((range.source.to_str(), range.len), (Some("d/a.bin"), p.size));
                (p.path.to_string_lossy().into_owned(), range.offset, range.len)
            })
            .collect()
    }

    #[test]
    fn five_gib_at_2000_mib_splits_as_split_does() {
        let [a, b, c] = ["d/a.bin.001", "d/a.bin.002", "d/a.bin.003"].map(String::from);
        let plain = [(a.clone(), 0, 2_097_152_000), (b.clone(), 2_097_152_000, 2_097_152_000)];
        assert_eq!(layout(false), [plain[0].clone(), plain[1].clone(), (c.clone(), 4_194_304_000, 1_174_405_120)]);
        let equal = [(a, 0, 1_789_569_708), (b, 1_789_569_708, 1_789_569_708), (c, 3_579_139_416, 1_789_569_704)];
        assert_eq!(layout(true), equal);
        let small = parts(&FileEntry::new("x", 7, FileKind::Other), 7, chunk(7, 4, true));
        assert_eq!(small.iter().map(|p| p.size).collect::<Vec<_>>(), [4, 3]);
    }
}
