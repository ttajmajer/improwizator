//! Simulated LV2 host: calls `lv2_descriptor(0)` (of the built `.so` through dlopen, or of the
//! crate linked in) and drives the plugin through the C ABI with a hand-made URID map, control
//! ports, atom buffers and state callbacks.

#![allow(dead_code)]

use impro_plugin::{PluginState, PARAMS};
use std::collections::HashMap;
use std::ffi::{c_char, c_void, CStr, CString};
use std::path::PathBuf;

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
    pub uri: *const c_char,
    pub instantiate: unsafe extern "C" fn(
        *const Descriptor,
        f64,
        *const c_char,
        *const *const Feature,
    ) -> *mut c_void,
    pub connect_port: unsafe extern "C" fn(*mut c_void, u32, *mut c_void),
    pub activate: Option<unsafe extern "C" fn(*mut c_void)>,
    pub run: unsafe extern "C" fn(*mut c_void, u32),
    pub deactivate: Option<unsafe extern "C" fn(*mut c_void)>,
    pub cleanup: unsafe extern "C" fn(*mut c_void),
    pub extension_data: Option<unsafe extern "C" fn(*const c_char) -> *const c_void>,
}

#[derive(Default)]
struct Mapper {
    uris: Vec<String>,
}

unsafe extern "C" fn map_uri(handle: *mut c_void, uri: *const c_char) -> u32 {
    let m = &mut *(handle as *mut Mapper);
    let uri = CStr::from_ptr(uri).to_str().unwrap().to_owned();
    match m.uris.iter().position(|u| *u == uri) {
        Some(i) => i as u32 + 1,
        None => {
            m.uris.push(uri);
            m.uris.len() as u32
        }
    }
}

/// Path of the plugin library; `cargo test` does not rebuild a cdylib, so build it (a no-op when
/// current) once per test process and take the path Cargo reports, whatever the target layout.
pub fn plugin_path() -> PathBuf {
    static PATH: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    PATH.get_or_init(|| {
        let mut build = std::process::Command::new(env!("CARGO"));
        build.args(["build", "-p", "impro-lv2", "--message-format=json"]);
        if !cfg!(debug_assertions) {
            build.arg("--release");
        }
        let out = build.output().unwrap();
        assert!(out.status.success(), "building the plugin failed");
        let stdout = String::from_utf8(out.stdout).unwrap();
        let so = stdout
            .lines()
            .filter(|l| l.contains("\"compiler-artifact\""))
            .flat_map(|l| l.split('"'))
            .find(|s| s.ends_with("libimpro_lv2.so"))
            .expect("cargo reported no libimpro_lv2.so");
        PathBuf::from(so)
    })
    .clone()
}

pub fn load() -> *const Descriptor {
    let path = CString::new(plugin_path().to_str().unwrap()).unwrap();
    unsafe {
        let lib = libc::dlopen(path.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL);
        assert!(!lib.is_null(), "dlopen failed");
        let sym = libc::dlsym(lib, c"lv2_descriptor".as_ptr());
        assert!(!sym.is_null(), "no lv2_descriptor symbol");
        let f: extern "C" fn(u32) -> *const Descriptor = std::mem::transmute(sym);
        assert!(f(1).is_null(), "index 1 must be null");
        let d = f(0);
        assert!(!d.is_null());
        d
    }
}

pub const ATOM_STRING: &str = "http://lv2plug.in/ns/ext/atom#String";
pub const BUF_BYTES: usize = 4096;
pub const CONTROL_BASE: u32 = 2;
pub const TIME: &str = "http://lv2plug.in/ns/ext/time#";
pub const STATE_KEY: &str = "urn:improwizator:state";
pub const LEARN_KEY: &str = "urn:improwizator:learn";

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

type StoreFn = unsafe extern "C" fn(*mut c_void, u32, *const c_void, usize, u32, u32) -> u32;
type RetrieveFn =
    unsafe extern "C" fn(*mut c_void, u32, *mut usize, *mut u32, *mut u32) -> *const c_void;

/// What a host keeps for a saved state: key -> (value, type, flags).
pub type Store = HashMap<u32, (Vec<u8>, u32, u32)>;

unsafe extern "C" fn store_fn(
    handle: *mut c_void,
    key: u32,
    value: *const c_void,
    size: usize,
    ty: u32,
    flags: u32,
) -> u32 {
    let store = &mut *(handle as *mut Store);
    let bytes = std::slice::from_raw_parts(value as *const u8, size).to_vec();
    store.insert(key, (bytes, ty, flags));
    0
}

unsafe extern "C" fn retrieve_fn(
    handle: *mut c_void,
    key: u32,
    size: *mut usize,
    ty: *mut u32,
    flags: *mut u32,
) -> *const c_void {
    let store = &*(handle as *const Store);
    match store.get(&key) {
        Some((bytes, t, f)) => {
            *size = bytes.len();
            *ty = *t;
            *flags = *f;
            bytes.as_ptr() as *const c_void
        }
        None => std::ptr::null(),
    }
}

