# Improwizator

**English** | [Polski](README.pl.md)

**Improwizator** is a desktop instrument for assisted improvisation on Linux. It generates chord
progressions in a chosen key, scale and style, and plays them as three parts (PAD, BASS and ARP)
over MIDI to your synthesizers. You play along, change the key, scale or style live, and every
part follows the current chord, so everything stays in key.

![Improwizator: dark theme, playing a Modal progression in C Dorian](docs/img/panel.png)

![Improwizator: light theme](docs/img/panel-light.png)

> The interface is available in English and Polish (toggle `EN | PL` in the panel header).
> Full documentation in English: [docs/en](docs/en); Polish originals in [docs](docs).

## Features

- **Progression generator** with three styles: Classic, Pop (tonic, subdominant and dominant flow
  with cadences) and Modal (mode-characteristic chords and vamps). Complexity, tension, phrase length
  and phrase ending are adjustable. It is deterministic: the same seed and settings always give the
  same progression, so you can come back to one you liked.
- **Complex harmony:** five optional decorations of the progression (secondary dominants with ii-V,
  borrowed chords with the Picardy third and the bVI-bVII-I run, tritone substitution, slash-chord
  inversions, pedal bass), controlled by a DENSITY knob from 0 to 10. The chord pads are labelled with
  the function, e.g. "V7/ii · A7", and chord names are spelled correctly for the key.
- **12 keys and 7 modes** (major, minor, Dorian, Phrygian, Lydian, Mixolydian, Locrian), 1 to 16
  chords per progression, 1, 2 or 4 bars per chord.
- **Key modulation:** a CHANGE JUMP/BRIDGE switch next to KEY. In BRIDGE mode a key or scale change
  plays a 2-bar bridge chosen for the distance between the keys and lands on the new tonic; the KEY
  LEDs hint at related keys.
- **Three parts, each on its own MIDI port and channel:**
  - **PAD**: chords with 1 to 8 voices, close/open/wide voicing, smooth voice leading, inversions,
    rhythm;
  - **BASS**: root of the key or of the chord, octave/fifth variants, rhythms from whole notes to
    sixteenth triplets, accents;
  - **ARP**: arpeggiator with up/down/random/chord patterns, 1 to 4 octaves, ratchets, gate, and an
    optional random direction drawn anew for every chord (RND DIR).
- **Change acceptance modes:** a structural change (key, scale, style and so on) enters on the next
  bar, at the end of the current sequence, or only after you confirm it. The progression never
  breaks mid-phrase unless you want it to.
- **Manual chords:** MANUAL holds the current chord until you jump, by clicking a progression pad or
  pressing NEXT; the jump happens at the start of the next bar.
- **MIDI learn:** drive the panel from a MIDI controller: right-click a control and move a knob or
  press a key. Works in the app and in the VST3 and CLAP plugins.
- **Note safety:** every NOTE ON has a NOTE OFF; STOP, PANIC, closing the window and starting the
  app all send All Notes Off.
- English and Polish interface, switchable live; dark and light themes.
- A real-time MIDI thread that is independent of the GUI.
- **Plugins** (VST3, CLAP and LV2): the same generator inside your DAW, synced to its transport.

## Installation

**Prebuilt:** download `improwizator-<version>-linux-x86_64.tar.gz` from the
[releases page](https://github.com/ttajmajer/improwizator/releases/latest) (app and plugins, glibc 2.35+: Ubuntu 22.04, Debian 12, Fedora 36 or
newer) and follow `INSTALL.txt` inside. To build from source instead:

Requirements:

- Linux with the ALSA sequencer (`/dev/snd/seq`) and a graphical session (X11 or Wayland).
- Rust stable (see `rust-toolchain.toml`), installed e.g. via <https://rustup.rs>.
- ALSA headers and `pkg-config`:
  - Debian/Ubuntu: `sudo apt install libasound2-dev pkg-config`
  - Arch/Manjaro: `sudo pacman -S alsa-lib pkgconf`
  - Fedora: `sudo dnf install alsa-lib-devel pkgconf`

Build and run:

```
git clone <repository-url> improwizator
cd improwizator
cargo run -p app --release
```

The binary ends up in `target/release/app`; you can copy it anywhere.

