use std::collections::HashMap;

use uuid::uuid;

use crate::{
    api::settings::CategoryId,
    connection::RfcommServiceSelectionStrategy,
    devices::soundcore::{
        a3134::{
            packets::{
                A3134StateUpdatePacket,
                inbound::ButtonLightUpdatePacket,
                outbound::{
                    REQUEST_BUTTON_LIGHT_COMMAND, SET_AURACAST_COMMAND, SET_BASS_UP_COMMAND,
                },
            },
            state::A3134State,
            structures::{Auracast, BassUp},
        },
        common::{
            device::SoundcoreDeviceConfig,
            macros::soundcore_device,
            modules::{auto_power_off::AutoPowerOffDuration, flag::FlagConfiguration},
            packet::{
                self,
                inbound::TryToPacket,
                outbound::{RequestState, ToPacket},
            },
        },
    },
    settings::SettingId,
};

mod modules;
mod packets;
mod state;
mod structures;

soundcore_device!(
    A3134State,
    async |packet_io| {
        let state_update_packet: A3134StateUpdatePacket = packet_io
            .send_with_response(&RequestState.to_packet())
            .await?
            .try_to_packet()?;
        // Not part of the state update packet. If it can't be read, the setting is hidden.
        let button_light_packet: Option<ButtonLightUpdatePacket> = packet_io
            .send_with_response(&packets::outbound::request_button_light())
            .await
            .ok()
            .and_then(|packet| packet.try_to_packet().ok());
        Ok(A3134State::new(state_update_packet, button_light_packet))
    },
    async |builder| {
        builder.module_collection().add_state_update();
        builder.single_battery(5);
        let packet_io = builder.packet_io_controller().clone();
        let database = builder.database();
        let device_model = builder.device_model();
        let change_notify = builder.change_notify();
        builder
            .module_collection()
            .add_a3134_equalizer(packet_io.clone(), database, device_model, change_notify)
            .await;
        builder
            .module_collection()
            .add_a3134_play_pause(packet_io.clone());
        builder.voice_prompt();
        builder.auto_power_off(AutoPowerOffDuration::five_ten_twenty_sixty());
        builder
            .module_collection()
            .add_a3134_volume(packet_io.clone());
        builder.module_collection().add_flag::<BassUp>(
            packet_io.clone(),
            FlagConfiguration {
                category_id: CategoryId::Equalizer,
                setting_id: SettingId::BassUp,
                set_command: SET_BASS_UP_COMMAND,
                update_command: None,
                is_inverted: false,
            },
        );
        builder.module_collection().add_flag::<Auracast>(
            packet_io.clone(),
            FlagConfiguration {
                category_id: CategoryId::General,
                setting_id: SettingId::Auracast,
                set_command: SET_AURACAST_COMMAND,
                update_command: None,
                is_inverted: false,
            },
        );
        builder.module_collection().add_a3134_lights(packet_io);
        builder
            .module_collection()
            .add_a3134_serial_number_and_firmware_version();
    },
    {
        HashMap::from([
            (
                RequestState::COMMAND,
                A3134StateUpdatePacket::default().to_packet(),
            ),
            (
                REQUEST_BUTTON_LIGHT_COMMAND,
                ButtonLightUpdatePacket::default().to_packet(),
            ),
        ])
    },
    CONFIG,
);

// Some firmware also offers ...7c3134, which is reported not to answer state requests (GH-437)
const CONFIG: SoundcoreDeviceConfig = SoundcoreDeviceConfig {
    checksum_kind: packet::ChecksumKind::Suffix,
    rfcomm_service_selection_strategy: RfcommServiceSelectionStrategy::Constant(uuid!(
        "0cf12d31-fac3-4553-bd80-d6832e7b3134"
    )),
};

#[cfg(test)]
mod tests {
    use std::borrow::Cow;

    use crate::{
        DeviceModel,
        devices::soundcore::common::device::test_utils::TestSoundcoreDevice,
        settings::{self, SettingId},
    };

    use super::*;

