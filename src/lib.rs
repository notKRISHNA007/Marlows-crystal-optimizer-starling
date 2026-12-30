//! Marlow's Crystal Optimizer for Starling: a port of Marlow's Crystal Optimizer
//! (https://modrinth.com/mod/marlow-crystal-optimizer) by Bram and Marlow.
//!
//! A crystal you break is hidden at once instead of when the server's answer arrives. It is never removed: the
//! server removes it, or it shows again.

mod attack_damage;
mod crystals;
mod kept;
mod notice;
mod protocol;
mod session;
mod settings;

use mod_api::{
    ClientAttackTargetEvent, ClientHost, ClientPacketEvent, ClientPacketSendEvent, ClientPickEvent,
    ClientPlayerLoggingInEvent, ClientPlayerLoggingOutEvent, ClientSetupContext, ClientSetupEvent,
    ClientTickPostEvent, ClientTickPreEvent, Flow, Hooks, Host, HostSide, InteractionKeyMappingTriggeredEvent,
    KeyMappingPreEvent, Registrar, RegistrationContext, RenderFramePostEvent, RenderFramePreEvent,
    RightClickBlockEvent, SettingChangedEvent,
};

pub const ID: &str = "marlowcrystal";

#[derive(Default)]
struct Marlowcrystal;

#[mod_api::sunrise_mod]
impl Hooks for Marlowcrystal {
    fn register(&self, r: &mut dyn Registrar, cx: &RegistrationContext) {
        session::log_start(cx.game_version());
        settings::register(r);
    }

    fn client_setup(&self, cx: &mut dyn ClientSetupContext, _event: &mut ClientSetupEvent) {
        settings::load(cx);
    }

    fn setting_changed(&self, _host: &dyn Host, event: &mut SettingChangedEvent<'_>) {
        settings::changed(event.mod_id, event.key, event.value);
    }

    fn client_player_logging_in(&self, host: &mut dyn ClientHost, _event: &mut ClientPlayerLoggingInEvent) {
        // Also a switch to another server behind a proxy, which answers nothing sent to the last one.
        crystals::clear(host);
        session::logging_in(host);
    }

    fn client_player_logging_out(&self, host: &mut dyn ClientHost, _event: &mut ClientPlayerLoggingOutEvent) {
        crystals::clear(host);
        session::logging_out();
    }

    fn client_packet(&self, host: &mut dyn ClientHost, event: &mut ClientPacketEvent<'_>) {
        if event.packet.id.as_str() == "minecraft:block_changed_ack" {
            crystals::acknowledged(host);
        }
        session::packet(host, event.packet);
    }

    fn client_packet_send(&self, _host: &dyn ClientHost, event: &mut ClientPacketSendEvent<'_>) -> Flow {
        crystals::packet_sent(event.packet)
    }

    fn client_tick_pre(&self, host: &mut dyn ClientHost, _event: &mut ClientTickPreEvent) {
        crystals::tick_started(host);
    }

    fn client_tick_post(&self, host: &mut dyn ClientHost, _event: &mut ClientTickPostEvent) {
        crystals::tick_ended(host);
        session::tick(host);
    }

    fn render_frame_pre(&self, host: &mut dyn ClientHost, _event: &mut RenderFramePreEvent) {
        crystals::frame_started(host);
    }

    fn render_frame_post(&self, host: &mut dyn ClientHost, _event: &mut RenderFramePostEvent) {
        crystals::frame_drawn(host);
    }

    fn client_pick(&self, host: &mut dyn ClientHost, event: &mut ClientPickEvent<'_>) {
        crystals::picked(host, event);
    }

    fn key_mapping_pre(&self, _host: &mut dyn ClientHost, event: &mut KeyMappingPreEvent<'_>) -> Flow {
        if event.pressed {
            crystals::key_pressed(event.mapping);
        }
        Flow::Continue
    }

    fn interaction_key_mapping_triggered(
        &self,
        host: &mut dyn ClientHost,
        event: &mut InteractionKeyMappingTriggeredEvent,
    ) -> Flow {
        crystals::clicked(host, event)
    }

    fn client_attack_target(&self, host: &mut dyn ClientHost, event: &mut ClientAttackTargetEvent<'_>) -> Flow {
        crystals::attacking(host, event);
        Flow::Continue
    }

    fn right_click_block(&self, host: HostSide<'_>, event: &mut RightClickBlockEvent<'_>) -> Flow {
        crystals::block_clicked(host, event)
    }
}
