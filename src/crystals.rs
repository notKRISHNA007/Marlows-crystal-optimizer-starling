//! Hides a crystal as soon as it is hit and aims past it: CrystalBreaker, PastKeptCrystal and the mixins of the
//! original, made of hooks only.
//!
//! No hook leaves one entity out of the game's lookups, so a hidden crystal stands far below for exactly as long as
//! the original leaves it out, and is back in its place in between, where the server still has it:
//!
//! - while a frame is drawn (`client_pick` of the frame to `render_frame_post`), unless Keep Render is on;
//! - while a tick or a frame picks its target (`client_tick_pre` or `render_frame_pre` to `client_pick`), so the
//!   game's own pick gives what is behind it;
//! - while a hand uses an end crystal on a block, so it is not in the way of the new one.
//!
//! The server is never told of any of this. The crystal is not removed either: the server removes it, or it shows
//! again.
//!
//! The original aims each click again. Here one pick serves all clicks of a tick, so the mod has to know the crystals
//! behind each other beforehand. Every pick shows one more: those already seen are away for it, hit or not.
//!
//! No lock is held while the game is called.

use std::sync::{Mutex, MutexGuard, PoisonError};

use mod_api::{
    ClientAttackTargetEvent, ClientHost, ClientPacket, ClientPickEvent, ClipBlock, ClipFluid, ClipOutcome,
    CollisionContext, CrosshairTarget, EntityRef, Flow, Hand, Host, HostSide, InteractionAttempt, InteractionKey,
    InteractionKeyMappingTriggeredEvent, InteractionResult, RightClickBlockEvent,
};

use crate::attack_damage::hit_breaks_crystal;
use crate::kept::{self, KeptCrystals};
use crate::{ID, session, settings};

type Place = kept::Place<EntityRef>;

const END_CRYSTAL: &str = "minecraft:end_crystal";
const ENTITY_REACH: &str = "minecraft:entity_interaction_range";
const ATTACK_KEY: &str = "key.attack";
const USE_KEY: &str = "key.use";

/// Out of reach, and farther than the game draws a crystal or its beam, in the same chunk column.
const AWAY: f64 = -4096.0;

/// What the current tick, and the clicks waiting for it, are about.
struct Clicks {
    /// Pressed since the last tick's pick. A controller's presses are not told.
    attacks_pressed: u32,
    use_pressed: bool,
    /// The crystals the last picks met that are not hidden, nearest first.
    seen: Vec<EntityRef>,
    ticking: bool,
    /// The next pick happens with the hidden crystals and `ahead` away.
    picking: bool,
    /// Crystals that are not hidden but away for the pick.
    ahead: Vec<Place>,
    /// The pick knew that a use would follow.
    use_expected: bool,
    /// Set when the tick's target is the block behind this crystal, for an end crystal to be placed on.
    base: Option<EntityRef>,
    /// The crystals that attacks of this tick go to, nearest first.
    line: Vec<EntityRef>,
    /// Another crystal could follow the last one of `line`.
    line_open: bool,
    eye: [f64; 3],
    /// The crystal of the attack being made, kept once its packet really goes out.
    struck: Option<(EntityRef, [f64; 3])>,
    /// The packet of a hand that has no business with the block behind.
    drop_use: bool,
}

impl Clicks {
    const fn new() -> Self {
        Self {
            attacks_pressed: 0,
            use_pressed: false,
            seen: Vec::new(),
            ticking: false,
            picking: false,
            ahead: Vec::new(),
            use_expected: false,
            base: None,
            line: Vec::new(),
            line_open: true,
            eye: [0.0; 3],
            struck: None,
            drop_use: false,
        }
    }

    /// Ends the tick. A press that a callback queued for the next one stays.
    fn end_tick(&mut self) {
        *self = Self {
            attacks_pressed: self.attacks_pressed,
            use_pressed: self.use_pressed,
            seen: std::mem::take(&mut self.seen),
            ..Self::new()
        };
    }
}

