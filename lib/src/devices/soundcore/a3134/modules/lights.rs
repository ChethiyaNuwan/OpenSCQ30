use std::{borrow::Cow, sync::Arc};

use async_trait::async_trait;
use openscq30_lib_has::{Has, MaybeHas};
use strum::{EnumIter, EnumString, IntoEnumIterator};
use tokio::sync::watch;

use crate::{
    api::{
        device,
        settings::{self, CategoryId, Select, Setting, SettingId, Value},
    },
    devices::soundcore::{
        a3134::{
            packets::outbound::{
                set_button_light, set_light_effect, set_lights_brightness, set_lights_enabled,
            },
            structures::{ButtonLight, LIGHT_EFFECT_NAMES, Lights},
        },
        common::{
            modules::ModuleCollection,
            packet::PacketIOController,
            settings_manager::{SettingHandler, SettingHandlerError, SettingHandlerResult},
            state_modifier::StateModifier,
        },
    },
    i18n::fl,
    macros::enum_subset,
};

enum_subset!(
    SettingId,
    #[derive(EnumIter, EnumString)]
    enum LightsSetting {
        LightsEnabled,
        LightsBrightness,
        LightsMode,
        LightColor1,
        LightColor2,
        LightColor3,
        LightColor4,
        LightColor5,
        LightColor6,
    }
);

impl LightsSetting {
    fn color_index(&self) -> Option<usize> {
        match self {
            Self::LightColor1 => Some(0),
            Self::LightColor2 => Some(1),
            Self::LightColor3 => Some(2),
            Self::LightColor4 => Some(3),
            Self::LightColor5 => Some(4),
            Self::LightColor6 => Some(5),
            _ => None,
        }
    }
}

enum_subset!(
    SettingId,
    #[derive(EnumIter, EnumString)]
    enum ButtonLightSetting {
        ButtonLight,
    }
);

impl<T> ModuleCollection<T>
where
    T: Has<Lights> + MaybeHas<ButtonLight> + Clone + Send + Sync + 'static,
{
    pub fn add_a3134_lights(&mut self, packet_io: Arc<PacketIOController>) {
        self.setting_manager
            .add_handler(CategoryId::Lights, LightsSettingHandler);
        self.setting_manager
            .add_handler(CategoryId::Lights, ButtonLightSettingHandler);
        self.state_modifiers
            .push(Box::new(LightsStateModifier { packet_io }));
    }
}

fn effect_name(id: u8) -> String {
    match id {
        0 => fl!("light-effect-rainbow"),
        1 => fl!("light-effect-flash"),
        2 => fl!("light-effect-flame"),
        3 => fl!("light-effect-lightning"),
        4 => fl!("light-effect-energy"),
        5 => fl!("light-effect-scan"),
        6 => fl!("light-effect-cyclone"),
        7 => fl!("light-effect-bounce"),
        _ => id.to_string(),
    }
}

fn effect_option(id: u8) -> Cow<'static, str> {
    LIGHT_EFFECT_NAMES
        .get(usize::from(id))
        .map_or_else(|| Cow::Owned(id.to_string()), |name| Cow::Borrowed(*name))
}

struct LightsSettingHandler;