    // State update packet from a real Boom 2 Plus (firmware 9.4.3), serial number replaced,
    // plus the button light response (100 = on)
    fn real_device_packets() -> HashMap<packet::Command, packet::Inbound> {
        HashMap::from([
            (
                packet::Command([1, 1]),
                packet::Inbound::new(
                    packet::Command([1, 1]),
                    vec![
                        5, 4, 0, 1, 1, 1, 2, 57, 46, 52, 46, 51, 65, 66, 67, 68, 69, 70, 65, 66,
                        67, 68, 69, 70, 65, 66, 67, 68, 1, 49, 0, 0, 0, 0, 120, 0, 0, 120, 0, 0,
                        120, 0, 0, 120, 0, 0, 120, 0, 0, 120, 0, 0, 120, 0, 0, 120, 0, 0, 120, 0,
                        0, 121, 0, 0, 86, 7, 34, 0, 0, 6, 255, 0, 216, 138, 0, 255, 0, 20, 255, 1,
                        184, 255, 255, 128, 0, 255, 9, 67, 1, 1, 19, 255, 42, 2, 4, 255, 30, 0,
                        255, 122, 0, 255, 168, 0, 255, 226, 0, 3, 1, 255, 255, 255, 4, 4, 0, 20,
                        255, 94, 0, 255, 138, 0, 255, 204, 0, 255, 5, 2, 97, 8, 255, 4, 255, 230,
                        6, 2, 0, 20, 255, 204, 0, 255, 7, 2, 0, 173, 255, 0, 255, 204, 1, 0,
                    ],
                ),
            ),
            (
                REQUEST_BUTTON_LIGHT_COMMAND,
                packet::Inbound::new(REQUEST_BUTTON_LIGHT_COMMAND, vec![100]),
            ),
        ])
    }

    #[tokio::test(start_paused = true)]
    async fn parses_packet_from_real_device() {
        let device = TestSoundcoreDevice::new(
            super::device_registry,
            DeviceModel::SoundcoreA3134,
            real_device_packets(),
            CONFIG,
        )
        .await;

        device.assert_setting_values([
            (SettingId::Volume, 5.into()),
            (SettingId::AutoPowerOff, Cow::from("20m").into()),
            (SettingId::BatteryLevel, Cow::from("4/5").into()),
            (SettingId::IsCharging, Cow::from("No").into()),
            (SettingId::BassUp, true.into()),
            (SettingId::LightsMode, Cow::from("Bounce").into()),
            (SettingId::LightsEnabled, false.into()),
            (SettingId::LightsBrightness, 34.into()),
            (SettingId::Auracast, false.into()),
            (SettingId::VoicePrompt, true.into()),
            (
                SettingId::VolumeAdjustments,
                settings::Value::I16Vec(vec![10, 0, 10, 0, 10, -10, 0, 15, 15]),
            ),
            (SettingId::ButtonLight, true.into()),
            (SettingId::FirmwareVersion, Cow::from("9.4.3").into()),
            (
                SettingId::SerialNumber,
                Cow::from("ABCDEFABCDEFABCD").into(),
            ),
        ]);
    }

    #[tokio::test(start_paused = true)]
    async fn light_color_is_sent_with_the_selected_effect() {
        let mut device = TestSoundcoreDevice::new(
            super::device_registry,
            DeviceModel::SoundcoreA3134,
            real_device_packets(),
            CONFIG,
        )
        .await;

        // Bounce (7) is selected, with colors 00adff and 00ffcc
        device.assert_setting_values([(SettingId::LightColor1, Cow::from("#00adff").into())]);
        device
            .assert_set_settings_response_unordered(
                vec![(SettingId::LightColor1, Cow::from("#ff8000").into())],
                vec![packet::Outbound::new(
                    packet::Command([0x0e, 0x07]),
                    vec![7, 2, 0xff, 0x80, 0x00, 0x00, 0xff, 0xcc],
                )],
            )
            .await;
    }

