#![allow(non_snake_case)]

use impro_vst3::GetPluginFactory;
use nice_plug::wrapper::vst3::vst3::Steinberg::Vst::*;
use nice_plug::wrapper::vst3::vst3::Steinberg::*;
use nice_plug::wrapper::vst3::vst3::{Class, ComPtr, ComWrapper, Interface};
use std::ffi::c_void;
use std::sync::Mutex;
use std::time::Duration;

const STEREO: bool = cfg!(feature = "stereo-out");

#[derive(Default)]
struct EventSink(Mutex<Vec<Event>>);

impl Class for EventSink {
    type Interfaces = (IEventList,);
}

impl IEventListTrait for EventSink {
    unsafe fn getEventCount(&self) -> int32 {
        self.0.lock().unwrap().len() as int32
    }
    unsafe fn getEvent(&self, index: int32, e: *mut Event) -> tresult {
        match self.0.lock().unwrap().get(index as usize) {
            Some(ev) => {
                unsafe { *e = *ev };
                kResultOk
            }
            None => kInvalidArgument,
        }
    }
    unsafe fn addEvent(&self, e: *mut Event) -> tresult {
        self.0.lock().unwrap().push(unsafe { *e });
        kResultOk
    }
}

#[derive(Default)]
struct MemStream(Mutex<(Vec<u8>, usize)>);

impl Class for MemStream {
    type Interfaces = (IBStream,);
}

impl IBStreamTrait for MemStream {
    unsafe fn read(&self, buffer: *mut c_void, num_bytes: int32, num_read: *mut int32) -> tresult {
        let mut guard = self.0.lock().unwrap();
        let (data, pos) = &mut *guard;
        let n = (num_bytes as usize).min(data.len() - *pos);
        unsafe { std::ptr::copy_nonoverlapping(data[*pos..].as_ptr(), buffer as *mut u8, n) };
        *pos += n;
        if !num_read.is_null() {
            unsafe { *num_read = n as int32 };
        }
        kResultOk
    }
    unsafe fn write(
        &self,
        buffer: *mut c_void,
        num_bytes: int32,
        num_written: *mut int32,
    ) -> tresult {
        let mut guard = self.0.lock().unwrap();
        let (data, pos) = &mut *guard;
        let bytes = unsafe { std::slice::from_raw_parts(buffer as *const u8, num_bytes as usize) };
        data.truncate(*pos);
        data.extend_from_slice(bytes);
        *pos = data.len();
        if !num_written.is_null() {
            unsafe { *num_written = num_bytes };
        }
        kResultOk
    }
    unsafe fn seek(&self, pos: int64, mode: int32, result: *mut int64) -> tresult {
        let mut guard = self.0.lock().unwrap();
        let (data, cursor) = &mut *guard;
        let base = match mode {
            0 => 0,
            1 => *cursor as i64,
            _ => data.len() as i64,
        };
        *cursor = (base + pos).clamp(0, data.len() as i64) as usize;
        if !result.is_null() {
            unsafe { *result = *cursor as int64 };
        }
        kResultOk
    }
    unsafe fn tell(&self, pos: *mut int64) -> tresult {
        unsafe { *pos = self.0.lock().unwrap().1 as int64 };
        kResultOk
    }
}

struct ParamQueue {
    id: ParamID,
    offset: i32,
    value: f64,
}

impl Class for ParamQueue {
    type Interfaces = (IParamValueQueue,);
}

impl IParamValueQueueTrait for ParamQueue {
    unsafe fn getParameterId(&self) -> ParamID {
        self.id
    }
    unsafe fn getPointCount(&self) -> int32 {
        1
    }
    unsafe fn getPoint(&self, index: int32, offset: *mut int32, value: *mut ParamValue) -> tresult {
        if index != 0 {
            return kInvalidArgument;
        }
        unsafe {
            *offset = self.offset;
            *value = self.value;
        }
        kResultOk
    }
    unsafe fn addPoint(&self, _: int32, _: ParamValue, _: *mut int32) -> tresult {
        kNotImplemented
    }
}

/// Host parameter changes of one block, one point per parameter.
struct ParamChanges(Vec<ComPtr<IParamValueQueue>>);

impl Class for ParamChanges {
    type Interfaces = (IParameterChanges,);
}

