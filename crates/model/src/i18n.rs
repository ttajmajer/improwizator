//! UI language: a typed string table (every key carries both translations, so the compiler
//! rejects a missing one), startup detection from the environment and the runtime setting.

use std::cell::Cell;

use crate::logic_parts::PlanError;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    En,
    Pl,
}

thread_local! {
    // The UI runs on the main thread only. Unit tests (also those of dependents, via the `test-pl` feature) default to Polish so that they keep
    // checking the original texts; each test thread has its own setting.
    static CURRENT: Cell<Lang> = const { Cell::new(if cfg!(any(test, feature = "test-pl")) { Lang::Pl } else { Lang::En }) };
}

/// Language the UI is drawn in right now.
pub fn lang() -> Lang {
    CURRENT.with(Cell::get)
}

pub fn set_lang(lang: Lang) {
    CURRENT.with(|c| c.set(lang));
}

/// `IMPRO_LANG` (`en`/`pl`) wins; otherwise the first non-empty of `LC_ALL`, `LC_MESSAGES`, `LANG`
/// decides (`pl...` is Polish); anything else is English.
pub fn detect(
    impro_lang: Option<&str>,
    lc_all: Option<&str>,
    lc_messages: Option<&str>,
    lang: Option<&str>,
) -> Lang {
    let from_code = |s: &str| {
        if s.trim().to_ascii_lowercase().starts_with("pl") {
            Lang::Pl
        } else {
            Lang::En
        }
    };
    match impro_lang.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        Some("en") => return Lang::En,
        Some("pl") => return Lang::Pl,
        _ => {}
    }
    [lc_all, lc_messages, lang]
        .into_iter()
        .flatten()
        .find(|s| !s.trim().is_empty())
        .map_or(Lang::En, from_code)
}

pub fn detect_from_env() -> Lang {
    let get = |k: &str| std::env::var(k).ok();
    detect(
        get("IMPRO_LANG").as_deref(),
        get("LC_ALL").as_deref(),
        get("LC_MESSAGES").as_deref(),
        get("LANG").as_deref(),
    )
}

macro_rules! messages {
    ($($key:ident => $en:expr, $pl:expr;)*) => {
        /// Fixed UI texts.
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum Msg { $($key),* }

        impl Msg {
            #[cfg(test)]
            pub const ALL: &'static [Msg] = &[$(Msg::$key),*];

            pub fn text(self, lang: Lang) -> &'static str {
                match lang {
                    Lang::En => match self { $(Msg::$key => $en),* },
                    Lang::Pl => match self { $(Msg::$key => $pl),* },
                }
            }
        }
    };
}

