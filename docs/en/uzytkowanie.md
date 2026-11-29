# Improwizator: user guide

**English** | [Polski](../uzytkowanie.md)

This document describes the version on the `main` branch (as of 2026-10-18). Control names are as shown on screen.
Default values and ranges come from the code (`crates/app/src`, `crates/midi/src`, `crates/core/src`).
Anything that could not be checked is marked "unverified". Sound on speakers was not checked.

Note: the app now has an English UI (language switch, see section 5). Labels below are the English ones; the original Polish label is
given in parentheses on first mention where it helps.

## 1. Startup and MIDI ports

```
cargo run -p app --release
```

The app creates three virtual ALSA-seq clients, one port each. The ports exist only while the
app is running.

| Part | Client:port | Port in the window | Default channel |
|---|---|---|---|
| PAD | `improwizator-pad:pad` | 1 | 01 |
| BASS | `improwizator-bass:bass` | 2 | 02 |
| ARP | `improwizator-arp:arp` | 3 | 03 |
| clock | `improwizator-sync:sync` | (4) | n/a |

- The route of each part is changed on its plate: PORT 1-3 and CH 01-16 (`-` and `+` buttons).
  Two parts cannot have the same port + channel pair (a message appears on the display).
- A route change takes effect immediately; NOTE OFF and CC 123 are sent on the old route.
- Fourth port, the MIDI clock: the engine is ready (`Outputs::alsa_pad_bass_arp_sync()`, the `SetSync` command,
  disabled by default, real-time bytes only: Start, Clock, Stop), but **the GUI does not support it yet**.
  The app creates only three ports, and the MIDI CLOCK strip at the bottom of the window is reserved and empty.
  The `improwizator-sync:sync` port will not show up in `aconnect -l`.
- If the outputs cannot be created, the display shows the message `No MIDI output: ...`,
  and the header shows `NO MIDI` (instead of `MIDI OUT`); START and PANIC are then inactive.

## 2. Connecting to synthesizers

### ALSA (without PipeWire)

The direct path has the best timing: the jitter is about 0.1-0.3 ms with no load
(through the PipeWire bridge the receiver sees events on the graph cycle, i.e. up to the quantum length).

```
aconnect -l                                         # clients and ports
aconnect improwizator-pad:pad  <client>:<port>      # e.g. an ALSA-seq synth or USB-MIDI hardware
aconnect -d improwizator-pad:pad <client>:<port>    # disconnect
aseqdump -p improwizator-pad:pad                    # watch notes from the port
```

Limitation: `helm-synth` in standalone mode has only the Midi Through port (usually `14:0`), which fans out
every event to all receivers, so several instances will not separate the parts (`docs/en/test-rig.md`).
Separation is only achieved by the `jalv` host with `pipewire-jack` (below).

### PipeWire

ALSA-seq ports appear in PipeWire as `Midi-Bridge:improwizator-pad:pad` etc. Target port names depend on the host
(for `jalv` from the test rig: `helm-pad:lv2_events_in`).

```
pw-link -o | grep -i improwizator                   # our ports (outputs)
pw-link -i | grep -i -E 'midi|events'               # MIDI input ports
pw-link 'Midi-Bridge:improwizator-pad:pad' 'helm-pad:lv2_events_in'
pw-link -d 'Midi-Bridge:improwizator-pad:pad' 'helm-pad:lv2_events_in'
```

Connections can also be made graphically in `qpwgraph` (unverified in this project).

### Demo and test rig

```
scripts/demo.sh            # app + 3 Helm instances, MIDI and audio connected
scripts/demo.sh 2          # number of Helm instances (default 3)
```

`demo.sh` requires `pipewire` and `wireplumber` to be active (it checks), builds the release version, waits for the three ports,
starts the Helms and connects them: `helm-pad` <- pad, `helm-bass` <- bass, `helm-arp` <- arp. Closing the app window
or pressing Ctrl+C cleans everything up. Then click START in the Improwizator window.

The test rig separately (`scripts/test-rig.sh`, description and limitations in `docs/en/test-rig.md`):

```
RIG_BACKEND=jalv scripts/test-rig.sh up        # starts the Helm instances (jalv)
scripts/test-rig.sh connect                    # after the app starts: the source port exists only while it runs
scripts/test-rig.sh status
scripts/test-rig.sh down
```

