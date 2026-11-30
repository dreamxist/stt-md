//! How loud the microphone is, for the bars of the floating recorder.
//!
//! Speech into a laptop microphone is quiet in linear terms (an RMS of one
//! or two hundredths of full scale), so the bars follow decibels: a level
//! drawn in proportion to the RMS barely leaves the floor.

use std::sync::atomic::{AtomicU32, Ordering};

/// Below this the room is taken to be silent, and the bars rest.
const FLOOR_DB: f32 = -58.0;
/// A loud voice close to the microphone: the bars are full.
const FULL_DB: f32 = -14.0;

/// Root mean square of a block, 0 for an empty one.
pub fn rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt()
}

/// One channel out of interleaved frames: their mean.
pub fn mono(interleaved: Vec<f32>, channels: usize) -> Vec<f32> {
    match channels {
        0 | 1 => interleaved,
        n => interleaved.chunks(n).map(|frame| frame.iter().sum::<f32>() / n as f32).collect(),
    }
}

/// An RMS as the bars show it, 0 to 1 along the decibel scale.
pub fn shown(rms: f32) -> f32 {
    if !rms.is_finite() || rms <= 0.0 {
        return 0.0;
    }
    let db = 20.0 * rms.log10();
    ((db - FLOOR_DB) / (FULL_DB - FLOOR_DB)).clamp(0.0, 1.0)
}

/// The loudest value offered since it was last taken, shared between the
/// audio thread and whoever draws. The reader comes by thirty times a
/// second and the audio in blocks of a hundredth: keeping only the latest
/// block would show whichever one happened to be last, quiet ones included.
#[derive(Debug, Default)]
pub struct Loudest(AtomicU32);

impl Loudest {
    pub fn offer(&self, value: f32) {
        if value.is_finite() && value > 0.0 {
            // The bit patterns of positive floats order the way the floats do.
            self.0.fetch_max(value.to_bits(), Ordering::Relaxed);
        }
    }

    /// The loudest since the last call, and starts over.
    pub fn take(&self) -> f32 {
        f32::from_bits(self.0.swap(0, Ordering::Relaxed))
    }

    /// The loudest so far, left in place.
    pub fn peek(&self) -> f32 {
        f32::from_bits(self.0.load(Ordering::Relaxed))
    }
}

/// Gain for the eye only: how tall the bars stand for a given loudness,
/// set by what this microphone and this voice have been doing. A fixed
/// scale leaves a quiet voice on a quiet microphone near the floor; here
/// the room's own noise is the floor and the recent voice is the top, so
/// ordinary speech fills most of the height and silence lies flat. The
/// audio that is recorded and transcribed is never touched.
#[derive(Debug, Clone)]
pub struct AutoGain {
    /// The room, in dB: falls to a quieter moment at once, creeps up.
    floor: f32,
    /// The voice lately, in dB: jumps up to a louder one, lets go slowly.
    top: f32,
}

/// Nothing below this is ever drawn: digital silence, a muted microphone.
const SILENCE_DB: f32 = -75.0;
/// How far over the room a sound must be before a bar moves.
const GATE_DB: f32 = 5.0;
/// The least distance kept between room and voice, so that a room with
/// nobody talking is not stretched to fill the bars.
const SPAN_DB: f32 = 14.0;
/// How fast the floor rises toward a steady sound, and the top falls back.
const FLOOR_RISE_DB_S: f32 = 2.0;
const TOP_FALL_DB_S: f32 = 4.0;

impl Default for AutoGain {
    fn default() -> Self {
        Self { floor: -62.0, top: -34.0 }
    }
}

