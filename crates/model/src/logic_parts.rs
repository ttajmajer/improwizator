//! Pad, Bass and Arp parts without egui: their parameters, the plan that turns them (with the
//! shared harmony) into engine commands, the commands that act at once (mute, route, velocity) and
//! the part information for the display.
//!
//! Everything that changes what or how a part plays (chord type, voices, rhythm, ...) is part of
//! the *sound* of the setup: it travels in one `StartParts` / `ReplaceParts`, so all parts change
//! in the same bar and the accept modes treat them like the key or the seed. Mute, route and
//! velocity are *live*: they go out at once as `SetMute` / `SetRoute` / `SetVelocity`.

use impro_core::{
    bridge, bridge_labels, generate_chords, progression_labels, ArpConfig, ArpPattern, ArpRestart,
    BassConfig, BassNotes, BassTrigger, ChordBody, ChordSpec, ChordStep, ChordType, GenParams, Key,
    Lead, PadConfig, Style, Voicing, MAX_NOTE, MAX_VOICES, MIN_NOTE, OCTAVES, RATCHETS,
};
use impro_engine::{
    validate_routes, Accent, Cmd, PartId, PartNotes, PartSpec, PartStatus, PartsState, Progression,
    Rate, Rhythm, Route, RouteError, ARP_ROUTE, BASS_ROUTE, PAD_ROUTE,
};

use crate::i18n::Msg;
use crate::logic::{bpm_command, chord_label, BridgeInfo, KeyChange, Params, Plan, ROOT_NAMES};

/// Number of MIDI outputs of the application (`improwizator-pad:pad`, `improwizator-bass:bass`,
/// `improwizator-arp:arp`).
pub const PORT_COUNT: usize = 3;
pub const MAX_CHANNEL: u8 = 15;
pub const POSITION_MIN: u8 = 36;
pub const POSITION_MAX: u8 = 72;
pub const BASS_OCTAVE_MIN: i32 = 0;
pub const BASS_OCTAVE_MAX: i32 = 4;
pub const GATE_MIN: u16 = 50;
pub const GATE_MAX: u16 = 950;
pub const GATE_STEP: u16 = 50;
/// The Pad plays 90 % of each step (the MVP gate).
pub const PAD_GATE: u16 = 900;
/// Range of the lowest note of the Arp window.
pub const ARP_POSITION_MIN: u8 = 36;
pub const ARP_POSITION_MAX: u8 = 96;

/// How a part is clocked: held notes (drone) or one step per [`Rate`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PartRhythm {
    Hold,
    Steps(Rate),
}

/// Rhythms offered for the Pad: held, a chord per bar, per half bar, per beat, per eighth.
pub const PAD_RHYTHMS: [PartRhythm; 5] = [
    PartRhythm::Hold,
    PartRhythm::Steps(Rate::Bar),
    PartRhythm::Steps(Rate::Half),
    PartRhythm::Steps(Rate::Quarter),
    PartRhythm::Steps(Rate::Eighth),
];

/// Rhythms offered for the Bass: held, bar, 1/2, 1/4, 1/8, 1/16 and the triplets 1/8T, 1/16T.
pub const BASS_RHYTHMS: [PartRhythm; 8] = [
    PartRhythm::Hold,
    PartRhythm::Steps(Rate::Bar),
    PartRhythm::Steps(Rate::Half),
    PartRhythm::Steps(Rate::Quarter),
    PartRhythm::Steps(Rate::Eighth),
    PartRhythm::Steps(Rate::Sixteenth),
    PartRhythm::Steps(Rate::EighthTriplet),
    PartRhythm::Steps(Rate::SixteenthTriplet),
];

/// Step lengths offered for the Arp: eighths, sixteenths and their triplets.
pub const ARP_RATES: [Rate; 4] = [
    Rate::Eighth,
    Rate::Sixteenth,
    Rate::EighthTriplet,
    Rate::SixteenthTriplet,
];

/// Indices (1-based, into the note pool) of the fixed pattern behind the key "1-3-2-4".
pub const CUSTOM_PATTERN: [u8; 4] = impro_core::PATTERN_1324;

/// Patterns offered for the Arp, in the order of the keys.
pub fn arp_patterns() -> [ArpPattern; 6] {
    [
        ArpPattern::Up,
        ArpPattern::Down,
        ArpPattern::UpDown,
        ArpPattern::Random,
        ArpPattern::AsChord,
        ArpPattern::custom(&CUSTOM_PATTERN),
    ]
}

pub fn arp_pattern_label(pattern: ArpPattern) -> &'static str {
    match pattern {
        ArpPattern::Up => "UP",
        ArpPattern::Down => "DOWN",
        ArpPattern::UpDown => "UP-DN",
        ArpPattern::UpDownInclusive => "UP-DN+",
        ArpPattern::Random => "RANDOM",
        ArpPattern::AsChord => Msg::Chord.t(),
        ArpPattern::Custom { .. } => "1-3-2-4",
    }
}

pub fn rate_label(rate: Rate) -> &'static str {
    match rate {
        Rate::Bar => Msg::Bar.t(),
        Rate::Half => "1/2",
        Rate::Quarter => "1/4",
        Rate::QuarterTriplet => "1/4T",
        Rate::Eighth => "1/8",
        Rate::EighthTriplet => "1/8T",
        Rate::Sixteenth => "1/16",
        Rate::SixteenthTriplet => "1/16T",
    }
}

pub fn rhythm_label(rhythm: Rhythm) -> &'static str {
    match rhythm {
        Rhythm::Hold => "HOLD",
        Rhythm::Steps { rate, .. } => rate_label(rate),
    }
}

impl PartRhythm {
    pub fn label(self) -> &'static str {
        match self {
            PartRhythm::Hold => "HOLD",
            PartRhythm::Steps(rate) => rate_label(rate),
        }
    }

    pub const fn to_rhythm(self, gate_permille: u16, accent: bool) -> Rhythm {
        match self {
            PartRhythm::Hold => Rhythm::Hold,
            PartRhythm::Steps(rate) => Rhythm::Steps {
                rate,
                gate_permille,
                accent: if accent { Accent::OnBeat } else { Accent::Flat },
            },
        }
    }
}

pub const fn voicing_label(voicing: Voicing) -> &'static str {
    match voicing {
        Voicing::Close => "CLOSE",
        Voicing::Open => "OPEN",
        Voicing::Wide => "WIDE",
    }
}

pub fn trigger_label(trigger: BassTrigger) -> &'static str {
    match trigger {
        BassTrigger::Root => Msg::Key.t(),
        BassTrigger::Chord => Msg::Chord.t(),
    }
}

pub const BASS_NOTE_SETS: [BassNotes; 4] = [
    BassNotes::Root,
    BassNotes::RootOct,
    BassNotes::RootFifth,
    BassNotes::RootFifthOct,
];

pub const fn bass_notes_label(notes: BassNotes) -> &'static str {
    match notes {
        BassNotes::Root => "1",
        BassNotes::RootOct => "1+8",
        BassNotes::RootFifth => "1+5",
        BassNotes::RootFifthOct => "1+5+8",
    }
}

/// Inversion states in the order the key cycles through them: automatic (from the position), then
/// the n-th chord component at the bottom.
pub const INVERSIONS: [Option<usize>; 5] = [None, Some(0), Some(1), Some(2), Some(3)];

pub fn next_inversion(current: Option<usize>) -> Option<usize> {
    let i = INVERSIONS.iter().position(|&x| x == current).unwrap_or(0);
    INVERSIONS[(i + 1) % INVERSIONS.len()]
}

pub fn inversion_label(inversion: Option<usize>) -> String {
    match inversion {
        None => format!("{} {}", Msg::Inversion.t(), Msg::Auto.t()),
        Some(n) => format!("{} {n}", Msg::Inversion.t()),
    }
}

fn step_clamped(value: i64, steps: i32, min: i64, max: i64) -> i64 {
    value.saturating_add(i64::from(steps)).clamp(min, max)
}

fn step_velocity(velocity: u8, steps: i32) -> u8 {
    step_clamped(i64::from(velocity), steps, 1, 127) as u8
}

/// Parameters of the Pad part.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PadParams {
    /// Used when `follow` is off, and as the chord type of the Classic style.
    pub chord_type: ChordType,
    /// Follow: the chords have the types the generator chose; off: every chord has `chord_type`.
    pub follow: bool,
    /// 1..=[`MAX_VOICES`].
    pub voices: usize,
    /// Lowest note of the chord window ([`POSITION_MIN`]..=[`POSITION_MAX`]).
    pub position: u8,
    pub voicing: Voicing,
    pub inversion: Option<usize>,
    pub lead: Lead,
    pub rhythm: PartRhythm,
    pub velocity: u8,
    pub muted: bool,
    pub route: Route,
}

impl Default for PadParams {
    /// Follows the generator's chord types (Seventh in the Classic style), four voices in the middle
    /// register, smooth voice leading, a chord per bar.
    fn default() -> Self {
        Self {
            chord_type: ChordType::Seventh,
            follow: true,
            voices: 4,
            position: 55,
            voicing: Voicing::Close,
            inversion: None,
            lead: Lead::Smooth,
            rhythm: PartRhythm::Steps(Rate::Bar),
            velocity: 85,
            muted: false,
            route: PAD_ROUTE,
        }
    }
}

