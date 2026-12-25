//! Frame-time log: one line per `retro_run` and a summary for the spike's pacing check.

use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;
use std::time::Instant;

pub struct FrameLog {
    out: BufWriter<File>,
    last: Option<Instant>,
    deltas_ms: Vec<f32>,
    dups: u64,
}

impl FrameLog {
    pub fn create(path: &Path) -> std::io::Result<Self> {
        let mut out = BufWriter::new(File::create(path)?);
        writeln!(out, "frame\tdelta_ms\tdup")?;
        Ok(Self {
            out,
            last: None,
            deltas_ms: Vec::new(),
            dups: 0,
        })
    }

    /// Records one `retro_run` that started at `now`; `dup` when the core re-presented the last frame.
    pub fn record(&mut self, now: Instant, dup: bool) {
        let delta = self.last.map_or(0.0, |l| (now - l).as_secs_f32() * 1000.0);
        if self.last.is_some() {
            self.deltas_ms.push(delta);
        }
        self.last = Some(now);
        self.dups += u64::from(dup);
        let _ = writeln!(
            self.out,
            "{}\t{delta:.3}\t{}",
            self.deltas_ms.len(),
            u8::from(dup)
        );
    }

    pub fn summary(&self) -> String {
        summarize(&self.deltas_ms, self.dups)
    }

    pub fn finish(&mut self) {
        let s = self.summary();
        let _ = writeln!(self.out, "# {s}");
        let _ = self.out.flush();
    }
}

/// `frames=N median_ms=M over25_pct=P dups=D` over the frame deltas.
pub fn summarize(deltas_ms: &[f32], dups: u64) -> String {
    if deltas_ms.is_empty() {
        return format!("frames=0 dups={dups}");
    }
    let mut sorted = deltas_ms.to_vec();
    sorted.sort_by(f32::total_cmp);
    let median = sorted[sorted.len() / 2];
    let over = deltas_ms.iter().filter(|&&d| d > 25.0).count();
    let pct = over as f64 * 100.0 / deltas_ms.len() as f64;
    format!(
        "frames={} median_ms={median:.2} over25_pct={pct:.2} dups={dups}",
        deltas_ms.len()
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn summary_median_and_over25() {
        let d = [16.0, 17.0, 16.5, 40.0];
        assert_eq!(
            super::summarize(&d, 2),
            "frames=4 median_ms=17.00 over25_pct=25.00 dups=2"
        );
        assert_eq!(super::summarize(&[], 0), "frames=0 dups=0");
    }
}