Requirements: PipeWire + wireplumber, `pipewire-jack`, `jalv` (preferably `jalv.gtk3`) with the Helm plugin
(`http://tytel.org/helm`), and for the standalone backend `helm-synth`. Variables:

| Variable | Default |
|---|---|
| `RIG_BACKEND` | `auto` (`jalv` if pipewire-jack is present, otherwise `standalone`) |
| `RIG_PORTS` | `improwizator-pad:pad improwizator-bass:bass improwizator-arp:arp` |
| `RIG_NAMES` | `helm-pad helm-bass helm-arp` |
| `RIG_N` | number of ports |
| `RIG_JALV` | `auto` (`jalv.gtk3` if present and X is running, otherwise `jalv`) |
| `RIG_URI` | `http://tytel.org/helm` |
| `RIG_DISPLAY` | `$DISPLAY` or `:0` |
| `RIG_THROUGH`, `RIG_HELM` | `14:0`, `helm-synth` (standalone only) |

Limitation of the standalone backend: all instances hear everything (Midi Through, Helm receives omni), so it
does not separate the parts. A single instance: `RIG_N=1 scripts/test-rig.sh up`.

## 3. Interface

![Panel](../img/panel.png)

Layout: the HARMONY main screen in the middle, BASS above ARP on the left, PAD above the GENERATOR plate on the right.
The window is about 1530x616 units and scales while keeping proportions; minimum 1020x416.

### Mouse control

- **Knob:** drag vertically (up increases) or use the wheel over the knob; **double-click
  restores the default value** (given below). A tooltip appears on hover.
- **Key:** click. LEDs: the selected option lights up, on/off buttons light up when active.
- **PROGRESSION STYLE and PHRASE ENDING:** additionally the wheel over the key row scrolls the selection (wrapping around).
- The PROGRESSION pads only display chords (the current one is highlighted); they do not react to clicks.
- Pending changes blink (2 Hz), see section 4.

### HARMONY main screen

- **Display:** key, scale, Pad chord type (or `FOLLOW`) and generator style, tempo, name and degree of the
  current chord, bar number (from START), position `n/N` in the progression, the `PAD`, `BAS`, `ARP` lines (notes being played and
  rhythm; when stopped, the part settings or `MUTE`) and a status line: `STOP | ...`, `PLAY | ...`,
  `PENDING`, `WAITING FOR APPLY`, and on error `! message`.
- **TEMPO:** 20-400 BPM, default 120. Takes effect from the next bar and is not subject to the apply modes.
- **BARS (TAKTY):** 1-16, default 8. Number of chords in the progression (one pad per chord). Changing it is a structural change.
- **SEED (ZIARNO):** endless knob, a 64-bit seed shown as 16 hexadecimal digits, default
  `0000000000000001`.
- **RANDOM SEED (LOSUJ ZIARNO):** sets the seed from the system clock.
- **PROGRESSION (pads):** chords with degree number and name. Up to 8 chords in one row, more in two.
- **SCALE (SKALA):** MAJOR (default), MINOR, DORIAN, PHRYGIAN, LYDIAN, MIXOLYD., LOCRIAN.
- **KEY (TONACJA):** C (default), C#, D, D#, E, F, F#, G, G#, A, A#, B.
- **BARS PER CHORD (TAKTÓW NA AKORD):** 1 (default), 2, 4. The sequence lasts `BARS x BARS PER CHORD` bars.
- **APPLY CHANGES (AKCEPTACJA ZMIAN):** BAR, SEQ., SEQ.+OK (default SEQ.+OK), section 4.
- **START / STOP:** starts and stops (the button changes its label).
- **APPLY (ZASTOSUJ):** active only in SEQ.+OK mode when changes are waiting (it blinks then).
- **PANIC:** silences all sounding notes (section 6).

### BASS plate

- **MUTE:** silences the part immediately.
- **OCTAVE (OKTAWA):** 0-4, default 2 (displays `OCT. n`).
- **GATE:** 5%-95% in steps of 5%, default 60%. Note length within a step, takes effect immediately.
- **VELOCITY:** 1-127, default 100, takes effect immediately.
- **PORT / CH:** MIDI route, default 2 / 02.
- **KEY / CHORD:** the bass base is the root of the key or the root of the current chord (default KEY).
- **ACCENT:** a stronger note at the start of every quarter note (enabled by default).
- **1, 1+8, 1+5, 1+5+8:** bass notes: root, octave up, fifth (default 1).
- **Rhythm:** HOLD (holds the note), BAR, 1/2, 1/4, 1/8 (default), 1/16, 1/8T, 1/16T (triplets).

