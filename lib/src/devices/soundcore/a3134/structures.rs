use std::fmt::Display;

use nom::{
    IResult, Parser,
    combinator::map_opt,
    error::{ContextError, ParseError, context},
};

use crate::devices::soundcore::common::packet::parsing::take_str;

/// Firmware version, 5 bytes. Depending on the firmware this is either x.x.x (seen: 9.4.3) or the
/// common xx.xx format (seen: 03.12), so the text is kept as is.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FirmwareVersion(String);

impl FirmwareVersion {
    pub fn take<'a, E: ParseError<&'a [u8]> + ContextError<&'a [u8]>>(
        input: &'a [u8],
    ) -> IResult<&'a [u8], Self, E> {
        context(
            "firmware version",
            map_opt(take_str(5usize), |s| {
                let is_valid = matches!(
                    s.as_bytes(),
                    [b'0'..=b'9', b'.', b'0'..=b'9', b'.', b'0'..=b'9']
                        | [b'0'..=b'9', b'0'..=b'9', b'.', b'0'..=b'9', b'0'..=b'9']
                );
                is_valid.then(|| Self(s.to_owned()))
            }),
        )
        .parse_complete(input)
    }

    pub fn bytes(&self) -> impl Iterator<Item = u8> {
        self.0.as_bytes().iter().copied()
    }
}

impl Default for FirmwareVersion {
    fn default() -> Self {
        Self("0.0.0".into())
    }
}

impl Display for FirmwareVersion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use nom_language::error::VerboseError;

    use super::*;

    #[test]
    fn parses_three_part_version() {
        let (rest, version) = FirmwareVersion::take::<VerboseError<_>>(b"9.4.3AB").unwrap();
        assert_eq!(version.to_string(), "9.4.3");
        assert_eq!(rest, b"AB");
    }

    #[test]
    fn parses_two_part_version() {
        let (_, version) = FirmwareVersion::take::<VerboseError<_>>(b"03.12").unwrap();
        assert_eq!(version.to_string(), "03.12");
    }

    #[test]
    fn rejects_other_text() {
        FirmwareVersion::take::<VerboseError<_>>(b"1234.").unwrap_err();
        FirmwareVersion::take::<VerboseError<_>>(b"ABCDE").unwrap_err();
    }
}

/// Speaker volume, 0 to 31 (31 confirmed as the maximum on a real device).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Volume(pub u8);

impl Volume {
    pub const MAX: u8 = 31;
}

crate::devices::soundcore::common::structures::flag!(BassUp);

/// The button backlight. The soundcore app only sends 0 (off) and 100 (on), so only those are used.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct ButtonLight(pub bool);

impl ButtonLight {
    pub fn brightness(&self) -> u8 {
        if self.0 { 100 } else { 0 }
    }
}

crate::devices::soundcore::common::structures::flag!(Auracast);

/// Set when play/pause is pressed in OpenSCQ30, cleared once the command is sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct PlayPausePending(pub bool);

/// Equalizer gains in tenths of a dB, -6.0 to +6.0, for the 9 bands.
pub type EqualizerConfiguration =
    crate::devices::soundcore::common::structures::EqualizerConfiguration<1, 9, -60, 60, 1>;
pub type VolumeAdjustments =
    crate::devices::soundcore::common::structures::VolumeAdjustments<9, -60, 60, 1>;

pub const CUSTOM_EQUALIZER_PRESET_ID: u8 = 0xfe;
/// On the wire, 120 means 0 dB and each step is 0.1 dB.
const EQUALIZER_GAIN_ZERO: i16 = 120;

/// Each band is sent as [gain, frequency index, unknown]. The second and third bytes change only in
/// the soundcore app's "Full-Band" mode, so they are kept as the speaker reports them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct EqualizerBandExtras(pub [[u8; 2]; 9]);

pub fn equalizer_gain_from_byte(byte: u8) -> i16 {
    i16::from(byte) - EQUALIZER_GAIN_ZERO
}

pub fn equalizer_gain_to_byte(gain: i16) -> u8 {
    (gain.clamp(-60, 60) + EQUALIZER_GAIN_ZERO) as u8
}

/// One light effect as stored by the speaker: its id and the colors it uses.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct LightEffect {
    pub id: u8,
    pub colors: Vec<[u8; 3]>,
}

impl LightEffect {
    pub fn bytes(&self) -> impl Iterator<Item = u8> + '_ {
        [self.id, self.colors.len() as u8]
            .into_iter()
            .chain(self.colors.iter().flatten().copied())
    }
}

/// Names shown in the soundcore app, in id order.
pub const LIGHT_EFFECT_NAMES: [&str; 8] = [
    "Rainbow",
    "Flash",
    "Flame",
    "Lightning",
    "Energy",
    "Scan",
    "Cyclone",
    "Bounce",
];

/// The light state: on/off, brightness, the selected effect and the effects the speaker knows about.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct Lights {
    pub is_enabled: bool,
    /// 0-100
    pub brightness: u8,
    pub selected_id: u8,
    pub effects: Vec<LightEffect>,
}

impl Lights {
    pub const MAX_COLORS: usize = 6;

    pub fn selected_effect(&self) -> Option<&LightEffect> {
        self.effects
            .iter()
            .find(|effect| effect.id == self.selected_id)
    }

    pub fn selected_effect_mut(&mut self) -> Option<&mut LightEffect> {
        let selected_id = self.selected_id;
        self.effects
            .iter_mut()
            .find(|effect| effect.id == selected_id)
    }

    /// Effects are stored as [id, color count, colors (3 bytes each)...] with ids counting up from 0.
    /// Returns the effects and whatever follows them.
    pub fn take_effects(input: &[u8]) -> (Vec<LightEffect>, &[u8]) {
        let mut effects = Vec::new();
        let mut rest = input;
        while let [id, count, tail @ ..] = rest {
            let color_bytes = usize::from(*count) * 3;
            if usize::from(*id) != effects.len()
                || *count == 0
                || usize::from(*count) > Self::MAX_COLORS
                || tail.len() < color_bytes
            {
                break;
            }
            effects.push(LightEffect {
                id: *id,
                colors: tail[..color_bytes].as_chunks::<3>().0.to_vec(),
            });
            rest = &tail[color_bytes..];
        }
        (effects, rest)
    }
}