messages! {
    Harmony => "HARMONY", "HARMONIA";
    NoMidi => "NO MIDI", "BRAK MIDI";
    Octave => "OCTAVE", "OKTAWA";
    Octaves => "OCTAVES", "OKTAWY";
    Channel => "CH", "KAN";
    Key => "KEY", "TONACJA";
    Chord => "CHORD", "AKORD";
    Accent => "ACCENT", "AKCENT";
    Bar => "BAR", "TAKT";
    Bars => "BARS", "TAKTY";
    Continuous => "CONT.", "CIĄGŁY";
    Seed => "SEED", "ZIARNO";
    RandomSeed => "RANDOM SEED", "LOSUJ ZIARNO";
    Progression => "PROGRESSION", "PROGRESJA";
    Scale => "SCALE", "SKALA";
    BarsPerChord => "BARS PER CHORD", "TAKTÓW NA AKORD";
    AcceptChanges => "APPLY CHANGES", "AKCEPTACJA ZMIAN";
    Apply => "APPLY", "ZASTOSUJ";
    Voices => "VOICES", "GŁOSY";
    VoiceSuffix => "V", "G";
    Position => "POSITION", "POZYCJA";
    Smooth => "SMOOTH", "GŁADKO";
    Inversion => "INV", "INW";
    Auto => "AUTO", "AUTO";
    ProgressionStyle => "PROGRESSION STYLE", "STYL PROGRESJI";
    Complexity => "COMPLEXITY", "ZŁOŻONOŚĆ";
    Tension => "TENSION", "NAPIĘCIE";
    Phrase => "PHRASE", "FRAZA";
    PhraseEnding => "PHRASE ENDING", "KONIEC FRAZY";
    BarsAbbrev => "BARS", "TAKT.";
    OctAbbrev => "OCT.", "OKT.";
    OctShort => "OCT", "OKT";
    RndDir => "RND DIR", "LOS. KIER.";
    Play => "PLAY", "GRA";
    PendingStatus => "PENDING", "OCZEKUJE";
    WaitingForApply => "WAITING FOR APPLY", "CZEKA NA ZASTOSUJ";
    Stopped => "Stopped", "Zatrzymany";
    KeyChange => "CHANGE", "ZMIANA";
    KeyJump => "JUMP", "SKOK";
    KeyBridge => "BRIDGE", "MOST";
    BridgeStatus => "BRIDGE", "MOST";
    TipKeyJump => "JUMP: a new key starts at once with its progression (when the accept mode lets it in)",
        "SKOK: nowa tonacja wchodzi od razu ze swoją progresją (gdy wpuści ją tryb akceptacji)";
    TipKeyBridge => "BRIDGE: two transition chords lead into a new key, which then starts on its I",
        "MOST: dwa akordy przejściowe prowadzą do nowej tonacji, która zaczyna się od I";
    TipKeyHint => "The brighter the key, the closer it is to the selected key (fewer accidentals change)",
        "Im jaśniejszy klawisz, tym bliższa tonacja wybranej (mniej zmienionych znaków)";
    TipKeyRelative => "Relative key: choose the scale too",
        "Równoległa: wybierz też skalę";

    ModeBarLabel => "BAR", "TAKT";
    ModeSeqLabel => "SEQ.", "SEKW.";
    ModeSeqOkLabel => "SEQ.+OK", "SEKW.+OK";
    ModeBarDisplay => "FROM BAR", "OD TAKTU";
    ModeSeqDisplay => "FROM SEQUENCE", "OD SEKWENCJI";
    ModeSeqOkDisplay => "FROM SEQUENCE+OK", "OD SEKWENCJI+OK";
    ModeBarHint => "From the next bar: the change is sent at once and enters at the start of the next chord",
        "Od następnego taktu: zmiana idzie od razu, wchodzi od początku następnego akordu";
    ModeSeqHint => "From the next sequence: the change is sent at once, the new progression starts when the current one ends its loop",
        "Od następnej sekwencji: zmiana idzie od razu, nowa progresja startuje, gdy bieżąca skończy pętlę";
    ModeSeqOkHint => "From the next sequence after accepting: changes wait for APPLY",
        "Od następnej sekwencji po akceptacji: zmiany czekają na ZASTOSUJ";

    ScaleMajorShort => "MAJOR", "DUR";
    ScaleMinorShort => "MINOR", "MOLL";
    ScaleDorianShort => "DORIAN", "DORYCKA";
    ScalePhrygianShort => "PHRYGIAN", "FRYGIJSKA";
    ScaleLydianShort => "LYDIAN", "LIDYJSKA";
    ScaleMixolydianShort => "MIXOLYD.", "MIKSOLID.";
    ScaleLocrianShort => "LOCRIAN", "LOKRYCKA";
    ScaleMajor => "Major (Ionian)", "Dur (jońska)";
    ScaleMinor => "Natural minor", "Moll naturalna";
    ScaleDorian => "Dorian", "Dorycka";
    ScalePhrygian => "Phrygian", "Frygijska";
    ScaleLydian => "Lydian", "Lidyjska";
    ScaleMixolydian => "Mixolydian", "Miksolidyjska";
    ScaleLocrian => "Locrian", "Lokrycka";

    TriadShort => "TRIAD", "TRIADA";
    SeventhShort => "7TH", "SEPT.";
    SixthShort => "6TH", "SEKSTA";
    NinthShort => "9TH", "NONA";
    Triad => "Triad", "Triada";
    Seventh => "Seventh", "Septyma";
    Sixth => "Sixth", "Seksta";
    Ninth => "Ninth", "Nona";

    StyleClassic => "Classic", "Klasyk";
    StyleModal => "Modal", "Modalny";
    EndingLoop => "Loop", "Pętla";
    EndingAuthentic => "Authentic", "Autentyczna";
    EndingPlagal => "Plagal", "Plagalna";
    EndingHalf => "Half cadence", "Półkadencja";

    ErrPadRange => "Pad goes out of the MIDI range", "Pad wychodzi poza zakres MIDI";
    ErrBassRange => "Bass goes out of the MIDI range", "Bas wychodzi poza zakres MIDI";
    ErrArpRange => "Arp goes out of the MIDI range", "Arp wychodzi poza zakres MIDI";
    ErrDuplicateRoute => "Two parts cannot share the same port and channel",
        "Dwie części nie mogą mieć tego samego portu i kanału";
    ErrBadRoute => "Invalid MIDI route", "Nieprawidłowa trasa MIDI";
    ErrEngineStopped => "The MIDI thread has ended", "Wątek MIDI zakończył pracę";
    ErrRejected => "The engine rejected a command (route or parts)",
        "Silnik odrzucił polecenie (trasa lub części)";
    ErrTimeSignature => "Host meter is not 4/4: bars stay four quarter notes",
        "Metrum hosta inne niż 4/4: takt nadal ma cztery ćwierćnuty";
    ErrWaitingForPlan => "No progression ready yet: the start moves to a later bar",
        "Progresja jeszcze niegotowa: start przesuwa się na dalszy takt";

    TipTempo => "Tempo: drag or scroll; double-click = 120",
        "Tempo: przeciągnij lub kółko; podwójne kliknięcie = 120";
    TipBars => "Bars: drag or scroll; double-click = 8",
        "Takty: przeciągnij lub kółko; podwójne kliknięcie = 8";
    TipSeed => "Seed: drag or scroll; double-click = 1",
        "Ziarno: przeciągnij lub kółko; podwójne kliknięcie = 1";
    LearnArm => "MIDI LEARN", "MIDI LEARN";
    LearnClear => "CLEAR MAPPING", "USUŃ MAPOWANIE";
    LearnCancel => "CANCEL", "ANULUJ";
    MidiIn => "MIDI IN", "MIDI IN";
    TipMidiIn => "Choose the MIDI input of the controller used for MIDI learn",
        "Wybierz wejście MIDI kontrolera używanego do MIDI learn";
    MidiInTitle => "MIDI input", "Wejście MIDI";
    MidiInIntro => "Virtual: the app's own port improwizator-in, connected by hand (aconnect, pw-link, a patchbay). System port: the app connects to it itself.",
        "Wirtualny: własny port aplikacji improwizator-in, łączony ręcznie (aconnect, pw-link, patchbay). Port systemowy: aplikacja łączy się z nim sama.";
    MidiInVirtual => "Virtual port improwizator-in", "Wirtualny port improwizator-in";
    MidiInOmni => "OMNI", "OMNI";
    TipMidiInOmni => "On: the MIDI channel of a mapping is ignored",
        "Włączone: kanał MIDI mapowania jest ignorowany";
    MidiInClearAll => "CLEAR ALL", "USUŃ WSZYSTKO";
    TipMidiInClearAll => "Remove every MIDI learn mapping",
        "Usuń wszystkie mapowania MIDI learn";
    LearnPrompt => "LEARN: MOVE A KNOB / PRESS A KEY", "LEARN: RUSZ POKRĘTŁEM / NACIŚNIJ KLAWISZ";
    LearnNeedsCc => "This parameter needs a CC", "Ten parametr wymaga CC";
    LearnMovedFrom => "Moved from", "Przeniesiono z";
    TipMute => "Mutes the part at once; the next notes return after clicking again",
        "Wycisza część od razu; kolejne nuty wracają po ponownym kliknięciu";
    TipVoices => "Number of chord voices: drag or scroll; double-click = 4",
        "Liczba głosów akordu: przeciągnij lub kółko; podwójne kliknięcie = 4";
    TipPosition => "Lowest note of the chord: drag or scroll; double-click = G3",
        "Najniższa nuta akordu: przeciągnij lub kółko; podwójne kliknięcie = G3";
    TipPadVelocity => "Pad note velocity (immediate): drag or scroll; double-click = 85",
        "Głośność nut pada (od razu): przeciągnij lub kółko; podwójne kliknięcie = 85";
    TipPadType => "Pad chord type", "Typ akordu pada";
    TipPadTypeDisabled => "Dimmed: while FOLLOW is on the generator picks the chord types (turn FOLLOW off on the GENERATOR plate)",
        "Wygaszone: przy włączonym FOLLOW typy akordów wybiera generator (wyłącz FOLLOW na płycie GENERATOR)";
    TipVoicing => "Voice spread: CLOSE tight, OPEN with the second voice from the top an octave lower, WIDE wide",
        "Rozstaw głosów: CLOSE zwarty, OPEN z oktawą niżej drugi głos od góry, WIDE szeroki";
    TipLead => "Voice leading: smooth (least movement between chords) or off",
        "Prowadzenie głosów: gładkie (najmniejszy ruch między akordami) albo wyłączone";
    TipInversion => "Inversion: AUTO follows the position, 0 root position, 1-3 chord tone at the bottom",
        "Inwersja: AUTO wynika z pozycji, 0 postawa zasadnicza, 1-3 składnik akordu na dole";
    TipPadRhythm => "Pad rhythm: HOLD sustains the chord, the rest play a new chord every bar, half bar, quarter, eighth",
        "Rytm pada: HOLD trzyma akord, reszta to nowy akord co takt, pół taktu, ćwierćnutę, ósemkę";
    TipBassOctave => "Bass octave (C2 = 36): drag or scroll; double-click = 2",
        "Oktawa basu (C2 = 36): przeciągnij lub kółko; podwójne kliknięcie = 2";
    TipBassGate => "Note length within the step, immediate: drag or scroll; double-click = 60%",
        "Długość nuty w kroku, działa od razu: przeciągnij lub kółko; podwójne kliknięcie = 60%";
    TipBassVelocity => "Bass velocity (immediate): drag or scroll; double-click = 100",
        "Głośność basu (od razu): przeciągnij lub kółko; podwójne kliknięcie = 100";
    TipBassTrigger => "Bass root: the root of the key or the root of the current chord",
        "Podstawa basu: pryma tonacji albo pryma bieżącego akordu";
    TipAccent => "Stronger note at the start of every quarter note",
        "Mocniejsza nuta na początku każdej ćwierćnuty";
    TipBassNotes => "Bass notes: 1 root, 8 octave up, 5 fifth",
        "Nuty basu: 1 pryma, 8 oktawa wyżej, 5 kwinta";
    TipBassRhythm => "Bass rhythm: HOLD sustains the note, the rest are one step per bar, 1/2, 1/4, 1/8, 1/16 and triplets 1/8T, 1/16T",
        "Rytm basu: HOLD trzyma nutę, reszta to krok na takt, 1/2, 1/4, 1/8, 1/16 i triole 1/8T, 1/16T";
    TipArpOctaves => "Arpeggio range in octaves (1-4): drag or scroll; double-click = 2",
        "Zakres arpeggio w oktawach (1-4): przeciągnij lub kółko; podwójne kliknięcie = 2";
    TipRatchet => "Note repeats within the step (1-4; only when the step divides evenly): drag or scroll; double-click = 1",
        "Powtórzenia nuty w kroku (1-4; tylko gdy krok dzieli się równo): przeciągnij lub kółko; podwójne kliknięcie = 1";
    TipArpGate => "Note length within the step, immediate: drag or scroll; double-click = 50%",
        "Długość nuty w kroku, działa od razu: przeciągnij lub kółko; podwójne kliknięcie = 50%";
    TipArpVelocity => "Arpeggio velocity (immediate): drag or scroll; double-click = 90",
        "Głośność arpeggio (od razu): przeciągnij lub kółko; podwójne kliknięcie = 90";
    TipArpPattern => "Note order: UP ascending, DOWN descending, UP-DN up and down, RANDOM random, CHORD as in the chord, 1-3-2-4 fixed pattern",
        "Kolejność nut: UP w górę, DOWN w dół, UP-DN góra i dół, RANDOM losowo, AKORD jak w akordzie, 1-3-2-4 stały wzór";
    TipArpRate => "Arpeggio step length: 1/8, 1/16 and triplets 1/8T, 1/16T",
        "Długość kroku arpeggio: 1/8, 1/16 i triole 1/8T, 1/16T";
    TipRndDir => "On every chord change the arp draws a direction from UP, DOWN, UP-DN, 1-3-2-4, never the same twice in a row",
        "Przy każdej zmianie akordu arp losuje kierunek spośród UP, DOWN, UP-DN, 1-3-2-4, bez powtórzeń";
    TipArpRestart => "Lit: the cycle runs through chord changes; unlit: the cycle restarts with every chord",
        "Świeci: cykl biegnie przez zmiany akordów; zgaszony: cykl startuje od początku z każdym akordem";
    Manual => "MANUAL", "RĘCZNIE";
    NextChord => "NEXT >", "DALEJ >";
    ManualStatus => "MANUAL", "RĘCZNIE";
    TipManual => "Lit: the chord holds until you jump (pads, NEXT); unlit: the progression runs by itself. Switching does not restart anything",
        "Świeci: akord trwa, dopóki nie skoczysz (pady, DALEJ); zgaszony: progresja idzie sama. Przełączenie niczego nie restartuje";
    TipNextChord => "Jump to the next chord at the next bar (manual mode only)",
        "Skok do następnego akordu na początku następnego taktu (tylko tryb ręczny)";
    TipPadJump => "Jump to this chord at the next bar (manual mode only)",
        "Skok do tego akordu na początku następnego taktu (tylko tryb ręczny)";
    TipFollow => "Lit: the generator picks the Pad chord types. Unlit: all chords use the type from the PAD plate",
        "Świeci: typy akordów pada wybiera generator. Zgaszony: wszystkie akordy mają typ z płyty PAD";
    TipStyle => "Progression style: Classic is the old seeds, Pop I-V-vi-IV loops, Modal modal chords (a change waits like a seed change)",
        "Styl progresji: Klasyk to stare ziarna, Pop pętle I-V-vi-IV, Modalny akordy trybów (zmiana czeka jak zmiana ziarna)";
    TipComplexity => "Complexity: share of extended chords (7, 9, sus): drag or scroll; double-click = 3",
        "Złożoność: udział akordów rozszerzonych (7, 9, sus): przeciągnij lub kółko; podwójne kliknięcie = 3";
    TipTension => "Tension: tension curve and share of dominants in the phrase: drag or scroll; double-click = 5",
        "Napięcie: krzywa napięcia i udział dominant w frazie: przeciągnij lub kółko; podwójne kliknięcie = 5";
    TipPhrase => "Phrase length in bars (2-8): drag or scroll; double-click = 4",
        "Długość frazy w taktach (2-8): przeciągnij lub kółko; podwójne kliknięcie = 4";
    TipEnding => "Progression ending: Loop (leads back to the start), Authentic V-I, Plagal IV-I, Half cadence on V",
        "Zakończenie progresji: Pętla (prowadzi do początku), Autentyczna V-I, Plagalna IV-I, Półkadencja na V";
    DecoTitle => "HARMONY DECOR", "DEKORACJE HARMONII";
    DecoSecDom => "SEC.DOM", "DOM.WT";
    TipDecoSecDom => "Secondary dominant: a V7 or ii-V before the target chord",
        "Dominanta wtórna: V7 lub ii-V przed akordem docelowym";
    DecoBorrow => "BORROW", "POŻYCZ.";
    TipDecoBorrow => "Borrowed chords from the parallel key (iv, bVII, bVI...)",
        "Zapożyczenia: akordy z tonacji jednoimiennej (iv, bVII, bVI...)";
    DecoTritone => "TRITONE", "TRYTON";
    TipDecoTritone => "Tritone substitution: bII7 instead of V7",
        "Podstawienie trytonowe: bII7 zamiast V7";
    DecoSlash => "SLASH", "PRZEWR.";
    TipDecoSlash => "Inversions: the bass steps toward the next chord; works with the bass in CHORD mode",
        "Przewroty: bas krokiem do następnego akordu; działa przy basie w trybie CHORD";
    DecoPedal => "PEDAL", "PEDAŁ";
    TipDecoPedal => "A common bass under several chords (tonic or dominant); works with the bass in CHORD mode",
        "Wspólny bas pod kilkoma akordami (tonika lub dominanta); działa przy basie w trybie CHORD";
    DecoAmount => "DENSITY", "GĘSTOŚĆ";
    TipDecoAmount => "How often to decorate: drag or scroll; 0 = never; double-click = 5",
        "Jak często dekorować: przeciągnij lub kółko; 0 = wcale; podwójne kliknięcie = 5";
    TipLangToggle => "Interface language", "Język interfejsu";

    MidiPorts => "MIDI PORTS", "PORTY MIDI";
    TipMidiPorts => "Choose where Pad, Bass and Arp send MIDI",
        "Wybierz, dokąd Pad, Bas i Arp wysyłają MIDI";
    PortsTitle => "MIDI outputs", "Wyjścia MIDI";
    PortsIntro => "Virtual: the app's own port, connected by hand (aconnect, pw-link, a patchbay). System port: the app connects to it itself.",
        "Wirtualny: własny port aplikacji, łączony ręcznie (aconnect, pw-link, patchbay). Port systemowy: aplikacja łączy się z nim sama.";
    PortsTakesEffect => "A change takes effect at the next START.",
        "Zmiana działa od następnego START.";
    PortsLocked => "Stop playback to change the outputs",
        "Zatrzymaj odtwarzanie, aby zmienić wyjścia";
    PortsRefresh => "Refresh", "Odśwież";
    TipPortsRefresh => "Read the list of system MIDI ports again",
        "Wczytaj ponownie listę portów MIDI systemu";
    PortsNone => "No system MIDI ports found", "Nie znaleziono portów MIDI systemu";
    PortVirtual => "Virtual", "Wirtualny";
    PortMissing => "not found", "nie znaleziono";
    PortsSystem => "System ports", "Porty systemowe";

    About => "ABOUT", "O PROGRAMIE";
    TipAbout => "About Improwizator", "O programie Improwizator";
    AboutTitle => "About Improwizator", "O programie Improwizator";
    AboutDescription => "An instrument for assisted improvisation: it generates chord progressions and plays them as pad, bass and arpeggio parts on external synthesizers over MIDI.",
        "Instrument do wspomaganej improwizacji: generuje progresje akordów i gra je jako partie pada, basu i arpeggio na zewnętrznych syntezatorach przez MIDI.";
    AboutVersion => "Version", "Wersja";
    AboutAuthor => "Author", "Autor";
    AboutLicense => "License: GNU GPL v3.0 only (GPL-3.0-only). A commercial license is available, see COMMERCIAL.md.",
        "Licencja: wyłącznie GNU GPL v3.0 (GPL-3.0-only). Dostępna jest licencja komercyjna, zob. COMMERCIAL.md.";
    AboutRepository => "Source code", "Kod źródłowy";
    AboutLibraries => "Built with open-source libraries, among others egui/eframe and midir (MIT/Apache-2.0 licenses).",
        "Korzysta z bibliotek open source, m.in. egui/eframe i midir (licencje MIT/Apache-2.0).";
}