static KEPT: Mutex<KeptCrystals<EntityRef>> = Mutex::new(KeptCrystals::new());
static CLICKS: Mutex<Clicks> = Mutex::new(Clicks::new());

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// `client_tick_pre`.
pub fn tick_started(host: &mut dyn ClientHost) {
    lock(&CLICKS).ticking = true;
    if !host.on(ID) {
        // Entries stop ageing while the mod is off, so none may outlive it.
        clear(host);
        return;
    }
    if host.local_player().is_none() || host.is_paused() {
        return;
    }

    let expired = lock(&KEPT).ticked();
    release(host, expired);
    // A spectator's clicks see hidden crystals as they are.
    if !session::active(host) || is_spectator(host) {
        return;
    }

    // Only for clicks that need it, so a plain attack keeps the game's own target.
    let attacks = lock(&CLICKS).attacks_pressed;
    let several = attacks > 1 || attacks == 1 && use_waits(host, 1) && holds_crystal(host);
    let look_ahead = several && hit_breaks_crystal(host);
    prepare_pick(host, look_ahead);
}

/// `render_frame_pre`: the frame's pick looks one crystal further than the last one did.
pub fn frame_started(host: &mut dyn ClientHost) {
    if session::active(host) && !is_spectator(host) {
        prepare_pick(host, true);
    }
}

fn prepare_pick(host: &mut dyn ClientHost, look_ahead: bool) {
    show_all(host);
    let mut ahead = Vec::new();
    if look_ahead {
        let seen = lock(&CLICKS).seen.clone();
        for crystal in seen {
            let hidden = lock(&KEPT).is_hidden(crystal);
            let mut place = Place {
                crystal,
                home: [0.0; 3],
                moved: false,
            };
            if !hidden && send_away(host, &mut place) {
                ahead.push(place);
            }
        }
    }
    hide_all(host);

    let nothing_hidden = lock(&KEPT).is_empty();
    let mut clicks = lock(&CLICKS);
    clicks.picking = !ahead.is_empty() || !nothing_hidden;
    clicks.ahead = ahead;
}

/// Whether the use key will act: pressed since the last tick, or held with at most `delay` ticks to wait.
fn use_waits(host: &dyn ClientHost, delay: u32) -> bool {
    let pressed = lock(&CLICKS).use_pressed;
    pressed
        || host
            .vanilla_key_mapping(USE_KEY)
            .and_then(|key| key.is_down(host))
            .unwrap_or(false)
            && host.right_click_delay().is_some_and(|left| left <= delay)
}

/// `client_pick`: once in each tick before its clicks, and once in each frame before it is drawn.
pub fn picked(host: &mut dyn ClientHost, event: &mut ClientPickEvent<'_>) {
    let (ticking, picking, ahead) = {
        let mut clicks = lock(&CLICKS);
        (
            clicks.ticking,
            std::mem::take(&mut clicks.picking),
            clicks.ahead.clone(),
        )
    };
    let hidden = lock(&KEPT).places();
    show_all(host);

    let aim = if picking {
        aim(host, event, &hidden, &ahead)
    } else {
        Some(Aim {
            front: None,
            line: Vec::new(),
            furthest: event.original,
        })
    };
    if ticking {
        // The clicks that waited for this tick act right after this. A press from now on is the next tick's.
        let use_expected = use_waits(host, 0);
        let attacks = {
            let mut clicks = lock(&CLICKS);
            clicks.use_expected = use_expected;
            clicks.use_pressed = false;
            clicks.eye = event.origin;
            std::mem::take(&mut clicks.attacks_pressed)
        };
        if let Some(aim) = aim {
            aim_clicks(host, event, aim, attacks);
        }
        return;
    }

    if let Some(aim) = aim {
        // Nothing sees a difference: what the look meets first is the frame's target, hidden or not.
        let nearest = aim.front.into_iter().chain(aim.line.first().copied()).min_by(nearer);
        if let Some(nearest) = nearest {
            *event.result = Some(aim_at(host, event.origin, nearest).unwrap_or(target(nearest.0, event.origin)));
        }
        let seen = aim.crystals(host);
        lock(&CLICKS).seen = seen;
    }
    if !settings::keep_render() {
        hide_all(host);
    }
}