### ARP plate

- **MUTE, VELOCITY (1-127, default 90), GATE (5%-95%, default 50%), PORT / CH (default 3 / 03).**
- **OCTAVES (OKTAWY):** range 1-4, default 2.
- **RATCHET:** note repeats within a step, x1-x4, default x1; only when the step divides evenly.
- **Patterns:** UP (default), DOWN, UP-DN, RANDOM, CHORD (order as in the chord; Polish label AKORD), 1-3-2-4 (fixed pattern).
- **Step length:** 1/8, 1/16 (default), 1/8T, 1/16T. The Arp has no HOLD mode.
- **ACCENT:** as in the bass (enabled by default).
- **CONTINUOUS (CIĄGŁY):** lit: the cycle runs across chord changes; off (default): the cycle restarts with every chord.
- The Arp plays the progression's chords; the lower bound of the window is a fixed C4 (60), with no control.

### PAD plate

- **MUTE, VELOCITY (1-127, default 85), PORT / CH (default 1 / 01).** The Pad has a fixed 90% gate (no GATE knob).
- **VOICES (GŁOSY):** 1-8, default 4.
- **POSITION (POZYCJA):** lowest note of the chord window, C2-C5 (MIDI 36-72), default G3 (55).
- **Chord type:** TRIAD, 7TH, SUS2, SUS4, 6TH, 9TH. Dimmed while FOLLOW is on (the generator then picks the types),
  except for the Classic style, which takes the type from these keys. Without FOLLOW the default type is 7TH.
- **Spread:** CLOSE (default), OPEN, WIDE.
- **SMOOTH (GŁADKO):** voice leading (smallest voice movement between chords), enabled by default.
- **INV AUTO:** successive clicks cycle through `INV AUTO` (from the position), `INV 0`, `INV 1`, `INV 2`, `INV 3`.
- **Rhythm:** HOLD (holds the chord), BAR (default), 1/2, 1/4, 1/8.

### GENERATOR plate

- **PAD FOLLOW:** lit (default): the generator picks the Pad chord types; off: all chords use the type from the PAD plate.
- **PROGRESSION STYLE (STYL PROGRESJI):** CLASSIC (KLASYK), POP (default), MODAL (MODALNY).
- **COMPLEXITY (ZŁOŻONOŚĆ):** 0-10, default 3.
- **TENSION (NAPIĘCIE):** 0-10, default 5.
- **PHRASE (FRAZA):** 2-8 bars, default 4.
- **PHRASE ENDING (KONIEC FRAZY):** LOOP (default), AUTHENTIC (V-I), PLAGAL (IV-I), HALF CADENCE (on V).

Mute, route and velocity take effect immediately, and so does GATE (Bass, Arp). Everything else is a structural change.

## 4. Change apply modes

A "sequence" is one pass through the progression from the first chord. The APPLY CHANGES switch decides when a
structural change (see below) enters the playback.

| Mode | Display | Behavior |
|---|---|---|
| BAR | `FROM BAR` | the change is sent immediately and takes effect from the start of the next bar; the current chord plays out |
| SEQ. | `FROM SEQUENCE` | the change is sent immediately, the new progression starts when the current one finishes its loop |
| SEQ.+OK (default) | `FROM SEQUENCE+OK` | changes wait; APPLY blinks; after clicking it works like SEQ. |

Example: an 8-chord progression, 1 bar per chord, you are on bar 4 and change the key.

- **BAR:** bars 1-4 play the old progression; from bar 5 chord 5 of the new progression plays (new key), then 6, 7, 8 and the loop
  from chord 1. The bar axis does not shift. With BARS PER CHORD > 1 the entry also happens at the start of the next bar,
  so it can be in the middle of a chord (per the description in `engine.rs`; not checked by ear).
