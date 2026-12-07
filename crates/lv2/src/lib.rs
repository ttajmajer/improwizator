//! Improwizator as an LV2 plugin, with hand-written FFI (no LV2 crates).
//!
//! # Ports
//!
//! | index | port | notes |
//! |---|---|---|
//! | 0 | `transport_in`, atom sequence in | receives the host transport as `time:Position` |
//! | 1 | `midi_out`, atom sequence out | `midi:MidiEvent`s |
//! | 2 + n | control in, one per entry `n` of [`PARAMS`] | symbol = key with `.` as `_` |
//! | 2 + [`PARAMS`]`.len()` | `midi_in`, atom sequence in | `midi:MidiEvent`s for MIDI learn ([`port_midi_in`]) |
//!
//! Port indices are part of the saved host projects: the parameter table is only ever appended
//! to, which keeps every index stable; the MIDI input sits after the last control port, so the
//! indices of all older ports stay as they were (a saved project that knows nothing of it just
//! leaves it unconnected). The Turtle files are generated from the table (see
//! [`ttl`]), so they cannot drift from it. There are no audio ports.
//!
//! # Threads
//!
//! The notes come from the plugin core (`impro-plugin`). Its real-time half, the [`Processor`],
//! runs inside `run`; its non-real-time half, the [`Builder`], lives on a background thread
//! ([`impro_plugin::sync`]) from `instantiate` to `cleanup`. `run` only stores control-port
//! values and trigger edges in atomics ([`AtomicParams`]); the thread forwards them to the
//! builder, which hands new plans to the processor lock-free. Nothing in `run` allocates, locks
//! or blocks.
//!
//! # Control ports and state
//!
//! The host owns the control-port values: a value that changes is stored at the start of the
//! next block and reaches the generator within a few milliseconds; when it takes effect musically
//! depends on the `accept` parameter (next bar, next sequence, or the Apply trigger). A trigger
//! fires on the rising edge of its port, even when the host holds it high for a single block.
//! The blob of the state (`impro-state v1`) is saved and restored through `state:interface`
//! as the property [`STATE_KEY_URI`], of type `atom:String`. It carries everything the ports
//! carry, plus what no port can hold (the seed). The MIDI learn mappings are a second property,
//! [`LEARN_KEY_URI`] (`atom:String`, `LearnConfig` text); a state without it (saved before MIDI
//! learn existed) restores to an empty map. After a restore the blob wins over the port
//! values the host holds at that moment: the ports are only read again once their values change.
//!
//! # MIDI learn
//!
//! CC and Note On arriving on `midi_in` go through the learn table ([`impro_plugin::learn_rt`]),
//! which comes from the saved state ([`LEARN_KEY_URI`]); there is no editor, so nothing can be
//! learned here. A mapped message writes the parameter value into [`AtomicParams`] (a trigger
//! counts an edge), exactly as a changed control port would. The host owns the port values, but
//! the plugin only reads them again when they change, so the MIDI value stands (and is saved)
//! until the host moves that port; a host that rewrites the same port value does not override it.
//! In a block, port changes are applied first and MIDI after them, in event order, so MIDI wins.
//! Messages apply at the start of the block (no sample accuracy). Unmapped messages, other
//! message types and `Act`/`SetApp` targets are ignored.
//!
//! # Transport and MIDI
//!
//! The host transport arrives as `time:Position` objects (merged and applied at the start of the
//! block) and is moved on by the plugin between them. The generator starts on the next host bar
//! boundary, stops with NOTE OFF and CC 123 at offset 0 of the block in which the host stops,
//! and is silent while the host is stopped or sends no transport at all. MIDI that does not fit
//! the output buffer waits in a fixed queue ([`Outbox`]) for the next `run`; the NOTE OFFs of a
//! `deactivate` go out at offset 0 of the next `run`.

pub mod atom;
pub mod transport;
pub mod ttl;

