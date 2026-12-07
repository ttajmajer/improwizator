//! MIDI learn core: sources, targets, the 1:1 mapping table and message parsing. No I/O.

use impro_engine::{MAX_BPM, MIN_BPM};

use crate::params::{param_by_key, ParamKind, ParamSpec, PARAMS};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SourceKind {
    Cc,
    Note,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Source {
    pub kind: SourceKind,
    pub number: u8,
    pub channel: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Action {
    StartStop,
    Panic,
}

/// Application-level continuous controls that are not host parameters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AppParam {
    Bpm,
}

impl AppParam {
    pub fn range(self) -> (f64, f64) {
        match self {
            AppParam::Bpm => (MIN_BPM, MAX_BPM),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Target {
    Param(&'static str),
    Action(Action),
    App(AppParam),
}

impl Target {
    /// A parameter target for a key present in `PARAMS`.
    pub fn param(key: &str) -> Option<Target> {
        param_by_key(key).map(|p| Target::Param(p.key))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Mapping {
    pub source: Source,
    pub target: Target,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MidiMsg {
    pub kind: SourceKind,
    pub number: u8,
    pub channel: u8,
    pub value: u8,
}

impl MidiMsg {
    pub fn source(&self) -> Source {
        Source {
            kind: self.kind,
            number: self.number,
            channel: self.channel,
        }
    }
}

/// Parses a Control Change or Note On (velocity > 0); everything else is `None`.
pub fn parse_message(bytes: &[u8]) -> Option<MidiMsg> {
    let [status, number, value, ..] = *bytes else {
        return None;
    };
    if number > 127 || value > 127 {
        return None;
    }
    let channel = status & 0x0F;
    let kind = match status & 0xF0 {
        0xB0 => SourceKind::Cc,
        0x90 if value > 0 => SourceKind::Note,
        _ => return None,
    };
    Some(MidiMsg {
        kind,
        number,
        channel,
        value,
    })
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LearnMap {
    mappings: Vec<Mapping>,
}

impl LearnMap {
    pub fn new() -> Self {
        Self::default()
    }

    /// Inserts keeping the table 1:1. Returns the mappings that were displaced
    /// (the one holding the source and the one holding the target, if any).
    pub fn insert(&mut self, mapping: Mapping) -> Vec<Mapping> {
        let mut removed = Vec::new();
        self.mappings.retain(|m| {
            let clash = m.source == mapping.source || m.target == mapping.target;
            if clash {
                removed.push(*m);
            }
            !clash
        });
        self.mappings.push(mapping);
        removed
    }

    pub fn remove_target(&mut self, target: Target) -> bool {
        let n = self.mappings.len();
        self.mappings.retain(|m| m.target != target);
        self.mappings.len() != n
    }

    pub fn remove_source(&mut self, source: Source) -> bool {
        let n = self.mappings.len();
        self.mappings.retain(|m| m.source != source);
        self.mappings.len() != n
    }

    pub fn source_of(&self, target: Target) -> Option<Source> {
        self.mappings
            .iter()
            .find(|m| m.target == target)
            .map(|m| m.source)
    }

    pub fn target_of(&self, source: Source) -> Option<Target> {
        self.mappings
            .iter()
            .find(|m| m.source == source)
            .map(|m| m.target)
    }

    pub fn iter(&self) -> impl Iterator<Item = &Mapping> {
        self.mappings.iter()
    }

    pub fn len(&self) -> usize {
        self.mappings.len()
    }

    pub fn is_empty(&self) -> bool {
        self.mappings.is_empty()
    }

    pub fn clear(&mut self) {
        self.mappings.clear();
    }
}

/// What a resolved message does. `index` is the position in `PARAMS`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Effect {
    SetParam { index: usize, value: f64 },
    Fire { index: usize },
    Toggle { index: usize },
    Act(Action),
    SetApp { param: AppParam, value: f64 },
}

/// Last CC value seen per channel and controller; fixed size, so the audio thread never allocates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CcMemory([[u8; 128]; 16]);

impl Default for CcMemory {
    fn default() -> Self {
        Self([[0; 128]; 16])
    }
}

impl CcMemory {
    pub fn new() -> Self {
        Self::default()
    }

    /// Stores `value` and returns the previous one (0 when none was seen).
    fn replace(&mut self, channel: u8, number: u8, value: u8) -> u8 {
        std::mem::replace(
            &mut self.0[usize::from(channel & 0x0F)][usize::from(number & 0x7F)],
            value,
        )
    }
}

/// Scales a CC value (0..=127) to a parameter value inside `spec.range()`.
pub fn cc_to_value(spec: &ParamSpec, cc: u8) -> f64 {
    scale_kind(&spec.kind, spec.range(), cc)
}

fn scale_kind(kind: &ParamKind, (lo, hi): (f64, f64), cc: u8) -> f64 {
    let cc = f64::from(cc.min(127));
    let value = match *kind {
        ParamKind::Bool => {
            if cc >= 64.0 {
                1.0
            } else {
                0.0
            }
        }
        ParamKind::Trigger => 0.0,
        ParamKind::Int { .. } => (lo + cc / 127.0 * (hi - lo)).round(),
        ParamKind::Enum { labels } => (cc * labels.len() as f64 / 128.0).floor(),
        ParamKind::Float { .. } => lo + cc / 127.0 * (hi - lo),
    };
    value.clamp(lo, hi)
}

impl LearnMap {
    fn find(&self, msg: &MidiMsg, omni: bool) -> Option<Target> {
        self.mappings
            .iter()
            .find(|m| {
                m.source.kind == msg.kind
                    && m.source.number == msg.number
                    && (omni || m.source.channel == msg.channel)
            })
            .map(|m| m.target)
    }

    /// Turns an incoming message into an effect. With `omni` the channel of the source is ignored.
    /// `memory` holds the previous CC values for the 64-crossing of triggers and actions; it is
    /// keyed by the channel of the message and updated for every matched CC.
    pub fn resolve(&self, msg: &MidiMsg, omni: bool, memory: &mut CcMemory) -> Option<Effect> {
        let target = self.find(msg, omni)?;
        let crossed = rising_cross(msg, memory);
        match target {
            Target::Action(action) => match msg.kind {
                SourceKind::Cc => crossed.then_some(Effect::Act(action)),
                SourceKind::Note => Some(Effect::Act(action)),
            },
            Target::App(param) => match msg.kind {
                SourceKind::Cc => {
                    let (lo, hi) = param.range();
                    Some(Effect::SetApp {
                        param,
                        value: lo + f64::from(msg.value.min(127)) / 127.0 * (hi - lo),
                    })
                }
                SourceKind::Note => None,
            },
            Target::Param(key) => {
                let index = PARAMS.iter().position(|p| p.key == key)?;
                param_effect(index, msg, crossed)
            }
        }
    }
}

/// Updates `memory` for a CC and tells whether it crossed 64 upwards; always false for notes.
pub(crate) fn rising_cross(msg: &MidiMsg, memory: &mut CcMemory) -> bool {
    match msg.kind {
        SourceKind::Cc => {
            memory.replace(msg.channel, msg.number, msg.value) < 64 && msg.value >= 64
        }
        SourceKind::Note => false,
    }
}

/// The effect of `msg` on the parameter at `index` in `PARAMS`; `crossed` comes from [`rising_cross`].
pub(crate) fn param_effect(index: usize, msg: &MidiMsg, crossed: bool) -> Option<Effect> {
    let spec = PARAMS.get(index)?;
    match (msg.kind, spec.kind) {
        (SourceKind::Cc, ParamKind::Trigger) => crossed.then_some(Effect::Fire { index }),
        (SourceKind::Cc, _) => Some(Effect::SetParam {
            index,
            value: cc_to_value(spec, msg.value),
        }),
        (SourceKind::Note, ParamKind::Trigger) => Some(Effect::Fire { index }),
        (SourceKind::Note, ParamKind::Bool) => Some(Effect::Toggle { index }),
        (SourceKind::Note, _) => None,
    }
}

/// Why a message was not accepted as a learn source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rejected {
    /// The armed target is continuous (or enum/app) and needs a CC, not a Note On.
    NeedsCc,
}

/// Outcome of feeding a message to an armed [`Learner`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Learned {
    Mapped {
        mapping: Mapping,
        displaced: Vec<Mapping>,
    },
    Rejected(Rejected),
}

/// "Learn armed" state: waits for the next suitable message and binds it to the target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Learner {
    #[default]
    Idle,
    Armed(Target),
}

fn accepts_note(target: Target) -> bool {
    match target {
        Target::Action(_) => true,
        Target::App(_) => false,
        Target::Param(key) => param_by_key(key)
            .is_some_and(|p| matches!(p.kind, ParamKind::Trigger | ParamKind::Bool)),
    }
}

impl Learner {
    pub fn arm(&mut self, target: Target) {
        *self = Learner::Armed(target);
    }

    pub fn cancel(&mut self) {
        *self = Learner::Idle;
    }

    pub fn armed(&self) -> Option<Target> {
        match *self {
            Learner::Idle => None,
            Learner::Armed(t) => Some(t),
        }
    }

    /// `None` when idle (the caller resolves the message normally). When armed, a CC is always
    /// accepted; a Note On only for trigger/bool/action targets, otherwise the learner stays armed.
    pub fn feed(&mut self, msg: &MidiMsg, map: &mut LearnMap) -> Option<Learned> {
        let Learner::Armed(target) = *self else {
            return None;
        };
        if msg.kind == SourceKind::Note && !accepts_note(target) {
            return Some(Learned::Rejected(Rejected::NeedsCc));
        }
        let mapping = Mapping {
            source: msg.source(),
            target,
        };
        let displaced = map.insert(mapping);
        *self = Learner::Idle;
        Some(Learned::Mapped { mapping, displaced })
    }
}

const HEADER: &str = "impro-learn v1";

/// The key a target is saved under (`pad.velocity`, `action.panic`, `app.bpm`).
pub fn target_key(target: Target) -> &'static str {
    match target {
        Target::Param(key) => key,
        Target::Action(Action::StartStop) => "action.start_stop",
        Target::Action(Action::Panic) => "action.panic",
        Target::App(AppParam::Bpm) => "app.bpm",
    }
}

/// The target saved under `key`.
pub fn parse_target(key: &str) -> Option<Target> {
    match key {
        "action.start_stop" => Some(Target::Action(Action::StartStop)),
        "action.panic" => Some(Target::Action(Action::Panic)),
        "app.bpm" => Some(Target::App(AppParam::Bpm)),
        _ => Target::param(key),
    }
}

fn parse_source(text: &str) -> Option<Source> {
    let mut parts = text.split(':');
    let kind = match parts.next()? {
        "cc" => SourceKind::Cc,
        "note" => SourceKind::Note,
        _ => return None,
    };
    let channel = match parts.next()? {
        // `Source` has no wildcard channel; omni is the global `omni=` switch, so `*` loads as channel 1.
        "*" => 0,
        c => c.parse::<u8>().ok().filter(|c| (1..=16).contains(c))? - 1,
    };
    let number = parts.next()?.parse::<u8>().ok().filter(|n| *n <= 127)?;
    if parts.next().is_some() {
        return None;
    }
    Some(Source {
        kind,
        number,
        channel,
    })
}

/// Persisted MIDI learn settings: the mapping table, omni switch and preferred input port.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LearnConfig {
    pub omni: bool,
    pub input: Option<String>,
    pub map: LearnMap,
}

impl LearnConfig {
    pub fn to_text(&self) -> String {
        let mut out = format!("{HEADER}\nomni={}\n", u8::from(self.omni));
        if let Some(input) = &self.input {
            let input = input.replace(['\n', '\r'], " ");
            out.push_str(&format!("input={input}\n"));
        }
        for m in self.map.iter() {
            let kind = match m.source.kind {
                SourceKind::Cc => "cc",
                SourceKind::Note => "note",
            };
            out.push_str(&format!(
                "map={kind}:{}:{}={}\n",
                u32::from(m.source.channel) + 1,
                m.source.number,
                target_key(m.target)
            ));
        }
        out
    }

    /// Tolerant reader: the version line is not enforced and unknown or invalid lines are skipped.
    pub fn from_text(text: &str) -> LearnConfig {
        let mut cfg = LearnConfig::default();
        for line in text.lines() {
            let Some((key, value)) = line.trim().split_once('=') else {
                continue;
            };
            match key.trim() {
                "omni" => match value.trim() {
                    "0" => cfg.omni = false,
                    "1" => cfg.omni = true,
                    _ => {}
                },
                "input" => {
                    cfg.input = (!value.trim().is_empty()).then(|| value.trim().to_string());
                }
                "map" => {
                    let Some((source, target)) = value.trim().rsplit_once('=') else {
                        continue;
                    };
                    if let (Some(source), Some(target)) =
                        (parse_source(source.trim()), parse_target(target.trim()))
                    {
                        cfg.map.insert(Mapping { source, target });
                    }
                }
                _ => {}
            }
        }
        cfg
    }
}

/// Merges consecutive-in-batch CCs of the same source into the last value, at the position of the
/// first occurrence. Note On messages are never merged.
pub fn coalesce(msgs: &mut Vec<MidiMsg>) {
    let mut kept: Vec<MidiMsg> = Vec::with_capacity(msgs.len());
    for msg in msgs.drain(..) {
        if msg.kind == SourceKind::Cc {
            if let Some(prev) = kept
                .iter_mut()
                .find(|k| k.kind == SourceKind::Cc && k.source() == msg.source())
            {
                prev.value = msg.value;
                continue;
            }
        }
        kept.push(msg);
    }
    *msgs = kept;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn src(kind: SourceKind, number: u8, channel: u8) -> Source {
        Source {
            kind,
            number,
            channel,
        }
    }

    fn vel() -> Target {
        Target::param("pad.velocity").expect("key in PARAMS")
    }

    fn map_to(source: Source, target: Target) -> Mapping {
        Mapping { source, target }
    }

    #[test]
    fn parse_cc_and_note() {
        let m = parse_message(&[0xB3, 7, 100]).unwrap();
        assert_eq!(
            (m.kind, m.number, m.channel, m.value),
            (SourceKind::Cc, 7, 3, 100)
        );
        let m = parse_message(&[0x95, 60, 1]).unwrap();
        assert_eq!(
            (m.kind, m.number, m.channel, m.value),
            (SourceKind::Note, 60, 5, 1)
        );
    }

    #[test]
    fn parse_rejects_others() {
        assert!(parse_message(&[0x90, 60, 0]).is_none());
        assert!(parse_message(&[0x80, 60, 64]).is_none());
        assert!(parse_message(&[0xE0, 1, 2]).is_none());
        assert!(parse_message(&[0xF8]).is_none());
        assert!(parse_message(&[0xB0, 7]).is_none());
        assert!(parse_message(&[]).is_none());
        assert!(parse_message(&[0xB0, 128, 5]).is_none());
        assert!(parse_message(&[0xB0, 5, 200]).is_none());
    }

    #[test]
    fn param_target_validates_key() {
        assert!(Target::param("pad.velocity").is_some());
        assert!(Target::param("nope.nothing").is_none());
    }

    #[test]
    fn insert_and_lookup() {
        let mut map = LearnMap::new();
        let s = src(SourceKind::Cc, 1, 0);
        assert!(map.insert(map_to(s, vel())).is_empty());
        assert_eq!(map.target_of(s), Some(vel()));
        assert_eq!(map.source_of(vel()), Some(s));
        assert_eq!(map.len(), 1);
        assert!(map.target_of(src(SourceKind::Cc, 1, 1)).is_none());
    }

    #[test]
    fn source_move_and_target_replace() {
        let mut map = LearnMap::new();
        let a = src(SourceKind::Cc, 1, 0);
        let b = src(SourceKind::Note, 36, 0);
        let panic = Target::Action(Action::Panic);
        let first = map_to(a, vel());
        map.insert(first);
        assert_eq!(map.insert(map_to(a, panic)), vec![first]);
        assert_eq!(map.source_of(vel()), None);
        assert_eq!(map.insert(map_to(b, panic)), vec![map_to(a, panic)]);
        assert_eq!(map.len(), 1);
        assert_eq!(map.target_of(a), None);
        assert_eq!(map.source_of(panic), Some(b));
    }

    #[test]
    fn remove_and_clear() {
        let mut map = LearnMap::new();
        let a = src(SourceKind::Cc, 1, 0);
        map.insert(map_to(a, vel()));
        assert!(!map.remove_source(src(SourceKind::Cc, 2, 0)));
        assert!(map.remove_source(a));
        map.insert(map_to(a, vel()));
        assert!(map.remove_target(vel()));
        assert!(!map.remove_target(vel()));
        map.insert(map_to(a, vel()));
        map.clear();
        assert!(map.is_empty());
        assert_eq!(map.iter().count(), 0);
    }

    fn spec(f: impl Fn(&ParamKind) -> bool) -> (usize, &'static ParamSpec) {
        PARAMS
            .iter()
            .enumerate()
            .find(|(_, p)| f(&p.kind))
            .expect("kind present")
    }

    fn cc(number: u8, channel: u8, value: u8) -> MidiMsg {
        MidiMsg {
            kind: SourceKind::Cc,
            number,
            channel,
            value,
        }
    }

    fn note(number: u8, channel: u8) -> MidiMsg {
        MidiMsg {
            kind: SourceKind::Note,
            number,
            channel,
            value: 100,
        }
    }

    fn learn(source: Source, target: Target) -> LearnMap {
        let mut m = LearnMap::new();
        m.insert(map_to(source, target));
        m
    }

    #[test]
    fn scale_bool_and_edges() {
        let (_, b) = spec(|k| matches!(k, ParamKind::Bool));
        assert_eq!(cc_to_value(b, 0), 0.0);
        assert_eq!(cc_to_value(b, 63), 0.0);
        assert_eq!(cc_to_value(b, 64), 1.0);
        assert_eq!(cc_to_value(b, 127), 1.0);
    }

    #[test]
    fn scale_int_and_float() {
        let (_, i) = spec(|k| matches!(k, ParamKind::Int { .. }));
        let (lo, hi) = i.range();
        assert_eq!(cc_to_value(i, 0), lo);
        assert_eq!(cc_to_value(i, 127), hi);
        let mid = cc_to_value(i, 64);
        assert_eq!(mid, mid.round());
        let (_, f) = spec(|k| matches!(k, ParamKind::Float { .. }));
        let (lo, hi) = f.range();
        assert_eq!(cc_to_value(f, 0), lo);
        assert_eq!(cc_to_value(f, 127), hi);
        let v = cc_to_value(f, 63);
        assert!(v > lo && v < hi);
    }

    #[test]
    fn scale_enum_many_and_single() {
        let (_, e) = spec(|k| matches!(k, ParamKind::Enum { labels } if labels.len() > 2));
        let ParamKind::Enum { labels } = e.kind else {
            unreachable!()
        };
        let n = labels.len() as f64;
        assert_eq!(cc_to_value(e, 0), 0.0);
        assert_eq!(cc_to_value(e, 64), (64.0 * n / 128.0).floor());
        assert_eq!(cc_to_value(e, 127), n - 1.0);
        let one = ParamKind::Enum { labels: &["only"] };
        for c in [0, 63, 64, 127] {
            assert_eq!(scale_kind(&one, (0.0, 0.0), c), 0.0);
        }
    }

    #[test]
    fn scale_always_in_range() {
        for p in PARAMS.iter().filter(|p| p.kind != ParamKind::Trigger) {
            let (lo, hi) = p.range();
            for c in 0..=127u8 {
                let v = cc_to_value(p, c);
                assert!(v >= lo && v <= hi, "{} cc {c} -> {v}", p.key);
            }
        }
    }

    #[test]
    fn resolve_cc_sets_param_and_channel_rules() {
        let (idx, f) = spec(|k| matches!(k, ParamKind::Float { .. }));
        let map = learn(src(SourceKind::Cc, 7, 2), Target::Param(f.key));
        let mut mem = CcMemory::new();
        let want = Some(Effect::SetParam {
            index: idx,
            value: cc_to_value(f, 100),
        });
        assert_eq!(map.resolve(&cc(7, 2, 100), false, &mut mem), want);
        assert_eq!(map.resolve(&cc(7, 3, 100), false, &mut mem), None);
        assert_eq!(map.resolve(&cc(7, 3, 100), true, &mut mem), want);
        assert_eq!(map.resolve(&cc(8, 2, 100), true, &mut mem), None);
    }

    #[test]
    fn resolve_trigger_edge_on_cc() {
        let (index, t) = spec(|k| matches!(k, ParamKind::Trigger));
        let map = learn(src(SourceKind::Cc, 20, 0), Target::Param(t.key));
        let mut mem = CcMemory::new();
        let fire = Some(Effect::Fire { index });
        let mut r = |v| map.resolve(&cc(20, 0, v), false, &mut mem);
        assert_eq!(r(63), None);
        assert_eq!(r(64), fire);
        assert_eq!(r(100), None);
        assert_eq!(r(10), None);
        assert_eq!(r(70), fire);
    }

    #[test]
    fn resolve_action_edge_and_first_value() {
        let map = learn(src(SourceKind::Cc, 21, 0), Target::Action(Action::Panic));
        let mut mem = CcMemory::new();
        let act = Some(Effect::Act(Action::Panic));
        assert_eq!(map.resolve(&cc(21, 0, 127), false, &mut mem), act);
        assert_eq!(map.resolve(&cc(21, 0, 127), false, &mut mem), None);
        assert_eq!(map.resolve(&cc(21, 0, 0), false, &mut mem), None);
        assert_eq!(map.resolve(&cc(21, 0, 64), false, &mut mem), act);
    }

    #[test]
    fn resolve_note_on_per_kind() {
        let mut mem = CcMemory::new();
        let s = src(SourceKind::Note, 36, 0);
        let (ib, b) = spec(|k| matches!(k, ParamKind::Bool));
        let (it, t) = spec(|k| matches!(k, ParamKind::Trigger));
        let cases = [
            (Target::Param(b.key), Some(Effect::Toggle { index: ib })),
            (Target::Param(t.key), Some(Effect::Fire { index: it })),
            (
                Target::Action(Action::StartStop),
                Some(Effect::Act(Action::StartStop)),
            ),
            (
                Target::Param(spec(|k| matches!(k, ParamKind::Int { .. })).1.key),
                None,
            ),
            (
                Target::Param(spec(|k| matches!(k, ParamKind::Float { .. })).1.key),
                None,
            ),
            (
                Target::Param(spec(|k| matches!(k, ParamKind::Enum { .. })).1.key),
                None,
            ),
        ];
        for (target, want) in cases {
            let map = learn(s, target);
            assert_eq!(
                map.resolve(&note(36, 0), false, &mut mem),
                want,
                "{target:?}"
            );
        }
    }

    #[test]
    fn resolve_unmapped_and_kind_mismatch() {
        let map = learn(src(SourceKind::Note, 36, 0), Target::Action(Action::Panic));
        let mut mem = CcMemory::new();
        assert_eq!(map.resolve(&cc(36, 0, 127), true, &mut mem), None);
        assert_eq!(LearnMap::new().resolve(&note(36, 0), true, &mut mem), None);
    }

    #[test]
    fn resolve_app_bpm() {
        let map = learn(src(SourceKind::Cc, 20, 0), Target::App(AppParam::Bpm));
        let mut mem = CcMemory::new();
        let at = |v| {
            Some(Effect::SetApp {
                param: AppParam::Bpm,
                value: MIN_BPM + f64::from(v) / 127.0 * (MAX_BPM - MIN_BPM),
            })
        };
        assert_eq!(map.resolve(&cc(20, 0, 0), false, &mut mem), at(0));
        assert_eq!(map.resolve(&cc(20, 0, 127), false, &mut mem), at(127));
        assert_eq!(map.resolve(&cc(20, 0, 50), false, &mut mem), at(50));
        let map = learn(src(SourceKind::Note, 20, 0), Target::App(AppParam::Bpm));
        assert_eq!(map.resolve(&note(20, 0), false, &mut mem), None);
    }

    fn all_targets() -> Vec<(Target, bool)> {
        let mut v: Vec<(Target, bool)> = PARAMS
            .iter()
            .map(|p| {
                (
                    Target::Param(p.key),
                    matches!(p.kind, ParamKind::Trigger | ParamKind::Bool),
                )
            })
            .collect();
        v.push((Target::Action(Action::StartStop), true));
        v.push((Target::Action(Action::Panic), true));
        v.push((Target::App(AppParam::Bpm), false));
        v
    }

    #[test]
    fn learner_idle_returns_none() {
        let mut l = Learner::default();
        let mut map = LearnMap::new();
        assert_eq!(l.feed(&cc(1, 0, 5), &mut map), None);
        assert_eq!(l.feed(&note(1, 0), &mut map), None);
        assert!(map.is_empty());
        assert_eq!(l.armed(), None);
    }

    #[test]
    fn learner_cc_accepted_for_every_target() {
        for (target, _) in all_targets() {
            let mut l = Learner::Idle;
            let mut map = LearnMap::new();
            l.arm(target);
            assert_eq!(l.armed(), Some(target));
            let got = l.feed(&cc(9, 4, 1), &mut map);
            let mapping = map_to(src(SourceKind::Cc, 9, 4), target);
            assert_eq!(
                got,
                Some(Learned::Mapped {
                    mapping,
                    displaced: vec![]
                })
            );
            assert_eq!(l.armed(), None, "{target:?}");
            assert_eq!(map.target_of(mapping.source), Some(target));
        }
    }

    #[test]
    fn learner_note_only_for_trigger_bool_action() {
        for (target, ok) in all_targets() {
            let mut l = Learner::Armed(target);
            let mut map = LearnMap::new();
            let got = l.feed(&note(36, 0), &mut map).unwrap();
            if ok {
                assert!(matches!(got, Learned::Mapped { .. }), "{target:?}");
                assert_eq!(l.armed(), None);
                assert_eq!(map.len(), 1);
            } else {
                assert_eq!(got, Learned::Rejected(Rejected::NeedsCc), "{target:?}");
                assert_eq!(l.armed(), Some(target));
                assert!(map.is_empty());
            }
        }
    }

    #[test]
    fn learner_rejected_then_cc_succeeds_and_cancel() {
        let mut l = Learner::Idle;
        let mut map = LearnMap::new();
        l.arm(vel());
        assert!(matches!(
            l.feed(&note(36, 0), &mut map),
            Some(Learned::Rejected(_))
        ));
        assert!(matches!(
            l.feed(&cc(1, 0, 1), &mut map),
            Some(Learned::Mapped { .. })
        ));
        l.arm(vel());
        l.cancel();
        assert_eq!(l.feed(&cc(2, 0, 1), &mut map), None);
        assert_eq!(map.len(), 1);
    }

    #[test]
    fn learner_moves_and_replaces() {
        let mut map = LearnMap::new();
        let a = src(SourceKind::Cc, 1, 0);
        let first = map_to(a, vel());
        map.insert(first);
        let panic = Target::Action(Action::Panic);
        let mut l = Learner::Armed(panic);
        let got = l.feed(&cc(1, 0, 9), &mut map);
        assert_eq!(
            got,
            Some(Learned::Mapped {
                mapping: map_to(a, panic),
                displaced: vec![first]
            })
        );
        let mut l = Learner::Armed(panic);
        let b = src(SourceKind::Cc, 2, 0);
        let got = l.feed(&cc(2, 0, 9), &mut map);
        assert_eq!(
            got,
            Some(Learned::Mapped {
                mapping: map_to(b, panic),
                displaced: vec![map_to(a, panic)]
            })
        );
        assert_eq!(map.len(), 1);
    }

    fn lcg(state: &mut u64) -> u64 {
        *state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        *state >> 33
    }

    #[test]
    fn config_round_trip_example() {
        let mut cfg = LearnConfig {
            omni: true,
            input: Some("virtual".into()),
            map: LearnMap::new(),
        };
        cfg.map.insert(map_to(src(SourceKind::Cc, 1, 0), vel()));
        cfg.map.insert(map_to(
            src(SourceKind::Note, 36, 0),
            Target::Action(Action::Panic),
        ));
        cfg.map.insert(map_to(
            src(SourceKind::Cc, 20, 15),
            Target::App(AppParam::Bpm),
        ));
        let text = cfg.to_text();
        assert!(text.starts_with("impro-learn v1\nomni=1\ninput=virtual\n"));
        assert!(text.contains("map=cc:1:1=pad.velocity\n"));
        assert!(text.contains("map=note:1:36=action.panic\n"));
        assert!(text.contains("map=cc:16:20=app.bpm\n"));
        assert_eq!(LearnConfig::from_text(&text), cfg);
    }

    #[test]
    fn config_round_trip_random() {
        let targets = all_targets();
        let mut state = 42u64;
        for _ in 0..200 {
            let mut cfg = LearnConfig {
                omni: lcg(&mut state).is_multiple_of(2),
                input: (lcg(&mut state).is_multiple_of(2))
                    .then(|| format!("port {}", lcg(&mut state) % 9)),
                map: LearnMap::new(),
            };
            for _ in 0..lcg(&mut state) % 12 {
                let kind = if lcg(&mut state).is_multiple_of(2) {
                    SourceKind::Cc
                } else {
                    SourceKind::Note
                };
                let source = src(
                    kind,
                    (lcg(&mut state) % 128) as u8,
                    (lcg(&mut state) % 16) as u8,
                );
                let (target, _) = targets[(lcg(&mut state) as usize) % targets.len()];
                cfg.map.insert(map_to(source, target));
            }
            assert_eq!(LearnConfig::from_text(&cfg.to_text()), cfg);
        }
    }

    #[test]
    fn config_skips_bad_lines() {
        let text = "impro-learn v1\nomni=1\nfoo=bar\nmap=cc:1:74=pad.velocity\n\
            map=cc:1:75=no.such.key\nmap=cc:17:1=pad.velocity\nmap=cc:0:1=pad.velocity\n\
            map=cc:1:200=pad.velocity\nmap=pc:1:1=pad.velocity\nmap=cc:1:2\nnonsense\n\
            map=note:1:36=action.start_stop\nomni=maybe\n";
        let cfg = LearnConfig::from_text(text);
        assert!(cfg.omni);
        assert_eq!(cfg.map.len(), 2);
        assert_eq!(cfg.map.target_of(src(SourceKind::Cc, 74, 0)), Some(vel()));
        assert_eq!(
            cfg.map.target_of(src(SourceKind::Note, 36, 0)),
            Some(Target::Action(Action::StartStop))
        );
    }

    #[test]
    fn config_duplicate_source_last_wins() {
        let cfg = LearnConfig::from_text(
            "map=cc:1:7=pad.velocity\nmap=cc:1:7=action.panic\nmap=cc:2:8=action.panic\n",
        );
        assert_eq!(cfg.map.len(), 1);
        assert_eq!(
            cfg.map.target_of(src(SourceKind::Cc, 8, 1)),
            Some(Target::Action(Action::Panic))
        );
    }

    #[test]
    fn config_empty_and_versions() {
        assert_eq!(LearnConfig::from_text(""), LearnConfig::default());
        assert_eq!(LearnConfig::from_text("garbage"), LearnConfig::default());
        let cfg =
            LearnConfig::from_text("impro-learn v9\nomni=1\ninput=x\nmap=cc:1:7=pad.velocity\n");
        assert!(cfg.omni);
        assert_eq!(cfg.input.as_deref(), Some("x"));
        assert_eq!(cfg.map.len(), 1);
        let no_header = LearnConfig::from_text("map=cc:1:7=pad.velocity\n");
        assert_eq!(no_header.map.len(), 1);
        assert_eq!(LearnConfig::from_text("input=\n").input, None);
    }

    #[test]
    fn config_wildcard_channel_loads_as_channel_one() {
        let cfg = LearnConfig::from_text("map=cc:*:64=action.start_stop\n");
        assert_eq!(
            cfg.map.target_of(src(SourceKind::Cc, 64, 0)),
            Some(Target::Action(Action::StartStop))
        );
    }

    #[test]
    fn coalesce_merges_cc_keeps_order_and_notes() {
        let mut v = vec![
            cc(1, 0, 10),
            note(36, 0),
            cc(2, 0, 5),
            cc(1, 0, 20),
            cc(1, 1, 7),
            note(36, 0),
            cc(1, 0, 30),
            cc(2, 0, 6),
        ];
        coalesce(&mut v);
        assert_eq!(
            v,
            vec![
                cc(1, 0, 30),
                note(36, 0),
                cc(2, 0, 6),
                cc(1, 1, 7),
                note(36, 0)
            ]
        );
        let mut empty = Vec::new();
        coalesce(&mut empty);
        assert!(empty.is_empty());
    }
}
