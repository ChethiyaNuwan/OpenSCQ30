use nom::{
    IResult, Parser,
    bytes::complete::take,
    combinator::{map, rest},
    error::{ContextError, ParseError, context},
    multi::count,
    number::complete::le_u8,
};

use crate::devices::soundcore::{
    a3134::{
        state::A3134State,
        structures::{
            Auracast, BassUp, EqualizerBandExtras, EqualizerConfiguration, FirmwareVersion, Lights,
            Volume, VolumeAdjustments, equalizer_gain_from_byte, equalizer_gain_to_byte,
        },
    },
    common::{
        macros::state_update_packet_module,
        packet::{self, Command, inbound::FromPacketBody, outbound::ToPacket},
        structures::{AutoPowerOff, SerialNumber, SingleBattery, VoicePrompt},
    },
};

/// Layout, from a real Boom 2 Plus on firmware 9.4.3:
///  0      volume (0-31)
///  1-2    battery level (0-5), is charging
///  3      unknown
///  4      speaker prompts
///  5-6    auto power off (enabled, duration index into 5m/10m/20m/60m)
///  7-11   firmware version ("x.x.x")
///  12-27  serial number
///  28     BassUp
///  29-32  unknown
///  33     equalizer preset (0-3, 0xfe for custom)
///  34-60  equalizer bands: 9 x [gain (120 = 0 dB, 0.1 dB steps), frequency index, unknown]
///  61-64  unknown
///  65     selected light effect
///  66     light brightness (0-100)
///  67     lights on
///  68-    light effects: [id, color count, colors (3 bytes RGB each)...], ids from 0
///  then   unknown, Auracast, and on some firmware more unknown bytes
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct A3134StateUpdatePacket {
    pub volume: Volume,
    pub battery: SingleBattery,
    pub voice_prompt: VoicePrompt,
    pub auto_power_off: AutoPowerOff,
    pub firmware_version: FirmwareVersion,
    pub serial_number: SerialNumber,
    pub bass_up: BassUp,
    pub equalizer_configuration: EqualizerConfiguration,
    pub equalizer_band_extras: EqualizerBandExtras,
    pub lights: Lights,
    pub auracast: Auracast,
}

fn take_equalizer<'a, E: ParseError<&'a [u8]> + ContextError<&'a [u8]>>(
    input: &'a [u8],
) -> IResult<&'a [u8], (EqualizerConfiguration, EqualizerBandExtras), E> {
    context(
        "equalizer",
        map(
            (le_u8, count((le_u8, le_u8, le_u8), 9)),
            |(preset_id, bands)| {
                let gains: [i16; 9] = std::array::from_fn(|i| equalizer_gain_from_byte(bands[i].0));
                let extras = std::array::from_fn(|i| [bands[i].1, bands[i].2]);
                (
                    EqualizerConfiguration::new_all_bands_present(
                        preset_id.into(),
                        [VolumeAdjustments::new(gains)],
                    ),
                    EqualizerBandExtras(extras),
                )
            },
        ),
    )
    .parse_complete(input)
}

/// [preset id, 1, 0xff, then per band: gain, frequency index, unknown], as sent by the soundcore app.
pub fn equalizer_bytes(
    configuration: &EqualizerConfiguration,
    extras: &EqualizerBandExtras,
) -> Vec<u8> {
    let gains = configuration
        .volume_adjustments_channel_1()
        .map_or_else(Default::default, |v| *v.adjustments());
    [configuration.preset_id() as u8, 0x01, 0xff]
        .into_iter()
        .chain(
            gains
                .iter()
                .zip(extras.0.iter())
                .flat_map(|(gain, [a, b])| [equalizer_gain_to_byte(*gain), *a, *b]),
        )
        .collect()
}

impl FromPacketBody for A3134StateUpdatePacket {
    type DirectionMarker = packet::InboundMarker;