#[async_trait]
impl<T> SettingHandler<T> for LightsSettingHandler
where
    T: Has<Lights> + Send,
{
    fn settings(&self) -> Vec<SettingId> {
        LightsSetting::iter().map(Into::into).collect()
    }

    fn get(&self, state: &T, setting_id: &SettingId) -> Option<Setting> {
        let setting: LightsSetting = (*setting_id).try_into().ok()?;
        let lights: &Lights = state.get();
        match setting {
            LightsSetting::LightsEnabled => Some(Setting::Toggle {
                value: lights.is_enabled,
            }),
            LightsSetting::LightsBrightness => Some(Setting::I32Range {
                setting: settings::Range {
                    range: 1..=100,
                    step: 1,
                },
                value: lights.brightness.into(),
            }),
            LightsSetting::LightsMode => {
                if lights.effects.is_empty() {
                    return None;
                }
                Some(Setting::Select {
                    setting: Select {
                        options: lights.effects.iter().map(|e| effect_option(e.id)).collect(),
                        localized_options: lights
                            .effects
                            .iter()
                            .map(|e| effect_name(e.id))
                            .collect(),
                    },
                    value: effect_option(lights.selected_id),
                })
            }
            _ => {
                let index = setting.color_index()?;
                let color = lights.selected_effect()?.colors.get(index)?;
                let [red, green, blue] = *color;
                Some(Setting::ColorPicker { red, green, blue })
            }
        }
    }

    async fn set(
        &self,
        state: &mut T,
        setting_id: &SettingId,
        value: Value,
    ) -> SettingHandlerResult<()> {
        let setting: LightsSetting = (*setting_id)
            .try_into()
            .expect("already filtered to valid values only by SettingsManager");
        let lights: &mut Lights = state.get_mut();
        match setting {
            LightsSetting::LightsEnabled => lights.is_enabled = value.try_as_bool()?,
            LightsSetting::LightsBrightness => {
                lights.brightness = value.try_as_i32()?.clamp(1, 100) as u8;
            }
            LightsSetting::LightsMode => {
                let option = value.try_as_str()?;
                let id = lights
                    .effects
                    .iter()
                    .map(|effect| effect.id)
                    .find(|id| effect_option(*id) == option)
                    .ok_or(SettingHandlerError::MissingData)?;
                lights.selected_id = id;
            }
            _ => {
                let index = setting
                    .color_index()
                    .expect("all other variants are colors");
                let new_color = settings::parse_hex_color(value.try_as_str()?)
                    .ok_or(SettingHandlerError::MissingData)?;
                let color = lights
                    .selected_effect_mut()
                    .and_then(|effect| effect.colors.get_mut(index))
                    .ok_or(SettingHandlerError::MissingData)?;
                *color = new_color;
            }
        }
        Ok(())
    }
}

struct ButtonLightSettingHandler;

#[async_trait]
impl<T> SettingHandler<T> for ButtonLightSettingHandler
where
    T: MaybeHas<ButtonLight> + Send,
{
    fn settings(&self) -> Vec<SettingId> {
        ButtonLightSetting::iter().map(Into::into).collect()
    }

    fn get(&self, state: &T, setting_id: &SettingId) -> Option<Setting> {
        let _: ButtonLightSetting = (*setting_id).try_into().ok()?;
        let button_light = state.maybe_get()?;
        Some(Setting::Toggle {
            value: button_light.0,
        })
    }

    async fn set(
        &self,
        state: &mut T,
        setting_id: &SettingId,
        value: Value,
    ) -> SettingHandlerResult<()> {
        let _: ButtonLightSetting = (*setting_id)
            .try_into()
            .expect("already filtered to valid values only by SettingsManager");
        let button_light = state
            .maybe_get_mut()
            .ok_or(SettingHandlerError::MissingData)?;
        *button_light = ButtonLight(value.try_as_bool()?);
        Ok(())
    }
}

struct LightsStateModifier {
    packet_io: Arc<PacketIOController>,
}

#[async_trait]
impl<T> StateModifier<T> for LightsStateModifier
where
    T: Has<Lights> + MaybeHas<ButtonLight> + Clone + Send + Sync,
{
    async fn move_to_state(
        &self,
        state_sender: &watch::Sender<T>,
        target_state: &T,
    ) -> device::Result<()> {
        let target: Lights = Has::<Lights>::get(target_state).clone();
        let target_button_light = target_state.maybe_get().copied();
        let (current, current_button_light) = {
            let state = state_sender.borrow();
            (
                Has::<Lights>::get(&*state).clone(),
                state.maybe_get().copied(),
            )
        };

        if current.is_enabled != target.is_enabled {
            self.packet_io
                .send_with_response(&set_lights_enabled(target.is_enabled))
                .await?;
            state_sender.send_modify(|state| {
                Has::<Lights>::get_mut(state).is_enabled = target.is_enabled;
            });
        }

        if current.brightness != target.brightness {
            self.packet_io
                .send_with_response(&set_lights_brightness(target.brightness))
                .await?;
            state_sender.send_modify(|state| {
                Has::<Lights>::get_mut(state).brightness = target.brightness;
            });
        }

        if (current.selected_id != target.selected_id
            || current.selected_effect() != target.selected_effect())
            && let Some(effect) = target.selected_effect()
        {
            self.packet_io
                .send_with_response(&set_light_effect(effect))
                .await?;
            let effect = effect.clone();
            state_sender.send_modify(|state| {
                let lights = Has::<Lights>::get_mut(state);
                lights.selected_id = effect.id;
                if let Some(current) = lights.selected_effect_mut() {
                    *current = effect;
                }
            });
        }

        if let Some(target) = target_button_light
            && current_button_light != Some(target)
        {
            self.packet_io
                .send_with_response(&set_button_light(target))
                .await?;
            state_sender.send_modify(|state| state.set_maybe(Some(target)));
        }
        Ok(())
    }
}