pub fn param_index(key: &str) -> usize {
    PARAMS.iter().position(|p| p.key == key).expect(key)
}

pub struct Host {
    desc: *const Descriptor,
    inst: *mut c_void,
    mapper: Box<Mapper>,
    in_buf: Vec<u64>,
    pub out_buf: Vec<u64>,
    pub out_cap: u32,
    midi_buf: Vec<u64>,
    controls: Vec<f32>,
    seq: u32,
    chunk: u32,
    midi: u32,
}

#[derive(Debug, PartialEq)]
pub struct Ev {
    pub offset: u32,
    pub bytes: Vec<u8>,
}

pub enum Prop {
    F(f32),
    L(i64),
    I(i32),
}

impl Host {
    /// The built plugin library, loaded with dlopen.
    pub fn new(rate: f64) -> Self {
        Self::with_descriptor(load(), rate)
    }

    pub fn with_descriptor(desc: *const Descriptor, rate: f64) -> Self {
        let mut mapper = Box::<Mapper>::default();
        let map = UridMap {
            handle: &mut *mapper as *mut Mapper as *mut c_void,
            map: map_uri,
        };
        let feature = Feature {
            uri: c"http://lv2plug.in/ns/ext/urid#map".as_ptr(),
            data: &map as *const UridMap as *mut c_void,
        };
        let features = [&feature as *const Feature, std::ptr::null()];
        let inst =
            unsafe { ((*desc).instantiate)(desc, rate, c"/tmp".as_ptr(), features.as_ptr()) };
        assert!(!inst.is_null());
        let mut h = Host {
            desc,
            inst,
            mapper,
            in_buf: vec![0; BUF_BYTES / 8],
            out_buf: vec![0; BUF_BYTES / 8],
            out_cap: (BUF_BYTES - 8) as u32,
            midi_buf: vec![0; BUF_BYTES / 8],
            controls: PARAMS.iter().map(|p| p.default as f32).collect(),
            seq: 0,
            chunk: 0,
            midi: 0,
        };
        h.seq = h.urid("http://lv2plug.in/ns/ext/atom#Sequence");
        h.chunk = h.urid("http://lv2plug.in/ns/ext/atom#Chunk");
        h.midi = h.urid("http://lv2plug.in/ns/ext/midi#MidiEvent");
        h.set_input(&[]);
        h.set_midi(&[]);
        unsafe {
            ((*desc).connect_port)(inst, 0, h.in_buf.as_mut_ptr() as *mut c_void);
            ((*desc).connect_port)(inst, 1, h.out_buf.as_mut_ptr() as *mut c_void);
            ((*desc).connect_port)(
                inst,
                CONTROL_BASE + PARAMS.len() as u32,
                h.midi_buf.as_mut_ptr() as *mut c_void,
            );
            for i in 0..PARAMS.len() {
                ((*desc).connect_port)(
                    inst,
                    CONTROL_BASE + i as u32,
                    &mut h.controls[i] as *mut f32 as *mut c_void,
                );
            }
        }
        h
    }

    pub fn set_control(&mut self, key: &str, value: f32) {
        self.controls[param_index(key)] = value;
    }

    pub fn urid(&mut self, uri: &str) -> u32 {
        let c = CString::new(uri).unwrap();
        unsafe { map_uri(&mut *self.mapper as *mut Mapper as *mut c_void, c.as_ptr()) }
    }

    fn write_u32s(&mut self, buf_is_input: bool, byte_off: usize, vals: &[u32]) {
        let buf = if buf_is_input {
            &mut self.in_buf
        } else {
            &mut self.out_buf
        };
        let bytes =
            unsafe { std::slice::from_raw_parts_mut(buf.as_mut_ptr() as *mut u8, BUF_BYTES) };
        for (i, v) in vals.iter().enumerate() {
            bytes[byte_off + 4 * i..byte_off + 4 * i + 4].copy_from_slice(&v.to_ne_bytes());
        }
    }