/// What a look meets.
struct Aim {
    /// The first hidden crystal.
    front: Option<(EntityRef, f64)>,
    /// The crystals that were away without being hidden, nearest first.
    line: Vec<(EntityRef, f64)>,
    /// The game's own pick, with all of them away.
    furthest: Option<CrosshairTarget>,
}

impl Aim {
    fn furthest_crystal(&self, host: &dyn ClientHost) -> Option<EntityRef> {
        match self.furthest {
            Some(CrosshairTarget::Entity { entity, .. }) if is_crystal(host, entity) => Some(entity),
            _ => None,
        }
    }

    /// All crystals that are not hidden, nearest first.
    fn crystals(&self, host: &dyn ClientHost) -> Vec<EntityRef> {
        self.line
            .iter()
            .map(|&(crystal, _)| crystal)
            .chain(self.furthest_crystal(host))
            .filter(|&crystal| !lock(&KEPT).is_hidden(crystal))
            .collect()
    }
}

fn nearer(a: &(EntityRef, f64), b: &(EntityRef, f64)) -> std::cmp::Ordering {
    a.1.total_cmp(&b.1)
}

fn look(host: &dyn ClientHost) -> Option<[f64; 3]> {
    // EntityRef::view_vector answers on a server only.
    host.camera_entity()?.rotation(host).map(kept::view_vector)
}

fn target(entity: EntityRef, point: [f64; 3]) -> CrosshairTarget {
    CrosshairTarget::Entity { entity, point }
}

fn aim_at(host: &dyn ClientHost, eye: [f64; 3], (crystal, distance): (EntityRef, f64)) -> Option<CrosshairTarget> {
    Some(target(crystal, kept::along(eye, look(host)?, distance)))
}

fn aim(host: &dyn ClientHost, event: &ClientPickEvent<'_>, hidden: &[Place], ahead: &[Place]) -> Option<Aim> {
    let eye = event.origin;
    let look = look(host)?;
    let reach = host
        .local_player()
        .and_then(|player| host.living(player.entity()))
        .and_then(|player| player.attribute_value(host, ENTITY_REACH))
        .unwrap_or(3.0);
    let furthest_at = event
        .original
        .and_then(point_of)
        .map(|point| kept::distance(eye, point));
    Some(Aim {
        front: kept::line(hidden, eye, look, reach, furthest_at).first().copied(),
        line: kept::line(ahead, eye, look, reach, furthest_at),
        furthest: event.original,
    })
}

/// A click still reaches a hidden crystal the way it reaches any crystal the server holds, except for two that are
/// for crystals only: an attack that would land on another end crystal, and a use with an end crystal in hand that
/// would land on obsidian or bedrock.
fn aim_clicks(host: &mut dyn ClientHost, event: &mut ClientPickEvent<'_>, aim: Aim, attacks: u32) {
    let eye = event.origin;
    let next = aim.line.first().copied();
    let front = aim
        .front
        .filter(|front| next.is_none_or(|next| nearer(front, &next).is_lt()));

    // Every crystal before the block has to be hidden by the time of the use.
    let base = match aim.furthest {
        Some(CrosshairTarget::Block { pos, .. }) => {
            let use_expected = lock(&CLICKS).use_expected;
            use_expected
                && holds_crystal(host)
                && takes_crystal(host, [pos.x, pos.y, pos.z])
                && aim.line.len() <= attacks as usize
                && aim.line.iter().all(|&(crystal, _)| can_be_added(host, crystal, eye))
        }
        _ => false,
    };
    let base = front.or(next).filter(|_| base).map(|(crystal, _)| crystal);
    if base.is_none() {
        let behind_front = next.is_some() || aim.furthest_crystal(host).is_some();
        let nearest = front.filter(|_| !behind_front).or(next);
        if let Some(nearest) = nearest
            && let Some(target) = aim_at(host, eye, nearest)
        {
            *event.result = Some(target);
        }
    }

    let line = aim.crystals(host);
    let line_open = aim.furthest_crystal(host).is_some();
    let mut clicks = lock(&CLICKS);
    for &crystal in &line {
        if !clicks.seen.contains(&crystal) {
            clicks.seen.push(crystal);
        }
    }
    clicks.base = base;
    clicks.line = line;
    clicks.line_open = line_open;
}

