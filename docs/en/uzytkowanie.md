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
- `ABOUT` in the header opens a window with the name, version, author, license (GPL-3.0-only, commercial
  license: `COMMERCIAL.md`) and the repository address.

## 2. Connecting to synthesizers

### Choosing ports in the app

`MIDI PORTS` in the header opens the "MIDI outputs" window: one row each for PAD, BASS and ARP, each with
a list holding the virtual port (`Virtual: improwizator-pad:pad` and so on, the default) and the system
MIDI ports (on Linux the ALSA-seq ports that can be connected to, e.g. `Midi Through:Midi Through Port-0 14:0`).
The app's own ports are not listed. `Refresh` reads the list again.

- System port: the app connects to it itself (client `improwizator-pad` with a `pad` port connected to
  the chosen port, visible in `aconnect -l`). No manual connection is needed then.
- The choice can be changed only while stopped (during playback the lists are disabled, a tooltip says why)
  and takes effect at the next START. Only the outputs that changed are reopened, so the other virtual
  ports and their connections stay.
- A port is looked up by name; if only its client number changed (`24:0` -> `28:0`), the app still finds it.
  If a chosen port is missing at START or refuses the connection, that output uses its virtual port, and
  the display and the window show `Port not found, using the virtual one: ...`. The next START tries again.
- The choice is not saved: after a restart every output is virtual.
- The clock port (`improwizator-sync:sync`) has no row, because the GUI does not open it yet.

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
The window is about 1530x660 units and scales while keeping proportions; minimum 1020x440.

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
- **MANUAL (RĘCZNIE):** manual mode key (below).
- **NEXT > (DALEJ >):** jump to the next chord (manual mode only).

#### Manual mode

The MANUAL key takes effect at once (it is not subject to the apply modes and restarts nothing). When lit, the chord holds until you change it:

- Clicking a progression pad (manual mode only; does nothing in AUTO) or NEXT > queues a jump. The jump happens at the start of the next bar.
- The waiting pad blinks and the display shows `MANUAL → N` (N: chord number, 1-based). Another click before the bar changes the target.
- Manual to auto: the progression continues from the chord after the held one.
- Looping a held chord does not redraw the Arp direction (RND DIR).
- Plugin: the same jumps are triggers `trigger.next_chord` (902) and `trigger.chord_1..8` (903-910). MIDI learn can be set on NEXT and on pads 1-8. After a host relocation (cursor jump, loop) the progression restarts from chord 1.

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
- **RND DIR (LOS. KIER.):** lit: on every chord change the direction is drawn from UP, DOWN, UP-DN, 1-3-2-4, never the same twice in a row.
  The first chord after START plays the pattern chosen on the plate; looping a held chord (e.g. HOLD, manual mode) does not redraw. Off by default.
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
- **DENSITY (GĘSTOŚĆ):** 0-10, default 5; the plate's fourth knob (see chapter 5).
- **HARMONY DECOR (DEKORACJE HARMONII):** a row of five switches with an LED: SEC.DOM, BORROW, TRITONE, PEDAL, SLASH (see chapter 5, "Harmony decorations").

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

### Key change: JUMP and BRIDGE

The **CHANGE: JUMP / BRIDGE** switch next to the KEY buttons (default JUMP; parameter 118, MIDI learn key `key_change`).

- **JUMP:** the old behaviour; the new progression enters at once according to the apply mode (section 4).
- **BRIDGE:** a key or scale change first plays a 2-bar bridge (one chord per bar) chosen for the distance between the keys,
  then the new progression. Its first chord is then always I (first pass only; afterwards the progression plays normally).
  Bass plays the roots of the bridge chords even in KEY mode.

Examples from C (chord names as on the pads):

| Target | Bridge | Rule |
|---|---|---|
| C to Cm | Fm - G7 | same root, scale change |
| C to Am | Dm - E7 | relative, cadence of the new key |
| C to G | Am - D7 | neighbour on the circle of fifths |
| C to F | Dm - C7 | neighbour on the circle of fifths |
| C to Db | G#7sus4 - G#7 | semitone up |
| C to D | Em7 - A7 | major second |
| C to E | C/E - B7 | major third |
| C to F# | G#m7 - C#7 | tritone |
| modal scales | the scale's characteristic chord | e.g. C to C Dorian: F - Bb |