    /// Input sequence with an optional `time:Position` object made of the given properties, for
    /// the next `run` only.
    pub fn set_input(&mut self, position: &[(&str, Prop)]) {
        let seq = self.seq;
        if position.is_empty() {
            self.write_u32s(true, 0, &[8, seq, 0, 0]);
            return;
        }
        let object = self.urid("http://lv2plug.in/ns/ext/atom#Object");
        let float = self.urid("http://lv2plug.in/ns/ext/atom#Float");
        let long = self.urid("http://lv2plug.in/ns/ext/atom#Long");
        let int = self.urid("http://lv2plug.in/ns/ext/atom#Int");
        let pos = self.urid(&format!("{TIME}Position"));
        let mut props: Vec<u8> = Vec::new();
        for (key, val) in position {
            let k = self.urid(&format!("{TIME}{key}"));
            let (size, ty, data): (u32, u32, Vec<u8>) = match val {
                Prop::F(f) => (4, float, f.to_ne_bytes().to_vec()),
                Prop::L(l) => (8, long, l.to_ne_bytes().to_vec()),
                Prop::I(i) => (4, int, i.to_ne_bytes().to_vec()),
            };
            for v in [k, 0, size, ty] {
                props.extend_from_slice(&v.to_ne_bytes());
            }
            props.extend_from_slice(&data);
            props.resize(props.len().div_ceil(8) * 8, 0);
        }
        let obj_size = 8 + props.len() as u32;
        let seq_size = 8 + 16 + obj_size.div_ceil(8) * 8;
        self.write_u32s(
            true,
            0,
            &[seq_size, seq, 0, 0, 0, 0, obj_size, object, 0, pos],
        );
        let bytes = unsafe {
            std::slice::from_raw_parts_mut(self.in_buf.as_mut_ptr() as *mut u8, BUF_BYTES)
        };
        bytes[40..40 + props.len()].copy_from_slice(&props);
    }

    /// The `midi_in` sequence for the next `run` only: events at frame 0, in order.
    pub fn set_midi(&mut self, messages: &[&[u8]]) {
        let (seq, midi) = (self.seq, self.midi);
        let bytes = unsafe {
            std::slice::from_raw_parts_mut(self.midi_buf.as_mut_ptr() as *mut u8, BUF_BYTES)
        };
        let mut off = 16;
        for m in messages {
            bytes[off..off + 8].copy_from_slice(&0i64.to_ne_bytes());
            bytes[off + 8..off + 12].copy_from_slice(&(m.len() as u32).to_ne_bytes());
            bytes[off + 12..off + 16].copy_from_slice(&midi.to_ne_bytes());
            bytes[off + 16..off + 16 + m.len()].copy_from_slice(m);
            off += 16 + m.len().div_ceil(8) * 8;
        }
        bytes[0..4].copy_from_slice(&((off - 8) as u32).to_ne_bytes());
        bytes[4..8].copy_from_slice(&seq.to_ne_bytes());
        bytes[8..16].fill(0);
    }

    /// Host transport message without a position: rolling (`speed` 1) or stopped (`speed` 0).
    pub fn transport(&mut self, speed: f32, bpm: f32) {
        self.set_input(&[
            ("speed", Prop::F(speed)),
            ("beatsPerMinute", Prop::F(bpm)),
            ("frame", Prop::L(0)),
        ]);
    }

    /// Host transport message at bar `bar` (0-based), beat `beat` of a 4/4 timeline.
    pub fn locate(&mut self, bar: i64, beat: f32, speed: f32, bpm: f32) {
        self.set_input(&[
            ("bar", Prop::L(bar)),
            ("barBeat", Prop::F(beat)),
            ("beatsPerBar", Prop::F(4.0)),
            ("beatUnit", Prop::I(4)),
            ("beatsPerMinute", Prop::F(bpm)),
            ("speed", Prop::F(speed)),
            ("frame", Prop::L(0)),
        ]);
    }

    /// One `run`: the host first resets the output buffer to an empty Chunk of `out_cap` bytes,
    /// and afterwards empties the input sequence (its events were for this block only).
    pub fn run(&mut self, frames: u32) -> Vec<Ev> {
        self.run_raw(frames);
        let ev = self.read_output();
        assert!(ev.iter().all(|e| e.offset < frames), "offset outside block");
        ev
    }

    /// [`Host::run`] without reading the output; allocates nothing itself.
    pub fn run_raw(&mut self, frames: u32) {
        self.write_u32s(false, 0, &[self.out_cap, self.chunk]);
        unsafe { ((*self.desc).run)(self.inst, frames) };
        let seq = self.seq;
        self.write_u32s(true, 0, &[8, seq, 0, 0]);
        self.set_midi(&[]);
    }

    pub fn read_output(&mut self) -> Vec<Ev> {
        let seq = self.urid("http://lv2plug.in/ns/ext/atom#Sequence");
        let midi = self.urid("http://lv2plug.in/ns/ext/midi#MidiEvent");
        let b =
            unsafe { std::slice::from_raw_parts(self.out_buf.as_ptr() as *const u8, BUF_BYTES) };
        let u32_at = |o: usize| u32::from_ne_bytes(b[o..o + 4].try_into().unwrap());
        let (size, ty, unit) = (u32_at(0) as usize, u32_at(4), u32_at(8));
        assert_eq!(ty, seq, "output must be atom:Sequence");
        assert_eq!(unit, 0, "frame time unit");
        assert!(size >= 8 && size <= self.out_cap as usize);
        let mut out = Vec::new();
        let mut off = 8;
        while off < size {
            let base = 8 + off;
            let frames = i64::from_ne_bytes(b[base..base + 8].try_into().unwrap());
            let (len, ety) = (u32_at(base + 8) as usize, u32_at(base + 12));
            assert_eq!(ety, midi, "event must be midi:MidiEvent");
            assert_eq!(len, 3);
            out.push(Ev {
                offset: frames as u32,
                bytes: b[base + 16..base + 16 + len].to_vec(),
            });
            off += 16 + len.div_ceil(8) * 8;
        }
        assert_eq!(off, size, "events must exactly fill the sequence");
        out
    }