use atom::{Atom, SeqWriter, Urids};
use impro_plugin::learn::{parse_message, CcMemory, Effect, LearnConfig};
use impro_plugin::learn_rt::{process_message, LearnShared, LearnTable};
use impro_plugin::{
    is_rising_edge, AtomicParams, Block, BuilderThread, MidiEvent, Outbox, ParamKind, ParamSource,
    PluginCore, PluginState, Processor, Sent, PARAMS,
};
use std::ffi::{c_char, c_void, CStr};
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use transport::Transport;

pub const PLUGIN_URI: &CStr = c"urn:improwizator:plugin";
/// Name of the shared library inside the bundle.
pub const BINARY_NAME: &str = "improwizator.so";
/// Key of the state property that holds the `impro-state` blob.
pub const STATE_KEY_URI: &CStr = c"urn:improwizator:state";

/// Key of the state property that holds the MIDI learn mappings (`LearnConfig` text).
pub const LEARN_KEY_URI: &CStr = c"urn:improwizator:learn";

pub const PORT_TRANSPORT_IN: u32 = 0;
pub const PORT_MIDI_OUT: u32 = 1;
/// Index of the first control port; parameter `n` of the table is port `PORT_CONTROL_BASE + n`.
pub const PORT_CONTROL_BASE: u32 = 2;

/// Index of the MIDI input port: right after the last control port.
pub fn port_midi_in() -> u32 {
    PORT_CONTROL_BASE + PARAMS.len() as u32
}

/// Number of ports of the plugin.
pub fn port_count() -> u32 {
    port_midi_in() + 1
}

const URID_MAP_URI: &CStr = c"http://lv2plug.in/ns/ext/urid#map";
const STATE_INTERFACE_URI: &CStr = c"http://lv2plug.in/ns/ext/state#interface";

#[repr(C)]
pub struct Feature {
    uri: *const c_char,
    data: *mut c_void,
}

#[repr(C)]
struct UridMap {
    handle: *mut c_void,
    map: unsafe extern "C" fn(*mut c_void, *const c_char) -> u32,
}

#[repr(C)]
pub struct Descriptor {
    uri: *const c_char,
    instantiate: unsafe extern "C" fn(
        *const Descriptor,
        f64,
        *const c_char,
        *const *const Feature,
    ) -> *mut c_void,
    connect_port: unsafe extern "C" fn(*mut c_void, u32, *mut c_void),
    activate: Option<unsafe extern "C" fn(*mut c_void)>,
    run: unsafe extern "C" fn(*mut c_void, u32),
    deactivate: Option<unsafe extern "C" fn(*mut c_void)>,
    cleanup: unsafe extern "C" fn(*mut c_void),
    extension_data: Option<unsafe extern "C" fn(*const c_char) -> *const c_void>,
}

struct SyncDescriptor(Descriptor);
// SAFETY: the descriptor is immutable and only holds a pointer to a 'static C string.
unsafe impl Sync for SyncDescriptor {}

static DESCRIPTOR: SyncDescriptor = SyncDescriptor(Descriptor {
    uri: PLUGIN_URI.as_ptr(),
    instantiate,
    connect_port,
    activate: Some(activate),
    run,
    deactivate: Some(deactivate),
    cleanup,
    extension_data: Some(extension_data),
});

/// `LV2_State_Interface`.
#[repr(C)]
struct StateInterface {
    save:
        unsafe extern "C" fn(*mut c_void, StoreFn, *mut c_void, u32, *const *const Feature) -> u32,
    restore: unsafe extern "C" fn(
        *mut c_void,
        RetrieveFn,
        *mut c_void,
        u32,
        *const *const Feature,
    ) -> u32,
}

struct SyncStateInterface(StateInterface);
// SAFETY: only function pointers.
unsafe impl Sync for SyncStateInterface {}

static STATE_INTERFACE: SyncStateInterface = SyncStateInterface(StateInterface { save, restore });

type StoreFn = unsafe extern "C" fn(*mut c_void, u32, *const c_void, usize, u32, u32) -> u32;
type RetrieveFn =
    unsafe extern "C" fn(*mut c_void, u32, *mut usize, *mut u32, *mut u32) -> *const c_void;