A bridge always ends with the cadence of the new key (V7 for major and minor; for modal scales the characteristic chord: bVII, bII or II).

**When it enters:**

| Mode | Behaviour |
|---|---|
| BAR | bridge from the next bar |
| SEQ. | bridge instead of the last 2 bars of the sequence (too late: after the sequence) |
| SEQ.+OK | after APPLY, like SEQ. |
| MANUAL | bridge from the next bar; during the bridge pads and NEXT are ignored, afterwards chord I is held |

A second key change during a bridge makes a chain (another bridge to the new target). Immediate changes, STOP and START abort the bridge.

**Display and pads:** a waiting bridge shows `BRIDGE → G`, a playing one `BRIDGE C→G 1/2`. Pads dim during the bridge, pad 1
blinks with the label I and lights up on landing. **KEY LEDs** hint at related keys: close ones on the circle of fifths are
brighter (up to 3 fifths), the parallel/relative key is green.

**Plugins:** the bridge also plays in VST3, CLAP and LV2 (with host transport; after a relocation there is no bridge).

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

### Harmony decorations

The HARMONY DECOR row in the GENERATOR plate has five switches with an LED, and DENSITY is the plate's fourth knob (the full-width strip is gone). Decorations replace
some chords of the finished progression with chords outside the scale, inversions and pedals. They never add or remove chords
and never touch the first chord. Everything off (or DENSITY 0) gives a progression identical to one without decorations.
Examples in C major for the progression C Am F G:

- **SEC.DOM:** a secondary dominant before a major or minor chord that is not the tonic: V7/x replaces the previous chord
  (before Am it plays E7; before Dm it plays A7). With COMPLEXITY 3 or more the whole ii-V/x may appear (e.g. Em7 A7 before Dm). Label "V7/ii · A7".
- **BORROW:** a chord from the parallel key (major borrows from minor and vice versa) with the same function: in C major IV as iv (Fm),
  ii as iiø7, V before the tonic as bVII (Bb, "backdoor"), vi as bVI (Ab), iii as bIII (Eb). In minor: v as V7, iv as IV.
  It also adds the Picardy third (a minor key ending on a major chord) and the bVI-bVII-I run (Ab Bb C).
- **TRITONE:** a dominant resolving down a fifth becomes the dominant a tritone away: G7 before C becomes Db7.
  Label "SubV · Db7". It may also replace a secondary dominant.
- **PEDAL:** 2-4 consecutive chords over a common bass: the tonic at the start (C, F/C, C) or the dominant before a cadence.
  Label e.g. "V/ped · G/C". No chord of a pedal has a note a semitone above the bass.
- **SLASH:** the third, fifth or seventh of a chord in the bass so that the bass moves by step (1-2 semitones) to the bass of the next chord:
  C/E before F, A7/C# before Dm. Label "I/3 · C/E". Not applied to sus chords or pedal chords.
- **DENSITY:** 0-10, default 5 (0 = no decorations). The cap on harmonic replacements (SEC.DOM, BORROW, TRITONE) is `ceil(BARS x DENSITY / 20)`:
  with 8 chords DENSITY 5 allows 2 replacements, 10 allows 4. SLASH and PEDAL only change the bass and do not count against the cap.
  The progression style changes the odds (MODAL adds dominants and SubV less often and borrows more).
- **Pad labels:** the pad of a changed chord shows function and chord, e.g. "V7/ii · A7", "SubV · Db7", "I/3 · C/E", "V/ped · G/C".
- **Apply mode:** changing a switch or DENSITY is a structural change: it waits according to the apply mode like a STYLE change (chapter 4),
  and the control blinks until applied. The seed and settings still determine the progression uniquely.