impl AutoGain {
    /// How tall to draw `rms`, 0 to 1, `dt` seconds after the last call.
    pub fn show(&mut self, rms: f32, dt: f32) -> f32 {
        let dt = if dt.is_finite() { dt.clamp(0.0, 0.25) } else { 0.0 };
        if !rms.is_finite() || rms <= 0.0 {
            return 0.0;
        }
        let db = (20.0 * rms.log10()).min(0.0);
        if db < SILENCE_DB {
            return 0.0;
        }
        // The floor is the quietest the room gets: down fast, up slowly.
        self.floor = if db < self.floor {
            self.floor + (db - self.floor) * (dt * 10.0).min(1.0)
        } else {
            (self.floor + FLOOR_RISE_DB_S * dt).min(db)
        };
        // The top is the voice: up fast, and back down slowly in a pause.
        self.top = if db > self.top {
            self.top + (db - self.top) * (dt * 14.0).min(1.0)
        } else {
            self.top - TOP_FALL_DB_S * dt
        }
        .max(self.floor + SPAN_DB);
        let gate = self.floor + GATE_DB;
        ((db - gate) / (self.top - gate)).clamp(0.0, 1.0)
    }
}

/// What the microphone of one dictation has been doing.
#[derive(Debug, Default)]
pub struct Meter {
    /// For the bars: loudest block since they were last drawn.
    recent: Loudest,
    /// For the log: loudest block of the whole dictation.
    peak: Loudest,
}

impl Meter {
    /// A block of mono audio as it arrives from the microphone.
    pub fn hear(&self, block: &[f32]) {
        let level = rms(block);
        self.recent.offer(level);
        self.peak.offer(level);
    }

    /// The loudest block since this was last asked, as a raw RMS.
    pub fn recent(&self) -> f32 {
        self.recent.take()
    }

    /// What to draw now on a fixed scale, 0 to 1.
    pub fn level(&self) -> f32 {
        shown(self.recent.take())
    }

