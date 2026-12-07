# Improwizator

[English](README.md) | **Polski**

**Improwizator** to instrument do wspomaganej improwizacji dla Linuksa. Generuje progresje akordów
w wybranej tonacji, skali i stylu, a potem gra je jako trzy części (PAD, BASS i ARP) przez MIDI
na Twoich syntezatorach. Grasz razem z nim i na żywo zmieniasz tonację, skalę albo styl. Każda część
podąża za bieżącym akordem, więc wszystko zostaje w tonacji.

![Improwizator: ciemny motyw, progresja w stylu Modalnym, C dorycka](docs/img/panel-pl.png)

![Improwizator: jasny motyw](docs/img/panel-light-pl.png)

## Możliwości

- **Generator progresji** w trzech stylach: Klasyk, Pop (przepływ tonika, subdominanta, dominanta
  z kadencjami) i Modalny (akordy charakterystyczne dla skali i wampy). Regulujesz złożoność,
  napięcie, długość frazy i zakończenie frazy. Generator jest deterministyczny: to samo ziarno
  i te same ustawienia zawsze dają tę samą progresję, więc łatwo wrócić do tej, która się podobała.
- **Harmonia złożona:** pięć opcjonalnych dekoracji progresji (dominanty wtórne z ii–V, akordy
  zapożyczone z tercją pikardyjską i biegiem bVI–bVII–I, podstawienie trytonowe, przewroty slash,
  bas pedałowy), sterowanych gałką GĘSTOŚĆ od 0 do 10. Pady akordów mają etykiety funkcji,
  np. „V7/ii · A7”, a nazwy akordów są zapisane poprawnie dla tonacji.
- **12 tonacji i 7 skal** (dur, moll, dorycka, frygijska, lidyjska, miksolidyjska, lokrycka),
  od 1 do 16 akordów w progresji, 1, 2 albo 4 takty na akord.
- **Modulacja:** przełącznik ZMIANA SKOK/MOST przy TONACJI. W trybie MOST zmiana tonacji lub skali
  gra 2-taktowy most dobrany do odległości między tonacjami i ląduje na nowej tonice;
  diody TONACJI podpowiadają pokrewne tonacje.
- **Trzy części, każda na własnym porcie i kanale MIDI:**
  - **PAD**: akordy od 1 do 8 głosów, układ zwarty, otwarty albo szeroki, płynne prowadzenie głosów,
    przewroty, rytm;
  - **BASS**: pryma tonacji albo akordu, warianty z oktawą i kwintą, rytmy od całej nuty do triol
    szesnastkowych, akcenty;
  - **ARP**: arpeggiator ze wzorcami w górę, w dół, losowo i po akordzie, 1-4 oktawy, ratchet, gate
    oraz opcjonalny losowy kierunek, losowany od nowa przy każdym akordzie (LOS. KIER.).
- **Tryby akceptacji zmian:** zmiana strukturalna (tonacja, skala, styl itd.) wchodzi od następnego
  taktu, po końcu bieżącej sekwencji albo dopiero po zatwierdzeniu. Progresja nie urywa się w pół
  frazy, chyba że tego chcesz.
- **Akordy ręcznie:** RĘCZNIE trzyma bieżący akord, dopóki nie skoczysz kliknięciem pada progresji
  albo przyciskiem DALEJ; skok następuje na początku następnego taktu.
- **MIDI learn:** sterowanie panelem z kontrolera MIDI: prawy klik na kontrolce, potem ruch
  pokrętłem albo klawisz. Działa w aplikacji i we wtyczkach VST3 i CLAP.
- **Bezpieczeństwo nut:** każde NOTE ON ma NOTE OFF. STOP, PANIC, zamknięcie okna i start aplikacji
  wysyłają All Notes Off.
- Interfejs po polsku i angielsku, przełączany w trakcie gry; motyw ciemny i jasny.
- Wątek MIDI czasu rzeczywistego niezależny od GUI.
- **Wtyczki** (VST3, CLAP i LV2): ten sam generator w Twoim DAW, zsynchronizowany z jego transportem.

## Instalacja

**Gotowe paczki:** pobierz `improwizator-<wersja>-linux-x86_64.tar.gz` ze
[strony wydań](https://github.com/ttajmajer/improwizator/releases/latest) (aplikacja i wtyczki, glibc 2.35+: Ubuntu 22.04, Debian 12, Fedora 36 lub
nowsze) i postępuj według `INSTALL.txt` w środku. Budowanie ze źródeł:

Wymagania:

- Linux z sekwencerem ALSA (`/dev/snd/seq`) i sesja graficzna (X11 lub Wayland).
- Rust stable (zob. `rust-toolchain.toml`), np. przez <https://rustup.rs>.
- Nagłówki ALSA i `pkg-config`:
  - Debian/Ubuntu: `sudo apt install libasound2-dev pkg-config`
  - Arch/Manjaro: `sudo pacman -S alsa-lib pkgconf`
  - Fedora: `sudo dnf install alsa-lib-devel pkgconf`

Budowanie i uruchomienie:

```
git clone <adres-repozytorium> improwizator
cd improwizator
cargo run -p app --release
```

Plik wykonywalny trafia do `target/release/app`; można go skopiować w dowolne miejsce.

Opcje (zmienne środowiskowe):

```
IMPRO_LANG=pl|en         # język interfejsu (domyślnie wg locale systemu: pl* -> polski, inaczej angielski)
IMPRO_THEME=light|dark   # motyw okna (domyślnie motyw systemu)
IMPRO_STYLE=classic|pop|modal   # styl startowy generatora (domyślnie pop)
```

Język można też przełączyć w trakcie pracy przełącznikiem `EN | PL` w nagłówku panelu.
`O PROGRAMIE` w nagłówku pokazuje wersję, autora i licencję.

## Pierwsze kroki

### 1. Podłącz syntezatory

Improwizator sam nie wydaje dźwięku. Tworzy trzy wyjściowe porty MIDI, które istnieją, dopóki
aplikacja działa:

| Część | Port ALSA | Kanał domyślny |
|---|---|---|
| PAD | `improwizator-pad:pad` | 1 |
| BASS | `improwizator-bass:bass` | 2 |
| ARP | `improwizator-arp:arp` | 3 |

Połącz je z syntezatorami sprzętowymi (USB-MIDI) albo programowymi.

**ALSA (najmniejsze opóźnienie):**

```
aconnect -l                                       # klienci i porty
aconnect improwizator-pad:pad  <klient>:<port>    # np. aconnect improwizator-pad:pad 24:0
aconnect improwizator-bass:bass <klient>:<port>
aconnect improwizator-arp:arp  <klient>:<port>
```

**PipeWire:** porty są widoczne jako `Midi-Bridge:improwizator-pad:pad` itd. Połącz je w
`qpwgraph`/Helvum albo z wiersza poleceń:

```
pw-link -o | grep improwizator
pw-link 'Midi-Bridge:improwizator-pad:pad' '<syntezator>:<wejście-midi>'
```

**Z aplikacji:** `PORTY MIDI` w nagłówku panelu otwiera okno wyjść MIDI. Dla PAD, BASS i ARP wybierz
port wirtualny (domyślnie, łączony ręcznie jak wyżej) albo istniejący port MIDI systemu (interfejs
USB-MIDI, wejście syntezatora programowego), z którym aplikacja połączy się sama. `Odśwież` wczytuje
listę portów ponownie. Wybór można zmienić tylko po zatrzymaniu, działa od następnego START; otwierane
są ponownie tylko zmienione wyjścia. Gdy wybranego portu przy START nie ma, wyjście używa portu
wirtualnego, a wyświetlacz o tym informuje. Wybór nie jest zapisywany między uruchomieniami.

![Okno wyjść MIDI](docs/img/midi-ports.png)

**Demo jedną komendą:** `scripts/demo.sh` buduje aplikację, uruchamia trzy instancje darmowego
syntezatora Helm (LV2 przez `jalv`) i łączy MIDI oraz audio. Wymaga PipeWire z wireplumberem,
`pipewire-jack`, `jalv` i Helma.

### 2. Graj

1. Wybierz **TONACJĘ** i **SKALĘ**.
2. Na płycie **GENERATOR** wybierz styl (KLASYK / POP / MODALNY), a pokrętłem **TAKTY** liczbę akordów.
3. Kliknij **START**. Wyświetlacz pokazuje bieżący akord, nuty każdej części i numer taktu; bieżący
   akord świeci w rzędzie **PROGRESJA**.
4. Progresja się nie podoba? Pokręć **ZIARNO** albo kliknij **LOSUJ ZIARNO**. Zapisz ziarno
   z wyświetlacza, jeśli chcesz wrócić do progresji.
5. W domyślnym trybie (SEKW.+OK) zmiany migają i czekają. Kliknij **ZASTOSUJ**, a wejdą od początku
   następnej sekwencji.