impl IParameterChangesTrait for ParamChanges {
    unsafe fn getParameterCount(&self) -> int32 {
        self.0.len() as int32
    }
    unsafe fn getParameterData(&self, index: int32) -> *mut IParamValueQueue {
        self.0
            .get(index as usize)
            .map_or(std::ptr::null_mut(), |q| q.as_ptr())
    }
    unsafe fn addParameterData(&self, _: *const ParamID, _: *mut int32) -> *mut IParamValueQueue {
        std::ptr::null_mut()
    }
}

const SR: f64 = 48_000.0;
const TEMPO: f64 = 120.0;
/// Samples per quarter note at 120 BPM and 48 kHz.
const BEAT: u64 = 24_000;
const BAR: u64 = 4 * BEAT;

/// A scripted host transport: position in quarter notes, advanced by every block while playing.
struct Host {
    sample: u64,
    playing: bool,
    pos: f64,
}

impl Host {
    fn at(pos: f64) -> Host {
        Host {
            sample: 0,
            playing: true,
            pos,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Out {
    Note {
        on: bool,
        sample: u64,
        offset: i32,
        channel: i16,
        pitch: i16,
    },
    Cc {
        sample: u64,
        offset: i32,
        channel: i8,
        cc: u8,
    },
}

impl Out {
    fn note_on(&self) -> Option<(u64, i16, i16)> {
        match *self {
            Out::Note {
                on: true,
                sample,
                channel,
                pitch,
                ..
            } => Some((sample, channel, pitch)),
            _ => None,
        }
    }
}

struct Rig {
    component: ComPtr<IComponent>,
    processor: ComPtr<IAudioProcessor>,
    controller: ComPtr<IEditController>,
}

impl Rig {
    fn new() -> Rig {
        unsafe {
            let factory =
                ComPtr::<IPluginFactory>::from_raw(GetPluginFactory() as *mut IPluginFactory)
                    .expect("factory");
            assert_eq!(factory.countClasses(), 1);
            let mut info: PClassInfo = std::mem::zeroed();
            assert_eq!(factory.getClassInfo(0, &mut info), kResultOk);
            let category: Vec<u8> = info
                .category
                .iter()
                .take_while(|c| **c != 0)
                .map(|c| *c as u8)
                .collect();
            assert_eq!(category, b"Audio Module Class");
            let name: Vec<u8> = info
                .name
                .iter()
                .take_while(|c| **c != 0)
                .map(|c| *c as u8)
                .collect();
            assert_eq!(name, b"Improwizator");

            let mut obj: *mut c_void = std::ptr::null_mut();
            let res = factory.createInstance(
                info.cid.as_ptr(),
                IComponent::IID.as_ptr() as *const _,
                &mut obj,
            );
            assert_eq!(res, kResultOk);
            let component = ComPtr::<IComponent>::from_raw(obj as *mut IComponent).unwrap();
            assert_eq!(component.initialize(std::ptr::null_mut()), kResultOk);
            let processor = component
                .cast::<IAudioProcessor>()
                .expect("IAudioProcessor");
            let controller = component
                .cast::<IEditController>()
                .expect("IEditController");
            Rig {
                component,
                processor,
                controller,
            }
        }
    }

    fn bus_count(&self, media: i32, dir: i32) -> i32 {
        unsafe { self.component.getBusCount(media, dir) }
    }

    fn activate(&self) {
        unsafe {
            let mut none: SpeakerArrangement = SpeakerArr::kEmpty;
            let mut none_out: SpeakerArrangement = SpeakerArr::kEmpty;
            let mut stereo: SpeakerArrangement = SpeakerArr::kStereo;
            let (outs, n_outs) = if STEREO {
                (&mut stereo, 1)
            } else {
                (&mut none_out, 0)
            };
            assert_eq!(
                self.processor
                    .setBusArrangements(&mut none, 0, outs, n_outs),
                kResultOk
            );
            let mut setup = ProcessSetup {
                processMode: ProcessModes_::kRealtime as i32,
                symbolicSampleSize: SymbolicSampleSizes_::kSample32 as i32,
                maxSamplesPerBlock: 4096,
                sampleRate: SR,
            };
            assert_eq!(self.processor.setupProcessing(&mut setup), kResultOk);
            assert_eq!(self.component.setActive(1), kResultOk);
            assert_eq!(self.processor.setProcessing(1), kResultOk);
        }
        // let the builder thread pick up the settings made before activation
        settle();
    }

    /// One block of `frames` at the host position, with optional parameter changes
    /// `(id, normalized)` at offset 0. Advances the host.
    fn process(&self, host: &mut Host, frames: i32, changes: &[(u32, f64)]) -> Vec<Out> {
        self.process_with(host, frames, changes, &[])
    }

    /// Like [`Rig::process`], with `events` in the host's input event list.
    fn process_with(
        &self,
        host: &mut Host,
        frames: i32,
        changes: &[(u32, f64)],
        events: &[Event],
    ) -> Vec<Out> {
        unsafe {
            let input = ComWrapper::new(EventSink(Mutex::new(events.to_vec())));
            let output = ComWrapper::new(EventSink::default());
            let in_ptr = input.to_com_ptr::<IEventList>().unwrap();
            let out_ptr = output.to_com_ptr::<IEventList>().unwrap();
            let queues = changes
                .iter()
                .map(|&(id, value)| {
                    ComWrapper::new(ParamQueue {
                        id,
                        offset: 0,
                        value,
                    })
                    .to_com_ptr::<IParamValueQueue>()
                    .unwrap()
                })
                .collect();
            let params = ComWrapper::new(ParamChanges(queues));
            let params_ptr = params.to_com_ptr::<IParameterChanges>().unwrap();
            let mut ctx: ProcessContext = std::mem::zeroed();
            // The flag constants are u32 on Linux/macOS but i32 on Windows.
            ctx.state = (ProcessContext_::StatesAndFlags_::kTempoValid
                | ProcessContext_::StatesAndFlags_::kProjectTimeMusicValid
                | ProcessContext_::StatesAndFlags_::kBarPositionValid
                | ProcessContext_::StatesAndFlags_::kTimeSigValid
                | if host.playing {
                    ProcessContext_::StatesAndFlags_::kPlaying
                } else {
                    0
                }) as _;
            ctx.tempo = TEMPO;
            ctx.sampleRate = SR;
            ctx.projectTimeMusic = host.pos;
            ctx.barPositionMusic = (host.pos / 4.0).floor() * 4.0;
            ctx.timeSigNumerator = 4;
            ctx.timeSigDenominator = 4;
            let mut data: ProcessData = std::mem::zeroed();
            data.processMode = ProcessModes_::kRealtime as i32;
            data.symbolicSampleSize = SymbolicSampleSizes_::kSample32 as i32;
            data.numSamples = frames;
            data.inputEvents = in_ptr.as_ptr();
            data.outputEvents = out_ptr.as_ptr();
            if !changes.is_empty() {
                data.inputParameterChanges = params_ptr.as_ptr();
            }
            data.processContext = &mut ctx;
            let mut left = vec![1.0f32; frames as usize];
            let mut right = vec![1.0f32; frames as usize];
            let mut channels = [left.as_mut_ptr(), right.as_mut_ptr()];
            let mut bus: AudioBusBuffers = std::mem::zeroed();
            if STEREO {
                bus.numChannels = 2;
                bus.__field0.channelBuffers32 = channels.as_mut_ptr();
                data.numOutputs = 1;
                data.outputs = &mut bus;
            }
            assert_eq!(self.processor.process(&mut data), kResultOk);
            if STEREO {
                assert!(left.iter().chain(right.iter()).all(|x| *x == 0.0));
            }
            let start = host.sample;
            host.sample += frames as u64;
            if host.playing {
                host.pos += f64::from(frames) / SR * TEMPO / 60.0;
            }
            let events = output.0.lock().unwrap();
            let mut last = 0;
            events
                .iter()
                .map(|e| {
                    let offset = e.sampleOffset;
                    assert!((0..frames).contains(&offset), "offset {offset}");
                    assert!(offset >= last, "events out of order");
                    last = offset;
                    let sample = start + offset as u64;
                    match e.r#type as Event_::EventTypes {
                        Event_::EventTypes_::kNoteOnEvent => Out::Note {
                            on: true,
                            sample,
                            offset,
                            channel: e.__field0.noteOn.channel,
                            pitch: e.__field0.noteOn.pitch,
                        },
                        Event_::EventTypes_::kNoteOffEvent => Out::Note {
                            on: false,
                            sample,
                            offset,
                            channel: e.__field0.noteOff.channel,
                            pitch: e.__field0.noteOff.pitch,
                        },
                        Event_::EventTypes_::kLegacyMIDICCOutEvent => Out::Cc {
                            sample,
                            offset,
                            channel: e.__field0.midiCCOut.channel,
                            cc: e.__field0.midiCCOut.controlNumber,
                        },
                        other => panic!("unexpected event type {other}"),
                    }
                })
                .collect()
        }
    }

    fn run(&self, host: &mut Host, blocks: usize, frames: i32) -> Vec<Out> {
        (0..blocks)
            .flat_map(|_| self.process(host, frames, &[]))
            .collect()
    }
}

/// Gives the builder thread time to forward parameter changes and publish a plan.
fn settle() {
    std::thread::sleep(Duration::from_millis(150));
}

#[test]
fn bus_layout_is_event_input_and_output() {
    let rig = Rig::new();
    let audio = MediaTypes_::kAudio as i32;
    let event = MediaTypes_::kEvent as i32;
    let (input, output) = (
        BusDirections_::kInput as i32,
        BusDirections_::kOutput as i32,
    );
    assert_eq!(rig.bus_count(audio, input), 0);
    assert_eq!(rig.bus_count(audio, output), i32::from(STEREO));
    assert_eq!(rig.bus_count(event, output), 1);
    assert_eq!(rig.bus_count(event, input), 1);
}

const FRAMES: i32 = 512;

fn blocks_for(samples: u64) -> usize {
    samples.div_ceil(FRAMES as u64) as usize
}

fn param_id(rig: &Rig, key: &str) -> u32 {
    let spec = impro_plugin::param_by_key(key).expect("table key");
    rig.param(spec.name).id
}

fn normalized(key: &str, value: f64) -> f64 {
    impro_plugin::param_by_key(key)
        .expect("table key")
        .normalize(value)
}

/// Notes sounding after `events`, as (channel, pitch); panics on a NOTE OFF without a NOTE ON.
fn sounding(events: &[Out]) -> Vec<(i16, i16)> {
    let mut active: Vec<(i16, i16)> = Vec::new();
    for e in events {
        if let Out::Note {
            on, channel, pitch, ..
        } = *e
        {
            if on {
                active.push((channel, pitch));
            } else if let Some(i) = active.iter().position(|n| *n == (channel, pitch)) {
                active.swap_remove(i);
            }
        }
    }
    active
}

fn channels_on_at(events: &[Out], at: u64) -> Vec<i16> {
    let mut channels: Vec<i16> = events
        .iter()
        .filter_map(Out::note_on)
        .filter(|(sample, _, _)| *sample == at)
        .map(|(_, channel, _)| channel)
        .collect();
    channels.sort_unstable();
    channels.dedup();
    channels
}

fn first_sample(events: &[Out]) -> Option<u64> {
    events.first().map(|e| match *e {
        Out::Note { sample, .. } | Out::Cc { sample, .. } => sample,
    })
}

#[test]
fn notes_start_on_the_next_bar_with_sample_offsets() {
    let rig = Rig::new();
    rig.activate();
    let mut host = Host::at(2.5);
    let events = rig.run(&mut host, blocks_for(3 * BAR), FRAMES);

    let start = 6 * BEAT / 4; // beat 2.5 -> beat 4
    assert_eq!(first_sample(&events), Some(start));
    let first = events.first().unwrap();
    assert!(
        matches!(first, Out::Note { on: true, offset, .. } if *offset as u64 == start % FRAMES as u64)
    );
    assert_eq!(channels_on_at(&events, start), [0, 1, 2]);
    assert_eq!(channels_on_at(&events, start + BAR), [0, 1, 2]);
    assert!(events.iter().all(|e| !matches!(e, Out::Cc { .. })));
}

#[test]
fn stop_and_reset_silence_every_note() {
    let rig = Rig::new();
    rig.activate();
    let mut host = Host::at(0.0);
    let mut events = rig.run(&mut host, blocks_for(BAR + BAR / 2), FRAMES);
    assert!(!sounding(&events).is_empty());

    host.playing = false;
    let stop = rig.process(&mut host, FRAMES, &[]);
    assert!(stop.iter().all(|e| matches!(
        e,
        Out::Note {
            on: false,
            offset: 0,
            ..
        } | Out::Cc {
            offset: 0,
            cc: 123,
            ..
        }
    )));
    let mut cc: Vec<i8> = stop
        .iter()
        .filter_map(|e| match *e {
            Out::Cc { channel, .. } => Some(channel),
            _ => None,
        })
        .collect();
    cc.sort_unstable();
    assert_eq!(cc, [0, 1, 2]);
    events.extend(stop);
    assert!(sounding(&events).is_empty());
    assert!(rig.run(&mut host, 20, FRAMES).is_empty());

    // a reset (processing switched off and on) while notes sound flushes them in the next block
    host.playing = true;
    let mut events = rig.run(&mut host, blocks_for(BAR + BAR / 2), FRAMES);
    assert!(!sounding(&events).is_empty());
    unsafe {
        assert_eq!(rig.processor.setProcessing(0), kResultOk);
        assert_eq!(rig.processor.setProcessing(1), kResultOk);
    }
    let after = rig.process(&mut host, FRAMES, &[]);
    assert!(after.iter().all(|e| matches!(
        e,
        Out::Note {
            on: false,
            offset: 0,
            ..
        } | Out::Cc {
            offset: 0,
            cc: 123,
            ..
        }
    )));
    events.extend(after);
    assert!(sounding(&events).is_empty());
}

#[test]
fn playing_from_mid_bar_three_starts_on_bar_four() {
    let rig = Rig::new();
    rig.activate();
    let mut host = Host::at(0.0);
    let first = rig.run(&mut host, blocks_for(2 * BAR), FRAMES);
    assert_eq!(first_sample(&first), Some(0));
    host.playing = false;
    rig.run(&mut host, 4, FRAMES);

    host.pos = 10.0;
    host.playing = true;
    let from = host.sample;
    let second = rig.run(&mut host, blocks_for(2 * BAR), FRAMES);
    let start = from + 2 * BEAT; // beat 10 -> beat 12, the start of bar 4
    assert_eq!(first_sample(&second), Some(start));
    assert_eq!(channels_on_at(&second, start), [0, 1, 2]);
}

/// Plays two instances side by side; `edit` is sent to the second one at `at` (sample).
fn diverge(accept: f64, edits: &[(u64, &str, f64)], bars: u64) -> (Vec<Out>, Vec<Out>) {
    let (a, b) = (Rig::new(), Rig::new());
    for rig in [&a, &b] {
        let id = param_id(rig, "accept");
        unsafe {
            assert_eq!(rig.controller.setParamNormalized(id, accept), kResultOk);
        }
        rig.activate();
    }
    let (mut ha, mut hb) = (Host::at(0.0), Host::at(0.0));
    let (mut ea, mut eb) = (Vec::new(), Vec::new());
    for _ in 0..blocks_for(bars * BAR) {
        let changes: Vec<(u32, f64)> = edits
            .iter()
            .filter(|(at, _, _)| (hb.sample..hb.sample + FRAMES as u64).contains(at))
            .map(|(_, key, value)| (param_id(&b, key), normalized(key, *value)))
            .collect();
        ea.extend(a.process(&mut ha, FRAMES, &[]));
        eb.extend(b.process(&mut hb, FRAMES, &changes));
        if !changes.is_empty() {
            settle();
        }
    }
    (ea, eb)
}

fn first_difference(a: &[Out], b: &[Out]) -> Option<u64> {
    let i = a.iter().zip(b).position(|(x, y)| x != y)?;
    first_sample(&a[i..])
}

#[test]
fn key_change_enters_at_the_next_bar_in_bar_mode() {
    let change = BAR + BAR / 4;
    let (a, b) = diverge(normalized("accept", 0.0), &[(change, "key", 5.0)], 4);
    assert_eq!(first_difference(&a, &b), Some(2 * BAR));
    assert_eq!(channels_on_at(&b, 2 * BAR), [0, 1, 2]);
}

#[test]
fn key_change_waits_for_apply_in_apply_mode() {
    let change = BAR + BAR / 4;
    let apply = 5 * BAR + BAR / 4;
    let edits = [
        (change, "key", 5.0),
        (apply, "trigger.apply", 1.0),
        (apply + BAR / 4, "trigger.apply", 0.0),
    ];
    let (a, b) = diverge(normalized("accept", 2.0), &edits, 24);
    let first = first_difference(&a, &b).expect("Apply changes the notes");
    assert!(first > apply, "changed at {first}, before Apply at {apply}");
    assert_eq!(first % BAR, 0, "changed at {first}, not on a bar boundary");
}

struct Info {
    id: u32,
    title: String,
    steps: i32,
    flags: i32,
}

impl Rig {
    /// The visible parameters; with MIDI input nice-plug adds hidden ones for CC, pressure and bend.
    fn parameters(&self) -> Vec<Info> {
        self.all_parameters()
            .into_iter()
            .filter(|p| p.flags & ParameterInfo_::ParameterFlags_::kIsHidden == 0)
            .collect()
    }

    fn all_parameters(&self) -> Vec<Info> {
        unsafe {
            (0..self.controller.getParameterCount())
                .map(|i| {
                    let mut info: ParameterInfo = std::mem::zeroed();
                    assert_eq!(self.controller.getParameterInfo(i, &mut info), kResultOk);
                    let title: Vec<u16> =
                        info.title.iter().copied().take_while(|c| *c != 0).collect();
                    Info {
                        id: info.id,
                        title: String::from_utf16(&title).unwrap(),
                        steps: info.stepCount,
                        flags: info.flags,
                    }
                })
                .collect()
        }
    }

    fn param(&self, title: &str) -> Info {
        self.parameters()
            .into_iter()
            .find(|p| p.title == title)
            .unwrap_or_else(|| panic!("no parameter {title}"))
    }

    fn save(&self) -> Vec<u8> {
        let stream = ComWrapper::new(MemStream::default());
        let ptr = stream.to_com_ptr::<IBStream>().unwrap();
        assert_eq!(unsafe { self.component.getState(ptr.as_ptr()) }, kResultOk);
        let bytes = stream.0.lock().unwrap().0.clone();
        bytes
    }

    fn load(&self, bytes: Vec<u8>) {
        let stream = ComWrapper::new(MemStream(Mutex::new((bytes, 0))));
        let ptr = stream.to_com_ptr::<IBStream>().unwrap();
        assert_eq!(unsafe { self.component.setState(ptr.as_ptr()) }, kResultOk);
    }
}

#[test]
fn controller_lists_all_parameters() {
    let rig = Rig::new();
    let params = rig.parameters();
    assert_eq!(params.len(), impro_plugin::PARAMS.len());
    assert_eq!(params.len(), 62);
    let voices = rig.param("Pad Voices");
    assert_eq!(voices.steps, 7);
    assert_ne!(
        voices.flags & ParameterInfo_::ParameterFlags_::kCanAutomate,
        0
    );
    let scale = rig.param("Scale");
    assert_eq!(scale.steps, 6);
    let tempo = rig.param("Tempo (when host has none)");
    assert_eq!(tempo.steps, 0);
    let mut ids: Vec<u32> = params.iter().map(|p| p.id).collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), 62);
    // 16 channels x (128 CC + channel pressure + pitch bend), hidden and read-only
    assert_eq!(rig.all_parameters().len(), 62 + 16 * 130);
}

