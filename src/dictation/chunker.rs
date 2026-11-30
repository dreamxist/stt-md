//! Cuts a dictation into pieces whisper can start on before it is over.
//!
//! Whisper decodes at most 30 s at a time, so a 70-second dictation is three
//! decodes. Run when the key is released, that is three waits in a row; run
//! as the audio arrives, the first two happen while the person is still
//! talking and only the last piece is left for after.

/// Samples per second of everything in here.
pub const RATE: usize = 16_000;
const FRAME: usize = RATE / 50;
/// Same limits as the meeting transcriber's windows, so a piece handed to it
/// is decoded as one window.
const MAX_PIECE: usize = 28 * RATE;
const MIN_PIECE: usize = 18 * RATE;

#[derive(Default)]
pub struct Chunker {
    pending: Vec<f32>,
}

impl Chunker {
    pub fn push(&mut self, samples_16k: &[f32]) {
        self.pending.extend_from_slice(samples_16k);
    }

    /// A piece that is ready to decode, once enough audio has piled up: cut
    /// at the quietest 20 ms between 18 and 28 s, so not in the middle of a
    /// word.
    pub fn take_ready(&mut self) -> Option<Vec<f32>> {
        if self.pending.len() < MAX_PIECE {
            return None;
        }
        let quietest = (MIN_PIECE / FRAME..MAX_PIECE / FRAME)
            .min_by(|&a, &b| self.energy(a).total_cmp(&self.energy(b)))
            .unwrap_or(MAX_PIECE / FRAME - 1);
        let cut = (quietest + 1) * FRAME;
        let rest = self.pending.split_off(cut);
        Some(std::mem::replace(&mut self.pending, rest))
    }

    /// Whatever is left when the dictation ends.
    pub fn take_rest(&mut self) -> Vec<f32> {
        std::mem::take(&mut self.pending)
    }

    pub fn pending_secs(&self) -> f32 {
        self.pending.len() as f32 / RATE as f32
    }

    fn energy(&self, frame: usize) -> f32 {
        self.pending[frame * FRAME..(frame + 1) * FRAME].iter().map(|s| s * s).sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(secs: f32) -> Vec<f32> {
        (0..(secs * RATE as f32) as usize).map(|i| (i as f32 * 0.2).sin() * 0.3).collect()
    }

    #[test]
    fn a_short_dictation_is_one_piece_at_the_end() {
        let mut chunker = Chunker::default();
        chunker.push(&tone(12.0));
        assert!(chunker.take_ready().is_none());
        chunker.push(&tone(15.9));
        assert!(chunker.take_ready().is_none());
        assert!((chunker.pending_secs() - 27.9).abs() < 0.01);
        assert_eq!(chunker.take_rest().len(), tone(12.0).len() + tone(15.9).len());
        assert!(chunker.take_rest().is_empty());
    }

    #[test]
    fn a_long_one_is_cut_at_the_pause() {
        let mut audio = tone(40.0);
        // A breath at second 23.
        for sample in &mut audio[23 * RATE..23 * RATE + RATE / 2] {
            *sample = 0.0;
        }
        let mut chunker = Chunker::default();
        chunker.push(&audio);
        let first = chunker.take_ready().expect("28 s are enough to cut");
        assert_eq!(first.len(), 23 * RATE + FRAME);
        assert!(chunker.take_ready().is_none(), "17 s left: not yet");
        let rest = chunker.take_rest();
        assert_eq!(first.len() + rest.len(), audio.len());
        assert_eq!([first, rest].concat(), audio);
    }

    #[test]
    fn without_a_pause_the_cut_still_falls_inside_the_limits() {
        let mut chunker = Chunker::default();
        chunker.push(&tone(95.0));
        let mut pieces = Vec::new();
        while let Some(piece) = chunker.take_ready() {
            pieces.push(piece.len());
        }
        pieces.push(chunker.take_rest().len());
        assert!(pieces.len() >= 4);
        assert!(pieces[..pieces.len() - 1].iter().all(|&len| (MIN_PIECE..=MAX_PIECE).contains(&len)));
        assert!(*pieces.last().unwrap() < MAX_PIECE);
        assert_eq!(pieces.iter().sum::<usize>(), 95 * RATE);
    }
}
