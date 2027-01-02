//! Reads ffprobe's packet rows as they stream by, keeping only the keyframes. `Mark`: seconds from the video's first
//! packet, which is where ffmpeg's segment muxer counts from, and byte offset; `Keyframes::line`: takes one row of
//! `time,offset,flags`; `marks`: them in order, or none when an offset is negative or there are over a million.

pub(crate) type Mark = (f64, u64);

const MOST: usize = 1_000_000;

#[derive(Debug, Default)]
pub(super) struct Keyframes {
    marks: Vec<Mark>,
    start: Option<f64>,
    unusable: bool,
}

impl Keyframes {
    pub(super) fn line(&mut self, line: &str) {
        let mut cols = line.trim().split(',');
        let (Some(time), Some(offset), Some(flags)) = (cols.next(), cols.next(), cols.next()) else { return };
        let Some(time) = time.parse::<f64>().ok().filter(|t| t.is_finite()) else { return };
        let start = *self.start.get_or_insert(time);
        let (true, Ok(offset)) = (flags.starts_with('K'), offset.parse::<i64>()) else { return };
        match u64::try_from(offset) {
            Ok(offset) if self.marks.len() < MOST => self.marks.push((time - start, offset)),
            _ => self.unusable = true,
        }
    }

    pub(super) fn marks(mut self) -> Vec<Mark> {
        if self.unusable {
            return Vec::new();
        }
        self.marks.sort_by(|a, b| a.0.total_cmp(&b.0));
        self.marks
    }
}

#[cfg(test)]
mod tests {
    use super::{Keyframes, Mark};

    fn read(rows: &str) -> Vec<Mark> {
        let mut keyframes = Keyframes::default();
        rows.lines().for_each(|row| keyframes.line(row));
        keyframes.marks()
    }

    #[test]
    fn recorded_rows_give_keyframes_counted_from_the_first_packet() {
        let ts = "1001.500000,564,K__,MPEGTS Stream ID,224\n1001.625000,9000,___\nN/A,9500,K__\n\
            1009.500000,8029856,K__,MPEGTS Stream ID,224\n1005.500000,3918296,K__\n1013.000000,N/A,K__\n\n";
        assert_eq!(read(ts), [(0.0, 564), (4.0, 3_918_296), (8.0, 8_029_856)]);
        assert_eq!(read("1.000000,48,___\n4.000000,90,KD_\n"), [(3.0, 90)], "a file cut from a stream");
        assert_eq!(read("0.000000,48,K__\n4.000000,-1,K__\n"), []);
    }
}