Options (environment variables):

```
IMPRO_LANG=en|pl         # UI language (default from the system locale: pl* -> Polish, otherwise English)
IMPRO_THEME=light|dark   # window theme (default: system theme)
IMPRO_STYLE=classic|pop|modal   # starting generator style (default: pop)
```

The language can also be switched at any time with the `EN | PL` toggle in the panel header.
`ABOUT` in the header shows the version, author and license.

## Getting started

### 1. Connect the synthesizers

Improwizator does not make sound itself. It creates three MIDI output ports, which exist while the app
is running:

| Part | ALSA port | Default channel |
|---|---|---|
| PAD | `improwizator-pad:pad` | 1 |
| BASS | `improwizator-bass:bass` | 2 |
| ARP | `improwizator-arp:arp` | 3 |

Connect them to hardware synths (USB-MIDI) or software synths.

**ALSA (lowest latency):**

```
aconnect -l                                       # list clients and ports
aconnect improwizator-pad:pad  <client>:<port>    # e.g. aconnect improwizator-pad:pad 24:0
aconnect improwizator-bass:bass <client>:<port>
aconnect improwizator-arp:arp  <client>:<port>
```

**PipeWire:** the ports are visible as `Midi-Bridge:improwizator-pad:pad` and so on. Connect them in
`qpwgraph`/Helvum or from the command line:

```
pw-link -o | grep improwizator
pw-link 'Midi-Bridge:improwizator-pad:pad' '<synth>:<midi-in>'
```

**From the app:** `MIDI PORTS` in the panel header opens the MIDI outputs window. For each of PAD, BASS
and ARP choose either its virtual port (the default, connected by hand as above) or an existing system
MIDI port (a USB-MIDI interface, a software synth input), which the app then connects to itself.
`Refresh` reads the port list again. The choice can be changed only while stopped and takes effect at
the next START; only the outputs that changed are reopened. If a chosen port is missing at START, that
output uses its virtual port and the display says so. The choice is not saved between runs.

![MIDI outputs window](docs/img/midi-ports.png)

**One-command demo:** `scripts/demo.sh` builds the app, starts three instances of the free Helm synth
(LV2 via `jalv`) and connects MIDI and audio. It needs PipeWire with wireplumber, `pipewire-jack`,
`jalv` and Helm.

### 2. Play

1. Choose a **KEY** and a **SCALE**.
2. Choose a style in the **GENERATOR** plate (CLASSIC / POP / MODAL) and the number of chords
   (**BARS**).
3. Press **START**. The display shows the current chord, the notes of each part and the bar number;
   the current chord pad lights up in **PROGRESSION**.
4. Don't like the progression? Turn **SEED** or press **RANDOM SEED**. Write down the seed shown on
   the display if you want to come back to a progression.
5. In the default mode (SEQ.+OK), changes blink and wait. Press **APPLY** and they enter at the start
   of the next sequence.
6. **STOP** stops playback; **PANIC** silences hanging notes and keeps playing.

![A pending key change: D blinks, APPLY lights up, the display shows "WAITING FOR APPLY"](docs/img/panel-pending.png)

### 3. Drive it from a controller

Right-click any control, then turn a knob or press a key on your MIDI controller: the control is
mapped (a dot lights on it). Knobs and choices take a CC, switches take a CC or a Note On, buttons
(APPLY, RANDOM SEED, START/STOP, PANIC, NEXT) take a Note On or a CC. In the app, `MIDI IN` in the
header opens the input port window; connect your controller to `improwizator-in` or pick it there.
Maps are saved between runs. In the VST3 and CLAP plugins the maps are part of the project.

## Interface

Mouse controls:

- **Knobs:** drag vertically or use the mouse wheel. **Double-click** resets the default.
- **Buttons:** click; the LED shows the selected option.
- The mouse wheel over the PROGRESSION STYLE and PHRASE ENDING rows scrolls the selection.
- **Right-click:** MIDI learn menu for the control.
- The window scales while keeping its proportions; the minimum size is 1020x440.

### Main screen: HARMONY

![Main screen](docs/img/screen-harmonia.png)