- **SEQ.:** bars 5-8 still play the old chords 5-8; from bar 9 the new progression starts from chord 1.
- **SEQ.+OK:** nothing is sent until APPLY is clicked (the LEDs of the changed controls blink, the status is
  `WAITING FOR APPLY`). Clicking in bar 6 starts the new progression in bar 9; clicking after bar 9 has started
  waits for the next sequence boundary (bar 17).

Details:

- The engine's queue has a single slot: the last change wins. START and STOP clear it.
- Switching the mode while changes are unsent sends them according to the new mode (BAR and SEQ. immediately, SEQ.+OK waits).
- While stopped nothing is sent; START plays the current settings.
- After a new progression length (e.g. 3 instead of 4) the phase is counted from the start of the new sequence.
- **Immediate:** MUTE, PORT and CH, VELOCITY, GATE (Bass, Arp) and TEMPO (from the next bar).
- **Structural (wait according to the mode):** KEY, SCALE, BARS, SEED, BARS PER CHORD, all GENERATOR settings
  (including PAD FOLLOW), on the PAD, BASS and ARP plates everything except what is listed above (chord type, VOICES, POSITION, spread,
  SMOOTH, inversion, rhythm, OCTAVE, bass notes, KEY/CHORD, ACCENT, OCTAVES, RATCHET, pattern, step, CONTINUOUS).
  All parts change in the same bar.
- **Blinking:** a pending choice blinks, and the option currently playing stays lit. A knob that is pending toggles the display
  between the new and the playing value. The display shows `PENDING` (the change is in the engine) or `WAITING FOR APPLY`.

## 5. Progression generator

The generator is pure and deterministic: **the same seed and the same settings (key, scale, BARS, style, sliders,
PHRASE ENDING) give the same progression.** Note the seed from the display to return to a progression.

