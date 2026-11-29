//! The state a plugin instance saves in the host project: a small versioned text blob.
//!
//! ```text
//! impro-state v1
//! key=2
//! scale=1
//! pad.voices=5
//! seed=0x00000000deadbeef
//! ```
//!
//! First line: the format name and version. Then one `key=value` line per parameter of
//! [`PARAMS`] (value as described in [`crate::params`]: integers for bool, int and enum
//! parameters, a decimal number for floats; triggers are never written) and the extra key `seed`
//! (`0x` and 16 hex digits, state-only because it does not fit a host parameter).
//!
//! The output port of each part is not saved: a plugin has one MIDI output, and the parts always
//! keep the distinct default ports, so their routes are valid whatever channels the user picks.
//!
//! # Loading
//!
//! Loading never fails on content: unknown keys are ignored, missing keys keep the default, values
//! are rounded and clamped into their range, lines that are not `key=value` or whose value does
//! not parse are skipped, the last of repeated keys wins, and a version above [`STATE_VERSION`]
//! is read as well as possible. An empty blob gives the defaults. The only error is a first line
//! that is not an `impro-state` header at all.

use std::fmt;

use impro_core::Style;
use impro_model::accept::AcceptMode;
use impro_model::logic::seed_from_nanos;
use impro_model::logic_parts::Setup;

use crate::params::{param_by_key, ParamKind, PARAMS};

/// Format name in the first line of the blob.
const FORMAT_NAME: &str = "impro-state";
/// Version written by [`PluginState::to_bytes`].
pub const STATE_VERSION: u32 = 1;
/// First line of the blob as written now.
pub const STATE_HEADER: &str = "impro-state v1";

const SEED_KEY: &str = "seed";

/// Everything a plugin instance remembers: the settings of the application plus the accept mode.
#[derive(Debug, Clone, PartialEq)]
pub struct PluginState {
    pub setup: Setup,
    pub accept: AcceptMode,
}

impl Default for PluginState {
    /// The application's defaults. The style is always Pop: the environment variable the
    /// application reads for its starting style must not change what a plugin starts with.
    fn default() -> Self {
        let mut setup = Setup::default();
        setup.params.style = Style::Pop;
        Self {
            setup,
            accept: AcceptMode::default(),
        }
    }
}

/// Why a blob could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StateError {
    /// The first line is not `impro-state v<number>`.
    BadHeader,
}

impl fmt::Display for StateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StateError::BadHeader => write!(f, "not an {FORMAT_NAME} blob"),
        }
    }
}

impl std::error::Error for StateError {}

impl PluginState {
    /// Draws a new seed from `entropy` (e.g. nanoseconds since the epoch), mixed so that close
    /// values give unrelated seeds. The action of the `Randomize seed` trigger.
    pub fn reseed(&mut self, entropy: u128) {
        self.setup.params.seed = seed_from_nanos(entropy);
    }

    /// The blob to store in the host project.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = String::from(STATE_HEADER);
        out.push('\n');
        for spec in PARAMS {
            if spec.kind == ParamKind::Trigger {
                continue;
            }
            let value = spec.get(self);
            match spec.kind {
                ParamKind::Float { .. } => out.push_str(&format!("{}={value}\n", spec.key)),
                _ => out.push_str(&format!("{}={}\n", spec.key, value.round() as i64)),
            }
        }
        out.push_str(&format!("{SEED_KEY}=0x{:016x}\n", self.setup.params.seed));
        out.into_bytes()
    }

    /// Reads a blob, see the module documentation for what is tolerated.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, StateError> {
        let text = String::from_utf8_lossy(bytes);
        let text = text.trim_start_matches('\u{feff}');
        let mut state = Self::default();
        if text.trim().is_empty() {
            return Ok(state);
        }
        let mut lines = text.lines().skip_while(|l| l.trim().is_empty());
        let header = lines.next().unwrap_or("");
        if !is_header(header) {
            return Err(StateError::BadHeader);
        }
        for line in lines {
            if let Some((key, value)) = line.split_once('=') {
                state.apply_line(key.trim(), value.trim());
            }
        }
        Ok(state)
    }

    fn apply_line(&mut self, key: &str, value: &str) {
        if key == SEED_KEY {
            if let Some(seed) = parse_seed(value) {
                self.setup.params.seed = seed;
            }
            return;
        }
        let Some(spec) = param_by_key(key) else {
            return;
        };
        let parsed = match spec.kind {
            ParamKind::Trigger => None,
            ParamKind::Bool => match value.to_ascii_lowercase().as_str() {
                "true" | "on" => Some(1.0),
                "false" | "off" => Some(0.0),
                other => other
                    .parse::<f64>()
                    .ok()
                    .map(|v| f64::from(u8::from(v >= 0.5))),
            },
            _ => value.parse::<f64>().ok(),
        };
        if let Some(v) = parsed {
            spec.set(self, v);
        }
    }
}

/// `impro-state` followed by `v` and a number.
fn is_header(line: &str) -> bool {
    let Some(rest) = line.trim().strip_prefix(FORMAT_NAME) else {
        return false;
    };
    if !rest.starts_with(char::is_whitespace) {
        return false;
    }
    let Some(version) = rest.trim().strip_prefix('v') else {
        return false;
    };
    !version.is_empty() && version.bytes().all(|b| b.is_ascii_digit())
}

fn parse_seed(value: &str) -> Option<u64> {
    match value
        .strip_prefix("0x")
        .or_else(|| value.strip_prefix("0X"))
    {
        Some(hex) => u64::from_str_radix(hex, 16).ok(),
        None => value.parse().ok(),
    }
}