| Label | Meaning |
|---|---|
| TEMPO | 20 to 400 BPM (default 120); takes effect on the next bar |
| BARS | number of chords in the progression, 1 to 16 (default 8) |
| SEED / RANDOM SEED | generator seed / new random seed |
| PROGRESSION | chord pads with Roman-numeral degree (decorated chords show the function, e.g. "V7/ii · A7"); the current one is lit; in MANUAL a click queues a jump |
| SCALE | MAJOR, MINOR, DORIAN, PHRYGIAN, LYDIAN, MIXOLYD., LOCRIAN |
| BARS PER CHORD | 1, 2 or 4 |
| KEY | C to B; related keys are hinted by the LEDs |
| CHANGE | JUMP (the new key enters per the apply mode) or BRIDGE (a 2-bar bridge, then I of the new key) |
| APPLY CHANGES | when changes enter: BAR (next bar), SEQ. (end of sequence), SEQ.+OK (end of sequence after APPLY) |
| MANUAL, NEXT > | hold the chord until a jump (click a pad or NEXT; the jump happens at the start of the next bar) |
| START / STOP, APPLY, PANIC | start/stop, apply pending changes, all notes off |

The display shows the key, scale, style, tempo, the current chord and its degree, the notes of PAD,
BAS and ARP, the bar number, the position in the progression and the status (`PLAY`, `STOP`,
`PENDING`, `WAITING FOR APPLY`, and `BRIDGE ...` or `MANUAL -> n` while a bridge or a manual jump is waiting).

### BASS and ARP

![BASS and ARP plates](docs/img/plates-bass-arp.png)

| Label | Meaning |
|---|---|
| MUTE, VELOCITY, GATE | mute (immediate), velocity 1 to 127, note length 5% to 95% |
| PORT / CH | output port 1 to 3 and MIDI channel 1 to 16 |
| OCTAVE (bass) | octave 0 to 4 |
| KEY / CHORD (bass) | bass follows the root of the key or of the current chord |
| 1, 1+8, 1+5, 1+5+8 (bass) | root, plus octave, plus fifth |
| HOLD, BAR, 1/2 … 1/16T | rhythm: hold, whole bar, note values, triplets |
| ACCENT | stronger first note of every beat |
| OCTAVES, RATCHET (arp) | range of 1 to 4 octaves, repeats x1 to x4 per step |
| UP, DOWN, UP-DN, RANDOM, CHORD, 1-3-2-4 (arp) | arpeggio pattern |
| CONT. (arp) | continuous: the pattern runs across chord changes instead of restarting |
| RND DIR (arp) | the direction is drawn anew for every chord (UP, DOWN, UP-DN, 1-3-2-4) |

### PAD and GENERATOR

![PAD and GENERATOR plates](docs/img/plates-pad-generator.png)

| Label | Meaning |
|---|---|
| VOICES | number of voices, 1 to 8 |
| POSITION | lowest note of the chord window, C2 to C5 |
| TRIAD, 7TH, SUS2, SUS4, 6TH, 9TH | chord type (disabled when PAD FOLLOW is on) |
| CLOSE, OPEN, WIDE | voicing spread |
| SMOOTH | smooth voice leading (smallest movement between chords) |
| INV AUTO / INV 0–3 | automatic or fixed inversion |
| PAD FOLLOW | the generator chooses the chord types |
| PROGRESSION STYLE | CLASSIC, POP, MODAL |
| COMPLEXITY | 0 to 10: share of extended chords (sevenths, ninths, sus) |
| TENSION | 0 to 10: amount of tension and dominants |
| PHRASE | phrase length, 2 to 8 bars |
| PHRASE ENDING | LOOP, AUTHENTIC (V–I), PLAGAL (IV–I), HALF CADENCE (ends on V) |
| DENSITY | 0 to 10: how many chords the decorations may replace (0 = none) |
| HARMONY DECOR | SEC.DOM, BORROW, TRITONE, SLASH, PEDAL: switches for the five decorations |

MUTE, PORT/CH, VELOCITY, GATE, TEMPO and MANUAL act immediately. Everything else is a structural change that
follows the APPLY CHANGES mode, and all parts switch in the same bar.

Every control, the acceptance modes, the generator, key modulation and MIDI learn in detail: [docs/en/uzytkowanie.md](docs/en/uzytkowanie.md).