    /// The loudest block of the dictation, as a raw RMS (0 to 1).
    pub fn peak(&self) -> f32 {
        self.peak.peek()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 220 Hz tone at 48 kHz, in blocks of 480 samples like the ones the
    /// microphone delivers.
    fn tone(amplitude: f32, blocks: usize) -> Vec<Vec<f32>> {
        (0..blocks)
            .map(|b| {
                (0..480)
                    .map(|i| {
                        let t = (b * 480 + i) as f32 / 48_000.0;
                        amplitude * (std::f32::consts::TAU * 220.0 * t).sin()
                    })
                    .collect()
            })
            .collect()
    }

    #[test]
    fn the_level_rises_with_a_voice_and_rests_in_silence() {
        let meter = Meter::default();
        assert_eq!(meter.level(), 0.0);
        for block in tone(0.0, 10) {
            meter.hear(&block);
        }
        assert_eq!(meter.level(), 0.0);

        // A quiet voice: an RMS near 0.014, which a linear meter would
        // draw as a bar one or two pixels tall.
        for block in tone(0.02, 10) {
            meter.hear(&block);
        }
        let quiet = meter.level();
        assert!((0.3..0.6).contains(&quiet), "{quiet}");

        for block in tone(0.2, 10) {
            meter.hear(&block);
        }
        let loud = meter.level();
        assert!(loud > quiet + 0.3 && loud <= 1.0, "{loud}");

        // Taken, it starts over: silence after a voice is drawn as silence.
        for block in tone(0.0, 10) {
            meter.hear(&block);
        }
        assert_eq!(meter.level(), 0.0);
    }

    #[test]
    fn the_loudest_block_between_two_readings_is_the_one_shown() {
        let meter = Meter::default();
        meter.hear(&tone(0.2, 1)[0]);
        // Ten quiet blocks arrive before the reader comes back.
        for block in tone(0.001, 10) {
            meter.hear(&block);
        }
        assert!(meter.level() > 0.8);
    }

    #[test]
    fn the_peak_of_the_dictation_survives_the_readings() {
        let meter = Meter::default();
        assert_eq!(meter.peak(), 0.0);
        for block in tone(0.1, 5) {
            meter.hear(&block);
            meter.level();
        }
        for block in tone(0.01, 5) {
            meter.hear(&block);
            meter.level();
        }
        let peak = meter.peak();
        assert!((peak - 0.1 / std::f32::consts::SQRT_2).abs() < 0.005, "{peak}");
    }

    #[test]
    fn the_scale_is_decibels_between_the_floor_and_full() {
        assert_eq!(shown(0.0), 0.0);
        assert_eq!(shown(-1.0), 0.0);
        assert_eq!(shown(f32::NAN), 0.0);
        assert_eq!(shown(0.001), 0.0); // -60 dB: under the floor
        assert_eq!(shown(1.0), 1.0);
        assert_eq!(shown(0.25), 1.0); // -12 dB: over full
        // Ten times the amplitude is 20 dB: the same step anywhere.
        let step = shown(0.05) - shown(0.005);
        assert!((step - 20.0 / 44.0).abs() < 0.001, "{step}");
    }

    #[test]
    fn several_channels_become_one() {
        assert_eq!(mono(vec![0.2, 0.4, -0.2, 0.0], 2), vec![0.3, -0.1]);
        assert_eq!(mono(vec![0.5, -0.5], 1), vec![0.5, -0.5]);
        assert_eq!(rms(&[]), 0.0);
        assert!((rms(&[0.5, -0.5, 0.5, -0.5]) - 0.5).abs() < 1e-6);
    }

    /// Runs `seconds` of a steady `rms` through the gain at sixty readings
    /// a second and returns the last height drawn.
    fn hold(gain: &mut AutoGain, rms: f32, seconds: f32) -> f32 {
        let mut last = 0.0;
        for _ in 0..(seconds * 60.0) as usize {
            last = gain.show(rms, 1.0 / 60.0);
        }
        last
    }

    #[test]
    fn a_quiet_voice_fills_the_bars_and_the_room_stays_flat() {
        // A dictation whose loudest block is an RMS of 0.036, the one that
        // barely moved the bars: syllables around 0.02 over a room at 0.0015.
        let (room, voice) = (0.0015, 0.02);
        let mut gain = AutoGain::default();
        assert!(hold(&mut gain, room, 1.0) < 0.05);
        let mut tallest: f32 = 0.0;
        let mut pauses: f32 = 0.0;
        for _ in 0..8 {
            tallest = tallest.max(hold(&mut gain, voice, 0.25));
            pauses = pauses.max(hold(&mut gain, room, 0.15));
        }
        assert!(tallest > 0.75, "a normal voice only reached {tallest}");
        assert!(pauses < 0.05, "the room drew {pauses} between words");
        // On the fixed scale the same voice stands under half the height.
        assert!(shown(voice) < 0.55);
    }

    #[test]
    fn the_gain_follows_the_voice_up_and_lets_go_slowly() {
        let mut gain = AutoGain::default();
        hold(&mut gain, 0.001, 1.0);
        // Up at once: a first word is tall within a tenth of a second.
        assert!(hold(&mut gain, 0.01, 0.1) > 0.6);
        // A louder voice takes the top; the quiet one is then smaller...
        assert!(hold(&mut gain, 0.2, 0.5) > 0.9);
        let after_loud = hold(&mut gain, 0.01, 0.1);
        assert!(after_loud < 0.6, "{after_loud}");
        // ...and stands taller again once the top has let go, which takes
        // seconds of pause, not one.
        hold(&mut gain, 0.001, 4.0);
        let later = hold(&mut gain, 0.01, 0.1);
        assert!(later > after_loud + 0.15, "{after_loud} then {later}");
    }

    #[test]
    fn a_steady_noise_becomes_the_floor_and_silence_is_flat() {
        let mut gain = AutoGain::default();
        // A fan starts: seen at first, then taken for the room.
        assert!(hold(&mut gain, 0.004, 0.2) > 0.0);
        assert_eq!(hold(&mut gain, 0.004, 12.0), 0.0);
        // A voice over the fan still stands tall.
        assert!(hold(&mut gain, 0.05, 0.3) > 0.75);
        for nothing in [0.0, -1.0, f32::NAN, 0.0001] {
            assert_eq!(gain.show(nothing, 1.0 / 60.0), 0.0);
        }
        // An absurd gap between readings moves nothing by more than a quarter second.
        assert!(gain.show(0.05, f32::INFINITY).is_finite());
        assert!(gain.show(0.05, 1000.0) <= 1.0);
    }
}