    fn take<'a, E: ParseError<&'a [u8]> + ContextError<&'a [u8]>>(
        input: &'a [u8],
    ) -> IResult<&'a [u8], Self, E> {
        context(
            "a3134 state update packet",
            map(
                (
                    (
                        map(le_u8, Volume),
                        SingleBattery::take,
                        le_u8, // unknown
                        VoicePrompt::take,
                        AutoPowerOff::take,
                        FirmwareVersion::take,
                        SerialNumber::take,
                        BassUp::take,
                        take(4usize), // unknown
                        take_equalizer,
                        take(4usize), // unknown
                    ),
                    (
                        le_u8, // selected light effect
                        le_u8, // light brightness
                        le_u8, // lights on
                        rest,
                    ),
                ),
                |(
                    (
                        volume,
                        battery,
                        _unknown1,
                        voice_prompt,
                        auto_power_off,
                        firmware_version,
                        serial_number,
                        bass_up,
                        _unknown2,
                        (equalizer_configuration, equalizer_band_extras),
                        _unknown3,
                    ),
                    (selected_id, brightness, lights_on, remaining),
                )| {
                    let (effects, after_effects) = Lights::take_effects(remaining);
                    Self {
                        volume,
                        battery,
                        voice_prompt,
                        auto_power_off,
                        firmware_version,
                        serial_number,
                        bass_up,
                        equalizer_configuration,
                        equalizer_band_extras,
                        lights: Lights {
                            is_enabled: lights_on != 0,
                            brightness,
                            selected_id,
                            effects,
                        },
                        auracast: Auracast(after_effects.get(1).is_some_and(|b| *b != 0)),
                    }
                },
            ),
        )
        .parse_complete(input)
    }
}

impl ToPacket for A3134StateUpdatePacket {
    type DirectionMarker = packet::InboundMarker;

    fn command(&self) -> Command {
        packet::inbound::STATE_COMMAND
    }

    fn body(&self) -> Vec<u8> {
        std::iter::once(self.volume.0)
            .chain(self.battery.bytes())
            .chain([0]) // unknown
            .chain(self.voice_prompt.bytes())
            .chain(self.auto_power_off.bytes())
            .chain(self.firmware_version.bytes())
            .chain(self.serial_number.bytes())
            .chain(self.bass_up.bytes())
            .chain([0; 4]) // unknown
            .chain(
                equalizer_bytes(&self.equalizer_configuration, &self.equalizer_band_extras)
                    .into_iter()
                    // equalizer_bytes includes the 2 bytes the set command has between preset and bands
                    .enumerate()
                    .filter(|(i, _)| *i != 1 && *i != 2)
                    .map(|(_, b)| b),
            )
            .chain([0; 4]) // unknown
            .chain([
                self.lights.selected_id,
                self.lights.brightness,
                self.lights.is_enabled.into(),
            ])
            .chain(self.lights.effects.iter().flat_map(|e| e.bytes()))
            .chain([1]) // unknown
            .chain(self.auracast.bytes())
            .collect()
    }
}

state_update_packet_module!(A3134State, A3134StateUpdatePacket);

pub mod inbound {
    use nom::{
        IResult, Parser,
        combinator::map,
        error::{ContextError, ParseError, context},
        number::complete::le_u8,
    };

    use crate::devices::soundcore::{
        a3134::structures::ButtonLight,
        common::packet::{self, Command, inbound::FromPacketBody, outbound::ToPacket},
    };

    /// Response to [`super::outbound::REQUEST_BUTTON_LIGHT_COMMAND`]: brightness 0-100.
    #[derive(Default)]
    pub struct ButtonLightUpdatePacket(pub ButtonLight);

    impl FromPacketBody for ButtonLightUpdatePacket {
        type DirectionMarker = packet::InboundMarker;

        fn take<'a, E: ParseError<&'a [u8]> + ContextError<&'a [u8]>>(
            input: &'a [u8],
        ) -> IResult<&'a [u8], Self, E> {
            context(
                "button light",
                map(le_u8, |brightness| Self(ButtonLight(brightness > 0))),
            )
            .parse_complete(input)
        }
    }

    impl ToPacket for ButtonLightUpdatePacket {
        type DirectionMarker = packet::InboundMarker;

        fn command(&self) -> Command {
            super::outbound::REQUEST_BUTTON_LIGHT_COMMAND
        }

        fn body(&self) -> Vec<u8> {
            vec![self.0.brightness()]
        }
    }
}