impl PadParams {
    /// Do the chord type keys change what plays? Not while the Pad follows a generator style that
    /// picks the types itself; the Classic style takes the type from the keys even then.
    pub fn type_keys_active(&self, style: Style) -> bool {
        !self.follow || style == Style::Classic
    }

    pub fn config(&self) -> PadConfig {
        PadConfig {
            chord_type: (!self.follow).then_some(self.chord_type),
            voices: self.voices.clamp(1, MAX_VOICES),
            position: self.position.clamp(POSITION_MIN, POSITION_MAX),
            lo: MIN_NOTE,
            hi: MAX_NOTE,
            voicing: self.voicing,
            inversion: self.inversion,
            lead: self.lead,
        }
    }

    pub fn spec(&self) -> PartSpec {
        PartSpec {
            id: PartId::Pad,
            notes: PartNotes::Pad(self.config()),
            rhythm: self.rhythm.to_rhythm(PAD_GATE, false),
            route: self.route,
            muted: self.muted,
            velocity: self.velocity.clamp(1, 127),
        }
    }

    /// Same notes and timing: only mute, route and velocity (sent at once) may differ.
    pub fn same_sound(&self, other: &Self) -> bool {
        *self
            == Self {
                velocity: self.velocity,
                muted: self.muted,
                route: self.route,
                ..*other
            }
    }

    pub fn step_voices(&mut self, steps: i32) {
        self.voices = step_clamped(self.voices as i64, steps, 1, MAX_VOICES as i64) as usize;
    }

    pub fn step_position(&mut self, steps: i32) {
        let v = step_clamped(
            i64::from(self.position),
            steps,
            i64::from(POSITION_MIN),
            i64::from(POSITION_MAX),
        );
        self.position = v as u8;
    }

    pub fn step_velocity(&mut self, steps: i32) {
        self.velocity = step_velocity(self.velocity, steps);
    }
}

/// Parameters of the Bass part.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BassParams {
    pub trigger: BassTrigger,
    pub notes: BassNotes,
    /// Octave of the anchor note (C4 = 60), [`BASS_OCTAVE_MIN`]..=[`BASS_OCTAVE_MAX`].
    pub octave: i32,
    pub rhythm: PartRhythm,
    /// Share of the step the note sounds, in thousandths ([`GATE_MIN`]..=[`GATE_MAX`]).
    pub gate_permille: u16,
    /// Louder note on each beat.
    pub accent: bool,
    pub velocity: u8,
    pub muted: bool,
    pub route: Route,
}

impl Default for BassParams {
    /// The key's root two octaves below middle C, eighth notes with a short gate and accented beats.
    fn default() -> Self {
        Self {
            trigger: BassTrigger::Root,
            notes: BassNotes::Root,
            octave: 2,
            rhythm: PartRhythm::Steps(Rate::Eighth),
            gate_permille: 600,
            accent: true,
            velocity: 100,
            muted: false,
            route: BASS_ROUTE,
        }
    }
}

impl BassParams {
    pub fn config(&self) -> BassConfig {
        BassConfig {
            trigger: self.trigger,
            octave: self.octave.clamp(BASS_OCTAVE_MIN, BASS_OCTAVE_MAX),
            notes: self.notes,
        }
    }

    pub fn spec(&self) -> PartSpec {
        PartSpec {
            id: PartId::Bass,
            notes: PartNotes::Bass(self.config()),
            rhythm: self
                .rhythm
                .to_rhythm(self.gate_permille.clamp(GATE_MIN, GATE_MAX), self.accent),
            route: self.route,
            muted: self.muted,
            velocity: self.velocity.clamp(1, 127),
        }
    }

    /// Same notes and timing: only mute, route, velocity and gate (sent at once) may differ.
    pub fn same_sound(&self, other: &Self) -> bool {
        *self
            == Self {
                velocity: self.velocity,
                muted: self.muted,
                route: self.route,
                gate_permille: self.gate_permille,
                ..*other
            }
    }

    pub fn step_octave(&mut self, steps: i32) {
        let v = step_clamped(
            i64::from(self.octave),
            steps,
            i64::from(BASS_OCTAVE_MIN),
            i64::from(BASS_OCTAVE_MAX),
        );
        self.octave = v as i32;
    }

    pub fn step_gate(&mut self, steps: i32) {
        let v = step_clamped(
            i64::from(self.gate_permille),
            steps.saturating_mul(i32::from(GATE_STEP)),
            i64::from(GATE_MIN),
            i64::from(GATE_MAX),
        );
        self.gate_permille = v as u16;
    }

    pub fn step_velocity(&mut self, steps: i32) {
        self.velocity = step_velocity(self.velocity, steps);
    }
}

/// Parameters of the Arp part (always stepped, the engine refuses a Hold Arp).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArpParams {
    pub pattern: ArpPattern,
    /// Window width in octaves, 1..=4.
    pub octaves: u8,
    /// Lowest note of the window ([`ARP_POSITION_MIN`]..=[`ARP_POSITION_MAX`]); no control yet.
    pub position: u8,
    pub rate: Rate,
    /// Share of the step the note sounds, in thousandths ([`GATE_MIN`]..=[`GATE_MAX`]).
    pub gate_permille: u16,
    /// Louder note on each beat.
    pub accent: bool,
    /// Repeats within a step, 1..=4 (only where the step divides evenly).
    pub ratchet: u8,
    pub restart: ArpRestart,
    /// Every chord change draws a new direction (UP, DOWN, UP-DN, 1-3-2-4) for the cycle.
    pub rnd_dir: bool,
    pub velocity: u8,
    pub muted: bool,
    pub route: Route,
}

impl Default for ArpParams {
    /// Upward over two octaves from middle C, sixteenths at half gate, the cycle restarting with
    /// every chord, accented beats.
    fn default() -> Self {
        Self {
            pattern: ArpPattern::Up,
            octaves: 2,
            position: 60,
            rate: Rate::Sixteenth,
            gate_permille: 500,
            accent: true,
            ratchet: 1,
            restart: ArpRestart::PerChord,
            rnd_dir: false,
            velocity: 90,
            muted: false,
            route: ARP_ROUTE,
        }
    }
}

impl ArpParams {
    /// The chord comes from the progression (`chord_type: None`), so the Arp follows the Pad's type.
    pub fn config(&self) -> ArpConfig {
        ArpConfig {
            pattern: self.pattern,
            position: self.position.clamp(ARP_POSITION_MIN, ARP_POSITION_MAX),
            octaves: self.octaves.clamp(*OCTAVES.start(), *OCTAVES.end()),
            chord_type: None,
            restart: self.restart,
            ratchet: self.ratchet.clamp(*RATCHETS.start(), *RATCHETS.end()),
            rnd_dir: self.rnd_dir,
        }
    }

    pub fn spec(&self) -> PartSpec {
        PartSpec {
            id: PartId::Arp,
            notes: PartNotes::Arp(self.config()),
            rhythm: PartRhythm::Steps(self.rate)
                .to_rhythm(self.gate_permille.clamp(GATE_MIN, GATE_MAX), self.accent),
            route: self.route,
            muted: self.muted,
            velocity: self.velocity.clamp(1, 127),
        }
    }

    /// Same notes and timing: only mute, route, velocity and gate (sent at once) may differ.
    pub fn same_sound(&self, other: &Self) -> bool {
        *self
            == Self {
                velocity: self.velocity,
                muted: self.muted,
                route: self.route,
                gate_permille: self.gate_permille,
                ..*other
            }
    }

    pub fn step_octaves(&mut self, steps: i32) {
        let v = step_clamped(
            i64::from(self.octaves),
            steps,
            i64::from(*OCTAVES.start()),
            i64::from(*OCTAVES.end()),
        );
        self.octaves = v as u8;
    }

    pub fn step_ratchet(&mut self, steps: i32) {
        let v = step_clamped(
            i64::from(self.ratchet),
            steps,
            i64::from(*RATCHETS.start()),
            i64::from(*RATCHETS.end()),
        );
        self.ratchet = v as u8;
    }

    pub fn step_gate(&mut self, steps: i32) {
        let v = step_clamped(
            i64::from(self.gate_permille),
            steps.saturating_mul(i32::from(GATE_STEP)),
            i64::from(GATE_MIN),
            i64::from(GATE_MAX),
        );
        self.gate_permille = v as u16;
    }

    pub fn step_velocity(&mut self, steps: i32) {
        self.velocity = step_velocity(self.velocity, steps);
    }
}

/// Which half of a route a control edits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RouteField {
    Port,
    Channel,
}

/// Everything the window sets: the harmony and the three parts.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Setup {
    pub params: Params,
    pub pad: PadParams,
    pub bass: BassParams,
    pub arp: ArpParams,
}

/// Mute, route, velocity and gate of a part: what is sent at once while playing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PartLive {
    pub muted: bool,
    pub velocity: u8,
    pub route: Route,
    /// Gate as the spec carries it (clamped), thousandths of a step.
    pub gate_permille: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Live {
    pub manual: bool,
    pub pad: PartLive,
    pub bass: PartLive,
    pub arp: PartLive,
}