#[test]
fn host_project_state_round_trips_through_vst3_layer() {
    let a = Rig::new();
    let voices = a.param("Pad Voices");
    let scale = a.param("Scale");
    unsafe {
        assert_eq!(a.controller.setParamNormalized(voices.id, 1.0), kResultOk);
        assert_eq!(
            a.controller.setParamNormalized(scale.id, 2.0 / 6.0),
            kResultOk
        );
    }
    let saved = a.save();
    let text = String::from_utf8(saved.clone()).unwrap();
    assert!(text.contains("impro-state v1"));
    assert!(text.contains("seed=0x"));

    let b = Rig::new();
    unsafe {
        assert!((b.controller.getParamNormalized(voices.id) - 3.0 / 7.0).abs() < 1e-6);
        b.load(saved.clone());
        assert_eq!(b.controller.getParamNormalized(voices.id), 1.0);
        assert!((b.controller.getParamNormalized(scale.id) - 2.0 / 6.0).abs() < 1e-6);
    }

    let edited = text.replace("pad.voices=8", "pad.voices=2");
    assert_ne!(edited, text, "voices max is 8");
    let c = Rig::new();
    c.load(edited.into_bytes());
    unsafe {
        assert!((c.controller.getParamNormalized(voices.id) - 1.0 / 7.0).abs() < 1e-6);
    }
}

