//! Whether a hit breaks an end crystal, a port of AttackDamage.java.

use std::ops::ControlFlow;

use mod_api::{ClientHost, Hand, Tag};

// The server ends an effect up to a round trip before the client hears about it.
const STRENGTH_ENDING_TICKS: i32 = 30;

const ATTACK_DAMAGE: &str = "minecraft:attack_damage";
const MODIFIERS: &str = "minecraft:attribute_modifiers";
const MODIFIERS_REMOVED: &str = "!minecraft:attribute_modifiers";

#[derive(Clone, Copy, Debug)]
struct Effect {
    /// Ticks left, -1 when infinite.
    duration: i32,
    amplifier: i32,
}

/// Whether a melee hit by the local player, with what is in its main hand now, would destroy
/// an end crystal: attack damage base value, plus the held item's main hand attack damage
/// modifiers, plus Strength (unless it is about to end), minus Weakness, is above zero.
///
/// False when there is no local player or one of these cannot be read, so that a crystal is
/// never hidden on a guess. Modifiers added by enchantments or by another mod's item hook are
/// not readable and are not counted.
pub fn hit_breaks_crystal(host: &dyn ClientHost) -> bool {
    read_and_decide(host).unwrap_or(false)
}

fn read_and_decide(host: &dyn ClientHost) -> Option<bool> {
    let player = host.living(host.local_player()?.entity())?;
    let base = player.attribute_base(host, ATTACK_DAMAGE)?;

    let mut strength = None;
    let mut weakness = None;
    let _ = player
        .visit_effects(host, &mut |active| {
            let effect = Effect {
                duration: active.duration,
                amplifier: active.amplifier,
            };
            match active.id.id(host) {
                Some("minecraft:strength") => strength = Some(effect),
                Some("minecraft:weakness") => weakness = Some(effect),
                _ => {}
            }
            ControlFlow::Continue(())
        })
        .ok()?;

    // No item is lent for an empty hand.
    let weapon = player
        .with_hand_item(host, Hand::Main, |held| {
            let stack = held.project()?;
            let patch = stack.components().map(|c| c.as_nbt());
            let entry = |name: &str| patch.and_then(|p| p.get(&name.into()));
            let default = host.item_default_component(stack.item(), MODIFIERS);
            Some(weapon_damage(effective_modifiers(
                entry(MODIFIERS_REMOVED).is_some(),
                entry(MODIFIERS),
                default.as_ref(),
            )))
        })
        .unwrap_or(Some(0.0))?;

    Some(breaks_crystal(base, weapon, strength, weakness))
}

/// The list in force on a stack: none if the stack removed it, else its own, else its item's.
fn effective_modifiers<'a>(
    removed: bool,
    own: Option<&'a Tag>,
    default: Option<&'a Tag>,
) -> Option<&'a Tag> {
    if removed { None } else { own.or(default) }
}

/// The sum of the amounts of the attack damage modifiers that apply in the main hand,
/// whatever their operation.
fn weapon_damage(modifiers: Option<&Tag>) -> f64 {
    let Some(Tag::List(entries)) = modifiers else {
        return 0.0;
    };
    entries
        .iter()
        .filter(|entry| {
            matches!(
                text(entry.get("type")).as_deref(),
                Some(ATTACK_DAMAGE | "attack_damage")
            ) && matches!(
                text(entry.get("slot")).as_deref(),
                None | Some("any" | "hand" | "mainhand")
            )
        })
        .filter_map(|entry| number(entry.get("amount")))
        .sum()
}

fn text(tag: Option<&Tag>) -> Option<String> {
    match tag {
        Some(Tag::String(s)) => Some(s.to_string_lossy()),
        _ => None,
    }
}

fn number(tag: Option<&Tag>) -> Option<f64> {
    match *tag? {
        Tag::Byte(v) => Some(v.into()),
        Tag::Short(v) => Some(v.into()),
        Tag::Int(v) => Some(v.into()),
        Tag::Long(v) => Some(v as f64),
        Tag::Float(bits) => Some(f32::from_bits(bits).into()),
        Tag::Double(bits) => Some(f64::from_bits(bits)),
        _ => None,
    }
}