pub mod outbound {
    use crate::devices::soundcore::{
        a3134::structures::{
            ButtonLight, EqualizerBandExtras, EqualizerConfiguration, LightEffect, Volume,
        },
        common::packet,
    };

    pub const SET_BASS_UP_COMMAND: packet::Command = packet::Command([0x02, 0x84]);
    pub const SET_AURACAST_COMMAND: packet::Command = packet::Command([0x10, 0x71]);
    pub const REQUEST_BUTTON_LIGHT_COMMAND: packet::Command = packet::Command([0x10, 0x93]);

    pub fn set_volume(volume: Volume) -> packet::Outbound {
        packet::Outbound::new(packet::Command([0x01, 0x88]), vec![volume.0])
    }

    pub fn play_pause() -> packet::Outbound {
        packet::Outbound::new(packet::Command([0x01, 0x91]), vec![0])
    }

    pub fn set_equalizer(
        configuration: &EqualizerConfiguration,
        extras: &EqualizerBandExtras,
    ) -> packet::Outbound {
        packet::Outbound::new(
            packet::Command([0x02, 0x88]),
            super::equalizer_bytes(configuration, extras),
        )
    }

    pub fn request_button_light() -> packet::Outbound {
        packet::Outbound::new(REQUEST_BUTTON_LIGHT_COMMAND, Vec::new())
    }

    pub fn set_button_light(button_light: ButtonLight) -> packet::Outbound {
        packet::Outbound::new(
            packet::Command([0x10, 0x92]),
            vec![button_light.brightness()],
        )
    }

    pub fn set_lights_enabled(is_enabled: bool) -> packet::Outbound {
        packet::Outbound::new(packet::Command([0x0e, 0x08]), vec![is_enabled.into()])
    }

    pub fn set_lights_brightness(brightness: u8) -> packet::Outbound {
        packet::Outbound::new(packet::Command([0x0e, 0x05]), vec![brightness])
    }

    /// Selects the effect and sets its colors.
    pub fn set_light_effect(effect: &LightEffect) -> packet::Outbound {
        packet::Outbound::new(packet::Command([0x0e, 0x07]), effect.bytes().collect())
    }
}

#[cfg(test)]
mod tests {
    use nom_language::error::VerboseError;

    use super::*;
    use crate::devices::soundcore::{
        a3134::structures::LightEffect,
        common::structures::{AutoPowerOffDurationIndex, BatteryLevel, IsBatteryCharging},
    };

    #[test]
    fn round_trips() {
        let packet = A3134StateUpdatePacket {
            volume: Volume(12),
            battery: SingleBattery {
                level: BatteryLevel(3),
                is_charging: IsBatteryCharging::Yes,
            },
            voice_prompt: VoicePrompt(true),
            auto_power_off: AutoPowerOff {
                is_enabled: true,
                duration: AutoPowerOffDurationIndex(2),
            },
            firmware_version: FirmwareVersion::default(),
            serial_number: SerialNumber::from("ABCDEFABCDEFABCD"),
            bass_up: BassUp(true),
            equalizer_configuration: EqualizerConfiguration::new_all_bands_present(
                0xfe,
                [VolumeAdjustments::new([15, 0, -10, 0, 60, -60, 0, 0, 5])],
            ),
            equalizer_band_extras: EqualizerBandExtras([[1, 2]; 9]),
            lights: Lights {
                is_enabled: true,
                brightness: 33,
                selected_id: 1,
                effects: vec![
                    LightEffect {
                        id: 0,
                        colors: vec![[1, 2, 3]],
                    },
                    LightEffect {
                        id: 1,
                        colors: vec![[4, 5, 6], [7, 8, 9]],
                    },
                ],
            },
            auracast: Auracast(true),
        };
        let (_, parsed) = A3134StateUpdatePacket::take::<VerboseError<_>>(&packet.body()).unwrap();
        assert_eq!(packet, parsed);
    }
}