/// The next crystal an attack of this tick goes to.
fn next_in_line() -> Option<EntityRef> {
    let line = lock(&CLICKS).line.clone();
    let kept = lock(&KEPT);
    line.into_iter().find(|&crystal| !kept.is_hidden(crystal))
}

fn point_of(target: CrosshairTarget) -> Option<[f64; 3]> {
    match target {
        CrosshairTarget::Block { hit, .. } => Some(hit.point),
        CrosshairTarget::Entity { point, .. } => Some(point),
        _ => None,
    }
}

/// What EndCrystalItem.useOn asks of the block before it looks for entities.
fn takes_crystal(host: &dyn ClientHost, [x, y, z]: [i32; 3]) -> bool {
    let Some(level) = host.local_player().and_then(|player| player.level(host)) else {
        return false;
    };
    let is = |pos, ids: &[&str]| {
        level
            .block(host, pos)
            .and_then(|block| block.id(host))
            .is_some_and(|id| ids.contains(&id))
    };
    is([x, y, z], &["minecraft:obsidian", "minecraft:bedrock"])
        && is(
            [x, y + 1, z],
            &["minecraft:air", "minecraft:cave_air", "minecraft:void_air"],
        )
}

/// A target that `client_attack_target` adds needs a clear line to its nearest point, unlike one under the
/// crosshair. A first hit must not be lost to that.
fn can_be_added(host: &dyn ClientHost, crystal: EntityRef, eye: [f64; 3]) -> bool {
    let (Some(player), Some(bounds)) = (host.local_player(), crystal.bounding_box(host)) else {
        return false;
    };
    let to = kept::nearest_point(eye, bounds);
    if to == eye {
        return true;
    }
    player.level(host).is_some_and(|level| {
        matches!(
            level.clip(
                host,
                eye,
                to,
                ClipBlock::Outline,
                ClipFluid::None,
                CollisionContext::Entity(player.entity()),
            ),
            Ok(ClipOutcome::Miss)
        )
    })
}

/// `key_mapping_pre`.
pub fn key_pressed(mapping: &str) {
    match mapping {
        ATTACK_KEY => {
            let mut clicks = lock(&CLICKS);
            clicks.attacks_pressed = clicks.attacks_pressed.saturating_add(1);
        }
        USE_KEY => lock(&CLICKS).use_pressed = true,
        _ => {}
    }
}

/// `interaction_key_mapping_triggered`: a click is about to act on the tick's target.
pub fn clicked(host: &mut dyn ClientHost, event: &mut InteractionKeyMappingTriggeredEvent) -> Flow {
    let base = {
        let mut clicks = lock(&CLICKS);
        clicks.drop_use = false;
        clicks.base
    };
    let retry = match event.key {
        // The block behind is a target for end crystals only: the original neither digs nor picks it.
        InteractionKey::Attack if event.attempt == InteractionAttempt::Held && base.is_some() => None,
        InteractionKey::PickBlock if base.is_some() => None,
        InteractionKey::Attack if event.attempt != InteractionAttempt::Held && attacked_too_early(host) => {
            Some(ATTACK_KEY)
        }
        InteractionKey::Use => {
            show_all(host);
            if !session::active(host) {
                return Flow::Continue;
            }
            if !(event.hand == Hand::Main && holds_crystal(host) && used_too_early(host, base)) {
                if hand_holds_crystal(host, event.hand)
                    && matches!(host.crosshair_target(), Some(CrosshairTarget::Block { .. }))
                {
                    hide_all(host);
                }
                return Flow::Continue;
            }
            Some(USE_KEY)
        }
        _ => return Flow::Continue,
    };

    if let Some(key) = retry {
        if event.attempt == InteractionAttempt::Held {
            host.set_right_click_delay(0);
        } else if let Ok(mapping) = host.vanilla_key_mapping(key)
            && mapping.click(host).is_ok()
        {
            key_pressed(key);
        }
    }
    event.swing_hand = false;
    Flow::Cancel
}

