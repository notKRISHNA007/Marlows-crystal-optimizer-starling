# Marlow's Crystal Optimizer for Starling

![Marlow's Crystal Optimizer: hit it, it's gone, place the next](page/poster.png)

Ported to Starling by notKRISHNA007. The original [Marlow's Crystal Optimizer](https://modrinth.com/mod/marlow-crystal-optimizer) (MIT) is by Bram and Marlow. Not affiliated with the original.

## What it does

An end crystal you hit normally stays in your way until the server answers. With this mod it disappears from your screen the moment you hit it, so you can aim and place past it right away.

- You can hit a crystal and place the next one in the same tick.
- Quick hits go to the next crystal behind, also several in one tick.
- A crystal is hidden only if your hit would really break it.
- If the server rejects the hit, the crystal shows again after at most 30 ticks (1.5 seconds).

It is client-side: the server doesn't need the mod. Like the original, it tells the server that you use it, and a server can turn it off for its players. Check the rules of the server you play on.

**Setting**, in Options > Mods: *Keep Render* keeps a broken crystal visible until the server removes it. You can still place past it.

## Install

1. On the [release page](https://github.com/notKRISHNA007/Marlows-crystal-optimizer-starling/releases/latest), copy the link of `marlowcrystal.smod`.
2. In the Starling launcher, open **Mods**, paste the link in the search box and tap **Import .smod**.
3. Start the game, open **Mods** and tap **Compile**. It takes about 2 minutes. Then tap **Restart now**.

The port has also been sent to the Starling library. The Starling team has not reviewed it yet.

## Differences from the original

This is a port of version 2.0.0. These parts differ:

- **Rejected hits:** the crystal can come back a little later than in the original, but within the same 30 ticks.
- **World border:** crystals outside the border are hidden too, for up to 30 ticks.
- **Crystals in a line:** right after you turn to a line of three or more crystals, one of several hits in the same tick can land a tick later.
- **Attack damage:** damage added by data pack enchantments or by other mods is not counted.
- **Version message:** it has a loader number the original doesn't know, no commit, and this port's own date.
- **Settings:** they are on the game's own mod page. An old `marlowcrystal.json` is not read.
- **Switching the mod off in the game:** hidden crystals show again at once, and the mod doesn't answer servers while it is off.
- **Update check:** left out.

## How it works

No hook can leave a single entity out of the game's lookups. So a hidden crystal is moved 4096 blocks down, on your client only, while a frame is drawn, while the game picks what you look at and while you place a crystal. It is put back right after. The server is never told.

- `src/crystals.rs`: which crystals are hidden, and what happens on a click.
- `src/kept.rs`: the list of hidden crystals and the geometry of a look, without game calls.
- `src/attack_damage.rs`: whether a hit breaks a crystal.
- `src/session.rs`, `src/protocol.rs`, `src/notice.rs`: the messages to and from the server.
- `src/settings.rs`: the Keep Render setting.

## Check the code

The project is pinned to the Sunrise build Dec 2 (`814d486`). With the mod tool of that build:

```sh
cargo sunrise-mod check
cargo test
```

The first command also fetches the SDK, which the tests need.

## Contact

Found a bug in this port, or have a question? Message `kagenou_cid0` on Discord. Please don't report problems with this port to the original authors.

## License

MIT, as the original. See [LICENSE](LICENSE).
