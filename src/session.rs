//! The original's `ServerSession` and the listeners in `MarlowCrystalFabric`.
//!
//! An opt-out lasts until disconnect. A backend switch behind a proxy logs in again on the same
//! connection, so logging in never resets it.
//!
//! For the rest of the mod:
//! - `session::active(host) -> bool`: the mod may act now (no opt-out, and not switched off in Options > Mods).
//! - `session::is_opted_out() -> bool`: the original's `serverSession().isOptedOut()`, for code without a host.
//!
//! For lib.rs:
//! - `fn register(&self, _: &mut dyn Registrar, cx: &RegistrationContext)`: `session::log_start(cx.game_version())`.
//! - `fn client_player_logging_in(&self, host: &mut dyn ClientHost, _: &mut ClientPlayerLoggingInEvent)`:
//!   `session::logging_in(host)`.
//! - `fn client_player_logging_out(&self, _: &mut dyn ClientHost, _: &mut ClientPlayerLoggingOutEvent)`:
//!   `session::logging_out()`.
//! - `fn client_packet(&self, host: &mut dyn ClientHost, event: &mut ClientPacketEvent<'_>)`:
//!   `session::packet(host, &event.packet)`.
//! - `fn client_tick_post(&self, host: &mut dyn ClientHost, _: &mut ClientTickPostEvent)`: `session::tick(host)`.

use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use mod_api::{ClientHost, ClientPacket, Host, Identifier, ServerboundPlayPacket, Text};

use crate::ID;
use crate::notice;
use crate::protocol::{self, Incoming};

const NOTICE_DELAY: Duration = Duration::from_secs(2);