impl Msg {
    /// Text in the current UI language.
    pub fn t(self) -> &'static str {
        self.text(lang())
    }
}

/// `ERROR` text for the output that could not be opened.
pub fn no_output(lang: Lang, error: &str) -> String {
    match lang {
        Lang::En => format!("No MIDI output: {error}"),
        Lang::Pl => format!("Brak wyjścia MIDI: {error}"),
    }
}

/// Tooltip of a port or channel stepper key.
pub fn route_tip(lang: Lang, name: &str, label: &str) -> String {
    match lang {
        Lang::En => format!("{name}: {label}1; MIDI output of this part"),
        Lang::Pl => format!("{name}: {label}1; wyjście MIDI tej części"),
    }
}

/// Outputs (`PAD, BASS`) whose system port was not found and that use their virtual port.
pub fn port_fallback(lang: Lang, outputs: &str) -> String {
    match lang {
        Lang::En => format!("Port not found, using the virtual one: {outputs}"),
        Lang::Pl => format!("Brak portu, użyto wirtualnego: {outputs}"),
    }
}

/// The saved MIDI learn file could not be read or written.
pub fn learn_config_error(lang: Lang, error: &str) -> String {
    match lang {
        Lang::En => format!("MIDI learn file: {error}"),
        Lang::Pl => format!("Plik MIDI learn: {error}"),
    }
}