## Plugins (VST3, CLAP, LV2)

Besides the standalone app, Improwizator is available as a **MIDI plugin** for DAWs and plugin
hosts: **VST3** and **CLAP** (one build, two bundles: `Improwizator.vst3` and `Improwizator.clap`)
and **LV2** (`improwizator.lv2`, URI `urn:improwizator:plugin`). Prebuilt for Linux x86_64 (VST3,
CLAP, LV2), Windows x86_64 and macOS 11+ (VST3, CLAP; universal Apple Silicon/Intel).

The plugin generates the same progression and plays the same three parts, but it **outputs MIDI
only, no audio**. The VST3 and CLAP plugins open the app's front panel as their editor: every
edit is a host parameter change (recorded as automation), and automation moves the panel. START,
STOP, PANIC and MIDI PORTS are left out (the plugin follows the host transport and the host routes
its MIDI), and the TEMPO knob shows the host tempo. The LV2 plugin has no GUI of its own: use the
host's generic parameter panel. All 62 parameters are automatable in every format. The whole
state, including the seed, the editor language and size, is saved in the host project.

![The panel as the VST3 editor in Ardour](docs/img/plugin-editor.png)

### Install

**Prebuilt:** download the archive for your system from the [releases page](https://github.com/ttajmajer/improwizator/releases/latest)
(`linux-x86_64.tar.gz`, `windows-x86_64.zip` or `macos-universal.zip`) and follow `INSTALL.txt`
inside. The macOS plugins are not notarized: `INSTALL.txt` shows the one `xattr` command that
allows them.

On Linux you can also build from source (Rust stable, `python3`), no `sudo` needed:

```
scripts/plugin-install.sh
```

This installs `~/.lv2/improwizator.lv2`, `~/.vst3/Improwizator.vst3` and `~/.clap/Improwizator.clap`;
override the target directories with `LV2_DIR`, `VST3_DIR` and `CLAP_DIR`. To uninstall,
delete those directories or files. Then rescan plugins in your host.

### Routing

1. Create a **MIDI track** and load Improwizator on it (in hosts that only list instruments, pick
   it from the instruments).
2. Route the MIDI output of that track to your instrument tracks or synths, one per channel:
   Pad on channel 1, Bass on 2, Arp on 3 (the channels are parameters, `Pad Channel` and so on).
3. Press play in the host.

Some hosts refuse to load an instrument without an audio output. For VST3 there is a build with a
silent stereo output: `scripts/bundle-vst3.sh stereo-out`, then copy
`target/bundled/Improwizator.vst3` to `~/.vst3/` yourself (`scripts/plugin-install.sh` builds the
default variant).

### Transport

- The plugin plays **only while the host plays**. It starts on the next bar boundary of the host,
  and the progression position follows the host's bar number.
- Stop sends All Notes Off. A loop or a jump of the playhead restarts the progression on a bar.
- The tempo comes from the host; `Tempo (when host has none)` is used only when the host gives none.
- Bars are assumed to be 4/4; in other meters a bar is four quarter notes.
- Structural changes (key, scale, style, ...) enter according to `Apply Changes`: `From bar`,
  `From sequence` or `From sequence + Apply`. In the last mode, changes wait for the `Apply` trigger.
  `Randomize Seed` draws a new seed and a new progression. Mute, velocity, gate, channel and
  fallback tempo take effect at once.

### Parameters

| Group | Examples |
|---|---|
| Harmony (1xx) | `Key`, `Scale`, `Chords in Progression`, `Progression Style`, `Complexity`, `Tension`, `Apply Changes`, `Decoration Density`, `Manual Chords`, `Key Change` |
| Pad (2xx) | `Pad Mute`, `Pad Velocity`, `Pad Channel`, `Pad Rhythm`, `Pad Voices`, `Pad Chord Type` |
| Bass (3xx) | `Bass Gate`, `Bass Octave`, `Bass Rhythm`, `Bass Root`, `Bass Notes` |
| Arp (4xx) | `Arp Rate`, `Arp Pattern`, `Arp Octaves`, `Arp Ratchet`, `Arp Continuous`, `Arp Random Direction` |
| Triggers (9xx) | `Randomize Seed`, `Apply`, `Next Chord`, `Chord 1`-`8` |

The full list with ranges and defaults: [docs/en/uzytkowanie.md](docs/en/uzytkowanie.md#9-plugins-vst3-clap-lv2).

### Limitations

- The standalone app is Linux-only; the LV2 plugin has no panel of its own (the host's generic parameter panel), and no plugin outputs audio.
- Tested so far in Ardour 9.8 on Linux (VST3 and LV2). The Windows and macOS builds pass the
  Steinberg VST3 validator but have not been tried in a DAW yet. Other hosts (Reaper, Bitwig, Qtractor, Carla) are not verified;
  in a quick test Qtractor loaded the plugin but no MIDI was observed. A checklist for your own
  host is in the guide.
- The output port of each part is not selectable: there is one MIDI output, parts are told apart by channel.
- The plugin licensing is the same as the app's (see [License](#license)).

*VST is a registered trademark of Steinberg Media Technologies GmbH.*

## Troubleshooting

- **No ports in `aconnect -l`:** is the app running, and does the header show `MIDI OUT` (not
  `NO MIDI`)? Is the ALSA sequencer loaded (`ls /dev/snd/seq`)?
- **Ports in `aconnect -l` but not in `pw-link -o`:** the ALSA to PipeWire bridge needs wireplumber:
  `systemctl --user status wireplumber`.
- **No sound:** check the connection (`aconnect -l`, `pw-link -l`), the synth's audio output and
  channel, and the MUTE and VELOCITY settings.
- **Timing feels loose through PipeWire:** latency grows with the quantum. Use a direct ALSA
  connection or a smaller quantum: `pw-metadata -n settings 0 clock.force-quantum 256`.
- **Hanging notes after a crash or `kill -9`:** press PANIC or start the app again (it sends All
  Notes Off on start).
- **Tiling window managers:** the panel scales and keeps its proportions; make the window floating
  for the best size.

## Known limitations

- MIDI clock output is implemented in the engine but not yet available in the GUI (the empty strip at
  the bottom is reserved for it).
- The generator has the Classic, Pop and Modal styles; chords outside the scale come only from the
  optional harmony decorations (SLASH and PEDAL are audible only with the bass on CHORD); Jazz/Blues
  styles are planned.
- In the VST3 and CLAP plugins, changes made from MIDI learn are not reported to the host (its generic
  sliders show the old value) and do not mark the project as modified: save it yourself after learning.
- No real-time scheduling priority yet: under heavy CPU load timing can drift by a few milliseconds.


## For developers

A Cargo workspace with three crates:

- `crates/core` (`impro-core`): pure music theory with no time or I/O. Scales, chords, the progression
  generator, note rendering for Pad, Bass and Arp. It is deterministic and unit-tested.
- `crates/midi`: a tick-grid engine and a real-time thread that is the sole owner of the MIDI ports
  (ALSA-seq via `midir`), driven by commands over a channel.
- `crates/app`: the `eframe`/`egui` panel, plan building from settings, change-acceptance modes,
  UI translations (`crates/app/src/i18n.rs`).
- `crates/plugin`, `crates/vst3`, `crates/lv2`: the plugin core (parameters, transport sync, state) and the VST3/CLAP and LV2 shells; see the [plugin chapter](docs/en/uzytkowanie.md#9-plugins-vst3-clap-lv2).

```
cargo test --workspace
cargo clippy --workspace --all-targets
cargo fmt --all --check
```

How to contribute: [CONTRIBUTING.md](CONTRIBUTING.md).

## License

Improwizator is **dual licensed**:

- **GNU GPL v3.0** ([LICENSE](LICENSE), `GPL-3.0-only`): free to use, modify and share, as long as
  derivative works stay under the GPL with full source code. A hardware device or embedded product
  built on this code must publish its complete firmware source and let users install modified
  firmware (GPLv3 section 6), so closed or locked-down hardware is not allowed under the GPL.
- **Commercial license**: for closed products, including hardware instruments with proprietary
  firmware. See [COMMERCIAL.md](COMMERCIAL.md).

Contributions are accepted under the [Contributor License Agreement](CLA.md), which keeps dual
licensing possible.

The GPL covers this code, not the idea: it does not stop anyone from building a similar instrument
with code written from scratch.