/// A payload to send: channel and body.
type Message = (&'static str, Vec<u8>);

/// What a payload from the server asks for.
#[derive(Debug, PartialEq, Eq)]
enum Reaction {
    Send(Message),
    /// The original's decoder throws on this body, which ends the connection.
    Disconnect,
    Nothing,
}

struct State {
    opted_out: bool,
    notified: bool,
    /// Whether this connection was told that the mod is here.
    announced: bool,
    notice_due: Option<Instant>,
}

impl State {
    const fn new() -> Self {
        Self { opted_out: false, notified: false, announced: false, notice_due: None }
    }

    /// `ServerSession.joined`, plus the channel registration Fabric does by itself.
    fn announce(&mut self, singleplayer: bool) -> Vec<Message> {
        self.announced = true;
        let mut messages = vec![(protocol::REGISTER, protocol::register())];
        if !singleplayer {
            messages.push((protocol::VERSION, protocol::version()));
        }
        messages
    }

    /// `optOutReceived` and `challengeReceived`. An opt-out counts even while the player has the mod switched
    /// off, or switching it back on would get around it. A challenge says the mod is active, so a mod that is
    /// switched off does not answer it.
    fn receive(&mut self, incoming: Incoming, enabled: bool, now: Instant) -> Reaction {
        match incoming {
            Incoming::OptOut => {
                self.opted_out = true;
                if !self.notified {
                    self.notified = true;
                    self.notice_due = Some(now + NOTICE_DELAY);
                }
                Reaction::Send((protocol::OPT_OUT_ACK, Vec::new()))
            }
            Incoming::Challenge(id) if enabled => {
                Reaction::Send((protocol::CHALLENGE_RESPONSE, protocol::challenge_response(id)))
            }
            Incoming::Malformed if enabled => Reaction::Disconnect,
            Incoming::Challenge(_) | Incoming::Malformed => Reaction::Nothing,
        }
    }

    /// True once, when the delay has passed.
    fn take_notice(&mut self, now: Instant) -> bool {
        self.notice_due.take_if(|at| now >= *at).is_some()
    }

    /// `ServerSession.disconnected`. A notice already on its way stays, as in the original, which shows it
    /// only if there is a player when its two seconds are up.
    fn disconnected(&mut self) {
        self.opted_out = false;
        self.notified = false;
        self.announced = false;
    }
}

static STATE: Mutex<State> = Mutex::new(State::new());

fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn is_opted_out() -> bool {
    state().opted_out
}

pub fn active(host: &dyn Host) -> bool {
    !is_opted_out() && host.on(ID)
}

/// The original's line at start (`MarlowCrystal.initialize`).
pub fn log_start(minecraft: &str) {
    eprintln!(
        "[MarlowCrystal] Mod initialized for Minecraft {minecraft}, a port of Marlow's Crystal Optimizer 2.0.0"
    );
}

/// The connection is in play here, after each login.
pub fn logging_in(host: &mut dyn ClientHost) {
    state().announced = false;
    if host.on(ID) {
        announce(host);
    }
}

fn announce(host: &mut dyn ClientHost) {
    // `Minecraft.isLocalServer`.
    let singleplayer = host
        .client_session()
        .client_server()
        .is_some_and(|server| server.integrated_local);
    let messages = state().announce(singleplayer);
    for (channel, data) in messages {
        send(host, channel, &data);
    }
}

pub fn logging_out() {
    state().disconnected();
}

/// Play phase only, so an opt-out sent during configuration is ignored, as in the original.
pub fn packet(host: &mut dyn ClientHost, packet: &ClientPacket<'_>) {
    let Some(payload) = packet.custom_payload else {
        return;
    };
    let Some(incoming) = protocol::decode(payload.channel, payload.data) else {
        return;
    };
    let enabled = host.on(ID);
    let reaction = state().receive(incoming, enabled, Instant::now());
    match reaction {
        Reaction::Send((channel, data)) => send(host, channel, &data),
        Reaction::Disconnect => {
            eprintln!("[MarlowCrystal] {} had a wrong length: {} bytes", payload.channel, payload.data.len());
            let reason = Text::translate("disconnect.packetError", Vec::new());
            if let Err(error) = host.disconnect(Some(reason)) {
                eprintln!("[MarlowCrystal] could not disconnect: {error:?}");
            }
        }
        Reaction::Nothing => {}
    }
}

pub fn tick(host: &mut dyn ClientHost) {
    let has_player = host.local_player().is_some();
    // Switched on again after joining without it.
    if has_player && !state().announced && host.on(ID) {
        announce(host);
    }
    let due = state().take_notice(Instant::now());
    if due && has_player {
        notice::show(host);
    }
}

/// A raw payload: the API's registered payload channels only exist between two games that run the mod.
fn send(host: &mut dyn ClientHost, channel: &str, data: &[u8]) {
    let Ok(id) = Identifier::parse(protocol::CUSTOM_PAYLOAD) else {
        return;
    };
    let packet = ServerboundPlayPacket::new(id, protocol::custom_payload(channel, data));
    if let Err(error) = host.send_packet(packet) {
        eprintln!("[MarlowCrystal] could not send {channel}: {error:?}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opt_out(state: &mut State, now: Instant) -> Reaction {
        state.receive(Incoming::OptOut, true, now)
    }

    #[test]
    fn starts_active_and_silent() {
        let mut state = State::new();
        assert!(!state.opted_out && !state.notified && !state.announced);
        assert!(!state.take_notice(Instant::now()));
    }

    #[test]
    fn join_announces_channels_then_version() {
        let mut state = State::new();
        let messages = state.announce(false);
        assert!(state.announced);
        assert_eq!(
            messages,
            [(protocol::REGISTER, protocol::register()), (protocol::VERSION, protocol::version())]
        );
    }

    #[test]
    fn singleplayer_gets_no_version() {
        let messages = State::new().announce(true);
        assert_eq!(messages, [(protocol::REGISTER, protocol::register())]);
    }

    #[test]
    fn opt_out_disables_and_is_acknowledged_every_time() {
        let mut state = State::new();
        let now = Instant::now();
        for _ in 0..3 {
            assert_eq!(opt_out(&mut state, now), Reaction::Send((protocol::OPT_OUT_ACK, Vec::new())));
            assert!(state.opted_out);
        }
    }

    #[test]
    fn notice_comes_once_after_two_seconds() {
        let mut state = State::new();
        let now = Instant::now();
        opt_out(&mut state, now);
        assert!(!state.take_notice(now));
        assert!(!state.take_notice(now + Duration::from_millis(1999)));
        opt_out(&mut state, now + Duration::from_secs(1));
        assert!(state.take_notice(now + NOTICE_DELAY));
        assert!(!state.take_notice(now + Duration::from_secs(10)));
        opt_out(&mut state, now + Duration::from_secs(20));
        assert!(!state.take_notice(now + Duration::from_secs(30)));
    }

    #[test]
    fn disconnect_resets_the_session() {
        let mut state = State::new();
        let now = Instant::now();
        state.announce(false);
        opt_out(&mut state, now);
        assert!(state.take_notice(now + NOTICE_DELAY));
        state.disconnected();
        assert!(!state.opted_out && !state.notified && !state.announced);
        // The next server is told about once again.
        opt_out(&mut state, now);
        assert!(state.take_notice(now + NOTICE_DELAY));
    }

    #[test]
    fn notice_on_its_way_survives_a_disconnect() {
        let mut state = State::new();
        let now = Instant::now();
        opt_out(&mut state, now);
        state.disconnected();
        assert!(state.take_notice(now + NOTICE_DELAY));
    }

    #[test]
    fn challenge_is_answered_with_its_id_even_after_an_opt_out() {
        let mut state = State::new();
        let now = Instant::now();
        let expected = || Reaction::Send((protocol::CHALLENGE_RESPONSE, vec![0, 0, 0, 7]));
        assert_eq!(state.receive(Incoming::Challenge(7), true, now), expected());
        opt_out(&mut state, now);
        assert_eq!(state.receive(Incoming::Challenge(7), true, now), expected());
    }

    #[test]
    fn switched_off_answers_no_challenge_but_keeps_an_opt_out() {
        let mut state = State::new();
        let now = Instant::now();
        assert_eq!(state.receive(Incoming::Challenge(7), false, now), Reaction::Nothing);
        assert!(matches!(state.receive(Incoming::OptOut, false, now), Reaction::Send(_)));
        assert!(state.opted_out);
    }

    #[test]
    fn malformed_disconnects_and_changes_nothing() {
        let mut state = State::new();
        assert_eq!(state.receive(Incoming::Malformed, false, Instant::now()), Reaction::Nothing);
        assert_eq!(state.receive(Incoming::Malformed, true, Instant::now()), Reaction::Disconnect);
        assert!(!state.opted_out && !state.notified && state.notice_due.is_none());
    }
}