const STATE_SUCCESS: u32 = 0;
const STATE_ERR_UNKNOWN: u32 = 1;
const STATE_ERR_BAD_TYPE: u32 = 2;
const STATE_ERR_NO_PROPERTY: u32 = 5;
const STATE_IS_POD: u32 = 1;
const STATE_IS_PORTABLE: u32 = 2;

struct Instance {
    urids: Urids,
    state_key: u32,
    learn_key: u32,
    rate: f64,
    /// Host-side parameter values, shared with the builder thread.
    params: Arc<AtomicParams>,
    processor: Processor,
    /// Owns the builder; dropped (and joined) in `cleanup`.
    _builder: BuilderThread,
    outbox: Outbox,
    transport: Transport,
    in_port: *const Atom,
    out_port: *mut Atom,
    midi_port: *const Atom,
    /// MIDI learn mappings read by `run`; replaced by `restore` (atomics only).
    learn_table: LearnTable,
    /// Never armed (no editor); `process_message` wants one.
    learn_shared: LearnShared,
    learn_omni: AtomicBool,
    cc_memory: CcMemory,
    /// The mappings as loaded, for `save`. Never touched by `run`.
    learn_config: Mutex<LearnConfig>,
    controls: Vec<*const f32>,
    /// Last port value seen per parameter (the previous value for a trigger).
    seen: Vec<f64>,
    /// A state was restored since the last block: the next block adopts the port values as seen
    /// instead of applying them.
    adopt_ports: bool,
    /// Position of `tempo_fallback` in [`PARAMS`]: the tempo used to move the position on when
    /// the host sends none.
    tempo_fallback: usize,
}

#[no_mangle]
pub extern "C" fn lv2_descriptor(index: u32) -> *const Descriptor {
    if index == 0 {
        &DESCRIPTOR.0
    } else {
        ptr::null()
    }
}

unsafe fn find_urid_map(features: *const *const Feature) -> Option<*const UridMap> {
    if features.is_null() {
        return None;
    }
    let mut i = 0;
    loop {
        let f = *features.add(i);
        if f.is_null() {
            return None;
        }
        if CStr::from_ptr((*f).uri) == URID_MAP_URI && !(*f).data.is_null() {
            return Some((*f).data as *const UridMap);
        }
        i += 1;
    }
}

unsafe extern "C" fn instantiate(
    _descriptor: *const Descriptor,
    rate: f64,
    _bundle_path: *const c_char,
    features: *const *const Feature,
) -> *mut c_void {
    let Some(map) = find_urid_map(features) else {
        return ptr::null_mut();
    };
    let urids = Urids::new(|uri| ((*map).map)((*map).handle, uri.as_ptr()));
    let state_key = ((*map).map)((*map).handle, STATE_KEY_URI.as_ptr());
    let learn_key = ((*map).map)((*map).handle, LEARN_KEY_URI.as_ptr());
    let rate = if rate.is_finite() && rate > 0.0 {
        rate
    } else {
        48_000.0
    };
    let state = PluginState::default();
    let params = Arc::new(AtomicParams::new(&state));
    let (builder, processor) = PluginCore::new(state);
    let Some(thread) = BuilderThread::start(builder, Arc::clone(&params)) else {
        return ptr::null_mut();
    };
    Box::into_raw(Box::new(Instance {
        urids,
        state_key,
        learn_key,
        rate,
        params,
        processor,
        _builder: thread,
        outbox: Outbox::default(),
        transport: Transport::default(),
        in_port: ptr::null(),
        out_port: ptr::null_mut(),
        midi_port: ptr::null(),
        learn_table: LearnTable::new(),
        learn_shared: LearnShared::new(),
        learn_omni: AtomicBool::new(false),
        cc_memory: CcMemory::new(),
        learn_config: Mutex::new(LearnConfig::default()),
        controls: vec![ptr::null(); PARAMS.len()],
        seen: vec![f64::NAN; PARAMS.len()],
        adopt_ports: false,
        tempo_fallback: PARAMS
            .iter()
            .position(|p| p.key == "tempo_fallback")
            .unwrap_or(0),
    })) as *mut c_void
}