/// Whether an attack of this tick already hit the target, and nobody knows what is behind it. The next tick's pick
/// will. Otherwise `attacking` sends the attack on, or hits the hidden crystal again when no other is behind it.
fn attacked_too_early(host: &dyn ClientHost) -> bool {
    if !session::active(host) {
        return false;
    }
    let Some(CrosshairTarget::Entity { entity, .. }) = host.crosshair_target() else {
        return false;
    };
    if !lock(&KEPT).is_hidden_since_this_tick(entity) {
        return false;
    }

    let (line_open, eye) = {
        let clicks = lock(&CLICKS);
        (clicks.line_open, clicks.eye)
    };
    match next_in_line() {
        Some(next) => !can_be_added(host, next, eye),
        None => line_open,
    }
}

/// Whether the tick's pick could not know about this use or about the hit before it. The next tick's will.
fn used_too_early(host: &dyn ClientHost, base: Option<EntityRef>) -> bool {
    let use_expected = lock(&CLICKS).use_expected;
    if base.is_some() {
        // An attack this pick counted on never went out.
        return next_in_line().is_some();
    }
    let Some(CrosshairTarget::Entity { entity, .. }) = host.crosshair_target() else {
        return false;
    };
    let kept = lock(&KEPT);
    kept.is_hidden_since_this_tick(entity) || !use_expected && kept.is_hidden(entity)
}

/// `client_attack_target`: MultiPlayerGameMode.attack is about to be called for the first of the targets.
pub fn attacking(host: &dyn ClientHost, event: &mut ClientAttackTargetEvent<'_>) {
    lock(&CLICKS).struck = None;
    if !session::active(host) {
        return;
    }

    // With no crystal left behind it, a hidden crystal is hit again.
    let base = lock(&CLICKS).base;
    match event.targets.first_mut() {
        Some(target) => {
            let just_hit = lock(&KEPT).is_hidden_since_this_tick(*target);
            if just_hit && let Some(next) = next_in_line() {
                *target = next;
            }
        }
        None => event.targets.extend(base.map(|base| next_in_line().unwrap_or(base))),
    }

    let struck = event
        .targets
        .first()
        .copied()
        .filter(|&target| is_crystal(host, target) && !lock(&KEPT).is_hidden(target))
        .filter(|_| hit_breaks_crystal(host))
        .and_then(|target| Some((target, target.position(host)?)));
    lock(&CLICKS).struck = struck;
}

/// `client_packet_send`.
pub fn packet_sent(packet: &ClientPacket<'_>) -> Flow {
    match packet.id.as_str() {
        "minecraft:attack" => {
            let struck = lock(&CLICKS).struck.take();
            if let Some((crystal, home)) = struck {
                lock(&KEPT).keep(crystal, home);
            }
        }
        "minecraft:use_item_on" if std::mem::take(&mut lock(&CLICKS).drop_use) => return Flow::Cancel,
        // Some player actions are never acknowledged. Counting them can only show a crystal later.
        "minecraft:use_item_on" | "minecraft:use_item" | "minecraft:player_action" => {
            lock(&KEPT).block_action_sent();
        }
        _ => {}
    }
    Flow::Continue
}

