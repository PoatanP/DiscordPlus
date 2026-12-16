// Adapted from Serein (https://github.com/ViceVerse-cz/Serein) at commit a0e72cc,
// file `crates/discord-voice/src/mixer.rs`.
// Copyright (c) 2026 Serein contributors. Licensed under MIT OR Apache-2.0; RustCord's
// modifications are under the same terms. See crates/voice/NOTICE.md.
//! One bounded decoder and reorder window per authenticated remote speaker.
use crate::{Frame, crypto::MAX_PARTICIPANTS, jitter::Jitter};
use opus2::{Channels, Decoder};

struct Speaker {
    user: u64,
    ssrc: u32,
    decoder: Decoder,
    jitter: Jitter,
    pcm: Box<[f32; 5760]>,
    offset: usize,
    length: usize,
    activity: u8,
    /// RustCord fork: "Voice Isolation" on what they send, while it is on for them.
    isolation: Option<Box<Isolation>>,
    /// Their loudest recent sample: what a raised volume is limited by.
    peak: f32,
}

/// The loudest a raised voice plays: boosted past it, it is turned down instead of crackling.
const CEILING: f32 = 0.9;
/// How fast the limiter lets go, per sample (about 100 ms).
const RELEASE: f32 = 0.9998;

/// RNNoise on one person's voice (10 ms of added latency), and silence between their words:
/// RNNoise alone lets a lot of a noise through until it has learned it.
struct Isolation {
    denoiser: Box<nnnoiseless::DenoiseState<'static>>,
    /// The last 10 ms as they came: RNNoise answers one hop late, and what is kept of the
    /// background has to line up with it.
    dry: [f32; HOP],
    /// The last hop had sound, so its end is still to come out.
    ringing: bool,
    /// Hops left until they count as not talking, and how open (0.0..=1.0) they play.
    talking: u8,
    open: f32,
}
/// 400 ms after the last speech, so soft word endings and short pauses stay.
const TALKING_HOPS: u8 = 40;
const HOP: usize = nnnoiseless::DenoiseState::FRAME_SIZE;
impl Isolation {
    fn new() -> Box<Self> {
        Box::new(Self { denoiser: nnnoiseless::DenoiseState::new(), dry: [0.0; HOP], ringing: false, talking: 0, open: 0.0 })
    }
    /// Cleans `frame` in place, keeping `background` (0.0..=1.0) of what RNNoise takes out.
    fn apply(&mut self, frame: &mut Frame, background: f32) {
        let mut input = [0.0f32; HOP];
        let mut clean = [0.0f32; HOP];
        for hop in frame.chunks_exact_mut(HOP) {
            // RNNoise works on 16-bit-scaled samples.
            for (scaled, sample) in input.iter_mut().zip(hop.iter()) {
                *scaled = sample * 32_768.0;
            }
            // (The answer is for the hop before: the ramp starts ahead of the word it opens for.)
            if self.denoiser.process_frame(&mut clean, &input) >= crate::settings::SPEECH_PROBABILITY {
                self.talking = TALKING_HOPS;
            } else {
                self.talking = self.talking.saturating_sub(1);
            }
            // Opens over 5 ms, closes over 50.
            let step = if self.talking > 0 { 1.0 / 240.0 } else { -1.0 / 2_400.0 };
            for ((sample, clean), dry) in hop.iter_mut().zip(&clean).zip(&mut self.dry) {
                let clean = if clean.is_finite() { clean / 32_768.0 } else { 0.0 };
                let late = std::mem::replace(dry, *sample);
                self.open = (self.open + step).clamp(0.0, 1.0);
                let clean = clean * self.open;
                *sample = clean + (late - clean) * background;
            }
        }
    }
}

/// `user`'s percentage, 100 where none is set.
fn percent_of(percents: &[(u64, u16)], user: u64) -> u16 {
    percents.iter().take(64).find(|(id, _)| *id == user).map_or(100, |(_, percent)| *percent)
}

