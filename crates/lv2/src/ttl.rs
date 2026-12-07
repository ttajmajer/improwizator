//! Turtle for the LV2 bundle, generated from [`PARAMS`] so the ports can never drift from the
//! parameter table. `gen-ttl` writes these files into a bundle directory.

use crate::{
    port_midi_in, BINARY_NAME, PLUGIN_URI, PORT_CONTROL_BASE, PORT_MIDI_OUT, PORT_TRANSPORT_IN,
};
use impro_plugin::{ParamKind, ParamSpec, PARAMS};
use std::fmt::Write;

/// File name of the plugin description inside the bundle.
pub const PLUGIN_TTL_NAME: &str = "improwizator.ttl";

/// Everything the generator derives from one [`ParamSpec`].
#[derive(Clone, Debug, PartialEq)]
pub struct ControlPort {
    pub index: u32,
    /// Port symbol: the key with `.` replaced by `_`.
    pub symbol: String,
    pub name: &'static str,
    pub default: f64,
    pub min: f64,
    pub max: f64,
    pub integer: bool,
    pub toggled: bool,
    pub enumeration: bool,
    pub trigger: bool,
    pub bpm: bool,
    /// Labels of an enumeration, value = position.
    pub scale_points: Vec<&'static str>,
}

/// The port symbol of a parameter key.
pub fn port_symbol(key: &str) -> String {
    key.replace('.', "_")
}

/// The control port of `spec`, which sits at table position `position`.
pub fn control_port(position: usize, spec: &ParamSpec) -> ControlPort {
    let (min, max) = spec.range();
    let mut port = ControlPort {
        index: PORT_CONTROL_BASE + position as u32,
        symbol: port_symbol(spec.key),
        name: spec.name,
        default: spec.default,
        min,
        max,
        integer: !matches!(spec.kind, ParamKind::Float { .. }),
        toggled: false,
        enumeration: false,
        trigger: false,
        bpm: false,
        scale_points: Vec::new(),
    };
    match spec.kind {
        ParamKind::Bool => port.toggled = true,
        ParamKind::Enum { labels } => {
            port.enumeration = true;
            port.scale_points = labels.to_vec();
        }
        ParamKind::Float { unit, .. } => port.bpm = unit == "BPM",
        ParamKind::Trigger => port.trigger = true,
        ParamKind::Int { .. } => {}
    }
    port
}

/// All control ports in table order.
pub fn control_ports() -> Vec<ControlPort> {
    PARAMS
        .iter()
        .enumerate()
        .map(|(i, spec)| control_port(i, spec))
        .collect()
}

/// `manifest.ttl`: the plugin, its binary and where its description lives.
pub fn manifest_ttl() -> String {
    format!(
        "@prefix lv2:  <http://lv2plug.in/ns/lv2core#> .\n\
         @prefix rdfs: <http://www.w3.org/2000/01/rdf-schema#> .\n\n\
         <{uri}>\n    a lv2:Plugin ;\n    lv2:binary <{bin}> ;\n    rdfs:seeAlso <{ttl}> .\n",
        uri = uri(),
        bin = BINARY_NAME,
        ttl = PLUGIN_TTL_NAME,
    )
}