#[test]
fn randomize_seed_trigger_reaches_the_saved_state() {
    let rig = Rig::new();
    rig.activate();
    let seed = |rig: &Rig| {
        let text = String::from_utf8(rig.save()).unwrap();
        let line = text.lines().find(|l| l.contains("seed=0x")).unwrap();
        line.to_string()
    };
    let before = seed(&rig);
    let id = param_id(&rig, "trigger.randomize_seed");
    let mut host = Host::at(0.0);
    host.playing = false;
    rig.process(&mut host, FRAMES, &[(id, 1.0)]);
    settle();
    rig.process(&mut host, FRAMES, &[(id, 0.0)]);
    assert_ne!(seed(&rig), before);
}

/// The saved state with its MIDI learn field replaced by `text`.
fn with_learn(state: &[u8], text: &str) -> Vec<u8> {
    let json = String::from_utf8(state.to_vec()).unwrap();
    let at = json.find("\"midi-learn\":").expect("learn field is saved");
    let field = serde_like_string(text);
    format!("{}\"midi-learn\":{field}}}}}", &json[..at]).into_bytes()
}

/// `text` as a JSON string holding a JSON string (the format of a persisted field).
fn serde_like_string(text: &str) -> String {
    let inner = format!("\"{}\"", text.replace('\n', "\\n"));
    format!("\"{}\"", inner.replace('\\', "\\\\").replace('"', "\\\""))
}