unsafe extern "C" fn connect_port(instance: *mut c_void, port: u32, data: *mut c_void) {
    let inst = &mut *(instance as *mut Instance);
    match port {
        PORT_TRANSPORT_IN => inst.in_port = data as *const Atom,
        PORT_MIDI_OUT => inst.out_port = data as *mut Atom,
        p if p == port_midi_in() => inst.midi_port = data as *const Atom,
        p if p >= PORT_CONTROL_BASE => {
            if let Some(slot) = inst.controls.get_mut((p - PORT_CONTROL_BASE) as usize) {
                *slot = data as *const f32;
            }
        }
        _ => {}
    }
}

/// Nothing to prepare: the builder thread runs from `instantiate` to `cleanup`, and the flush
/// of a previous `deactivate` waits in the outbox for the next `run`.
unsafe extern "C" fn activate(_instance: *mut c_void) {}

impl Instance {
    /// Stores changed control-port values and counts trigger edges for the builder thread.
    unsafe fn read_controls(&mut self) {
        let adopt = std::mem::take(&mut self.adopt_ports);
        for (i, spec) in PARAMS.iter().enumerate() {
            let port = self.controls[i];
            if port.is_null() {
                continue;
            }
            let value = f64::from(ptr::read(port));
            let previous = std::mem::replace(&mut self.seen[i], value);
            if adopt {
                continue;
            }
            if spec.kind == ParamKind::Trigger {
                if is_rising_edge(previous, value) {
                    self.params.fire(i);
                }
            } else if value != previous {
                self.params.set_value(i, value);
            }
        }
    }

    /// Applies the MIDI messages of the block through the learn table. Does not allocate.
    unsafe fn read_midi(&mut self) {
        if self.midi_port.is_null() {
            return;
        }
        let omni = self.learn_omni.load(Ordering::Relaxed);
        let (table, shared, params, memory) = (
            &self.learn_table,
            &self.learn_shared,
            &*self.params,
            &mut self.cc_memory,
        );
        atom::for_each_midi(self.midi_port, &self.urids, |bytes| {
            let Some(msg) = parse_message(bytes) else {
                return;
            };
            match process_message(table, shared, omni, memory, &msg) {
                Some(Effect::SetParam { index, value }) => params.set_value(index, value),
                Some(Effect::Toggle { index }) => {
                    let on = params.value(index) >= 0.5;
                    params.set_value(index, if on { 0.0 } else { 1.0 });
                }
                Some(Effect::Fire { index }) => params.fire(index),
                Some(Effect::Act(_) | Effect::SetApp { .. }) | None => {}
            }
        });
    }

    /// Replaces the learn mappings. Not for the audio thread.
    fn load_learn(&self, config: &LearnConfig) {
        if let Ok(mut c) = self.learn_config.lock() {
            c.clone_from(config);
        }
        self.learn_table.load(&config.map);
        self.learn_omni.store(config.omni, Ordering::Relaxed);
    }

    /// Runs the core over one block, delivering its MIDI (and what waited from earlier blocks)
    /// through `send`.
    fn process(&mut self, frames: u32, send: &mut impl FnMut(MidiEvent) -> Sent) {
        let block = Block {
            frames,
            sample_rate: self.rate,
            transport: Some(self.transport.to_core()),
        };
        let outbox = &mut self.outbox;
        outbox.begin_block(send);
        self.processor
            .process_block(&block, &mut |e| outbox.deliver(e, send));
    }
}