impl Setup {
    pub fn live(&self) -> Live {
        Live {
            manual: self.params.manual,
            pad: PartLive {
                muted: self.pad.muted,
                velocity: self.pad.velocity.clamp(1, 127),
                route: self.pad.route,
                gate_permille: PAD_GATE,
            },
            bass: PartLive {
                muted: self.bass.muted,
                velocity: self.bass.velocity.clamp(1, 127),
                route: self.bass.route,
                gate_permille: self.bass.gate_permille.clamp(GATE_MIN, GATE_MAX),
            },
            arp: PartLive {
                muted: self.arp.muted,
                velocity: self.arp.velocity.clamp(1, 127),
                route: self.arp.route,
                gate_permille: self.arp.gate_permille.clamp(GATE_MIN, GATE_MAX),
            },
        }
    }

    pub fn route_of(&self, part: PartId) -> Route {
        match part {
            PartId::Pad => self.pad.route,
            PartId::Bass => self.bass.route,
            PartId::Arp => self.arp.route,
        }
    }

    /// Routes of the parts in [`PartId::ALL`] order.
    pub fn routes(&self) -> [Route; 3] {
        PartId::ALL.map(|part| self.route_of(part))
    }

    /// Moves `part` to `route` unless the pair (port, channel) is out of range or taken by
    /// another part; the setup is unchanged on error.
    pub fn set_route(&mut self, part: PartId, route: Route) -> Result<(), RouteError> {
        let mut routes = self.routes();
        routes[PartId::ALL.iter().position(|&p| p == part).unwrap_or(0)] = route;
        validate_routes(&routes, PORT_COUNT)?;
        let [pad, bass, arp] = routes;
        self.pad.route = pad;
        self.bass.route = bass;
        self.arp.route = arp;
        Ok(())
    }

    /// One step of the PORT or KAN control; stops at the ends of the range (no error then).
    pub fn step_route(
        &mut self,
        part: PartId,
        field: RouteField,
        delta: i32,
    ) -> Result<(), RouteError> {
        let mut route = self.route_of(part);
        match field {
            RouteField::Port => {
                let v = step_clamped(route.port as i64, delta, 0, PORT_COUNT as i64 - 1);
                route.port = v as usize;
            }
            RouteField::Channel => {
                let v = step_clamped(i64::from(route.channel), delta, 0, i64::from(MAX_CHANNEL));
                route.channel = v as u8;
            }
        }
        if route == self.route_of(part) {
            return Ok(());
        }
        self.set_route(part, route)
    }
}

/// Do the two setups differ in something that needs a new plan in the engine (everything but the
/// tempo, manual mode, mute, route, velocity and the gate of Bass and Arp)?
pub fn needs_restart(played: &Setup, now: &Setup) -> bool {
    let (p, n) = (&played.params, &now.params);
    p.root != n.root
        || p.scale != n.scale
        || p.clamped_bars() != n.clamped_bars()
        || p.seed != n.seed
        || p.chord_bars != n.chord_bars
        || p.style != n.style
        || p.clamped_complexity() != n.clamped_complexity()
        || p.clamped_tension() != n.clamped_tension()
        || p.clamped_phrase_bars() != n.clamped_phrase_bars()
        || p.ending != n.ending
        || p.clamped_deco() != n.clamped_deco()
        || !played.pad.same_sound(&now.pad)
        || !played.bass.same_sound(&now.bass)
        || !played.arp.same_sound(&now.arp)
}

/// Commands for the parts' mute, route, velocity and gate that changed between `old` and `new`.
/// The route comes first, so a part that moves and is unmuted sounds on its new route.
pub fn live_commands(old: &Live, new: &Live) -> Vec<Cmd> {
    let mut cmds = Vec::new();
    if old.manual != new.manual {
        cmds.push(Cmd::SetManual(new.manual));
    }
    for (part, o, n) in [
        (PartId::Pad, old.pad, new.pad),
        (PartId::Bass, old.bass, new.bass),
        (PartId::Arp, old.arp, new.arp),
    ] {
        if o.route != n.route {
            cmds.push(Cmd::SetRoute {
                part,
                route: n.route,
            });
        }
        if o.muted != n.muted {
            cmds.push(Cmd::SetMute {
                part,
                muted: n.muted,
            });
        }
        if o.velocity != n.velocity {
            cmds.push(Cmd::SetVelocity {
                part,
                velocity: n.velocity,
            });
        }
        if o.gate_permille != n.gate_permille {
            cmds.push(Cmd::SetGate {
                part,
                gate_permille: n.gate_permille,
            });
        }
    }
    cmds
}

/// Why a plan could not be built.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlanError {
    /// A part cannot be rendered for this key (its notes leave the MIDI range).
    Render(PartId),
    Route(RouteError),
}

impl PlanError {
    pub fn message(&self) -> String {
        match self {
            PlanError::Render(PartId::Pad) => Msg::ErrPadRange,
            PlanError::Render(PartId::Bass) => Msg::ErrBassRange,
            PlanError::Render(PartId::Arp) => Msg::ErrArpRange,
            PlanError::Route(RouteError::Duplicate(_)) => Msg::ErrDuplicateRoute,
            PlanError::Route(_) => Msg::ErrBadRoute,
        }
        .t()
        .to_string()
    }
}

/// Progression of the harmony with the three parts: `SetBpm` + `StartParts`, labels for the pads.
/// Fails when the routes collide or a part does not render, so that the engine never has to
/// refuse the command.
pub fn build_plan(setup: &Setup) -> Result<Plan, PlanError> {
    validate_routes(&setup.routes(), PORT_COUNT).map_err(PlanError::Route)?;
    let params = &setup.params;
    let key = params.key();
    let mut steps = generate_chords(
        key,
        &GenParams {
            style: params.style,
            bars: params.clamped_bars(),
            complexity: params.clamped_complexity(),
            tension: params.clamped_tension(),
            deco: params.clamped_deco(),
            phrase_bars: params.clamped_phrase_bars(),
            ending: params.ending,
            chord_type: setup.pad.chord_type,
            seed: params.seed,
        },
    );
    if !setup.pad.follow {
        let ty = setup.pad.chord_type;
        steps = steps.iter().map(|s| s.with_type(ty)).collect();
    }
    let labels = progression_labels(key, &steps);
    let progression = Progression { key, steps };
    let parts = vec![setup.pad.spec(), setup.bass.spec(), setup.arp.spec()];
    for spec in &parts {
        spec.render(&progression)
            .ok_or(PlanError::Render(spec.id))?;
    }
    Ok(Plan {
        labels,
        commands: vec![
            bpm_command(params),
            Cmd::SetManual(params.manual),
            Cmd::StartParts {
                parts,
                progression,
                chord_bars: params.chord_bars,
            },
        ],
        bridge: None,
    })
}

/// The plan that replaces the playing `active` setup with `setup`: [`build_plan`], with a bridge
/// ([`BridgeInfo`]) when the key (root or scale) changes in mode [`KeyChange::Bridge`]. The bridge
/// is left out when its parts do not render; the progression itself is the one of a jump.
pub fn build_replace(active: &Setup, setup: &Setup) -> Result<Plan, PlanError> {
    let mut plan = build_plan(setup)?;
    if setup.params.key_change == KeyChange::Bridge {
        plan.bridge = bridge_info(active.params.key(), setup, &plan);
    }
    Ok(plan)
}

fn bridge_info(from: Key, setup: &Setup, plan: &Plan) -> Option<BridgeInfo> {
    let to = setup.params.key();
    let mut chords = bridge(from, to)?;
    if !setup.pad.follow {
        chords = chords.map(|c| c.with_type(setup.pad.chord_type));
    }
    let (parts, target) = plan.commands.iter().find_map(|c| match c {
        Cmd::StartParts {
            parts, progression, ..
        } => Some((parts, progression)),
        _ => None,
    })?;
    let parts: Vec<PartSpec> = parts.iter().map(|&p| bass_on_chord(p)).collect();
    let progression = Progression {
        key: to,
        steps: chords.to_vec(),
    };
    for spec in &parts {
        spec.render(&progression)?;
    }
    let first = *target.steps.first()?;
    let ty = match first.body {
        ChordBody::Scale { ty, .. } => ty,
        ChordBody::Fixed { .. } => setup.pad.chord_type,
    };
    let landing = ChordSpec::scale(0, ty);
    let landed = first.body == landing.body && first.bass.is_none();
    Some(BridgeInfo {
        from,
        to,
        labels: bridge_labels(to, &chords),
        progression,
        parts,
        landing: (!landed).then_some(landing),
        landing_label: chord_label(
            to,
            ChordStep {
                degree: 0,
                chord_type: ty,
            },
        ),
    })
}

/// The part with its Bass (if it is one) anchored on the chord root: the bridge's bass plays the
/// root of each bridge chord, also when the part follows the key root.
fn bass_on_chord(mut spec: PartSpec) -> PartSpec {
    if let PartNotes::Bass(cfg) = &mut spec.notes {
        cfg.trigger = BassTrigger::Chord;
    }
    spec
}