#[test]
fn midi_input_moves_learned_parameters_through_the_host_layer() {
    let rig = Rig::new();
    let learn =
        "impro-learn v1\nomni=0\nmap=cc:1:20=pad.voices\nmap=note:3:36=trigger.randomize_seed\n";
    rig.load(with_learn(&rig.save(), learn));
    rig.activate();
    let voices = rig.param("Pad Voices");
    let seed = |rig: &Rig| {
        let text = String::from_utf8(rig.save()).unwrap();
        let at = text.find("seed=0x").expect("seed is saved");
        text[at..at + 23].to_string()
    };
    let before = seed(&rig);
    let mut host = Host::at(0.0);
    host.playing = false;

    // CC 20 on channel 1 arrives as a change of the hidden parameter IMidiMapping names
    let mapping = rig.controller.cast::<IMidiMapping>().expect("IMidiMapping");
    let hidden = |channel: i16, cc: i16| {
        let mut id = 0;
        assert_eq!(
            unsafe { mapping.getMidiControllerAssignment(0, channel, cc, &mut id) },
            kResultOk
        );
        id
    };
    unsafe {
        let start = rig.controller.getParamNormalized(voices.id);
        assert!(start < 1.0);
        rig.process(&mut host, FRAMES, &[(hidden(0, 21), 1.0)]);
        assert_eq!(
            rig.controller.getParamNormalized(voices.id),
            start,
            "unmapped CC"
        );
        rig.process(&mut host, FRAMES, &[(hidden(1, 20), 1.0)]);
        assert_eq!(
            rig.controller.getParamNormalized(voices.id),
            start,
            "other channel"
        );
        rig.process(&mut host, FRAMES, &[(hidden(0, 20), 1.0)]);
        assert_eq!(rig.controller.getParamNormalized(voices.id), 1.0);
    }

    let note_on = |channel: i16, pitch: i16| {
        let mut event: Event = unsafe { std::mem::zeroed() };
        event.r#type = Event_::EventTypes_::kNoteOnEvent as u16;
        event.__field0.noteOn.channel = channel;
        event.__field0.noteOn.pitch = pitch;
        event.__field0.noteOn.velocity = 0.8;
        event.__field0.noteOn.noteId = -1;
        event
    };
    rig.process_with(&mut host, FRAMES, &[], &[note_on(2, 37), note_on(0, 36)]);
    settle();
    assert_eq!(seed(&rig), before, "unmapped notes");
    rig.process_with(&mut host, FRAMES, &[], &[note_on(2, 36)]);
    settle();
    assert_ne!(seed(&rig), before, "the mapped Note On fires the trigger");
}