How it works (`crates/core/src/gen`): it splits the progression into phrases of PHRASE length (shape A A' B A''), sets the cadences
according to PHRASE ENDING, lays out chords by tonic/subdominant/dominant function with a rising tension curve, takes chords
from the dictionary of the given scale, and finally decorates them according to COMPLEXITY and repairs rule violations (e.g. two identical chords in a row).

- **CLASSIC:** the old generator; the same seeds give the same progressions as before. It ignores COMPLEXITY, TENSION, PHRASE
  and PHRASE ENDING; the chord type comes from the PAD plate keys.
- **POP:** T-S-D flow, the dominant resolves, phrases end on the dominant.
- **MODAL:** mode-characteristic chords, vamps, almost no dominants (good for DORIAN, PHRYGIAN, LYDIAN...).
- **COMPLEXITY:** the probability that a chord is extended (seventh, ninth, sixth, sus) is COMPLEXITY x 10 %.
  At 3 most chords are plain triads (about 30% extended), at 8 about 80% are sevenths, ninths, sixths and sus.
  With PAD FOLLOW off the type is dictated by the PAD plate and this slider does not change the types.
- **TENSION:** amplitude of the tension curve, share of dominants and sus chords. Low: calmer, high: more tension.
- **PHRASE:** phrase length in bars (8 chords give A A', 16 give A A' B A'' with a phrase of 4).
- **PHRASE ENDING:** LOOP leaves the last chord open so that it leads to the first (the engine loops);
  AUTHENTIC ends V-I, PLAGAL IV-I, HALF CADENCE on V.

App environment variables (full list: `rg IMPRO_ crates`; in the app code only the following three):

```
IMPRO_STYLE=classic|pop|modal cargo run -p app --release   # starting style (also klasyk, modalny; case-insensitive)
IMPRO_THEME=light|dark cargo run -p app --release          # window theme; defaults to the system theme
IMPRO_LANG=en|pl cargo run -p app --release                # UI language
```

`IMPRO_STYLE` sets only the initial style (default POP, an unknown value gives POP); afterwards it is changed with the STYLE keys.
`IMPRO_LANG=en|pl` selects the UI language (default from the system locale: `pl*` gives Polish, anything else English; the EN | PL toggle
in the panel header switches it at runtime).
The remaining `IMPRO_RT_PRIO` and `IMPRO_SYNC_BARS` are read only by tests and jitter measurements (`crates/midi/src/scheduler.rs`,
`crates/midi/tests/sync_jitter.rs`); the app does not use them.

## 6. Note safety

Every NOTE ON has a NOTE OFF; even so, stuck notes at the receiver are possible, so there are safeguards:

- **PANIC:** NOTE OFF for sounding notes and CC 123 (All Notes Off) on the channels in use. Playback continues
  (the next chord plays normally): this is the author's decision of 2026-10-17.
- **STOP:** NOTE OFF and CC 123, playback stops.
- **Closing the window:** the MIDI thread is shut down and active notes are silenced (NOTE OFF and CC 123).
- **App start:** CC 123 on every port and channel of the routes.
- **`kill -9`:** a killed process has no time to send NOTE OFF, so the receiver is left with stuck notes
  (confirmed by a test). Start the app again (CC 123 at startup) or click PANIC.
- The clock port gets neither CC 123 nor notes; PANIC does not touch the clock.

## 7. Troubleshooting

- **No port in `aconnect -l`:** check that the app is running and that the header shows `MIDI OUT` (not `NO MIDI`);
  check `ls /dev/snd/seq` (the ALSA sequencer module).
- **The port is in `aconnect -l` but not in `pw-link -o`:** the ALSA-seq to PipeWire bridge is not working; check
  `systemctl --user status wireplumber pipewire`. With wireplumber inactive the bridge did not show the ports.
- **No sound:** is the port connected (`aconnect -l` or `pw-link -l`), is the synth's audio connected
  to the speakers, is a patch loaded in the Helm window (unverified whether an empty Helm is silent), system volume,
  the MUTE LEDs, VELOCITY, the channel (Helm receives omni). In standalone `helm-synth` without JACK there are no audio ports.
- **All instances play the same thing:** the standalone backend through Midi Through does not separate the parts; use `jalv` (section 2).
- **Jitter, notes "drift apart":** through the PipeWire bridge the latency grows with the quantum (1024 at 48 kHz is about 21 ms).
  Reduce the quantum or connect directly through ALSA (`aconnect`):

```
pw-metadata -n settings 0 clock.force-quantum 256   # test
pw-metadata -n settings 0 clock.force-quantum 0     # back to the default
```

- **The window does not open / `DISPLAY`:** the app requires an X11 or Wayland server; the scripts set `DISPLAY=:0`
  if it is empty (`RIG_DISPLAY` for the jalv windows).
- **i3 and other tiling window managers:** the manager imposes the size, and the panel scales while keeping proportions
  (with bars at the edges). With small windows the controls are small; make the window floating
  (e.g. a rule for the title `Improwizator`; i3 configuration unverified).
- **Message "Two parts cannot share the same port and channel":** change PORT or CH of one of the parts.
- **Message "The engine rejected a command":** the engine refused the route or part change; check PORT/CH.
- **Message "Pad/Bass/Arp goes out of the MIDI range":** change POSITION, OCTAVE or OCTAVES.

## 8. Known limitations

- Smooth voice leading (SMOOTH) does not carry over after a progression change: every replacement starts from the Pad's POSITION
  (the continuation parameter is not used yet). Also, the Pad's Smooth is not equal to the general `voice_lead`,
  and the greedy selection does not always give the smallest movement (about 5% of seeds when the voice count differs from the chord size).
- A known UI race after a replacement: when another replacement is sent before the UI has received the state, the displayed
  configuration can briefly run ahead of the playback (until the next state).
- Jitter without real-time priority: under CPU load the thread misses deadlines (on the order of 6 ms, max 8-14 ms; for the MIDI clock max 4-10 ms in the measurement under load). Possible solutions (rtkit, ALSA time
  queue) are planned. Through the PipeWire bridge the quantum is added.
- MIDI clock: the engine is ready and measured, with no GUI support (no `improwizator-sync:sync` port, empty MIDI CLOCK strip).
- Generator: only the Classic, Pop and Modal styles and chords from the scale. Borrowed chords, secondary dominants and the Jazz, Blues,
  Ambient/Film styles are not implemented; the borrowed-chords slider is reserved and has the value 0.
  A chord every half bar is not either.
- PANIC does not stop playback (the author's decision).
- The Arp has no HOLD or position control; the Pad has no GATE control.

## 9. Developer commands

```
cargo build --release -p app
cargo test --workspace
cargo clippy --workspace --all-targets
cargo fmt --all --check
cargo run -p midi --example two_ports -- split          # test of separating two ports
cargo test -p midi --release -- --ignored sync_jitter --nocapture   # clock jitter measurement (long, ~1 min)
```