/// Name of a MIDI note with C4 = 60 (`48` -> `C3`).
pub fn note_name(midi: u8) -> String {
    format!(
        "{}{}",
        ROOT_NAMES[usize::from(midi % 12)],
        i32::from(midi / 12) - 1
    )
}

pub fn notes_text(notes: &[u8]) -> String {
    notes
        .iter()
        .map(|&n| note_name(n))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Port and channel as printed on the panel: port 1-based, channel 1-based and two digits.
pub fn port_text(route: Route) -> String {
    format!("{}", route.port + 1)
}

pub fn channel_text(route: Route) -> String {
    format!("{:02}", u16::from(route.channel) + 1)
}

/// What the engine reports about one part, for the display.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PartLine {
    /// MIDI notes of the chord of the current bar.
    pub notes: Vec<u8>,
    pub muted: bool,
    pub velocity: u8,
    pub route: Route,
    pub rhythm: Rhythm,
}

impl From<&PartStatus> for PartLine {
    fn from(s: &PartStatus) -> Self {
        Self {
            notes: s.notes.clone(),
            muted: s.muted,
            velocity: s.velocity,
            route: s.route,
            rhythm: s.rhythm,
        }
    }
}

/// `PartsState` of the engine sorted into the three parts the window knows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PartsView {
    pub pad: Option<PartLine>,
    pub bass: Option<PartLine>,
    pub arp: Option<PartLine>,
    /// Commands the engine refused so far.
    pub rejected: u64,
}

pub fn parts_view(state: &PartsState) -> PartsView {
    let find = |id: PartId| state.parts.iter().find(|p| p.id == id).map(PartLine::from);
    PartsView {
        pad: find(PartId::Pad),
        bass: find(PartId::Bass),
        arp: find(PartId::Arp),
        rejected: state.rejected,
    }
}

/// Longest part line the display shows (monospace columns).
pub const LINE_COLUMNS: usize = 30;

fn line(prefix: &str, body: &str, rhythm: &str) -> String {
    let with_rhythm = format!("{prefix} {body}  {rhythm}");
    if with_rhythm.chars().count() <= LINE_COLUMNS {
        with_rhythm
    } else {
        format!("{prefix} {body}")
    }
}

/// Display line of the Pad: the notes it plays now, `MUTE`, or (stopped) its settings.
pub fn pad_line(live: Option<&PartLine>, pad: &PadParams) -> String {
    match live {
        Some(l) if l.muted => "PAD  MUTE".to_string(),
        Some(l) => line("PAD ", &notes_text(&l.notes), rhythm_label(l.rhythm)),
        None if pad.muted => "PAD  MUTE".to_string(),
        None => line(
            "PAD ",
            &format!(
                "{} {}{}",
                if pad.follow {
                    "FOLLOW".to_string()
                } else {
                    crate::logic::chord_type_label(pad.chord_type).to_uppercase()
                },
                pad.voices,
                Msg::VoiceSuffix.t()
            ),
            pad.rhythm.label(),
        ),
    }
}

/// Display line of the Bass: the notes it plays now, `MUTE`, or (stopped) its settings.
pub fn bass_line(live: Option<&PartLine>, bass: &BassParams) -> String {
    match live {
        Some(l) if l.muted => "BAS  MUTE".to_string(),
        Some(l) => line("BAS ", &notes_text(&l.notes), rhythm_label(l.rhythm)),
        None if bass.muted => "BAS  MUTE".to_string(),
        None => line(
            "BAS ",
            &format!(
                "{} {}{}",
                trigger_label(bass.trigger),
                Msg::OctAbbrev.t(),
                bass.octave
            ),
            bass.rhythm.label(),
        ),
    }
}

/// The distinct notes of an Arp cycle, lowest first, as many as fit in `columns` characters.
fn arp_notes_text(cycle: &[u8], columns: usize) -> String {
    let mut notes = cycle.to_vec();
    notes.sort_unstable();
    notes.dedup();
    let mut text = String::new();
    for n in notes {
        let name = note_name(n);
        let extra = name.chars().count() + usize::from(!text.is_empty());
        if text.chars().count() + extra > columns {
            break;
        }
        if !text.is_empty() {
            text.push(' ');
        }
        text.push_str(&name);
    }
    text
}