/// The chosen MIDI input port is missing, the virtual input is used.
pub fn midi_in_fallback(lang: Lang, port: &str) -> String {
    match lang {
        Lang::En => format!("MIDI input not found, using the virtual one: {port}"),
        Lang::Pl => format!("Brak wejścia MIDI, użyto wirtualnego: {port}"),
    }
}

/// No MIDI input could be opened.
pub fn no_midi_in(lang: Lang, error: &str) -> String {
    match lang {
        Lang::En => format!("No MIDI input: {error}"),
        Lang::Pl => format!("Brak wejścia MIDI: {error}"),
    }
}

/// Number of mappings shown in the MIDI input window.
pub fn midi_in_mappings(lang: Lang, n: usize) -> String {
    match lang {
        Lang::En => format!("Mappings: {n}"),
        Lang::Pl => format!("Mapowania: {n}"),
    }
}

/// The system port list could not be read.
pub fn ports_list_error(lang: Lang, error: &str) -> String {
    match lang {
        Lang::En => format!("Cannot list MIDI ports: {error}"),
        Lang::Pl => format!("Nie można odczytać portów MIDI: {error}"),
    }
}

/// Status of the engine: `bar` is 1-based.
pub fn engine_status(lang: Lang, playing: bool, bar: u64, bpm: f64) -> String {
    status_text(lang, playing, bar, bpm, false, None)
}