/// `right_click_block`: a hand that does not hold an end crystal still meets the hidden crystal, which does nothing
/// when used, so the hand goes on to its item without touching the block behind.
pub fn block_clicked(host: HostSide<'_>, event: &mut RightClickBlockEvent<'_>) -> Flow {
    let HostSide::Client(host) = host else {
        return Flow::Continue;
    };
    let holds_crystal = event
        .click
        .stack
        .is_some_and(|stack| stack.item().id(host) == Some(END_CRYSTAL));
    let mut clicks = lock(&CLICKS);
    if clicks.base.is_none() || holds_crystal {
        return Flow::Continue;
    }
    clicks.drop_use = true;
    *event.cancellation_result = InteractionResult::Pass;
    Flow::Cancel
}

/// `client_packet`: the server answered a block action.
pub fn acknowledged(host: &mut dyn ClientHost) {
    let rejected = lock(&KEPT).acknowledged();
    release(host, rejected);
}

/// `client_tick_post`.
pub fn tick_ended(host: &mut dyn ClientHost) {
    show_all(host);
    lock(&CLICKS).end_tick();
}

/// `render_frame_post`.
pub fn frame_drawn(host: &mut dyn ClientHost) {
    show_all(host);
}

/// Puts everything back and forgets it.
pub fn clear(host: &mut dyn ClientHost) {
    show_all(host);
    lock(&KEPT).clear();
    lock(&CLICKS).end_tick();
}

fn hide_all(host: &mut dyn ClientHost) {
    let places = lock(&KEPT).places();
    for mut place in places {
        if send_away(host, &mut place) {
            lock(&KEPT).update(place);
        } else {
            lock(&KEPT).forget(place.crystal);
        }
    }
}

fn show_all(host: &mut dyn ClientHost) {
    let ahead = std::mem::take(&mut lock(&CLICKS).ahead);
    release(host, ahead);
    let places = lock(&KEPT).places();
    for mut place in places {
        if place.moved {
            bring_back(host, &mut place);
            lock(&KEPT).update(place);
        }
    }
}

fn release(host: &mut dyn ClientHost, places: Vec<Place>) {
    for mut place in places {
        bring_back(host, &mut place);
    }
}

fn away_from([x, y, z]: [f64; 3]) -> [f64; 3] {
    [x, y + AWAY, z]
}

/// False when the crystal is gone.
fn send_away(host: &mut dyn ClientHost, place: &mut Place) -> bool {
    if place.moved {
        return true;
    }
    if !is_crystal(host, place.crystal) {
        return false;
    }
    // The server may have moved it since.
    let Some(home) = place.crystal.position(host) else {
        return false;
    };
    place.home = home;
    place.moved = place.crystal.set_pos(host, away_from(home)).is_ok();
    place.moved
}

fn bring_back(host: &mut dyn ClientHost, place: &mut Place) {
    if !std::mem::take(&mut place.moved) {
        return;
    }
    // Anywhere else means that the server moved it, or that the id is another entity's now.
    if place.crystal.position(host) == Some(away_from(place.home)) {
        let _ = place.crystal.set_pos(host, place.home);
    }
}

fn is_crystal(host: &dyn Host, entity: EntityRef) -> bool {
    entity
        .kind(host)
        .and_then(|kind| kind.id(host))
        .is_some_and(|id| id.as_str() == END_CRYSTAL)
}

fn is_spectator(host: &dyn ClientHost) -> bool {
    host.local_player()
        .is_some_and(|player| player.entity().spectator(host) == Some(true))
}

fn holds_crystal(host: &dyn ClientHost) -> bool {
    hand_holds_crystal(host, Hand::Main) || hand_holds_crystal(host, Hand::Off)
}

fn hand_holds_crystal(host: &dyn ClientHost, hand: Hand) -> bool {
    host.local_player()
        .and_then(|player| host.living(player.entity()))
        .and_then(|player| player.with_hand_item(host, hand, |stack| stack.item().id(host) == Some(END_CRYSTAL)))
        .unwrap_or(false)
}