    // Command bytes match what the soundcore app sent in a Bluetooth capture
    #[tokio::test(start_paused = true)]
    async fn sends_same_commands_as_soundcore_app() {
        let mut device = TestSoundcoreDevice::new(
            super::device_registry,
            DeviceModel::SoundcoreA3134,
            real_device_packets(),
            CONFIG,
        )
        .await;

        device
            .assert_set_settings_response_unordered(
                vec![
                    (SettingId::Volume, 16.into()),
                    (SettingId::AutoPowerOff, Cow::from("60m").into()),
                    (SettingId::BassUp, false.into()),
                    (SettingId::ButtonLight, false.into()),
                    (SettingId::LightsMode, Cow::from("Scan").into()),
                    (SettingId::LightsEnabled, true.into()),
                    (SettingId::LightsBrightness, 78.into()),
                    (SettingId::Auracast, true.into()),
                    (SettingId::VoicePrompt, false.into()),
                    (SettingId::PlayPause, settings::Value::Bool(true)),
                ],
                vec![
                    packet::Outbound::new(packet::Command([0x01, 0x88]), vec![16]),
                    packet::Outbound::new(packet::Command([0x01, 0x86]), vec![1, 3]),
                    packet::Outbound::new(packet::Command([0x02, 0x84]), vec![0]),
                    packet::Outbound::new(packet::Command([0x10, 0x92]), vec![0]),
                    packet::Outbound::new(
                        packet::Command([0x0e, 0x07]),
                        vec![5, 2, 0x61, 0x08, 0xff, 0x04, 0xff, 0xe6],
                    ),
                    packet::Outbound::new(packet::Command([0x0e, 0x08]), vec![1]),
                    packet::Outbound::new(packet::Command([0x0e, 0x05]), vec![78]),
                    packet::Outbound::new(packet::Command([0x10, 0x71]), vec![1]),
                    packet::Outbound::new(packet::Command([0x01, 0x90]), vec![0]),
                    packet::Outbound::new(packet::Command([0x01, 0x91]), vec![0]),
                ],
            )
            .await;
    }

    async fn assert_preset_sends(
        device: &mut TestSoundcoreDevice,
        preset: &'static str,
        id: u8,
        gains: [u8; 9],
    ) {
        let body = [id, 0x01, 0xff]
            .into_iter()
            .chain(gains.into_iter().flat_map(|gain| [gain, 0, 0]))
            .collect();
        device
            .assert_set_settings_response_unordered(
                vec![(
                    SettingId::PresetEqualizerProfile,
                    settings::Value::OptionalString(Some(Cow::from(preset))),
                )],
                vec![packet::Outbound::new(packet::Command([0x02, 0x88]), body)],
            )
            .await;
    }

    // Captured from the soundcore app with BassUp on, which raises the first band by 5 dB
    #[tokio::test(start_paused = true)]
    async fn presets_include_bass_up_gain_only_while_it_is_on() {
        let mut device = TestSoundcoreDevice::new(
            super::device_registry,
            DeviceModel::SoundcoreA3134,
            real_device_packets(),
            CONFIG,
        )
        .await;
        for (preset, id, gains) in [
            ("Voice", 1, [150, 120, 140, 130, 140, 140, 140, 120, 120]),
            (
                "TrebleBoost",
                2,
                [160, 110, 130, 120, 140, 120, 130, 140, 160],
            ),
            ("Balanced", 3, [160, 110, 120, 110, 120, 110, 120, 130, 110]),
            (
                "AnkerSignature",
                0,
                [180, 120, 130, 120, 130, 110, 120, 135, 135],
            ),
        ] {
            assert_preset_sends(&mut device, preset, id, gains).await;
        }

        device
            .assert_set_settings_response_unordered(
                vec![(SettingId::BassUp, false.into())],
                vec![packet::Outbound::new(
                    packet::Command([0x02, 0x84]),
                    vec![0],
                )],
            )
            .await;
        let gains = [100, 120, 140, 130, 140, 140, 140, 120, 120];
        assert_preset_sends(&mut device, "Voice", 1, gains).await;
    }

    // Firmware 03.12 uses the xx.xx version format and has 2 more bytes at the end (GH-437)
    #[tokio::test(start_paused = true)]
    async fn parses_older_firmware_layout() {
        let mut packets = real_device_packets();
        let state_command = packet::Command([1, 1]);
        let mut body = packets[&state_command].body.clone();
        body[7..12].copy_from_slice(b"03.12");
        let auracast_index = body.len() - 1;
        body[auracast_index] = 1;
        body.extend([0, 0]);
        packets.insert(state_command, packet::Inbound::new(state_command, body));

        let device = TestSoundcoreDevice::new(
            super::device_registry,
            DeviceModel::SoundcoreA3134,
            packets,
            CONFIG,
        )
        .await;
        device.assert_setting_values([
            (SettingId::FirmwareVersion, Cow::from("03.12").into()),
            (SettingId::Auracast, true.into()),
        ]);
    }
}