/// Like [`engine_status`] with the manual mode: ` | MANUAL` and ` → N` (1-based) for a waiting jump.
pub fn status_text(
    lang: Lang,
    playing: bool,
    bar: u64,
    bpm: f64,
    manual: bool,
    queued: Option<usize>,
) -> String {
    let mut text = match (lang, playing) {
        (Lang::En, true) => format!("Playing: bar {bar}, {bpm:.0} BPM"),
        (Lang::Pl, true) => format!("Gra: takt {bar}, {bpm:.0} BPM"),
        (_, false) => format!("{}, {bpm:.0} BPM", Msg::Stopped.text(lang)),
    };
    if manual {
        text.push_str(" | ");
        text.push_str(Msg::ManualStatus.text(lang));
        if let (true, Some(q)) = (playing, queued) {
            text.push_str(&format!(" → {}", q + 1));
        }
    }
    text
}

/// A message on the display; stored as data so that it follows the language switch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Notice {
    NoOutput(String),
    /// Names of the outputs that fell back to their virtual port.
    PortFallback(String),
    EngineStopped,
    Rejected,
    Plan(PlanError),
    /// Plugin: the host time signature is not four quarter notes long.
    TimeSignature,
    /// Plugin: the host plays but no plan was ready at the last bar boundary.
    WaitingForPlan,
    /// App: the MIDI learn file could not be read or written.
    LearnConfig(String),
    /// App: the chosen MIDI input port is missing, the virtual input is used.
    MidiInFallback(String),
    /// App: no MIDI input could be opened.
    NoMidiIn(String),
}

