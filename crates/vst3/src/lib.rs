//! The Improwizator VST3/CLAP plugin: the format-independent plugin core (`impro-plugin`) in a
//! nice-plug shell.
//!
//! # Threads
//!
//! * The audio thread owns the core's [`Processor`]: `process` maps the host transport to a
//!   [`Block`], runs [`Processor::process_block`] and hands the resulting MIDI to the host.
//!   Nothing on this path allocates or blocks.
//! * The core's [`Builder`] lives on a background thread (see [`impro_plugin::sync`]) from `activate` to
//!   `deactivate`. It polls the host parameters every few milliseconds, builds the plans and
//!   passes them to the processor lock-free. A thread was chosen over nice-plug's task executor
//!   because the builder needs regular housekeeping ([`Builder::maintain`]) even when nothing is
//!   automated, and nice-plug has no timer outside of `process`.
//!
//! # MIDI learn input
//!
//! With `MIDI_INPUT = MidiCCs` the host delivers CC and Note On to `process`, where they go through
//! the learn table ([`ImproParams::apply_midi`]). A mapped message writes the parameter slot like
//! a host change; the host is not told, and the builder thread sees the new value when it polls.
//!
//! # Output
//!
//! Every core event becomes a nice-plug `NoteOn`/`NoteOff` (channel 0-based) or `MidiCC` (the
//! CC 123 sent on stop) at its sample offset. Events the host has no room for wait for the next
//! block ([`outbox`]), so NOTE OFFs are never lost silently.
//!
//! The plugin has no audio ports. With the `stereo-out` feature it gets a silent stereo output
//! instead, for hosts that do not load an instrument without audio outputs.

pub mod editor;
pub mod outbox;
pub mod params;

use editor::{EditorApp, EditorLink};
use impro_plugin::learn::{CcMemory, MidiMsg, SourceKind};
use impro_plugin::{
    Block, Builder, BuilderThread, MidiEvent, PluginCore, Processor, Transport as CoreTransport,
};
use nice_plug::context::process::SendEventError;
use nice_plug::editor::dpi::LogicalSize;
use nice_plug::midi::{Channel, Key};
use nice_plug::prelude::*;
use nice_plug_egui::{create_egui_editor, EguiEditor, EguiEditorState, EguiNiceSettings};
use outbox::{to_note_event, Outbox, Sent};
use params::ImproParams;
use std::sync::{Arc, Mutex};

pub struct Improwizator {
    params: Arc<ImproParams>,
    /// What the editor reads: the parameters and the core's feedback.
    link: Arc<EditorLink>,
    processor: Processor,
    /// The builder while its thread is not running.
    builder: Option<Builder>,
    thread: Option<BuilderThread>,
    outbox: Outbox,
    /// Last CC values for the 64-crossing of triggers; audio thread only.
    cc_memory: CcMemory,
}

impl Default for Improwizator {
    fn default() -> Self {
        let params = Arc::new(ImproParams::default());
        let (builder, processor) = PluginCore::new(params.snapshot());
        let link = Arc::new(EditorLink {
            params: params.clone(),
            monitor: Mutex::new(builder.monitor()),
        });
        Self {
            params,
            link,
            processor,
            builder: Some(builder),
            thread: None,
            outbox: Outbox::default(),
            cc_memory: CcMemory::new(),
        }
    }
}

impl Improwizator {
    #[cfg(feature = "stereo-out")]
    const LAYOUTS: &'static [AudioIOLayout] = &[AudioIOLayout {
        main_output_channels: NonZeroU32::new(2),
        ..AudioIOLayout::const_default()
    }];
    #[cfg(not(feature = "stereo-out"))]
    const LAYOUTS: &'static [AudioIOLayout] = &[AudioIOLayout::const_default()];

    /// MIDI events lost because neither the host nor the outbox had room for them.
    pub fn dropped_events(&self) -> u64 {
        self.outbox.dropped()
    }

    fn stop_builder(&mut self) {
        if let Some(thread) = self.thread.take() {
            self.builder = thread.stop();
        }
    }
}

/// The host transport as the core sees it.
fn core_transport(t: &Transport) -> CoreTransport {
    let time_sig = match (t.time_sig_numerator, t.time_sig_denominator) {
        (Some(n), Some(d)) if (1..=255).contains(&n) && (1..=255).contains(&d) => {
            Some((n as u8, d as u8))
        }
        _ => None,
    };
    CoreTransport {
        playing: t.playing,
        tempo_bpm: t.tempo,
        pos_beats: t.pos_beats(),
        time_sig,
        bar_start_beats: t.bar_start_pos_beats(),
    }
}

/// The MIDI message a learned controller can use: a Control Change or a Note On with velocity > 0.
/// CC and velocity are scaled to 0-127.
pub fn midi_message(event: &NoteEvent<()>) -> Option<MidiMsg> {
    let scale = |v: f32| (v * 127.0).round().clamp(0.0, 127.0) as u8;
    match *event {
        NoteEvent::MidiCC {
            channel, cc, value, ..
        } if cc < 128 && channel < 16 => Some(MidiMsg {
            kind: SourceKind::Cc,
            number: cc,
            channel,
            value: scale(value),
        }),
        NoteEvent::NoteOn {
            channel: Channel::Number(channel),
            key: Key::Number(key),
            velocity,
            ..
        } if velocity > 0.0 && key < 128 && channel < 16 => Some(MidiMsg {
            kind: SourceKind::Note,
            number: key,
            channel,
            value: scale(velocity).max(1),
        }),
        _ => None,
    }
}