    pub fn activate(&mut self) {
        unsafe { ((*self.desc).activate.unwrap())(self.inst) };
    }

    pub fn deactivate(&mut self) {
        unsafe { ((*self.desc).deactivate.unwrap())(self.inst) };
    }

    fn state_interface(&self) -> &StateInterface {
        let ext = unsafe {
            ((*self.desc).extension_data.unwrap())(
                c"http://lv2plug.in/ns/ext/state#interface".as_ptr(),
            )
        };
        assert!(!ext.is_null(), "state:interface missing");
        unsafe { &*(ext as *const StateInterface) }
    }

    pub fn save(&mut self) -> Store {
        let mut store = Store::new();
        let status = unsafe {
            (self.state_interface().save)(
                self.inst,
                store_fn,
                &mut store as *mut Store as *mut c_void,
                0,
                std::ptr::null(),
            )
        };
        assert_eq!(status, 0);
        store
    }

    pub fn restore(&mut self, store: &mut Store) -> u32 {
        unsafe {
            (self.state_interface().restore)(
                self.inst,
                retrieve_fn,
                store as *mut Store as *mut c_void,
                0,
                std::ptr::null(),
            )
        }
    }

    /// The saved state as the plugin sees it now.
    pub fn saved_state(&mut self) -> PluginState {
        let key = self.urid(STATE_KEY);
        let string = self.urid("http://lv2plug.in/ns/ext/atom#String");
        let store = self.save();
        let (bytes, ty, flags) = &store[&key];
        assert_eq!(*ty, string, "blob is an atom:String");
        assert_eq!(*flags, 1 | 2, "IS_POD | IS_PORTABLE");
        assert_eq!(bytes.last(), Some(&0), "NUL-terminated");
        PluginState::from_bytes(&bytes[..bytes.len() - 1]).unwrap()
    }

    /// A store with the default state blob and the learn property `learn` (`LearnConfig` text).
    pub fn learn_store(&mut self, learn: &str) -> Store {
        let mut store = self.blob_store(&PluginState::default().to_bytes(), ATOM_STRING);
        let mut bytes = learn.as_bytes().to_vec();
        bytes.push(0);
        let (key, ty) = (self.urid(LEARN_KEY), self.urid(ATOM_STRING));
        store.insert(key, (bytes, ty, 3));
        store
    }

    pub fn blob_store(&mut self, blob: &[u8], ty_uri: &str) -> Store {
        let mut bytes = blob.to_vec();
        bytes.push(0);
        let (key, ty) = (self.urid(STATE_KEY), self.urid(ty_uri));
        Store::from([(key, (bytes, ty, 3))])
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        unsafe { ((*self.desc).cleanup)(self.inst) };
    }
}

/// Runs `total` frames in blocks of `block`, returning events with absolute frame positions.
pub fn run_blocks(h: &mut Host, total: u32, block: u32) -> Vec<(u64, Vec<u8>)> {
    let mut abs = Vec::new();
    let mut done = 0u32;
    while done < total {
        let n = block.min(total - done);
        for e in h.run(n) {
            abs.push((u64::from(done + e.offset), e.bytes));
        }
        done += n;
    }
    abs
}

pub fn is_on(b: &[u8]) -> bool {
    b[0] & 0xF0 == 0x90 && b[2] > 0
}

/// NOTE OFF, or NOTE ON with velocity 0.
pub fn is_off(b: &[u8]) -> bool {
    b[0] & 0xF0 == 0x80 || (b[0] & 0xF0 == 0x90 && b[2] == 0)
}

/// A state with non-default values in several parts and a known seed.
pub fn sample_state() -> PluginState {
    let mut st = PluginState::default();
    for (key, value) in [
        ("key", 7.0),
        ("scale", 1.0),
        ("pad.voices", 5.0),
        ("pad.mute", 1.0),
        ("bass.octave", 3.0),
        ("arp.pattern", 2.0),
        ("tempo_fallback", 97.5),
    ] {
        impro_plugin::param_by_key(key).unwrap().set(&mut st, value);
    }
    st.setup.params.seed = 0x1234_5678_9abc_def0;
    st
}