/// The plugin description: metadata, the atom ports and one control port per parameter.
pub fn plugin_ttl() -> String {
    let mut s = String::new();
    s.push_str(
        "@prefix atom:   <http://lv2plug.in/ns/ext/atom#> .\n\
         @prefix doap:   <http://usefulinc.com/ns/doap#> .\n\
         @prefix lv2:    <http://lv2plug.in/ns/lv2core#> .\n\
         @prefix midi:   <http://lv2plug.in/ns/ext/midi#> .\n\
         @prefix pprops: <http://lv2plug.in/ns/ext/port-props#> .\n\
         @prefix rdf:    <http://www.w3.org/1999/02/22-rdf-syntax-ns#> .\n\
         @prefix rdfs:   <http://www.w3.org/2000/01/rdf-schema#> .\n\
         @prefix state:  <http://lv2plug.in/ns/ext/state#> .\n\
         @prefix time:   <http://lv2plug.in/ns/ext/time#> .\n\
         @prefix units:  <http://lv2plug.in/ns/extensions/units#> .\n\
         @prefix urid:   <http://lv2plug.in/ns/ext/urid#> .\n\n\
         # Generated from the parameter table by `gen-ttl`; do not edit.\n",
    );
    let _ = write!(
        s,
        "<{uri}>\n    a lv2:Plugin , lv2:MIDIPlugin ;\n    doap:name \"Improwizator\" ;\n    \
         doap:license <https://www.gnu.org/licenses/gpl-3.0> ;\n    \
         lv2:requiredFeature urid:map ;\n    lv2:extensionData state:interface ;\n    lv2:port [\n        \
         a lv2:InputPort , atom:AtomPort ;\n        atom:bufferType atom:Sequence ;\n        \
         atom:supports time:Position ;\n        lv2:designation lv2:control ;\n        \
         lv2:index {tin} ;\n        lv2:symbol \"transport_in\" ;\n        lv2:name \"Transport in\"\n    ] , [\n        \
         a lv2:OutputPort , atom:AtomPort ;\n        atom:bufferType atom:Sequence ;\n        \
         atom:supports midi:MidiEvent ;\n        lv2:index {mout} ;\n        \
         lv2:symbol \"midi_out\" ;\n        lv2:name \"MIDI out\"\n    ]",
        uri = uri(),
        tin = PORT_TRANSPORT_IN,
        mout = PORT_MIDI_OUT,
    );
    for port in control_ports() {
        s.push_str(" , ");
        render_control_port(&mut s, &port);
    }
    let _ = write!(
        s,
        " , [\n        a lv2:InputPort , atom:AtomPort ;\n        atom:bufferType atom:Sequence ;\n        \
         atom:supports midi:MidiEvent ;\n        lv2:index {min} ;\n        \
         lv2:symbol \"midi_in\" ;\n        lv2:name \"MIDI in\"\n    ]",
        min = port_midi_in(),
    );
    s.push_str(" .\n");
    s
}

fn uri() -> &'static str {
    PLUGIN_URI.to_str().expect("plugin URI is ASCII")
}

fn number(v: f64, integer: bool) -> String {
    if integer {
        format!("{}", v.round() as i64)
    } else {
        format!("{v:?}")
    }
}

fn escape(text: &str) -> String {
    text.replace('\\', "\\\\").replace('"', "\\\"")
}

fn render_control_port(s: &mut String, p: &ControlPort) {
    let mut props: Vec<&str> = Vec::new();
    if p.integer {
        props.push("lv2:integer");
    }
    if p.toggled {
        props.push("lv2:toggled");
    }
    if p.enumeration {
        props.push("lv2:enumeration");
    }
    if p.trigger {
        props.push("pprops:trigger");
    }
    let _ = write!(
        s,
        "[\n        a lv2:InputPort , lv2:ControlPort ;\n        lv2:index {} ;\n        \
         lv2:symbol \"{}\" ;\n        lv2:name \"{}\" ;\n        lv2:default {} ;\n        \
         lv2:minimum {} ;\n        lv2:maximum {}",
        p.index,
        p.symbol,
        escape(p.name),
        number(p.default, p.integer),
        number(p.min, p.integer),
        number(p.max, p.integer),
    );
    if !props.is_empty() {
        let _ = write!(s, " ;\n        lv2:portProperty {}", props.join(" , "));
    }
    if p.bpm {
        s.push_str(" ;\n        units:unit units:bpm");
    }
    for (i, label) in p.scale_points.iter().enumerate() {
        let _ = write!(
            s,
            " ;\n        lv2:scalePoint [ rdfs:label \"{}\" ; rdf:value {i} ]",
            escape(label)
        );
    }
    s.push_str("\n    ]");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn symbols_are_valid_lv2_symbols_and_unique() {
        let ports = control_ports();
        let mut seen = std::collections::HashSet::new();
        for p in &ports {
            let mut chars = p.symbol.chars();
            let first = chars.next().unwrap();
            assert!(first == '_' || first.is_ascii_alphabetic(), "{}", p.symbol);
            assert!(
                chars.all(|c| c == '_' || c.is_ascii_alphanumeric()),
                "{}",
                p.symbol
            );
            assert!(seen.insert(p.symbol.clone()), "duplicate {}", p.symbol);
        }
        assert!(
            !seen.contains("transport_in")
                && !seen.contains("midi_out")
                && !seen.contains("midi_in")
        );
    }

    #[test]
    fn generated_text_has_every_port_once() {
        let ttl = plugin_ttl();
        assert_eq!(ttl.matches("lv2:index").count(), 3 + PARAMS.len());
        assert_eq!(
            ttl.matches("a lv2:InputPort , lv2:ControlPort").count(),
            PARAMS.len()
        );
        assert!(ttl.contains("units:unit units:bpm"));
        assert!(ttl.contains("pprops:trigger"));
        assert_eq!(
            ttl.matches("lv2:toggled").count(),
            PARAMS.iter().filter(|p| p.kind == ParamKind::Bool).count()
        );
    }
}