6. **STOP** zatrzymuje grę; **PANIC** wycisza wiszące nuty i gra dalej.

![Oczekująca zmiana tonacji: D miga, wyświetlacz pokazuje „CZEKA NA ZASTOSUJ”](docs/img/panel-pending-pl.png)

### 3. Sterowanie z kontrolera

Kliknij prawym przyciskiem dowolną kontrolkę, potem pokręć gałką albo naciśnij klawisz na kontrolerze
MIDI: kontrolka zostaje przypisana (zapala się na niej kropka). Pokrętła i wybory przyjmują CC,
przełączniki CC albo Note On, przyciski (ZASTOSUJ, LOSUJ ZIARNO, START/STOP, PANIC, DALEJ) Note On
albo CC. W aplikacji link `MIDI IN` w nagłówku otwiera okno portu wejściowego; podłącz kontroler do
`improwizator-in` albo wybierz go tam. Mapy zapisują się między uruchomieniami. We wtyczkach VST3
i CLAP mapy są częścią projektu.

## Interfejs

Sterowanie myszą:

- **Pokrętła:** przeciągnij w pionie albo użyj kółka. **Podwójne kliknięcie** przywraca wartość domyślną.
- **Klawisze:** kliknięcie; dioda pokazuje wybraną opcję.
- Kółko nad rzędami STYL i KONIEC FRAZY przewija wybór.
- **Prawy klik:** menu MIDI learn dla kontrolki.
- Okno skaluje się z zachowaniem proporcji; minimalny rozmiar to 1020x440.

### Ekran główny HARMONIA

![Ekran główny](docs/img/screen-harmonia-pl.png)

| Kontrolka | Znaczenie |
|---|---|
| TEMPO | 20-400 BPM (domyślnie 120), działa od następnego taktu |
| TAKTY | liczba akordów w progresji, 1-16 (domyślnie 8) |
| ZIARNO / LOSUJ ZIARNO | ziarno generatora / losowe ziarno |
| PROGRESJA | pady akordów ze stopniem rzymskim (akordy z dekoracjami pokazują funkcję, np. „V7/ii · A7”); bieżący świeci; w trybie RĘCZNIE kliknięcie ustawia skok w kolejce |
| SKALA | DUR, MOLL, DORYCKA, FRYGIJSKA, LIDYJSKA, MIKSOLID., LOKRYCKA |
| TAKTÓW NA AKORD | 1, 2 albo 4 |
| TONACJA | C-B; diody podpowiadają pokrewne tonacje |
| ZMIANA | SKOK (nowa tonacja wchodzi wg trybu akceptacji) albo MOST (2-taktowy most, potem I nowej tonacji) |
| AKCEPTACJA ZMIAN | kiedy wchodzą zmiany: TAKT (następny takt), SEKW. (koniec sekwencji), SEKW.+OK (koniec sekwencji po ZASTOSUJ) |
| RĘCZNIE, DALEJ > | trzymanie akordu do skoku (kliknij pad albo DALEJ; skok na początku następnego taktu) |
| START / STOP, ZASTOSUJ, PANIC | start/stop, zatwierdzenie czekających zmian, wyciszenie nut |

Wyświetlacz pokazuje tonację, skalę, styl, tempo, bieżący akord i jego stopień, nuty PAD, BAS i ARP,
numer taktu, pozycję w progresji i stan (`GRA`, `STOP`, `OCZEKUJE`, `CZEKA NA ZASTOSUJ`, a także `MOST ...` lub `RĘCZNIE -> n`, gdy czeka most albo skok ręczny).

### BASS i ARP

![Płyty BASS i ARP](docs/img/plates-bass-arp-pl.png)

| Kontrolka | Znaczenie |
|---|---|
| MUTE, VELOCITY, GATE | wyciszenie (od razu), velocity 1-127, długość nuty 5-95% |
| PORT / KAN | port wyjściowy 1-3 i kanał MIDI 1-16 |
| OKTAWA (bas) | oktawa 0-4 |
| TONACJA / AKORD (bas) | bas gra prymę tonacji albo bieżącego akordu |
| 1, 1+8, 1+5, 1+5+8 (bas) | pryma, z oktawą, z kwintą |
| HOLD, TAKT, 1/2 … 1/16T | rytm: trzymanie, cały takt, wartości nut, triole |
| AKCENT | mocniejsza pierwsza nuta każdej ćwierćnuty |
| OKTAWY, RATCHET (arp) | zakres 1-4 oktaw, powtórzenia x1-x4 w kroku |
| UP, DOWN, UP-DN, RANDOM, AKORD, 1-3-2-4 (arp) | wzorzec arpeggio |
| CIĄGŁY (arp) | wzorzec biegnie przez zmiany akordów zamiast startować od nowa |
| LOS. KIER. (arp) | kierunek losowany od nowa przy każdym akordzie (UP, DOWN, UP-DN, 1-3-2-4) |

