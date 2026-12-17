use std::sync::Arc;

use async_trait::async_trait;
use openscq30_lib_has::Has;
use tokio::sync::watch;

use crate::{
    DeviceModel, device,
    devices::soundcore::{
        a3134::{
            packets::outbound::set_equalizer,
            structures::{
                BassUp, CUSTOM_EQUALIZER_PRESET_ID, EqualizerBandExtras, EqualizerConfiguration,
                VolumeAdjustments,
            },
        },
        common::{
            modules::{
                ModuleCollection,
                equalizer::{EqualizerModuleSettings, EqualizerPreset, InvisibleBandsMode},
            },
            packet::PacketIOController,
            state_modifier::StateModifier,
        },
    },
    i18n::fl,
    storage::OpenSCQ30Database,
};

/// The soundcore app raises the first band of presets by 5 dB while BassUp is on. Custom profiles are
/// sent unchanged.
const BASS_UP_PRESET_GAIN: i16 = 50;

/// Presets and their curves while BassUp is off (gains in tenths of a dB).
fn presets() -> Vec<EqualizerPreset<9, -60, 60, 1>> {
    vec![
        EqualizerPreset {
            name: "AnkerSignature",
            localized_name: || fl!("anker-signature"),
            id: 0,
            volume_adjustments: VolumeAdjustments::new([10, 0, 10, 0, 10, -10, 0, 15, 15]),
        },
        EqualizerPreset {
            name: "Voice",
            localized_name: || fl!("voice"),
            id: 1,
            volume_adjustments: VolumeAdjustments::new([-20, 0, 20, 10, 20, 20, 20, 0, 0]),
        },
        EqualizerPreset {
            name: "TrebleBoost",
            localized_name: || fl!("treble-booster"),
            id: 2,
            volume_adjustments: VolumeAdjustments::new([-10, -10, 10, 0, 20, 0, 10, 20, 40]),
        },
        EqualizerPreset {
            name: "Balanced",
            localized_name: || fl!("balanced"),
            id: 3,
            volume_adjustments: VolumeAdjustments::new([-10, -10, 0, -10, 0, -10, 0, 10, -10]),
        },
    ]
}

fn module_settings() -> EqualizerModuleSettings<9, 9, -60, 60, 1> {
    EqualizerModuleSettings {
        custom_preset_id: Some(CUSTOM_EQUALIZER_PRESET_ID.into()),
        band_hz: [48, 95, 190, 379, 759, 1500, 3000, 6000, 12100],
        invisible_bands_mode: InvisibleBandsMode::Fixed(Vec::new()),
        preset_min_volume: -60,
        preset_max_volume: 60,
        presets: presets(),
    }
}

/// The speaker reports the custom curve even while a preset is selected, so show the preset's curve.
pub fn with_preset_curve(configuration: EqualizerConfiguration) -> EqualizerConfiguration {
    presets()
        .into_iter()
        .find(|preset| preset.id == configuration.preset_id())
        .map_or(configuration, |preset| {
            EqualizerConfiguration::new_all_bands_present(preset.id, [preset.volume_adjustments])
        })
}

fn with_bass_up_gain(
    configuration: &EqualizerConfiguration,
    BassUp(is_bass_up): BassUp,
) -> EqualizerConfiguration {
    let is_custom = configuration.preset_id() == u16::from(CUSTOM_EQUALIZER_PRESET_ID);
    match configuration.volume_adjustments_channel_1() {
        Some(volume_adjustments) if is_bass_up && !is_custom => {
            let mut gains = *volume_adjustments.adjustments();
            gains[0] += BASS_UP_PRESET_GAIN;
            EqualizerConfiguration::new_all_bands_present(
                configuration.preset_id(),
                [VolumeAdjustments::new(gains)],
            )
        }
        _ => *configuration,
    }
}

impl<T> ModuleCollection<T>
where
    T: Has<EqualizerConfiguration>
        + Has<EqualizerBandExtras>
        + Has<BassUp>
        + Clone
        + Send
        + Sync
        + 'static,
{
    pub async fn add_a3134_equalizer(
        &mut self,
        packet_io: Arc<PacketIOController>,
        database: Arc<OpenSCQ30Database>,
        device_model: DeviceModel,
        change_notify: watch::Sender<()>,
    ) {
        self.add_equalizer_with_custom_state_modifier(
            database,
            device_model,
            change_notify,
            Box::new(EqualizerStateModifier { packet_io }),
            module_settings(),
        )
        .await;
    }
}

struct EqualizerStateModifier {
    packet_io: Arc<PacketIOController>,
}

#[async_trait]
impl<T> StateModifier<T> for EqualizerStateModifier
where
    T: Has<EqualizerConfiguration> + Has<EqualizerBandExtras> + Has<BassUp> + Clone + Send + Sync,
{
    async fn move_to_state(
        &self,
        state_sender: &watch::Sender<T>,
        target_state: &T,
    ) -> device::Result<()> {
        let target: &EqualizerConfiguration = target_state.get();
        let extras: EqualizerBandExtras = *Has::<EqualizerBandExtras>::get(target_state);
        let bass_up: BassUp = *Has::<BassUp>::get(target_state);
        {
            let state = state_sender.borrow();
            let current: &EqualizerConfiguration = state.get();
            if current == target {
                return Ok(());
            }
        }

        self.packet_io
            .send_with_response(&set_equalizer(&with_bass_up_gain(target, bass_up), &extras))
            .await?;
        let target = *target;
        state_sender.send_modify(|state| *Has::<EqualizerConfiguration>::get_mut(state) = target);
        Ok(())
    }
}