#[derive(Default)]
pub(crate) struct Mixer {
    speakers: Vec<Speaker>,
}
impl Mixer {
    pub fn announce(&mut self, user: u64, ssrc: u32) -> Result<(), &'static str> {
        if self
            .speakers
            .iter()
            .any(|s| s.ssrc == ssrc && s.user != user)
        {
            return Err("Voice SSRC belongs to another participant");
        }
        if self
            .speakers
            .iter()
            .any(|s| s.user == user && s.ssrc == ssrc)
        {
            return Ok(());
        }
        self.remove(user);
        if self.speakers.len() >= MAX_PARTICIPANTS - 1 {
            return Err("Voice decoder budget exceeded");
        }
        self.speakers.push(Speaker {
            user,
            ssrc,
            decoder: Decoder::new(48_000, Channels::Mono)
                .map_err(|_| "Opus decoder initialization failed")?,
            jitter: Jitter::default(),
            pcm: Box::new([0.0; 5760]),
            offset: 0,
            length: 0,
            activity: 0,
            isolation: None,
            peak: 0.0,
        });
        Ok(())
    }
    pub fn remove(&mut self, user: u64) {
        self.speakers.retain(|s| s.user != user);
    }
    pub fn user(&self, ssrc: u32) -> Option<u64> {
        self.speakers
            .iter()
            .find(|s| s.ssrc == ssrc)
            .map(|s| s.user)
    }
    pub fn push(&mut self, ssrc: u32, sequence: u16, opus: Vec<u8>) {
        if let Some(speaker) = self.speakers.iter_mut().find(|s| s.ssrc == ssrc) {
            speaker.jitter.push(sequence, opus);
        }
    }
    pub fn clear(&mut self) {
        for speaker in &mut self.speakers {
            speaker.jitter.clear();
            speaker.pcm.fill(0.0);
            speaker.offset = 0;
            speaker.length = 0;
            speaker.activity = 0;
            speaker.isolation = None;
            speaker.peak = 0.0;
        }
    }
    pub fn speaking(&self) -> impl Iterator<Item = u64> + '_ {
        self.speakers
            .iter()
            .filter(|s| s.activity > 0)
            .map(|s| s.user)
    }
    /// Someone is talking and heard: not turned all the way down (a local mute is volume 0).
    pub fn heard_speaking(&self, volumes: &[(u64, u16)]) -> bool {
        self.speakers.iter().any(|s| s.activity > 0 && percent_of(volumes, s.user) > 0)
    }
    /// Mix one 20ms frame, preserving up to 120ms packets without bursting playback queues.
    #[cfg(test)]
    pub fn pop(&mut self) -> (Option<Frame>, bool) {
        self.pop_with_volumes(&[], &[])
    }
    /// `backgrounds`: how much of each person's background noise is kept (100 %, all of it,
    /// leaves their audio alone).
    pub fn pop_with_volumes(&mut self, volumes: &[(u64, u16)], backgrounds: &[(u64, u16)]) -> (Option<Frame>, bool) {
        let mut output = [0.0; 960];
        let mut active = false;
        let mut heard = false;
        for speaker in &mut self.speakers {
            let gain = f32::from(percent_of(volumes, speaker.user).min(crate::MAX_USER_PERCENT)) / 100.0;
            let background = percent_of(backgrounds, speaker.user);
            let mut voice = [0.0; 960];
            let mut energy = 0.0;
            let mut filled = 0;
            let mut decoded = 0;
            while filled < voice.len() {
                if speaker.offset == speaker.length {
                    // The shortest supported packet is 2.5ms: at most eight decodes per tick.
                    if decoded == 8 {
                        break;
                    }
                    let Some(opus) = speaker.jitter.pop() else {
                        break;
                    };
                    decoded += 1;
                    let limit = if opus.is_empty() {
                        // Preserve the lost packet duration; long concealment drains over 20ms ticks.
                        speaker
                            .decoder
                            .get_last_packet_duration()
                            .unwrap_or(960)
                            .clamp(120, 5760) as usize
                    } else {
                        speaker.pcm.len()
                    };
                    let Ok(length) =
                        speaker
                            .decoder
                            .decode_float(&opus, &mut speaker.pcm[..limit], false)
                    else {
                        continue;
                    };
                    speaker.offset = 0;
                    speaker.length = length;
                    heard |= !opus.is_empty() && opus != davey::OPUS_SILENCE_PACKET;
                }
                let count = (voice.len() - filled).min(speaker.length - speaker.offset);
                for (slot, sample) in voice[filled..filled + count]
                    .iter_mut()
                    .zip(&speaker.pcm[speaker.offset..speaker.offset + count])
                {
                    if sample.is_finite() {
                        *slot = *sample;
                        energy += sample * sample;
                    }
                }
                speaker.offset += count;
                filled += count;
                active |= count != 0;
            }
            speaker.activity = crate::activity::hold(energy, speaker.activity);
            if background < 100 {
                let isolation = speaker.isolation.get_or_insert_with(Isolation::new);
                if filled > 0 || isolation.ringing {
                    isolation.apply(&mut voice, f32::from(background) / 100.0);
                    active = true;
                }
                isolation.ringing = filled > 0;
            } else {
                speaker.isolation = None;
            }
            for sample in &mut voice {
                *sample *= gain;
                if gain > 1.0 {
                    speaker.peak = sample.abs().max(speaker.peak * RELEASE);
                    if speaker.peak > CEILING {
                        *sample *= CEILING / speaker.peak;
                    }
                }
            }
            crate::activity::meter(speaker.user, &voice);
            for (mixed, sample) in output.iter_mut().zip(&voice) {
                *mixed += sample;
            }
        }
        // Many people talking at once are hard-limited, not compressed.
        output
            .iter_mut()
            .for_each(|sample| *sample = sample.clamp(-1.0, 1.0));
        (active.then_some(output), heard)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opus2::{Application, Encoder};
    fn opus(frequency: f32) -> Vec<u8> {
        let mut encoder = Encoder::new(48_000, Channels::Mono, Application::Voip).unwrap();
        let pcm: Frame = std::array::from_fn(|i| (i as f32 * frequency).sin() * 0.2);
        let mut encoded = [0; 1275];
        let length = encoder.encode_float(&pcm, &mut encoded).unwrap();
        encoded[..length].to_vec()
    }
    #[test]
    fn independent_streams_mix_on_one_clock_and_release_on_leave() {
        let mut together = Mixer::default();
        let mut alice = Mixer::default();
        let mut bob = Mixer::default();
        for (user, ssrc, single, frequency) in [(1, 11, &mut alice, 0.03), (2, 22, &mut bob, 0.08)]
        {
            together.announce(user, ssrc).unwrap();
            single.announce(user, ssrc).unwrap();
            // Same sequence from separate SSRCs must never collide or share decoder state.
            let packet = opus(frequency);
            together.push(ssrc, 7, packet.clone());
            single.push(ssrc, 7, packet);
        }
        assert!(together.announce(3, 11).is_err());
        for _ in 0..2 {
            assert!(together.pop().0.is_none());
            assert!(alice.pop().0.is_none());
            assert!(bob.pop().0.is_none());
        }
        let mixed = together.pop().0.unwrap();
        let a = alice.pop().0.unwrap();
        let b = bob.pop().0.unwrap();
        assert!(a.iter().any(|s| s.abs() > 0.01));
        assert!(b.iter().any(|s| s.abs() > 0.01));
        for i in 0..960 {
            assert!((mixed[i] - (a[i] + b[i]).clamp(-1.0, 1.0)).abs() < 0.0001);
        }
        together.remove(1);
        assert_eq!(together.user(11), None);
        together.clear();
        assert!(together.pop().0.is_none());
        for user in 3..(crate::crypto::MAX_PARTICIPANTS as u64 + 1) {
            together.announce(user, user as u32 + 100).unwrap();
        }
        assert!(together.announce(1000, 1100).is_err());
        assert_eq!(together.speakers.len(), crate::crypto::MAX_PARTICIPANTS - 1);

        {
            let mut mixer = Mixer::default();
            mixer.announce(1, 11).unwrap();
            mixer.announce(2, 22).unwrap();
            for (volumes, expected) in [
                (vec![], 0.3),
                (vec![(1, 0)], 0.2),
                (vec![(1, 50), (2, 200)], 0.45),
                (vec![(1, 200), (2, 0)], 0.2),
                (vec![(1, 0), (2, 0)], 0.0),
                (vec![(99, 0)], 0.3),
                // 0.1 raised 800 % is 0.8, beside the other's 0.2.
                (vec![(1, u16::MAX)], 1.0),
            ] {
                for speaker in &mut mixer.speakers {
                    speaker.pcm.fill(speaker.user as f32 * 0.1);
                    speaker.offset = 0;
                    speaker.length = 960;
                }
                let frame = mixer.pop_with_volumes(&volumes, &[]).0.unwrap();
                assert!(
                    frame
                        .iter()
                        .all(|sample| (*sample - expected).abs() < 0.0001)
                );
                assert_eq!(mixer.speaking().count(), 2);
            }
            for speaker in &mut mixer.speakers {
                speaker.pcm.fill(0.8);
                speaker.offset = 0;
            }
            assert!(
                mixer
                    .pop_with_volumes(&[(1, 200)], &[])
                    .0
                    .unwrap()
                    .iter()
                    .all(|s| *s == 1.0)
            );
        }
    }
    /// What the mixer plays of `signal` sent by user 1, 20 ms at a time.
    fn played(signal: &[f32], volumes: &[(u64, u16)], backgrounds: &[(u64, u16)]) -> Vec<f32> {
        let mut mixer = Mixer::default();
        mixer.announce(1, 11).unwrap();
        let mut out = Vec::new();
        for frame in signal.as_chunks::<960>().0 {
            let speaker = &mut mixer.speakers[0];
            speaker.pcm[..960].copy_from_slice(frame);
            speaker.offset = 0;
            speaker.length = 960;
            out.extend(mixer.pop_with_volumes(volumes, backgrounds).0.unwrap());
        }
        out
    }
    fn rms(samples: &[f32]) -> f32 {
        (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt()
    }
    #[test]
    fn isolation_takes_out_noise_by_the_chosen_amount() {
        // Steady hiss, measured once RNNoise has learned it isn't speech.
        const FROM: usize = 5 * 48_000;
        let mut seed = 1u32;
        let hiss: Vec<f32> = (0..FROM + 48_000)
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (seed >> 16) as f32 / 65_536.0 * 0.04 - 0.02
            })
            .collect();
        let level = |background| rms(&played(&hiss, &[], &[(1, background)])[FROM..]);
        let (off, half, full) = (level(100), level(50), level(0));
        assert!((off - rms(&hiss[FROM..])).abs() < 1e-6, "off leaves it alone");
        assert!(full < off * 0.1, "fully isolated: {full} of {off}");
        assert!(full < half && half < off * 0.6, "halfway: {half} of {off}");
        // What is kept lines up with RNNoise's late answer: no echo of itself.
        let kept = &played(&hiss, &[], &[(1, 99)])[FROM..];
        let late = &hiss[FROM - HOP..FROM + 48_000 - HOP];
        assert!(kept.iter().zip(late).all(|(a, b)| (a - b).abs() < 0.01));
    }
    #[test]
    fn a_boosted_voice_is_louder_without_clipping() {
        let tone = |level: f32| -> Vec<f32> { (0..48_000).map(|i| (i as f32 * 0.03).sin() * level).collect() };
        let quiet = played(&tone(0.02), &[(1, 400)], &[]);
        assert!((rms(&quiet) / rms(&tone(0.02)) - 4.0).abs() < 0.01);
        let loud = played(&tone(0.6), &[(1, 400)], &[]);
        assert!(loud.iter().all(|s| s.abs() <= CEILING + 1e-4));
        // The meter shows what plays: +12 dB, for the one person it was asked about.
        let mut mixer = Mixer::default();
        mixer.announce(77, 11).unwrap();
        assert_eq!(crate::user_level_db(77), -100.0);
        mixer.speakers[0].pcm.fill(0.01);
        mixer.speakers[0].length = 960;
        mixer.pop_with_volumes(&[(77, 400)], &[]);
        assert!((crate::user_level_db(77) + 27.96).abs() < 0.1);
        // Turned down whole, not flattened: still close to a sine once settled.
        assert!((rms(&loud[24_000..]) / CEILING - std::f32::consts::FRAC_1_SQRT_2).abs() < 0.02);
    }
    #[test]
    fn short_packets_fill_realtime_ticks_without_silence_or_reorder_starvation() {
        for samples in [120, 240, 480, 960, 2880] {
            let mut mixer = Mixer::default();
            mixer.announce(1, 11).unwrap();
            let mut encoder = Encoder::new(48_000, Channels::Mono, Application::Audio).unwrap();
            let mut reference = Decoder::new(48_000, Channels::Mono).unwrap();
            let mut expected = std::collections::VecDeque::new();
            let mut sequence = 0;
            let mut played = 0;
            for tick in 0..18 {
                // Packets arrive at their actual duration, before the shared 20ms playout tick.
                let packets = if samples <= 960 {
                    960 / samples
                } else {
                    usize::from(tick % 3 == 0)
                };
                for _ in 0..packets {
                    let pcm: Vec<_> = (0..samples)
                        .map(|index| {
                            ((usize::from(sequence) * samples + index) as f32 * 0.037).sin() * 0.2
                        })
                        .collect();
                    let mut encoded = [0; 1275];
                    let len = encoder.encode_float(&pcm, &mut encoded).unwrap();
                    let packet = &encoded[..len];
                    let mut decoded = [0.0; 5760];
                    let length = reference.decode_float(packet, &mut decoded, false).unwrap();
                    assert_eq!(length, samples);
                    expected.extend(decoded[..length].iter().copied());
                    mixer.push(11, sequence, packet.to_vec());
                    sequence = sequence.wrapping_add(1);
                }
                if let Some(frame) = mixer.pop().0 {
                    played += 1;
                    for actual in frame {
                        let expected = expected
                            .pop_front()
                            .expect("playout cannot outrun received PCM");
                        assert!(
                            (actual - expected).abs() < 0.0001,
                            "duration={samples} tick={tick}"
                        );
                    }
                }
            }
            assert!(
                played >= 16,
                "duration={samples}: short packets must not starve"
            );
        }
    }

    #[test]
    fn packet_loss_preserves_short_and_long_packet_timing() {
        for samples in [240, 2880, 5760] {
            let mut mixer = Mixer::default();
            mixer.announce(1, 11).unwrap();
            let mut encoder = Encoder::new(48_000, Channels::Mono, Application::Audio).unwrap();
            encoder.set_bitrate(opus2::Bitrate::Bits(32_000)).unwrap();
            let mut reference = Decoder::new(48_000, Channels::Mono).unwrap();
            let mut expected = Vec::new();
            for sequence in 0..4 {
                let mut encoded = [0; 1275];
                let input: Vec<f32> = (0..samples.min(2880))
                    .map(|i| (i as f32 * 0.037).sin() * 0.2)
                    .collect();
                let mut len = encoder.encode_float(&input, &mut encoded).unwrap();
                if samples == 5760 {
                    // A valid 120ms Opus packet can aggregate two matching 60ms packets.
                    let packet = encoded[..len].to_vec();
                    len = opus2::Repacketizer::new()
                        .unwrap()
                        .combine(&[&packet, &packet], &mut encoded)
                        .unwrap();
                }
                let mut decoded = vec![0.0; samples];
                let packet = if sequence == 1 {
                    &[][..]
                } else {
                    &encoded[..len]
                };
                assert_eq!(
                    reference.decode_float(packet, &mut decoded, false).unwrap(),
                    samples
                );
                expected.extend(decoded);
                if sequence != 1 {
                    mixer.push(11, sequence, packet.to_vec());
                }
            }
            assert!(mixer.pop().0.is_none());
            assert!(mixer.pop().0.is_none());
            for expected in expected.as_chunks::<960>().0 {
                let frame = mixer.pop().0.expect("one 20ms frame per playout tick");
                for (actual, expected) in frame.iter().zip(expected) {
                    assert!(
                        (actual - expected).abs() < 0.0001,
                        "packet duration={samples}"
                    );
                }
            }
        }
    }
}