### PAD i GENERATOR

![Płyty PAD i GENERATOR](docs/img/plates-pad-generator-pl.png)

| Kontrolka | Znaczenie |
|---|---|
| GŁOSY | liczba głosów 1-8 |
| POZYCJA | najniższa nuta okna akordu, C2-C5 |
| TRIADA, SEPT., SUS2, SUS4, SEKSTA, NONA | typ akordu (wygaszone przy PAD FOLLOW) |
| CLOSE, OPEN, WIDE | rozstaw głosów |
| GŁADKO | płynne prowadzenie głosów (najmniejszy ruch między akordami) |
| INW AUTO / INW 0-3 | przewrót automatyczny albo stały |
| PAD FOLLOW | typy akordów wybiera generator |
| STYL PROGRESJI | KLASYK, POP, MODALNY |
| ZŁOŻONOŚĆ | 0-10: udział akordów rozszerzonych (septymy, nony, sus) |
| NAPIĘCIE | 0-10: ilość napięcia i dominant |
| FRAZA | długość frazy 2-8 taktów |
| KONIEC FRAZY | PĘTLA, AUTENTYCZNA (V-I), PLAGALNA (IV-I), PÓŁKADENCJA |
| GĘSTOŚĆ | 0-10: ile akordów mogą zastąpić dekoracje (0 = żadnego) |
| DEKORACJE HARMONII | DOM.WT, POŻYCZ., TRYTON, PRZEW., PEDAŁ: przełączniki pięciu dekoracji |

MUTE, PORT/KAN, VELOCITY, GATE, TEMPO i RĘCZNIE działają od razu. Wszystko inne to zmiana strukturalna, która
wchodzi według trybu AKCEPTACJA ZMIAN, i to we wszystkich częściach w tym samym takcie.

Pełny opis każdej kontrolki, trybów akceptacji, generatora, modulacji i MIDI learn: [docs/uzytkowanie.md](docs/uzytkowanie.md).

## Wtyczki (VST3, CLAP, LV2)

Poza samodzielną aplikacją Improwizator jest dostępny jako **wtyczka MIDI** dla DAW i hostów
wtyczek: **VST3** i **CLAP** (jeden build, dwa pakiety: `Improwizator.vst3` i `Improwizator.clap`)
oraz **LV2** (`improwizator.lv2`, URI `urn:improwizator:plugin`). Gotowe paczki: Linux x86_64 (VST3,
CLAP, LV2), Windows x86_64 i macOS 11+ (VST3, CLAP; universal Apple Silicon/Intel).

Wtyczka generuje tę samą progresję i gra te same trzy części, ale **wysyła wyłącznie MIDI, bez
dźwięku**. Wtyczki VST3 i CLAP otwierają jako edytor ten sam panel co aplikacja: każda zmiana to
zmiana parametru hosta (zapisywana jako automatyzacja), a automatyzacja rusza panelem. START, STOP,
PANIC i PORTY MIDI są pominięte (wtyczka podąża za transportem hosta, a host kieruje jej MIDI),
pokrętło TEMPO pokazuje tempo hosta. Wtyczka LV2 nie ma własnego GUI: używaj ogólnego panelu
parametrów hosta. Wszystkie 62 parametry są automatyzowalne we wszystkich formatach. Cały stan,
razem z ziarnem, językiem i rozmiarem edytora, zapisuje się w projekcie hosta.

![Panel jako edytor VST3 w Ardour](docs/img/plugin-editor.png)

### Instalacja

