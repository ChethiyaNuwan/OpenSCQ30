use openscq30_lib_macros::Has;

use crate::devices::soundcore::{
    a3134::{
        modules::equalizer::with_preset_curve,
        packets::inbound::ButtonLightUpdatePacket,
        structures::{
            Auracast, BassUp, ButtonLight, EqualizerBandExtras, EqualizerConfiguration,
            FirmwareVersion, Lights, PlayPausePending, Volume,
        },
    },
    common::{
        state::Update,
        structures::{AutoPowerOff, SerialNumber, SingleBattery, VoicePrompt},
    },
};

use super::packets::A3134StateUpdatePacket;

#[derive(Debug, Clone, PartialEq, Eq, Has)]
pub struct A3134State {
    volume: Volume,
    battery: SingleBattery,
    voice_prompt: VoicePrompt,
    auto_power_off: AutoPowerOff,
    firmware_version: FirmwareVersion,
    serial_number: SerialNumber,
    bass_up: BassUp,
    equalizer_configuration: EqualizerConfiguration,
    equalizer_band_extras: EqualizerBandExtras,
    lights: Lights,
    auracast: Auracast,
    #[has(maybe)]
    button_light: Option<ButtonLight>,
    play_pause_pending: PlayPausePending,
}

impl A3134State {
    pub fn new(
        state_update_packet: A3134StateUpdatePacket,
        button_light_packet: Option<ButtonLightUpdatePacket>,
    ) -> Self {
        let A3134StateUpdatePacket {
            volume,
            battery,
            voice_prompt,
            auto_power_off,
            firmware_version,
            serial_number,
            bass_up,
            equalizer_configuration,
            equalizer_band_extras,
            lights,
            auracast,
        } = state_update_packet;
        Self {
            volume,
            battery,
            voice_prompt,
            auto_power_off,
            firmware_version,
            serial_number,
            bass_up,
            equalizer_configuration: with_preset_curve(equalizer_configuration),
            equalizer_band_extras,
            lights,
            auracast,
            button_light: button_light_packet.map(|packet| packet.0),
            play_pause_pending: PlayPausePending::default(),
        }
    }
}

impl Update<A3134StateUpdatePacket> for A3134State {
    fn update(&mut self, partial: A3134StateUpdatePacket) {
        let button_light = self.button_light;
        *self = Self::new(partial, None);
        self.button_light = button_light;
    }
}