- **Bass limitation:** SLASH and PEDAL are audible only when the BASS plate plays the chord root (BASS: CHORD, parameter `Bass Root` = Chord).
  In KEY mode the bass plays the key root and does not perform them (the pad label still shows the bass note).
- **MIDI learn and plugins:** the switches and DENSITY have the keys `deco.secdom`, `deco.borrow`, `deco.tritone`, `deco.slash`, `deco.pedal`, `deco.amount`
  and host parameters 111-116. Everything is off by default; an old project or plugin state without these fields loads with no decorations.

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
- Generator: the Classic, Pop and Modal styles; chords outside the scale come only from the HARMONY DECOR switches (chapter 5). The Jazz, Blues,
  Ambient/Film styles are not implemented.
- SLASH and PEDAL work only with the bass in CHORD mode (in KEY mode the bass does not play them).
  A chord every half bar is not either.
- PANIC does not stop playback (the author's decision).
- The Arp has no HOLD or position control; the Pad has no GATE control.

## 9. Plugins (VST3, CLAP, LV2)

The plugins run the same generator and the same three parts as the app inside a DAW or plugin host.
They output **MIDI only (no audio)**, have no GUI of their own (use the host's generic parameter
panel) and follow the host's transport. Prebuilt for Linux x86_64 (VST3, CLAP, LV2), Windows x86_64
and macOS 11+ (VST3, CLAP); see the releases page.

### Formats and installation

| Format | Bundle | Notes |
|---|---|---|
| VST3 | `Improwizator.vst3` | one build with CLAP |
| CLAP | `Improwizator.clap` | the same `.so` file as inside the VST3 bundle |
| LV2 | `improwizator.lv2` | URI `urn:improwizator:plugin`; Turtle files are generated from the parameter table |

`scripts/plugin-install.sh` builds (release) and installs for the current user, without `sudo`:

- LV2 to `${LV2_DIR:-~/.lv2}/improwizator.lv2`;
- VST3 to `${VST3_DIR:-~/.vst3}/Improwizator.vst3`;
- CLAP to `${CLAP_DIR:-~/.clap}/Improwizator.clap`.

Running it again replaces the bundles. To only build the bundles: `scripts/bundle-vst3.sh`
(`Improwizator.vst3` and `Improwizator.clap` in `target/bundled`). `crates/lv2/bundle.sh [--release] [OUT_DIR]` builds only the LV2 bundle (default `target/lv2`);
test it with `LV2_PATH="<OUT_DIR>" jalv -n urn:improwizator:plugin`. To uninstall, remove
`~/.lv2/improwizator.lv2`, `~/.vst3/Improwizator.vst3` and `~/.clap/Improwizator.clap`.

**Instrument without audio.** The plugin has no audio ports. A host that does not load an instrument
without an audio output needs the VST3 variant with a silent stereo output:
`scripts/bundle-vst3.sh stereo-out` (the argument is the Cargo feature `stereo-out`), then copy
`target/bundled/Improwizator.vst3` to `~/.vst3/` yourself.

### Routing

1. Create a MIDI track (or an instrument track, if your host requires it) and load Improwizator.
2. Send the MIDI output of that track to instrument tracks or synths. Each part has its own channel:
   Pad 1, Bass 2, Arp 3 by default (`Pad Channel`, `Bass Channel`, `Arp Channel`). The plugin has one MIDI output;
   the output port of a part is not selectable, only the channel.
3. Start playback in the host.

### Transport behavior

| Host event | Plugin |
|---|---|
| play | starts on the next bar boundary of the host (immediately when exactly on one); the progression position follows the host bar number, so it stays in phase with the host's bars |
| stop | NOTE OFF for every sounding note and All Notes Off (CC 123) on the used channels, then silence |
| loop, jump of the playhead | everything is silenced and the progression restarts on the next bar of the new position |
| tempo change | taken from the host; takes effect from the next bar. `Tempo (when host has none)` is only the fallback when the host gives no tempo |
| no transport information | the plugin does not play |

A bar is always four quarter notes: in 3/4, 6/8 and other meters the plugin still uses four-quarter bars.
Positions before the start of the song wait for it.

### Applying changes

Mute, velocity, gate, channel and the fallback tempo take effect at once. The rest are structural
changes and follow `Apply Changes`, as in the app (section 4):

- `From bar`: the change enters at the next bar;
- `From sequence`: the new progression starts when the current one finishes its loop;
- `From sequence + Apply` (default): changes wait until you fire the `Apply` trigger (in the host: set the
  parameter from 0 to 1, or press its button). While the host is stopped, changes apply at once, so playback
  starts with them.

Triggers fire on the rising edge (the value crossing 0.5); holding the value high does not repeat them.
`Randomize Seed` draws a new seed and regenerates the progression. The seed is not a host parameter; it is saved
in the plugin state in the host project together with all parameters, so a saved project plays the same
progression after reopening.

### Parameters

All 62 parameters; all are automatable. Names are shown by the host as below. The ID never changes
between versions (it is stored in host projects); new parameters are only appended.
"Per mille of a step" means that 1000 is a note as long as the step.

**Harmony (1xx)**

| ID | Parameter | Values | Default |
|---|---|---|---|
| 100 | Key | C, C#, D, D#, E, F, F#, G, G#, A, A#, B | C |
| 101 | Scale | Major, Minor, Dorian, Phrygian, Lydian, Mixolydian, Locrian | Major |
| 102 | Chords in Progression | 1 to 16 | 8 |
| 103 | Bars per Chord | 1 bar, 2 bars, 4 bars | 1 bar |
| 104 | Tempo (when host has none) | 20 to 400 BPM | 120 BPM |
| 105 | Progression Style | Classic, Pop, Modal | Pop |
| 106 | Complexity | 0 to 10 | 3 |
| 107 | Tension | 0 to 10 | 5 |
| 108 | Phrase Length (bars) | 2 to 8 | 4 |
| 109 | Phrase Ending | Loop, Authentic, Plagal, Half | Loop |
| 110 | Apply Changes | From bar, From sequence, From sequence + Apply | From sequence + Apply |
| 111 | Secondary Dominants | Off, On | Off |
| 112 | Borrowed Chords | Off, On | Off |
| 113 | Tritone Substitution | Off, On | Off |
| 114 | Slash Bass | Off, On | Off |
| 115 | Pedal Bass | Off, On | Off |
| 116 | Decoration Density | 0 to 10 | 5 |
| 117 | Manual Chords | Off, On | Off |
| 118 | Key Change | Jump, Bridge | Jump |

**Pad (2xx)**

| ID | Parameter | Values | Default |
|---|---|---|---|
| 200 | Pad Mute | Off, On | Off |
| 201 | Pad Velocity | 1 to 127 | 85 |
| 202 | Pad Channel | 1 to 16 | 1 |
| 203 | Pad Rhythm | Hold, 1 bar, 1/2, 1/4, 1/8 | 1 bar |
| 204 | Pad Voices | 1 to 8 | 4 |
| 205 | Pad Position | MIDI note 36 to 72 | 55 |
| 206 | Pad Spread | Close, Open, Wide | Close |
| 207 | Pad Smooth | Off, On | On |
| 208 | Pad Inversion | Auto, Root, 1st, 2nd, 3rd | Auto |
| 209 | Pad Chord Type | Triad, Seventh, Sus2, Sus4, Sixth, Ninth | Seventh |
| 210 | Pad Follow Generator | Off, On | On |

**Bass (3xx)**

| ID | Parameter | Values | Default |
|---|---|---|---|
| 300 | Bass Mute | Off, On | Off |
| 301 | Bass Velocity | 1 to 127 | 100 |
| 302 | Bass Gate (per mille of a step) | 50 to 950 | 600 |
| 303 | Bass Channel | 1 to 16 | 2 |
| 304 | Bass Octave | 0 to 4 | 2 |
| 305 | Bass Rhythm | Hold, 1 bar, 1/2, 1/4, 1/8, 1/16, 1/8T, 1/16T | 1/8 |
| 306 | Bass Accent | Off, On | On |
| 307 | Bass Root | Key, Chord | Key |
| 308 | Bass Notes | 1, 1+8, 1+5, 1+5+8 | 1 |

**Arp (4xx)**

| ID | Parameter | Values | Default |
|---|---|---|---|
| 400 | Arp Mute | Off, On | Off |
| 401 | Arp Velocity | 1 to 127 | 90 |
| 402 | Arp Gate (per mille of a step) | 50 to 950 | 500 |
| 403 | Arp Channel | 1 to 16 | 3 |
| 404 | Arp Octaves | 1 to 4 | 2 |
| 405 | Arp Rate | 1/8, 1/16, 1/8T, 1/16T | 1/16 |
| 406 | Arp Pattern | Up, Down, Up-Down, Random, As chord, 1-3-2-4 | Up |
| 407 | Arp Position | MIDI note 36 to 96 | 60 |
| 408 | Arp Accent | Off, On | On |
| 409 | Arp Continuous | Off, On | Off |
| 410 | Arp Ratchet | 1 to 4 | 1 |
| 411 | Arp Random Direction | Off, On | Off |

**Triggers (9xx)**

| ID | Parameter | Values | Default |
|---|---|---|---|
| 900 | Randomize Seed | trigger | - |
| 901 | Apply | trigger | - |
| 902 | Next Chord (`trigger.next_chord`) | trigger | - |
| 903-910 | Jump to Chord 1..8 (`trigger.chord_1..8`) | trigger | - |

Notes:

- `Pad Position`, `Arp Position`: the position of the part on the keyboard as a MIDI note number (60 = middle C).
- `Pad Follow Generator` and the chord type, voices, spread, smooth, inversion and rhythm parameters work as the
  PAD plate in section 3; BASS and ARP parameters match their plates.
- `Bass Root`: `Key` plays the root of the key, `Chord` the root of the current chord.
- `Arp Continuous`: when on, the pattern is not restarted at each chord.

### Verify in your host

Tested so far: **Ardour 9.8 (VST3)**: MIDI out on channels 1, 2 and 3, aligned to bars; on stop Ardour sends All
Notes Off itself. **Not verified:** Reaper, Bitwig, Carla; in Qtractor the plugin loads, but no MIDI was observed
in a quick test. A checklist for your host:

1. The plugin appears after a rescan and loads without errors; the generic panel shows 62 parameters.
2. Playing: notes come out of the MIDI output (use a MIDI monitor or a synth) on channels 1, 2 and 3.
3. The first chord starts exactly on a bar of the host, also when you start from the middle of a bar.
4. Stop: notes stop at once and nothing hangs.
5. Loop or move the playhead: the progression restarts on a bar, without hanging notes.
6. Change the host tempo: the parts follow it.
7. `Apply Changes` = `From sequence + Apply`: a changed `Key` waits until `Apply` fires.
8. Save and reopen the project: the settings and the same progression come back.

### Limitations

- Windows and macOS builds: validated with the Steinberg VST3 validator, not yet tried in a DAW;
  no GUI of its own; no audio.
- Only the Ardour result above has been verified; see the checklist.
- 4/4 bars assumed; tempo and position come from the host only as far as it provides them.
- The same dual license as the app (GPL-3.0-only or a commercial license, see `COMMERCIAL.md`).

*VST is a registered trademark of Steinberg Media Technologies GmbH.*

## 10. MIDI learn

MIDI learn lets a MIDI controller (a keyboard with knobs, pads) drive the panel. It works in the app and in the VST3/CLAP plugins;
the LV2 plugin uses maps loaded from its state (no learning).

### Learning

1. **Right-click** a control. Menu: `MIDI LEARN`, `CLEAR MAPPING` (when mapped), `CANCEL` (when the control is armed).
2. The control pulses amber and the panel screen shows `LEARN: ...`. Turn a knob or press a key on the controller:
   the first message becomes the source. Only one control is armed at a time.
3. A mapped control shows a dot (LED); the tooltip shows the source, e.g. `MIDI: CC 74, channel 1`.
   Moving the knob on the controller moves the ring in the panel.

Cancel with `CANCEL`, `Esc`, `MIDI LEARN` again on the same control, or by arming another one.

| Control | Accepts |
|---|---|
| Knobs, choices (scale, key, chord type, etc.), numbers | **CC only** (0-127 is scaled to the parameter range; choices: `floor(cc * n / 128)`) |
| Switches (Bool, e.g. MUTE, SMOOTH) | CC (>= 64 = on) or **Note On** (toggles) |
| Buttons and triggers (APPLY, RANDOM SEED; in the app START/STOP, PANIC) | Note On, or CC (fires when crossing 64 upwards) |

Note Off, pitch bend, Program Change, aftertouch and MIDI clock are ignored. Trying to learn a knob from a note gives a message
(CC required).

Mapping rules:
- **One source = one target.** Learning a source already used by another control **moves** the mapping (with a message);
  learning a control that already has a source replaces that source.
- **Channel:** a mapping remembers the channel it was learned on. A global `OMNI` switch (off by default) accepts any channel.
- **No soft takeover:** the value jumps to the controller knob position on first movement.

### App

- The MIDI input is by default the virtual ALSA-seq port `improwizator-in`. Connect a controller to it:
  `aconnect -l` (list), `aconnect <controller>:0 improwizator-in:0`, or `pw-link` on PipeWire.
- The `MIDI IN` link in the header opens a window: port choice (virtual or a chosen input port; if the port disappears the app falls back to the virtual one),
  the `OMNI` switch and `CLEAR ALL` (removes all mappings). The `MIDI IN` indicator flashes on every message.
- In the app you can also map START/STOP and PANIC (actions) and the TEMPO knob.
- Maps, `OMNI` and the port choice are saved at once to `$XDG_CONFIG_HOME/improwizator/midi-learn.conf`
  (without `XDG_CONFIG_HOME`: `~/.config/improwizator/midi-learn.conf`), independent of any session; they return after a restart.
  Text format (`impro-learn v1`), one line per mapping: `map=cc:1:74=pad.velocity` (kind, channel 1-16 or `*`, number, parameter key).
- **Apply modes:** a change from MIDI takes the same path as a mouse change (chapter 4). In BAR and SEQ. structural changes wait
  for the bar or sequence boundary; in SEQ.+OK they wait for `APPLY`. Velocity, gate, mute and route take effect at once.
- The `IMPRO_DEBUG_MIDI=1` variable prints the effect of every input message to stderr (diagnostics).

### VST3 and CLAP plugins

- Learning from the plugin editor, as in the app. Maps are part of the project state (field `midi-learn`); old projects without it get an empty map.
- The plugin exposes **2080 hidden MIDI CC parameters** to the host (the `IMidiMapping` mechanism); the host needs them to pass CCs on.
  They are not in the automation parameter list and can be ignored.
- The TEMPO knob maps the `tempo_fallback` parameter ("Tempo (when host has none)"): it works only when the host gives no tempo. START/STOP and PANIC exist only in the app.
- **Changes from MIDI are not reported to the host.** The plugin plays the new value, but the host's generic slider shows the old one and
  Read automation may overwrite it. Saved state is correct.
- **Changing the map does not mark the project as modified** (the host does not know): save the project manually after learning.
- Limitation: the same CC or note number on two channels: only one mapping works.

### LV2 plugin

The `midi_in` port (MIDI atom input) accepts CC and Note On. LV2 has no editor, so there is no learning: maps load from state
(property `urn:improwizator:learn`). A map from VST3 does not carry over automatically.

## 11. Developer commands

```
cargo build --release -p app
cargo test --workspace
cargo clippy --workspace --all-targets
cargo fmt --all --check
cargo run -p midi --example two_ports -- split          # test of separating two ports
cargo test -p midi --release -- --ignored sync_jitter --nocapture   # clock jitter measurement (long, ~1 min)
```