**Gotowe paczki:** pobierz archiwum dla swojego systemu ze [strony wydań](https://github.com/ttajmajer/improwizator/releases/latest)
(`linux-x86_64.tar.gz`, `windows-x86_64.zip` albo `macos-universal.zip`) i postępuj według
`INSTALL.txt` w środku. Wtyczki dla macOS nie są notaryzowane: `INSTALL.txt` podaje polecenie
`xattr`, które je odblokowuje.

Na Linuksie możesz też zbudować je ze źródeł (Rust stable, `python3`), bez `sudo`:

```
scripts/plugin-install.sh
```

Skrypt instaluje `~/.lv2/improwizator.lv2`, `~/.vst3/Improwizator.vst3` i `~/.clap/Improwizator.clap`;
katalogi docelowe zmienisz przez `LV2_DIR`, `VST3_DIR` i `CLAP_DIR`. Odinstalowanie to
usunięcie tych katalogów lub plików. Potem przeskanuj wtyczki w hoście.

### Routing

1. Utwórz **ścieżkę MIDI** i załaduj na niej Improwizatora (w hostach, które pokazują tylko
   instrumenty, wybierz go z instrumentów).
2. Skieruj wyjście MIDI tej ścieżki do ścieżek instrumentów lub syntezatorów, po jednym na kanał:
   Pad na kanale 1, Bass na 2, Arp na 3 (kanały są parametrami, `Pad Channel` itd.).
3. Uruchom odtwarzanie w hoście.

Niektóre hosty nie ładują instrumentu bez wyjścia audio. Dla VST3 jest wariant z cichym wyjściem
stereo: `scripts/bundle-vst3.sh stereo-out`, a potem skopiuj `target/bundled/Improwizator.vst3` do
`~/.vst3/` ręcznie (`scripts/plugin-install.sh` buduje wariant domyślny).

### Transport

- Wtyczka gra **tylko wtedy, gdy gra host**. Startuje na najbliższej granicy taktu hosta, a pozycja
  w progresji podąża za numerem taktu hosta.
- Stop wysyła All Notes Off. Pętla lub skok kursora restartuje progresję na początku taktu.
- Tempo pochodzi z hosta; `Tempo (when host has none)` działa tylko wtedy, gdy host go nie podaje.
- Zakładany jest takt 4/4; w innych metrach takt to cztery ćwierćnuty.
- Zmiany strukturalne (tonacja, skala, styl, ...) wchodzą wg `Apply Changes`: `From bar`,
  `From sequence` albo `From sequence + Apply`. W ostatnim trybie zmiany czekają na wyzwalacz `Apply`.
  `Randomize Seed` losuje nowe ziarno i nową progresję. Mute, velocity, gate, kanał i tempo
  zapasowe działają od razu.

### Parametry

| Grupa | Przykłady |
|---|---|
| Harmony (1xx) | `Key`, `Scale`, `Chords in Progression`, `Progression Style`, `Complexity`, `Tension`, `Apply Changes`, `Decoration Density`, `Manual Chords`, `Key Change` |
| Pad (2xx) | `Pad Mute`, `Pad Velocity`, `Pad Channel`, `Pad Rhythm`, `Pad Voices`, `Pad Chord Type` |
| Bass (3xx) | `Bass Gate`, `Bass Octave`, `Bass Rhythm`, `Bass Root`, `Bass Notes` |
| Arp (4xx) | `Arp Rate`, `Arp Pattern`, `Arp Octaves`, `Arp Ratchet`, `Arp Continuous`, `Arp Random Direction` |
| Wyzwalacze (9xx) | `Randomize Seed`, `Apply`, `Next Chord`, `Chord 1`-`8` |

Nazwy parametrów są takie, jak pokazuje host (po angielsku). Pełna lista z zakresami i wartościami
domyślnymi: [docs/uzytkowanie.md](docs/uzytkowanie.md#9-wtyczki-vst3-clap-lv2).

### Ograniczenia

- Samodzielna aplikacja działa tylko na Linuksie; wtyczka LV2 nie ma własnego panelu (ogólny panel parametrów hosta), żadna wtyczka nie wysyła dźwięku.
- Sprawdzone dotąd w Ardour 9.8 na Linuksie (VST3 i LV2). Wersje dla Windows i macOS przechodzą
  walidator VST3 Steinberga, ale nie były jeszcze uruchamiane w DAW. Pozostałe hosty (Reaper, Bitwig, Qtractor, Carla) nie są
  zweryfikowane; w krótkim teście Qtractor załadował wtyczkę, ale nie zaobserwowano MIDI. Lista
  kontrolna dla własnego hosta jest w instrukcji.
- Port wyjściowy części nie jest wybieralny: jest jedno wyjście MIDI, części rozróżnia kanał.
- Licencja wtyczek jest taka sama jak aplikacji (zob. [Licencja](#licencja)).

*VST jest zastrzeżonym znakiem towarowym firmy Steinberg Media Technologies GmbH.*
(VST is a registered trademark of Steinberg Media Technologies GmbH.)

## Rozwiązywanie problemów

- **Brak portów w `aconnect -l`:** czy aplikacja działa i czy w nagłówku jest `MIDI OUT` (nie
  `BRAK MIDI`)? Czy sekwencer ALSA jest załadowany (`ls /dev/snd/seq`)?
- **Porty są w `aconnect -l`, ale nie w `pw-link -o`:** most ALSA do PipeWire wymaga wireplumbera:
  `systemctl --user status wireplumber`.
- **Brak dźwięku:** sprawdź połączenie (`aconnect -l`, `pw-link -l`), wyjście audio i kanał
  syntezatora oraz ustawienia MUTE i VELOCITY.
- **Przez PipeWire timing „pływa”:** opóźnienie rośnie z quantum. Połącz bezpośrednio przez ALSA albo
  zmniejsz quantum: `pw-metadata -n settings 0 clock.force-quantum 256`.
- **Wiszące nuty po awarii lub `kill -9`:** kliknij PANIC albo uruchom aplikację ponownie (przy starcie
  wysyła All Notes Off).
- **Kafelkowe menedżery okien:** panel skaluje się z zachowaniem proporcji; ustaw okno jako pływające.

## Znane ograniczenia

- Wyjście zegara MIDI jest gotowe w silniku, ale jeszcze nie w GUI (pusty pasek u dołu jest dla niego
  zarezerwowany).
- Generator ma style Klasyk, Pop i Modalny; akordy spoza skali dają tylko opcjonalne dekoracje
  harmonii (PRZEW. i PEDAŁ słychać tylko przy basie w trybie AKORD); style Jazz/Blues są w planach.
- We wtyczkach VST3 i CLAP zmiany z MIDI learn nie są zgłaszane hostowi (jego ogólne suwaki pokazują
  starą wartość) i nie oznaczają projektu jako zmienionego: zapisz go ręcznie po nauczeniu.
- Brak priorytetu czasu rzeczywistego: pod dużym obciążeniem CPU timing może pływać o kilka milisekund.


## Dla programistów

Workspace Cargo z trzema crate'ami:

- `crates/core` (`impro-core`): czysta teoria muzyki bez czasu i wejścia-wyjścia. Skale, akordy,
  generator progresji, render nut dla Pada, Basu i Arpa. Deterministyczny, z testami jednostkowymi.
- `crates/midi`: silnik na siatce tickowej i wątek czasu rzeczywistego, jedyny właściciel portów MIDI
  (ALSA-seq przez `midir`), sterowany komendami przez kanał.
- `crates/app`: panel `eframe`/`egui`, budowa planu z ustawień, tryby akceptacji zmian, tłumaczenia
  interfejsu.
- `crates/plugin`, `crates/vst3`, `crates/lv2`: rdzeń wtyczek (parametry, synchronizacja z transportem, stan) oraz powłoki VST3/CLAP i LV2; zob. [rozdział o wtyczkach](docs/uzytkowanie.md#9-wtyczki-vst3-clap-lv2).

```
cargo test --workspace
cargo clippy --workspace --all-targets
cargo fmt --all --check
```

Jak pomóc w rozwoju: [CONTRIBUTING.md](CONTRIBUTING.md).
Dokumentacja po angielsku: [docs/en](docs/en).

## Licencja

Improwizator ma **podwójną licencję**:

- **GNU GPL v3.0** ([LICENSE](LICENSE), `GPL-3.0-only`): wolno używać, zmieniać i udostępniać, o ile
  pochodne zostają na GPL z pełnym kodem źródłowym. Urządzenie sprzętowe albo produkt wbudowany
  oparty na tym kodzie musi opublikować pełne źródła firmware i pozwolić użytkownikom wgrać zmieniony
  firmware (GPLv3, sekcja 6), więc zamknięty lub zablokowany sprzęt na GPL nie jest dozwolony.
- **Licencja komercyjna**: dla zamkniętych produktów, w tym instrumentów sprzętowych z zamkniętym
  firmware. Szczegóły: [COMMERCIAL.md](COMMERCIAL.md).

Wkłady przyjmujemy na podstawie umowy [CLA](CLA.md), która pozwala utrzymać podwójną licencję.

GPL chroni ten kod, nie pomysł: nie zabrania zbudowania podobnego instrumentu na kodzie napisanym
od zera.
