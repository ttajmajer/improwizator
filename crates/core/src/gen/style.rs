//! Style tables: how functions follow each other and how strongly the mode's colour is used.

use super::Style;

pub(crate) struct StyleTable {
    /// `trans[from][to]` weights over functions in the order T, S, D.
    pub trans: [[u32; 3]; 3],
    /// Functions allowed for the half cadence at the end of inner phrases (T, S, D).
    pub half_funcs: [bool; 3],
    /// Factor applied to non-dominant chords in cadence sets (keeps modal styles free of dominants).
    pub d_damp: u32,
    /// Multiplier for the mode's characteristic degrees.
    pub char_boost: u32,
    /// Percent chance that a fresh A phrase is a vamp.
    pub vamp_chance: usize,
    /// Multipliers of the decoration techniques.
    pub deco: DecoMul,
}

/// Per-technique multipliers of the decoration chance, in percent (100 = x1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DecoMul {
    pub secdom: u32,
    pub borrow: u32,
    pub tritone: u32,
    pub slash: u32,
    pub pedal: u32,
}

const NEUTRAL_DECO: DecoMul = DecoMul {
    secdom: 100,
    borrow: 100,
    tritone: 100,
    slash: 100,
    pedal: 100,
};

/// Decoration multipliers of a style; [`Style::Classic`] has no table and uses x1 everywhere.
pub(crate) fn deco_mul(style: Style) -> DecoMul {
    table(style).map_or(NEUTRAL_DECO, |t| t.deco)
}

/// `None` for [`Style::Classic`], which is the old table-driven generator.
pub(crate) fn table(style: Style) -> Option<&'static StyleTable> {
    match style {
        Style::Classic => None,
        Style::Pop => Some(&POP),
        Style::Modal => Some(&MODAL),
    }
}

static POP: StyleTable = StyleTable {
    trans: [[3, 6, 1], [2, 1, 7], [9, 1, 0]],
    half_funcs: [false, false, true],
    d_damp: 1,
    char_boost: 1,
    vamp_chance: 0,
    deco: NEUTRAL_DECO,
};

static MODAL: StyleTable = StyleTable {
    trans: [[4, 12, 1], [10, 6, 1], [12, 3, 0]],
    half_funcs: [false, true, true],
    d_damp: 8,
    char_boost: 3,
    vamp_chance: 50,
    deco: DecoMul {
        secdom: 25,
        borrow: 150,
        tritone: 25,
        slash: 100,
        pedal: 100,
    },
};