unsafe extern "C" fn run(instance: *mut c_void, n_samples: u32) {
    let inst = &mut *(instance as *mut Instance);
    if !inst.in_port.is_null() {
        let position = atom::read_position(inst.in_port, &inst.urids);
        inst.transport.apply(&position);
    }
    inst.read_controls();
    inst.read_midi();
    if inst.out_port.is_null() {
        inst.process(n_samples, &mut |_| Sent::Refused);
    } else {
        let capacity = (*inst.out_port).size;
        let mut w = SeqWriter::begin(inst.out_port, capacity, &inst.urids);
        inst.process(n_samples, &mut |e| {
            if w.push(e.offset, &e.bytes) {
                Sent::Delivered
            } else {
                Sent::Full
            }
        });
        w.finish();
    }
    let fallback = inst.params.value(inst.tempo_fallback);
    inst.transport.advance(n_samples, inst.rate, fallback);
}

/// Silences every sounding note. The LV2 spec only guarantees buffers during `run`, so the NOTE
/// OFFs and CC 123 wait in the outbox and go out at offset 0 of the next `run`.
unsafe extern "C" fn deactivate(instance: *mut c_void) {
    let inst = &mut *(instance as *mut Instance);
    let outbox = &mut inst.outbox;
    inst.processor.deactivate(&mut |e| outbox.queue(e));
}

unsafe extern "C" fn cleanup(instance: *mut c_void) {
    drop(Box::from_raw(instance as *mut Instance));
}

unsafe extern "C" fn extension_data(uri: *const c_char) -> *const c_void {
    if !uri.is_null() && CStr::from_ptr(uri) == STATE_INTERFACE_URI {
        &STATE_INTERFACE.0 as *const StateInterface as *const c_void
    } else {
        ptr::null()
    }
}

/// Stores the blob as a NUL-terminated `atom:String`.
unsafe extern "C" fn save(
    instance: *mut c_void,
    store: StoreFn,
    handle: *mut c_void,
    _flags: u32,
    _features: *const *const Feature,
) -> u32 {
    // may run concurrently with `run`: only the atomics are read
    let inst = &*(instance as *const Instance);
    let mut blob = inst.params.snapshot().to_bytes();
    blob.push(0);
    let status = store(
        handle,
        inst.state_key,
        blob.as_ptr() as *const c_void,
        blob.len(),
        inst.urids.string,
        STATE_IS_POD | STATE_IS_PORTABLE,
    );
    if status != STATE_SUCCESS {
        return status;
    }
    let mut learn = inst
        .learn_config
        .lock()
        .map(|c| c.to_text())
        .unwrap_or_default()
        .into_bytes();
    learn.push(0);
    store(
        handle,
        inst.learn_key,
        learn.as_ptr() as *const c_void,
        learn.len(),
        inst.urids.string,
        STATE_IS_POD | STATE_IS_PORTABLE,
    )
}

unsafe extern "C" fn restore(
    instance: *mut c_void,
    retrieve: RetrieveFn,
    handle: *mut c_void,
    _flags: u32,
    _features: *const *const Feature,
) -> u32 {
    let inst = &mut *(instance as *mut Instance);
    let (mut size, mut ty, mut flags) = (0usize, 0u32, 0u32);
    let learn = retrieve(handle, inst.learn_key, &mut size, &mut ty, &mut flags);
    if !learn.is_null() && ty == inst.urids.string {
        let bytes = std::slice::from_raw_parts(learn as *const u8, size);
        let bytes = bytes.strip_suffix(&[0]).unwrap_or(bytes);
        inst.load_learn(&LearnConfig::from_text(&String::from_utf8_lossy(bytes)));
    } else {
        inst.load_learn(&LearnConfig::default());
    }
    let value = retrieve(handle, inst.state_key, &mut size, &mut ty, &mut flags);
    if value.is_null() {
        return STATE_ERR_NO_PROPERTY;
    }
    if ty != inst.urids.string {
        return STATE_ERR_BAD_TYPE;
    }
    let bytes = std::slice::from_raw_parts(value as *const u8, size);
    let bytes = bytes.strip_suffix(&[0]).unwrap_or(bytes);
    match PluginState::from_bytes(bytes) {
        Ok(state) => {
            inst.params.apply_state(&state);
            inst.adopt_ports = true;
            STATE_SUCCESS
        }
        Err(_) => STATE_ERR_UNKNOWN,
    }
}