/// Display line of the Arp: the notes of the chord it arpeggiates now (distinct, lowest first),
/// `MUTE`, or (stopped) its settings.
pub fn arp_line(live: Option<&PartLine>, arp: &ArpParams) -> String {
    const PREFIX: &str = "ARP ";
    match live {
        Some(l) if l.muted => "ARP  MUTE".to_string(),
        Some(l) => {
            let rhythm = rhythm_label(l.rhythm);
            let room = LINE_COLUMNS - PREFIX.len() - 1;
            let with_rhythm = arp_notes_text(&l.notes, room - rhythm.len() - 2);
            let all = arp_notes_text(&l.notes, room);
            if with_rhythm == all {
                format!("{PREFIX} {all}  {rhythm}")
            } else {
                format!("{PREFIX} {all}")
            }
        }
        None if arp.muted => "ARP  MUTE".to_string(),
        None => line(
            PREFIX,
            &format!(
                "{}{} {}{}{}",
                arp_pattern_label(arp.pattern),
                if arp.rnd_dir { " RND" } else { "" },
                arp.octaves,
                Msg::OctShort.t(),
                if arp.ratchet > 1 {
                    format!(" x{}", arp.ratchet)
                } else {
                    String::new()
                }
            ),
            rate_label(arp.rate),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use impro_core::{
        generate_chords, generate_progression, render_bass, render_pad_progression, ChordBody,
        ChordKind, ChordSpec, Deco, Ending, Key, PitchClass, Scale, Style,
    };
    use impro_engine::{ApplyAt, ChordBars};

    fn setup() -> Setup {
        Setup::default()
    }

    fn start_parts(plan: &Plan) -> (Vec<PartSpec>, Progression, ChordBars) {
        match plan.commands.last().cloned() {
            Some(Cmd::StartParts {
                parts,
                progression,
                chord_bars,
            }) => (parts, progression, chord_bars),
            other => panic!("last command is not StartParts: {other:?}"),
        }
    }

    #[test]
    fn defaults_are_musically_sensible() {
        let s = setup();
        assert_eq!(s.pad.chord_type, ChordType::Seventh);
        assert_eq!((s.pad.voices, s.pad.lead), (4, Lead::Smooth));
        assert_eq!(s.pad.voicing, Voicing::Close);
        assert_eq!(s.pad.rhythm, PartRhythm::Steps(Rate::Bar));
        assert_eq!(
            (s.bass.trigger, s.bass.notes, s.bass.octave),
            (BassTrigger::Root, BassNotes::Root, 2)
        );
        assert_eq!(s.bass.rhythm, PartRhythm::Steps(Rate::Eighth));
        assert_eq!((s.pad.route, s.bass.route), (PAD_ROUTE, BASS_ROUTE));
        assert_eq!((s.pad.route.channel, s.bass.route.channel), (0, 1));
        assert!(!s.pad.muted && !s.bass.muted);
        let a = s.arp;
        assert_eq!(a.pattern, ArpPattern::Up);
        assert_eq!(
            (a.octaves, a.rate, a.gate_permille),
            (2, Rate::Sixteenth, 500)
        );
        assert_eq!((a.velocity, a.muted, a.ratchet), (90, false, 1));
        assert_eq!(a.restart, ArpRestart::PerChord);
        assert_eq!((a.route, a.route.port, a.route.channel), (ARP_ROUTE, 2, 2));
        assert_eq!(s.params.chord_bars, ChordBars::One);
    }

    #[test]
    fn plan_has_three_specs_that_agree_with_the_key() {
        let mut s = setup();
        s.params.root = 7;
        s.params.scale = Scale::Dorian;
        s.params.bars = 6;
        s.params.seed = 42;
        s.params.bpm = 90.0;
        s.params.chord_bars = ChordBars::Two;
        s.params.style = Style::Classic;
        let plan = build_plan(&s).unwrap();
        assert_eq!(plan.labels.len(), 6);
        assert_eq!(plan.commands[0], Cmd::SetBpm(90.0));
        let (parts, progression, chord_bars) = start_parts(&plan);
        let key = Key::new(PitchClass::new(7), Scale::Dorian);
        assert_eq!(progression.key, key);
        assert_eq!(progression.steps.len(), 6);
        let chord_steps = progression.scale_steps().unwrap();
        assert!(chord_steps
            .iter()
            .all(|st| st.chord_type == ChordType::Seventh));
        assert_eq!(chord_bars, ChordBars::Two);
        let ids: Vec<PartId> = parts.iter().map(|p| p.id).collect();
        assert_eq!(ids, [PartId::Pad, PartId::Bass, PartId::Arp]);
        let rendered_pad = render_pad_progression(key, &chord_steps, &s.pad.config()).unwrap();
        let pad_midi: Vec<Vec<u8>> = rendered_pad
            .iter()
            .map(|c| c.iter().map(|n| n.midi()).collect())
            .collect();
        assert_eq!(parts[0].render(&progression), Some(pad_midi));
        let bass_midi: Vec<Vec<u8>> = chord_steps
            .iter()
            .map(|st| {
                render_bass(key, st.degree, st.chord_type, &s.bass.config())
                    .iter()
                    .map(|n| n.midi())
                    .collect()
            })
            .collect();
        assert_eq!(parts[1].render(&progression), Some(bass_midi));
        let arp = parts[2].render(&progression).unwrap();
        assert_eq!(arp.len(), 6);
        for (cycle, step) in arp.iter().zip(&chord_steps) {
            let pcs = impro_core::chord_pitch_classes(key, step.degree, step.chord_type);
            assert!(!cycle.is_empty());
            assert!(cycle.iter().all(|&n| pcs.contains(&PitchClass::new(n))));
            assert!(cycle.iter().all(|&n| (60..84).contains(&n)), "{cycle:?}");
        }
        assert_eq!(plan, build_plan(&s).unwrap(), "deterministic");
    }

    #[test]
    fn plan_carries_rhythm_route_velocity_and_mute_of_each_part() {
        let mut s = setup();
        s.pad.rhythm = PartRhythm::Hold;
        s.pad.velocity = 70;
        s.bass.muted = true;
        s.bass.rhythm = PartRhythm::Steps(Rate::SixteenthTriplet);
        s.bass.gate_permille = 300;
        s.bass.accent = false;
        s.bass.velocity = 90;
        s.arp.rate = Rate::EighthTriplet;
        s.arp.gate_permille = 250;
        s.arp.accent = false;
        s.arp.velocity = 77;
        s.arp.muted = true;
        s.arp.ratchet = 2;
        s.arp.octaves = 3;
        let (parts, _, _) = start_parts(&build_plan(&s).unwrap());
        assert_eq!(parts[0].rhythm, Rhythm::Hold);
        assert_eq!((parts[0].velocity, parts[0].muted), (70, false));
        assert_eq!(parts[0].route, PAD_ROUTE);
        assert_eq!(
            parts[1].rhythm,
            Rhythm::Steps {
                rate: Rate::SixteenthTriplet,
                gate_permille: 300,
                accent: Accent::Flat
            }
        );
        assert_eq!((parts[1].velocity, parts[1].muted), (90, true));
        assert_eq!(parts[1].route, BASS_ROUTE);
        assert_eq!(
            parts[2].rhythm,
            Rhythm::Steps {
                rate: Rate::EighthTriplet,
                gate_permille: 250,
                accent: Accent::Flat
            }
        );
        assert_eq!((parts[2].velocity, parts[2].muted), (77, true));
        assert_eq!(parts[2].route, ARP_ROUTE);
        assert!(matches!(
            parts[2].notes,
            PartNotes::Arp(c) if c.ratchet == 2 && c.octaves == 3 && c.chord_type.is_none()
        ));
        s.bass.accent = true;
        let (parts, _, _) = start_parts(&build_plan(&s).unwrap());
        assert!(matches!(
            parts[1].rhythm,
            Rhythm::Steps {
                accent: Accent::OnBeat,
                ..
            }
        ));
    }

    #[test]
    fn rhythm_table_maps_labels_to_the_engine_grid() {
        let table = [
            (PartRhythm::Hold, "HOLD", None),
            (PartRhythm::Steps(Rate::Bar), "TAKT", Some(1)),
            (PartRhythm::Steps(Rate::Half), "1/2", Some(2)),
            (PartRhythm::Steps(Rate::Quarter), "1/4", Some(4)),
            (PartRhythm::Steps(Rate::Eighth), "1/8", Some(8)),
            (PartRhythm::Steps(Rate::Sixteenth), "1/16", Some(16)),
            (PartRhythm::Steps(Rate::EighthTriplet), "1/8T", Some(12)),
            (PartRhythm::Steps(Rate::SixteenthTriplet), "1/16T", Some(24)),
        ];
        assert_eq!(table.len(), BASS_RHYTHMS.len());
        for (rhythm, label, steps) in table {
            assert!(BASS_RHYTHMS.contains(&rhythm), "{label}");
            assert_eq!(rhythm.label(), label);
            let r = rhythm.to_rhythm(500, true);
            assert_eq!(rhythm_label(r), label);
            match (r, steps) {
                (Rhythm::Hold, None) => {}
                (Rhythm::Steps { rate, .. }, Some(n)) => assert_eq!(rate.steps_per_bar(), n),
                other => panic!("{other:?}"),
            }
        }
        assert!(PAD_RHYTHMS.iter().all(|r| BASS_RHYTHMS.contains(r)));
    }

    #[test]
    fn every_chord_type_voicing_and_rhythm_builds_in_every_key() {
        for root in 0..12 {
            for scale in Scale::ALL {
                for chord_type in ChordType::ALL {
                    let mut s = setup();
                    s.params.root = root;
                    s.params.scale = scale;
                    s.pad.chord_type = chord_type;
                    for voicing in Voicing::ALL {
                        s.pad.voicing = voicing;
                        for lead in [Lead::Off, Lead::Smooth] {
                            s.pad.lead = lead;
                            let plan = build_plan(&s).unwrap_or_else(|e| {
                                panic!("{root} {scale:?} {chord_type:?} {voicing:?}: {e:?}")
                            });
                            assert!(plan.labels.iter().all(|l| !l.name.contains('?')));
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn pad_chord_type_selects_the_chord_labels() {
        let mut s = setup();
        s.pad.follow = false;
        s.pad.chord_type = ChordType::Sus4;
        let plan = build_plan(&s).unwrap();
        assert!(plan.labels.iter().all(|l| l.name.contains("sus")));
        s.pad.chord_type = ChordType::Ninth;
        let plan = build_plan(&s).unwrap();
        assert!(plan.labels.iter().all(|l| l.name.contains('9')));
    }

    #[test]
    fn routes_table_rejects_same_pair_and_out_of_range() {
        let r = |port, channel| Route { port, channel };
        let table = [
            (r(0, 0), r(1, 1), r(2, 2), true),
            (r(0, 0), r(0, 1), r(0, 2), true),
            (r(0, 3), r(1, 3), r(2, 3), true),
            (r(0, 2), r(0, 2), r(2, 2), false),
            (r(1, 0), r(1, 0), r(2, 2), false),
            (r(0, 0), r(1, 1), r(0, 0), false),
            (r(0, 0), r(1, 1), r(1, 1), false),
            (r(2, 5), r(1, 5), r(2, 5), false),
            (r(3, 0), r(1, 1), r(2, 2), false),
            (r(0, 0), r(1, 1), r(3, 2), false),
            (r(0, 16), r(1, 1), r(2, 2), false),
            (r(0, 0), r(5, 1), r(2, 2), false),
            (r(0, 0), r(1, 1), r(2, 16), false),
        ];
        for (pad, bass, arp, ok) in table {
            let mut s = setup();
            s.pad.route = pad;
            s.bass.route = bass;
            s.arp.route = arp;
            assert_eq!(build_plan(&s).is_ok(), ok, "{pad:?} {bass:?} {arp:?}");
        }
        let mut s = setup();
        s.pad.route = Route {
            port: 1,
            channel: 1,
        };
        let err = build_plan(&s).unwrap_err();
        assert!(matches!(err, PlanError::Route(RouteError::Duplicate(_))));
        assert!(!err.message().is_empty());
        let mut s = setup();
        s.arp.route = s.pad.route;
        assert!(matches!(
            build_plan(&s).unwrap_err(),
            PlanError::Route(RouteError::Duplicate(_))
        ));
    }

    #[test]
    fn step_route_moves_within_range_and_refuses_collisions() {
        let mut s = setup();
        assert_eq!(s.step_route(PartId::Pad, RouteField::Channel, 1), Ok(()));
        assert_eq!(
            s.pad.route,
            Route {
                port: 0,
                channel: 1
            }
        );
        s.step_route(PartId::Pad, RouteField::Channel, -9).unwrap();
        assert_eq!(s.pad.route.channel, 0, "stops at channel 1");
        s.step_route(PartId::Bass, RouteField::Channel, 99).unwrap();
        assert_eq!(s.bass.route.channel, 15);
        s.step_route(PartId::Bass, RouteField::Port, 5).unwrap();
        assert_eq!(s.bass.route.port, PORT_COUNT - 1, "stops at the last port");
        // bass to port 0 channel 15, then pad to channel 15 would collide
        s.step_route(PartId::Bass, RouteField::Port, -9).unwrap();
        assert_eq!(s.bass.route, Route::new(0, 15));
        let before = s.clone();
        let err = s
            .step_route(PartId::Pad, RouteField::Channel, 99)
            .unwrap_err();
        assert!(matches!(err, RouteError::Duplicate(_)));
        assert_eq!(s, before, "refused change leaves the setup alone");
        // the Arp moves like the others and collides with the bass at (0, 15)
        s.step_route(PartId::Arp, RouteField::Channel, 99).unwrap();
        assert_eq!(s.arp.route, Route::new(2, 15));
        assert_eq!(s.route_of(PartId::Arp), s.arp.route);
        let before = s.clone();
        let err = s.step_route(PartId::Arp, RouteField::Port, -9).unwrap_err();
        assert!(matches!(err, RouteError::Duplicate(_)));
        assert_eq!(s, before);
        s.step_route(PartId::Arp, RouteField::Port, -1).unwrap();
        assert_eq!(s.arp.route, Route::new(1, 15));
        assert_eq!(
            s.set_route(PartId::Arp, Route::new(PORT_COUNT, 0)),
            Err(RouteError::UnknownPort(Route::new(PORT_COUNT, 0)))
        );
        assert_eq!(s.set_route(PartId::Pad, Route::new(2, 2)), Ok(()));
        assert_eq!(s.pad.route, Route::new(2, 2));
    }

    #[test]
    fn restart_is_needed_for_the_sound_but_not_for_live_values_or_tempo() {
        let a = setup();
        assert!(!needs_restart(&a, &a));
        let live_only: [fn(&mut Setup); 12] = [
            |s| s.params.bpm = 90.0,
            |s| s.pad.muted = true,
            |s| s.bass.muted = true,
            |s| s.pad.velocity = 30,
            |s| s.bass.velocity = 31,
            |s| s.pad.route.channel = 5,
            |s| s.bass.route.port = 0,
            |s| s.arp.muted = true,
            |s| s.arp.velocity = 20,
            |s| s.arp.route.channel = 9,
            |s| s.bass.gate_permille = 300,
            |s| s.arp.gate_permille = 900,
        ];
        for f in live_only {
            let mut b = a.clone();
            f(&mut b);
            assert!(!needs_restart(&a, &b));
        }
        let sound: [fn(&mut Setup); 26] = [
            |s| s.params.root = 1,
            |s| s.params.scale = Scale::Dorian,
            |s| s.params.bars = 5,
            |s| s.params.seed = 2,
            |s| s.params.chord_bars = ChordBars::Four,
            |s| s.pad.chord_type = ChordType::Sus2,
            |s| s.pad.voices = 3,
            |s| s.pad.position = 60,
            |s| s.pad.voicing = Voicing::Wide,
            |s| s.pad.inversion = Some(1),
            |s| s.pad.lead = Lead::Off,
            |s| s.pad.rhythm = PartRhythm::Hold,
            |s| s.bass.trigger = BassTrigger::Chord,
            |s| s.bass.notes = BassNotes::RootFifth,
            |s| s.bass.octave = 3,
            |s| s.bass.rhythm = PartRhythm::Hold,
            |s| s.bass.accent = false,
            |s| {
                s.pad.voices = 2;
                s.bass.octave = 1;
            },
            |s| s.params.bars = 99,
            |s| s.arp.pattern = ArpPattern::Down,
            |s| s.arp.octaves = 3,
            |s| s.arp.position = 48,
            |s| s.arp.rate = Rate::Eighth,
            |s| s.arp.accent = false,
            |s| s.arp.ratchet = 2,
            |s| s.arp.restart = ArpRestart::Free,
        ];
        for (i, f) in sound.iter().enumerate() {
            let mut b = a.clone();
            f(&mut b);
            assert!(needs_restart(&a, &b), "case {i}");
        }
        let mut clamped = a.clone();
        clamped.params.bars = 99;
        let mut max = a.clone();
        max.params.bars = 16;
        assert!(!needs_restart(&clamped, &max), "bars clamp to 16");
    }

    #[test]
    fn gate_is_live_for_every_part_and_clamped_like_the_spec() {
        use impro_engine::Rhythm;
        let a = setup().live();
        // (edit, part, gate the engine must get)
        type Edit = fn(&mut Setup);
        let table: [(Edit, PartId, u16); 5] = [
            (|s| s.bass.gate_permille = 300, PartId::Bass, 300),
            (|s| s.arp.gate_permille = 900, PartId::Arp, 900),
            (|s| s.bass.gate_permille = 5000, PartId::Bass, GATE_MAX),
            (|s| s.arp.gate_permille = 1, PartId::Arp, GATE_MIN),
            (|s| s.arp.gate_permille = 250, PartId::Arp, 250),
        ];
        for (edit, part, gate) in table {
            let mut s = setup();
            edit(&mut s);
            assert_eq!(
                live_commands(&a, &s.live()),
                [Cmd::SetGate {
                    part,
                    gate_permille: gate
                }],
                "{part:?} {gate}"
            );
            let spec = match part {
                PartId::Bass => s.bass.spec(),
                _ => s.arp.spec(),
            };
            assert!(
                matches!(spec.rhythm, Rhythm::Steps { gate_permille, .. } if gate_permille == gate),
                "the live gate is the one the spec would carry: {part:?} {gate}"
            );
        }
        // the Pad's gate is a constant: nothing to send, and the live value is that constant
        assert_eq!(a.pad.gate_permille, PAD_GATE);
        // mute, route, velocity first, then the gate, per part
        let mut s = setup();
        s.arp.gate_permille = 900;
        s.arp.velocity = 40;
        s.arp.muted = true;
        assert_eq!(
            live_commands(&a, &s.live()),
            [
                Cmd::SetMute {
                    part: PartId::Arp,
                    muted: true
                },
                Cmd::SetVelocity {
                    part: PartId::Arp,
                    velocity: 40
                },
                Cmd::SetGate {
                    part: PartId::Arp,
                    gate_permille: 900
                },
            ]
        );
    }

    #[test]
    fn live_commands_cover_mute_route_and_velocity_of_each_part() {
        let a = setup().live();
        assert!(live_commands(&a, &a).is_empty());
        let mut s = setup();
        s.pad.muted = true;
        s.bass.velocity = 64;
        assert_eq!(
            live_commands(&a, &s.live()),
            [
                Cmd::SetMute {
                    part: PartId::Pad,
                    muted: true
                },
                Cmd::SetVelocity {
                    part: PartId::Bass,
                    velocity: 64
                },
            ]
        );
        let mut s = setup();
        s.bass.route = Route {
            port: 0,
            channel: 5,
        };
        s.bass.muted = true;
        assert_eq!(
            live_commands(&a, &s.live()),
            [
                Cmd::SetRoute {
                    part: PartId::Bass,
                    route: s.bass.route
                },
                Cmd::SetMute {
                    part: PartId::Bass,
                    muted: true
                },
            ]
        );
        let mut s = setup();
        s.arp.route = Route::new(2, 7);
        s.arp.muted = true;
        s.arp.velocity = 40;
        s.pad.velocity = 50;
        assert_eq!(
            live_commands(&a, &s.live()),
            [
                Cmd::SetVelocity {
                    part: PartId::Pad,
                    velocity: 50
                },
                Cmd::SetRoute {
                    part: PartId::Arp,
                    route: Route::new(2, 7)
                },
                Cmd::SetMute {
                    part: PartId::Arp,
                    muted: true
                },
                Cmd::SetVelocity {
                    part: PartId::Arp,
                    velocity: 40
                },
            ]
        );
    }

    #[test]
    fn arp_knobs_clamp_and_specs_stay_in_range() {
        let mut a = ArpParams::default();
        a.step_octaves(99);
        assert_eq!(a.octaves, 4);
        a.step_octaves(-99);
        assert_eq!(a.octaves, 1);
        a.step_ratchet(99);
        assert_eq!(a.ratchet, 4);
        a.step_ratchet(-99);
        assert_eq!(a.ratchet, 1);
        a.step_gate(-99);
        assert_eq!(a.gate_permille, GATE_MIN);
        a.step_gate(99);
        assert_eq!(a.gate_permille, GATE_MAX);
        a.step_velocity(-999);
        assert_eq!(a.velocity, 1);
        a.step_velocity(999);
        assert_eq!(a.velocity, 127);
        let wild = ArpParams {
            octaves: 0,
            ratchet: 9,
            position: 3,
            velocity: 0,
            gate_permille: 5000,
            ..ArpParams::default()
        };
        let cfg = wild.config();
        assert_eq!(
            (cfg.octaves, cfg.ratchet, cfg.position),
            (1, 4, ARP_POSITION_MIN)
        );
        assert_eq!(cfg.chord_type, None);
        assert_eq!(wild.spec().velocity, 1);
        assert!(matches!(
            wild.spec().rhythm,
            Rhythm::Steps {
                gate_permille: GATE_MAX,
                ..
            }
        ));
    }

    #[test]
    fn arp_pattern_and_rate_tables_match_the_engine() {
        let labels: Vec<&str> = arp_patterns()
            .iter()
            .map(|p| arp_pattern_label(*p))
            .collect();
        assert_eq!(
            labels,
            ["UP", "DOWN", "UP-DN", "RANDOM", "AKORD", "1-3-2-4"]
        );
        let steps: Vec<u32> = ARP_RATES.iter().map(|r| r.steps_per_bar()).collect();
        assert_eq!(steps, [8, 16, 12, 24]);
        let labels: Vec<&str> = ARP_RATES.iter().map(|r| rate_label(*r)).collect();
        assert_eq!(labels, ["1/8", "1/16", "1/8T", "1/16T"]);
        // the engine renders every offered pattern for a seventh chord, and refuses Hold
        let (mut s, key) = (setup(), Key::new(PitchClass::C, Scale::Major));
        for pattern in arp_patterns() {
            s.arp.pattern = pattern;
            let progression =
                Progression::diatonic(key, generate_progression(key, 4, ChordType::Seventh, 1));
            let cycles = s.arp.spec().render(&progression).unwrap();
            assert!(cycles.iter().all(|c| !c.is_empty()), "{pattern:?}");
        }
        let hold = PartSpec {
            rhythm: Rhythm::Hold,
            ..s.arp.spec()
        };
        let progression =
            Progression::diatonic(key, generate_progression(key, 4, ChordType::Seventh, 1));
        assert_eq!(hold.render(&progression), None);
    }

    #[test]
    fn arp_display_line_shows_distinct_notes_mute_or_settings() {
        let s = setup();
        let arp_status = |notes: &[u8], muted| PartLine {
            notes: notes.to_vec(),
            muted,
            velocity: 90,
            route: ARP_ROUTE,
            rhythm: PartRhythm::Steps(Rate::Sixteenth).to_rhythm(500, false),
        };
        assert_eq!(arp_line(None, &s.arp), "ARP  UP 2OKT  1/16");
        let mut a = s.arp;
        a.ratchet = 3;
        a.pattern = ArpPattern::Random;
        assert_eq!(arp_line(None, &a), "ARP  RANDOM 2OKT x3  1/16");
        a.rnd_dir = true;
        assert_eq!(arp_line(None, &a), "ARP  RANDOM RND 2OKT x3  1/16");
        a.muted = true;
        assert_eq!(arp_line(None, &a), "ARP  MUTE");
        let live = arp_status(&[60, 64, 67, 64, 60, 67, 72], false);
        assert_eq!(arp_line(Some(&live), &s.arp), "ARP  C4 E4 G4 C5  1/16");
        assert_eq!(
            arp_line(Some(&arp_status(&[60], true)), &s.arp),
            "ARP  MUTE"
        );
        // many sharp notes never run past the display
        let many: Vec<u8> = (61..=72).collect();
        let text = arp_line(Some(&arp_status(&many, false)), &s.arp);
        assert!(text.chars().count() <= LINE_COLUMNS, "{text}");
        assert!(text.starts_with("ARP  C#4 D4"));
    }

    #[test]
    fn knob_steps_clamp_at_the_ends() {
        let mut p = PadParams::default();
        p.step_voices(99);
        assert_eq!(p.voices, MAX_VOICES);
        p.step_voices(-99);
        assert_eq!(p.voices, 1);
        p.step_position(-999);
        assert_eq!(p.position, POSITION_MIN);
        p.step_position(999);
        assert_eq!(p.position, POSITION_MAX);
        p.step_velocity(-999);
        assert_eq!(p.velocity, 1);
        p.step_velocity(999);
        assert_eq!(p.velocity, 127);
        let mut b = BassParams::default();
        b.step_octave(-9);
        assert_eq!(b.octave, BASS_OCTAVE_MIN);
        b.step_octave(9);
        assert_eq!(b.octave, BASS_OCTAVE_MAX);
        b.step_gate(-99);
        assert_eq!(b.gate_permille, GATE_MIN);
        b.step_gate(1);
        assert_eq!(b.gate_permille, GATE_MIN + GATE_STEP);
        b.step_gate(99);
        assert_eq!(b.gate_permille, GATE_MAX);
        b.step_velocity(-300);
        assert_eq!(b.velocity, 1);
    }

    #[test]
    fn out_of_range_values_are_clamped_in_the_specs() {
        let p = PadParams {
            voices: 0,
            position: 3,
            velocity: 0,
            ..PadParams::default()
        };
        let cfg = p.config();
        assert_eq!((cfg.voices, cfg.position), (1, POSITION_MIN));
        assert_eq!(p.spec().velocity, 1);
        let b = BassParams {
            octave: 40,
            gate_permille: 5000,
            ..BassParams::default()
        };
        assert_eq!(b.config().octave, BASS_OCTAVE_MAX);
        assert!(matches!(
            b.spec().rhythm,
            Rhythm::Steps {
                gate_permille: GATE_MAX,
                ..
            }
        ));
    }

    #[test]
    fn inversion_cycles_through_all_states_and_back() {
        let mut inv = None;
        let mut seen = Vec::new();
        for _ in 0..INVERSIONS.len() {
            inv = next_inversion(inv);
            seen.push(inv);
        }
        assert_eq!(seen, [Some(0), Some(1), Some(2), Some(3), None]);
        assert_eq!(inversion_label(None), "INW AUTO");
        assert_eq!(inversion_label(Some(0)), "INW 0");
        assert_eq!(inversion_label(Some(2)), "INW 2");
    }

    #[test]
    fn note_names_use_c4_equals_60() {
        let table = [
            (60, "C4"),
            (48, "C3"),
            (36, "C2"),
            (61, "C#4"),
            (0, "C-1"),
            (127, "G9"),
        ];
        for (midi, name) in table {
            assert_eq!(note_name(midi), name);
        }
        assert_eq!(notes_text(&[48, 52, 55]), "C3 E3 G3");
    }

    #[test]
    fn route_text_is_one_based() {
        let r = Route {
            port: 1,
            channel: 1,
        };
        assert_eq!(
            (port_text(r).as_str(), channel_text(r).as_str()),
            ("2", "02")
        );
        assert_eq!(channel_text(Route::default()), "01");
    }

    fn status(id: PartId, notes: &[u8], muted: bool, rhythm: Rhythm) -> PartStatus {
        PartStatus {
            id,
            route: match id {
                PartId::Pad => PAD_ROUTE,
                PartId::Bass => BASS_ROUTE,
                PartId::Arp => ARP_ROUTE,
            },
            muted,
            velocity: 80,
            rhythm,
            notes: notes.to_vec(),
        }
    }

    #[test]
    fn parts_view_sorts_engine_parts_and_builds_display_lines() {
        let state = PartsState {
            parts: vec![
                status(
                    PartId::Bass,
                    &[36],
                    false,
                    BASS_RHYTHMS[4].to_rhythm(600, true),
                ),
                status(
                    PartId::Pad,
                    &[55, 59, 60, 64],
                    false,
                    PartRhythm::Steps(Rate::Bar).to_rhythm(900, false),
                ),
            ],
            chord_bars: ChordBars::One,
            rejected: 3,
        };
        let v = parts_view(&state);
        assert_eq!(v.rejected, 3);
        let s = setup();
        assert_eq!(pad_line(v.pad.as_ref(), &s.pad), "PAD  G3 B3 C4 E4  TAKT");
        assert_eq!(bass_line(v.bass.as_ref(), &s.bass), "BAS  C2  1/8");
        let muted = PartsState {
            parts: vec![status(PartId::Bass, &[36], true, Rhythm::Hold)],
            ..PartsState::default()
        };
        let v = parts_view(&muted);
        assert_eq!(bass_line(v.bass.as_ref(), &s.bass), "BAS  MUTE");
        assert_eq!(v.pad, None);
    }

    #[test]
    fn stopped_lines_describe_the_settings_and_fit_the_display() {
        let mut s = setup();
        assert_eq!(pad_line(None, &s.pad), "PAD  FOLLOW 4G  TAKT");
        s.pad.follow = false;
        assert_eq!(pad_line(None, &s.pad), "PAD  SEPTYMA 4G  TAKT");
        assert_eq!(bass_line(None, &s.bass), "BAS  TONACJA OKT.2  1/8");
        let mut m = s.clone();
        m.pad.muted = true;
        assert_eq!(pad_line(None, &m.pad), "PAD  MUTE");
        let eight = PartLine {
            notes: vec![36, 40, 43, 47, 50, 53, 57, 60],
            muted: false,
            velocity: 80,
            route: PAD_ROUTE,
            rhythm: Rhythm::Hold,
        };
        let text = pad_line(Some(&eight), &s.pad);
        assert!(text.chars().count() <= LINE_COLUMNS, "{text}");
        assert!(text.starts_with("PAD  C2 E2 G2"));
    }

    #[test]
    fn replacing_after_editing_both_parts_is_one_command_with_both() {
        let mut s = setup();
        s.pad.follow = false;
        s.pad.chord_type = ChordType::Sus2;
        s.bass.rhythm = PartRhythm::Hold;
        let plan = build_plan(&s).unwrap();
        let Some(Cmd::ReplaceParts { parts, when, .. }) = plan.replace_command(ApplyAt::NextBar)
        else {
            panic!("no ReplaceParts");
        };
        assert_eq!(when, ApplyAt::NextBar);
        assert_eq!(parts.len(), 3);
        assert!(
            matches!(parts[0].notes, PartNotes::Pad(c) if c.chord_type == Some(ChordType::Sus2))
        );
        assert_eq!(parts[1].rhythm, Rhythm::Hold);
        assert_eq!(parts[2].id, PartId::Arp);
    }

    fn start_steps(s: &Setup) -> Vec<impro_core::ChordStep> {
        start_parts(&build_plan(s).unwrap())
            .1
            .scale_steps()
            .unwrap()
    }

    #[test]
    fn defaults_are_pop_eight_bars_loop_and_pad_follows() {
        let s = setup();
        assert_eq!(s.params.style, Style::Pop);
        assert_eq!(s.params.bars, 8);
        assert_eq!(s.params.ending, Ending::Loop);
        assert_eq!(
            (s.params.complexity, s.params.tension, s.params.phrase_bars),
            (3, 5, 4)
        );
        assert!(s.pad.follow);
        assert_eq!(s.pad.config().chord_type, None);
        let forced = PadParams {
            follow: false,
            chord_type: ChordType::Ninth,
            ..s.pad
        };
        assert_eq!(forced.config().chord_type, Some(ChordType::Ninth));
    }

    #[test]
    fn every_style_builds_in_every_key_and_matches_the_generator() {
        for style in crate::logic::STYLES {
            for scale in Scale::ALL {
                for root in 0..12 {
                    for bars in [1, 4, 8, 16] {
                        let mut s = setup();
                        s.params.style = style;
                        s.params.scale = scale;
                        s.params.root = root;
                        s.params.bars = bars;
                        s.params.seed = u64::from(root) * 31 + bars as u64;
                        let plan = build_plan(&s)
                            .unwrap_or_else(|e| panic!("{style:?} {scale:?} {root} {bars}: {e:?}"));
                        assert_eq!(plan.labels.len(), bars);
                        let expected = impro_core::to_steps(&generate_chords(
                            s.params.key(),
                            &GenParams {
                                style,
                                bars,
                                complexity: 3,
                                tension: 5,
                                deco: Deco::default(),
                                phrase_bars: 4,
                                ending: Ending::Loop,
                                chord_type: ChordType::Seventh,
                                seed: s.params.seed,
                            },
                        ))
                        .unwrap();
                        assert_eq!(start_steps(&s), expected, "{style:?} {scale:?} {root}");
                    }
                }
            }
        }
    }

    #[test]
    fn classic_with_follow_is_the_old_progression_of_the_pad_type() {
        for ty in ChordType::ALL {
            for seed in 0..20 {
                let mut s = setup();
                s.params.style = Style::Classic;
                s.params.bars = 6;
                s.params.seed = seed;
                s.pad.chord_type = ty;
                let key = s.params.key();
                assert_eq!(
                    start_steps(&s),
                    generate_progression(key, 6, ty, seed),
                    "{ty:?} {seed}"
                );
            }
        }
    }

    #[test]
    fn pop_uses_more_than_three_chord_types_and_follow_off_forces_one() {
        let mut types = std::collections::HashSet::new();
        for seed in 0..40 {
            let mut s = setup();
            s.params.seed = seed;
            s.params.complexity = 8;
            types.extend(start_steps(&s).iter().map(|st| st.chord_type));
        }
        assert!(types.len() > 3, "{types:?}");
        let mut s = setup();
        s.params.complexity = 8;
        s.pad.follow = false;
        s.pad.chord_type = ChordType::Sixth;
        assert!(start_steps(&s)
            .iter()
            .all(|st| st.chord_type == ChordType::Sixth));
    }

    #[test]
    fn bass_does_not_depend_on_the_chord_type() {
        let mut a = setup();
        a.params.complexity = 9;
        let mut b = a.clone();
        b.pad.follow = false;
        b.pad.chord_type = ChordType::Sus2;
        let render = |s: &Setup| {
            let (parts, progression, _) = start_parts(&build_plan(s).unwrap());
            parts[1].render(&progression).unwrap()
        };
        assert_eq!(render(&a), render(&b));
    }

    #[test]
    fn chord_type_keys_are_dimmed_only_while_the_generator_picks_the_types() {
        let table = [
            (true, Style::Pop, false),
            (true, Style::Modal, false),
            (true, Style::Classic, true),
            (false, Style::Pop, true),
            (false, Style::Modal, true),
            (false, Style::Classic, true),
        ];
        for (follow, style, active) in table {
            let pad = PadParams {
                follow,
                ..PadParams::default()
            };
            assert_eq!(pad.type_keys_active(style), active, "{follow} {style:?}");
        }
    }

    #[test]
    fn follow_toggle_changes_the_progression_types_and_needs_a_restart() {
        let mut played = setup();
        played.params.complexity = 8;
        let mut now = played.clone();
        now.pad.follow = false;
        assert!(needs_restart(&played, &now));
        now.pad.follow = true;
        assert!(!needs_restart(&played, &now));
    }

    #[test]
    fn generator_settings_need_a_restart_like_the_seed() {
        type Edit = fn(&mut Params);
        let edits: [(&str, Edit, bool); 9] = [
            ("style", |p| p.step_style(1), true),
            ("ending", |p| p.step_ending(1), true),
            ("complexity", |p| p.step_complexity(1), true),
            ("tension", |p| p.step_tension(-1), true),
            ("phrase", |p| p.step_phrase_bars(1), true),
            ("seed", |p| p.seed += 1, true),
            ("phrase below range", |p| p.phrase_bars = 1, true),
            ("bpm", |p| p.bpm = 90.0, false),
            ("same style", |p| p.style = Style::Pop, false),
        ];
        for (name, edit, restart) in edits {
            let played = setup();
            let mut now = played.clone();
            edit(&mut now.params);
            assert_eq!(needs_restart(&played, &now), restart, "{name}");
        }
        let mut played = setup();
        played.params.complexity = 10;
        let mut now = played.clone();
        now.params.complexity = 99;
        assert!(!needs_restart(&played, &now), "out of range is clamped");
        now.pad.follow = false;
        assert!(needs_restart(&played, &now));
    }

    #[test]
    fn generator_settings_change_the_progression_only_when_they_should() {
        let base = setup();
        let steps = start_steps(&base);
        for (name, edit) in [
            (
                "style",
                (|p: &mut Params| p.style = Style::Modal) as fn(&mut Params),
            ),
            ("complexity", |p| p.complexity = 10),
            ("tension", |p| p.tension = 10),
            ("ending", |p| p.ending = Ending::Authentic),
        ] {
            let differs = (0..30).any(|seed| {
                let (mut a, mut b) = (base.clone(), base.clone());
                a.params.seed = seed;
                b.params.seed = seed;
                edit(&mut b.params);
                start_steps(&a) != start_steps(&b)
            });
            assert!(differs, "{name}");
        }
        assert_eq!(steps, start_steps(&base), "deterministic");
    }

    fn deco_setup(scale: Scale, root: u8, seed: u64) -> Setup {
        let mut s = setup();
        s.params.scale = scale;
        s.params.root = root;
        s.params.seed = seed;
        s.params.bars = 8;
        s.params.deco = Deco {
            secdom: true,
            amount: 10,
            ..Deco::default()
        };
        s
    }

    #[test]
    fn labels_without_decoration_match_the_scale_chord_labels() {
        for style in crate::logic::STYLES {
            for scale in Scale::ALL {
                for seed in 0..6 {
                    let mut s = setup();
                    s.params.style = style;
                    s.params.scale = scale;
                    s.params.seed = seed;
                    let plan = build_plan(&s).unwrap();
                    let key = s.params.key();
                    let steps = start_steps(&s);
                    let expected: Vec<_> = steps
                        .iter()
                        .map(|st| crate::logic::chord_label(key, *st))
                        .collect();
                    assert_eq!(plan.labels, expected, "{style:?} {scale:?} {seed}");
                }
            }
        }
    }

    #[test]
    fn secondary_dominants_build_for_every_scale_and_key() {
        let mut seen = false;
        for scale in Scale::ALL {
            for root in 0..12 {
                for seed in 0..20 {
                    let s = deco_setup(scale, root, seed);
                    let plan =
                        build_plan(&s).unwrap_or_else(|e| panic!("{scale:?} {root} {seed}: {e:?}"));
                    assert_eq!(plan.labels.len(), 8);
                    seen |= plan.labels.iter().any(|l| l.numeral.contains("V7/"));
                }
            }
        }
        assert!(seen, "no V7/ label in the sample");
    }

    #[test]
    fn follow_off_turns_fixed_chords_into_the_pad_type() {
        let a7 = ChordSpec::fixed(9, ChordKind::Dom7).with_type(ChordType::Triad);
        assert_eq!(a7, ChordSpec::fixed(9, ChordKind::Maj));
        let mut fixed_dom7 = false;
        for seed in 0..40 {
            let mut s = deco_setup(Scale::Major, 0, seed);
            fixed_dom7 |= build_plan(&s)
                .map(|p| {
                    start_parts(&p).1.steps.iter().any(|st| {
                        matches!(
                            st.body,
                            ChordBody::Fixed {
                                kind: ChordKind::Dom7,
                                ..
                            }
                        )
                    })
                })
                .unwrap();
            s.pad.follow = false;
            s.pad.chord_type = ChordType::Triad;
            let plan = build_plan(&s).unwrap();
            for st in &start_parts(&plan).1.steps {
                if let ChordBody::Fixed { kind, .. } = st.body {
                    assert_eq!(kind, kind.with_type(ChordType::Triad), "{seed}");
                    assert_ne!(kind, ChordKind::Dom7);
                }
            }
        }
        assert!(fixed_dom7, "no Dom7 chord to convert in the sample");
    }
}
