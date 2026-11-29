# 3x Helm test rig (`scripts/test-rig.sh`, `scripts/demo.sh`)

**English** | [Polski](../test-rig.md)

Goal: three Helm instances, each receiving MIDI from a separate Improwizator port
(`improwizator-pad:pad` channel 1 -> `helm-pad`, `improwizator-bass:bass` channel 2 -> `helm-bass`, `improwizator-arp:arp` channel 3 -> `helm-arp`).
The app creates only these three ports (there is no `improwizator:out` any more); `scripts/demo.sh` starts the app, waits for all three
ports (`pw-link -o`), starts three Helms and connects MIDI and audio.

Two backends (`RIG_BACKEND`, default `auto`):

- **jalv** (target): Helm as an LV2 plugin (`http://tytel.org/helm`) in `jalv.gtk3` (plugin window on `DISPLAY`) or `jalv`.
  Each instance is a separate JACK/PipeWire client (`-n helm-pad` etc.) with its own MIDI port, so the streams are separated.
  **Requires `pipewire-jack`** (installed; see below).
- **standalone**: `helm-synth`; all instances listen to Midi Through (no separation, see "Limitations").
  `auto` picks this backend when pipewire-jack is absent. `RIG_BACKEND=jalv` without pipewire-jack ends with a clear error.

## Usage

```
scripts/test-rig.sh up        # starts 3 instances (helm-pad, helm-bass, helm-arp) (pids in $XDG_RUNTIME_DIR/impro-rig or /tmp/impro-rig)
scripts/test-rig.sh connect   # connects the tool's ports per the mapping (pw-link; in standalone aconnect -> Midi Through)
scripts/test-rig.sh status    # instances, our connections, ALSA-seq, PipeWire ports
scripts/test-rig.sh down      # disconnects our connections, SIGTERM (then SIGKILL) only to its own pids
```

| Variable | Default | Meaning |
|---|---|---|
| `RIG_PORTS` | `improwizator-pad:pad improwizator-bass:bass improwizator-arp:arp` | ALSA-seq `client:port` sources; the i-th instance <- the i-th source |
| `RIG_NAMES` | `helm-pad helm-bass helm-arp` | JACK client names (`jalv -n`) |
| `RIG_N` | number of ports | number of instances |
| `RIG_JALV` | `auto` | `jalv.gtk3` if present and X is running, otherwise `jalv` |
| `RIG_URI` | `http://tytel.org/helm` | plugin URI |
| `RIG_DISPLAY` | `$DISPLAY` or `:0` | where to open the windows |
| `RIG_THROUGH`, `RIG_HELM` | `14:0`, `helm-synth` | standalone backend only |

Two instances (without the Arp): `RIG_N=2 scripts/test-rig.sh up` and `connect`. A single Helm instance (e.g. all ports into one synth): `RIG_N=1 scripts/test-rig.sh up` and `connect` (connects only the pad); connect the rest manually with `pw-link`.
Separation test: `cargo run -p midi --example two_ports -- split` (plays on `improwizator-pad:pad` and `improwizator-bass:bass`).

## State of jalv on this system (checked, pipewire-jack installed)

- `jalv.gtk3` + the Helm LV2 plugin work through `pw-jack`; the plugin windows open on `DISPLAY=:0`.
- The instances are PipeWire nodes `helm-pad`, `helm-bass`, `helm-arp` with `lv2_events_in` (MIDI) and `lv2_audio_out_1/2` ports.
- The Improwizator ports show up as `Midi-Bridge:improwizator-pad:pad (capture)` etc.; `connect` links them with `pw-link`.
- **The source port exists only while the tool is running** (midir creates it at startup), so `connect` runs only after the app has started.
- Separation test (`two_ports split`, pad 2 s, then bass 2 s): the pad instance's peak about 21000 (sound 2.4-4.4 s), bass about 21300
  (sound from 4.3 s after the pad note), `helm-3` 0 (silence). So each instance gets only its own stream.
- Per-instance recording: `pw-record -P '{ node.name=rec-X node.autoconnect=false }' ...`, then
  `pw-link helm-pad:lv2_audio_out_1 rec-X:input_FL` (and `_2` -> `input_FR`). Note: in zsh write `${n}:...`, because `$n:l` is a modifier.
  `pw-record --target helm-pad` records silence (it does not connect to the JACK client's output).
- Without pipewire-jack `RIG_BACKEND=jalv` ends with an error, and `auto` falls back to standalone.

## Standalone (helm-synth) investigation result

1. `helm-synth --help`: only `--version` and `--headless`. No port, channel or client-name option.
2. Each instance has its own ALSA-seq client (e.g. 128, 129, 130), but each has **a single port 0 named
   "Midi Through Port-0"** without the SUBS_WRITE permission, subscribed by the kernel from `14:0`. `aconnect <ours> <helm>:0`
   and `aconnect <helm>:0 <ours>` give "Operation not permitted"; disconnecting 14:0 too. The only path is Midi Through,
   which **fans out every event to all** subscribers.
3. Without root: `aseqnet` (network bridge) and `amidi` (no rawmidi devices) do not help, because the target must still be
   subscribable; `snd-virmidi` requires a module (forbidden).
4. Separation by MIDI channels: Helm is always omni. Verified experimentally: notes on channel 1 and 2 are played by
   all instances. `~/.helm/Helm.config` has no channel setting (only midi_learn, window size). Ruled out.
5. LV2 host: `jalv` is already installed, but without a JACK server (see above).
6. MIDI proxy: will not separate the streams, because Helm's only input is the shared Midi Through.

**Choice:** the simplest working solution is a script as above: it starts/cleans up the instances and sets up
the connections; `connect` tries a direct `src -> helm:0` (it will work if Helm ever provides a subscribable port)
and on refusal connects the source port to Midi Through.

## Limitations (measured)

Test: `spike` (C major chord, channel 1) -> Midi Through -> 3x Helm. `aseqdump -p 14:0` sees the events once, and
recording each instance's audio output separately (`pw-link` to `pw-record`) showed sound in **all three**
(peak about 30000 in each). So today: "one instance = one receiver" does **not** hold, they all play the same thing.
The port -> instance mapping is recorded in the script, but physically it applies only after the host is changed.
The instances can be differentiated only manually (a different patch in each window), which still plays all ports at once.

## What would fix it

The `jalv` backend with pipewire-jack (see above); this is the only way without patching Helm.