impl Notice {
    pub fn text(&self) -> String {
        let lang = lang();
        match self {
            Notice::NoOutput(e) => no_output(lang, e),
            Notice::PortFallback(outputs) => port_fallback(lang, outputs),
            Notice::EngineStopped => Msg::ErrEngineStopped.text(lang).to_string(),
            Notice::Rejected => Msg::ErrRejected.text(lang).to_string(),
            Notice::Plan(e) => e.message(),
            Notice::TimeSignature => Msg::ErrTimeSignature.text(lang).to_string(),
            Notice::WaitingForPlan => Msg::ErrWaitingForPlan.text(lang).to_string(),
            Notice::LearnConfig(e) => learn_config_error(lang, e),
            Notice::MidiInFallback(port) => midi_in_fallback(lang, port),
            Notice::NoMidiIn(e) => no_midi_in(lang, e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn has_polish_diacritics(s: &str) -> bool {
        s.chars().any(|c| "ąćęłńóśźżĄĆĘŁŃÓŚŹŻ".contains(c))
    }

    #[test]
    fn impro_lang_overrides_the_locale() {
        assert_eq!(
            detect(Some("en"), None, None, Some("pl_PL.UTF-8")),
            Lang::En
        );
        assert_eq!(
            detect(Some("PL"), Some("en_US.UTF-8"), None, None),
            Lang::Pl
        );
    }

    #[test]
    fn locale_variables_are_read_in_order_skipping_empty_ones() {
        assert_eq!(detect(None, None, None, Some("pl_PL.UTF-8")), Lang::Pl);
        assert_eq!(
            detect(None, Some("pl_PL.UTF-8"), None, Some("en_US.UTF-8")),
            Lang::Pl
        );
        assert_eq!(
            detect(None, Some(""), Some("en_US.UTF-8"), Some("pl_PL")),
            Lang::En
        );
        assert_eq!(
            detect(None, Some(""), Some(""), Some("pl_PL.UTF-8")),
            Lang::Pl
        );
        assert_eq!(detect(None, None, None, Some("en_US.UTF-8")), Lang::En);
        assert_eq!(detect(None, None, None, Some("")), Lang::En);
        assert_eq!(detect(None, None, None, None), Lang::En);
        assert_eq!(detect(Some("xx"), None, None, Some("pl_PL")), Lang::Pl);
    }

    #[test]
    fn english_texts_have_no_polish_diacritics() {
        for m in Msg::ALL {
            assert!(!has_polish_diacritics(m.text(Lang::En)), "{m:?}");
        }
        let all = [
            no_output(Lang::En, "x"),
            port_fallback(Lang::En, "PAD"),
            learn_config_error(Lang::En, "x"),
            midi_in_fallback(Lang::En, "x"),
            no_midi_in(Lang::En, "x"),
            midi_in_mappings(Lang::En, 2),
            ports_list_error(Lang::En, "x"),
            route_tip(Lang::En, "CH", "+"),
            engine_status(Lang::En, true, 1, 120.0),
            engine_status(Lang::En, false, 1, 120.0),
        ];
        for s in all {
            assert!(!has_polish_diacritics(&s), "{s}");
        }
    }

    #[test]
    fn every_text_is_non_empty_in_both_languages() {
        for m in Msg::ALL {
            assert!(
                !m.text(Lang::En).is_empty() && !m.text(Lang::Pl).is_empty(),
                "{m:?}"
            );
        }
    }
}