fn breaks_crystal(
    base: f64,
    weapon: f64,
    strength: Option<Effect>,
    weakness: Option<Effect>,
) -> bool {
    let mut damage = base + weapon;

    if let Some(strength) = strength
        && (strength.duration < 0 || strength.duration > STRENGTH_ENDING_TICKS)
    {
        damage += 3.0 * f64::from(strength.amplifier + 1);
    }

    if let Some(weakness) = weakness {
        damage -= 4.0 * f64::from(weakness.amplifier + 1);
    }

    damage > 0.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn effect(duration: i32, amplifier: i32) -> Option<Effect> {
        Some(Effect {
            duration,
            amplifier,
        })
    }

    fn modifier(attribute: &str, amount: f64, slot: Option<&str>) -> Tag {
        let mut fields = vec![
            ("type", Tag::String(attribute.into())),
            ("amount", Tag::Double(amount.to_bits())),
        ];
        if let Some(slot) = slot {
            fields.push(("slot", Tag::String(slot.into())));
        }
        Tag::compound(fields)
    }

    #[test]
    fn the_base_value_alone_must_be_above_zero() {
        assert!(breaks_crystal(1.0, 0.0, None, None));
        assert!(!breaks_crystal(0.0, 0.0, None, None));
    }

    #[test]
    fn the_weapon_adds_or_takes_away() {
        assert!(breaks_crystal(0.0, 3.0, None, None));
        assert!(!breaks_crystal(1.0, -1.0, None, None));
    }

    #[test]
    fn weakness_stops_a_hand_and_a_weak_tool() {
        assert!(!breaks_crystal(1.0, 0.0, None, effect(200, 0)));
        assert!(!breaks_crystal(1.0, 3.0, None, effect(200, 0)));
        assert!(breaks_crystal(1.0, 7.0, None, effect(200, 0)));
        assert!(!breaks_crystal(1.0, 7.0, None, effect(200, 1)));
        // Weakness counts to its last tick.
        assert!(!breaks_crystal(1.0, 0.0, None, effect(1, 0)));
    }

    #[test]
    fn strength_counts_only_while_it_will_last() {
        let weakness = effect(200, 0);
        assert!(breaks_crystal(1.0, 1.0, effect(31, 0), weakness));
        assert!(breaks_crystal(1.0, 1.0, effect(-1, 0), weakness));
        assert!(!breaks_crystal(1.0, 1.0, effect(30, 0), weakness));
        assert!(breaks_crystal(1.0, 0.0, effect(100, 1), weakness));
    }

    #[test]
    fn only_attack_damage_in_the_main_hand_counts() {
        let list = Tag::List(vec![
            modifier(ATTACK_DAMAGE, 7.0, Some("mainhand")),
            modifier("attack_damage", 1.0, Some("hand")),
            modifier(ATTACK_DAMAGE, 0.5, Some("any")),
            modifier(ATTACK_DAMAGE, 0.25, None),
            modifier(ATTACK_DAMAGE, 100.0, Some("offhand")),
            modifier(ATTACK_DAMAGE, 100.0, Some("armor")),
            modifier("minecraft:attack_speed", 100.0, Some("mainhand")),
        ]);
        assert_eq!(weapon_damage(Some(&list)), 8.75);
        assert_eq!(weapon_damage(None), 0.0);
    }

    #[test]
    fn whole_amounts_are_read_too() {
        let list = Tag::List(vec![Tag::compound([
            ("type", Tag::String(ATTACK_DAMAGE.into())),
            ("amount", Tag::Int(4)),
        ])]);
        assert_eq!(weapon_damage(Some(&list)), 4.0);
    }

    #[test]
    fn the_stacks_own_list_replaces_its_items() {
        let own = Tag::List(vec![modifier(ATTACK_DAMAGE, 2.0, None)]);
        let item = Tag::List(vec![modifier(ATTACK_DAMAGE, 7.0, None)]);
        let sum = |removed, own, item| weapon_damage(effective_modifiers(removed, own, item));
        assert_eq!(sum(false, None, Some(&item)), 7.0);
        assert_eq!(sum(false, Some(&own), Some(&item)), 2.0);
        assert_eq!(sum(true, None, Some(&item)), 0.0);
    }
}