fn send_to(context: &mut impl ProcessContext<Improwizator>, e: MidiEvent) -> Sent {
    let Some(event) = to_note_event(e) else {
        return Sent::Delivered;
    };
    match context.try_send_event(event) {
        Ok(()) => Sent::Delivered,
        Err((_, SendEventError::HostBufferFull)) => Sent::Full,
        Err(_) => Sent::Refused,
    }
}

impl Plugin for Improwizator {
    const NAME: &'static str = "Improwizator";
    const VENDOR: &'static str = "Improwizator";
    const URL: &'static str = "https://github.com/ttajmajer/improwizator";
    const EMAIL: &'static str = "";
    const VERSION: &'static str = env!("CARGO_PKG_VERSION");

    const AUDIO_IO_LAYOUTS: &'static [AudioIOLayout] = Self::LAYOUTS;
    const MIDI_INPUT: MidiConfig = MidiConfig::MidiCCs;
    const MIDI_OUTPUT: MidiConfig = MidiConfig::MidiCCs;

    type Editor = EguiEditor<EditorApp>;
    type SysExMessage = ();
    type BackgroundTask = ();

    fn params(&self) -> Arc<dyn Params> {
        self.params.clone()
    }

    fn editor(&mut self, _async_executor: AsyncExecutor<Self>) -> Option<Self::Editor> {
        let (width, height) = editor::initial_size(&self.params);
        let [min_w, min_h] = impro_ui::panel::MIN_WINDOW;
        let settings = EguiNiceSettings::new()
            .with_tile("Improwizator")
            .with_resize_hint(
                ResizeHint::resizable().with_min_logical_size(LogicalSize::new(min_w, min_h)),
            );
        create_egui_editor(
            EguiEditorState::from_size(LogicalSize::new(width, height), 1.0),
            nice_plug_egui::RepaintNotifier::new(),
            settings,
            EditorApp::new(self.link.clone()),
        )
    }

    fn activate(
        &mut self,
        _layout: &AudioIOLayout,
        _config: &BufferConfig,
        _context: &mut impl ActivateContext<Self>,
    ) -> bool {
        if self.thread.is_some() {
            return true;
        }
        let builder = match self.builder.take() {
            Some(builder) => builder,
            None => {
                // the previous builder thread died: start over with a fresh core
                let (builder, processor) = PluginCore::new(self.params.snapshot());
                self.processor = processor;
                if let Ok(mut monitor) = self.link.monitor.lock() {
                    *monitor = builder.monitor();
                }
                builder
            }
        };
        self.thread = BuilderThread::start(builder, self.params.clone());
        self.thread.is_some()
    }

    fn reset(&mut self) {
        let outbox = &mut self.outbox;
        self.processor.reset(&mut |e| outbox.queue(e));
    }

    fn process(
        &mut self,
        buffer: &mut Buffer,
        _aux: &mut AuxiliaryBuffers,
        context: &mut impl ProcessContext<Self>,
    ) -> ProcessStatus {
        for channel in buffer.as_slice() {
            channel.fill(0.0);
        }
        while let Some(event) = context.next_event() {
            if let Some(msg) = midi_message(&event) {
                self.params.apply_midi(&mut self.cc_memory, &msg);
            }
        }
        let t = context.transport();
        let block = Block {
            frames: buffer.samples() as u32,
            sample_rate: f64::from(t.sample_rate),
            transport: Some(core_transport(t)),
        };
        let outbox = &mut self.outbox;
        let mut send = |e: MidiEvent| send_to(context, e);
        outbox.begin_block(&mut send);
        self.processor
            .process_block(&block, &mut |e| outbox.deliver(e, &mut send));
        ProcessStatus::Normal
    }

    fn deactivate(&mut self) {
        let outbox = &mut self.outbox;
        self.processor.deactivate(&mut |e| outbox.queue(e));
        self.stop_builder();
    }
}

impl Drop for Improwizator {
    fn drop(&mut self) {
        self.stop_builder();
    }
}

impl Vst3Plugin for Improwizator {
    const VST3_CLASS_ID: [u8; 16] = *b"ImprowizatorVst3";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] =
        &[Vst3SubCategory::Instrument, Vst3SubCategory::Tools];
}

impl ClapPlugin for Improwizator {
    const CLAP_ID: &'static str = "org.improwizator.improwizator";
    const CLAP_DESCRIPTION: Option<&'static str> = Some("MIDI note generator for improvisation");
    const CLAP_MANUAL_URL: Option<&'static str> = None;
    const CLAP_SUPPORT_URL: Option<&'static str> = None;
    const CLAP_FEATURES: &'static [ClapFeature] = &[ClapFeature::NoteEffect, ClapFeature::Utility];
}

nice_export_vst3!(Improwizator);
nice_export_clap!(Improwizator);
