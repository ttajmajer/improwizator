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
  z kadencjami) i Modalny (akordy charakterystyczne dla skali, wampy). Regulujesz złożoność,
  napięcie, długość frazy i zakończenie frazy. Generator jest deterministyczny: to samo ziarno
  i te same ustawienia zawsze dają tę samą progresję, więc łatwo wrócić do tej, która się podobała.
- **12 tonacji i 7 skal** (dur, moll, dorycka, frygijska, lidyjska, miksolidyjska, lokrycka),
  od 1 do 16 akordów w progresji, 1, 2 albo 4 takty na akord.
- **Trzy części, każda na własnym porcie i kanale MIDI:**
  - **PAD**: akordy od 1 do 8 głosów, układ zwarty, otwarty albo szeroki, płynne prowadzenie głosów,
    przewroty, rytm;
  - **BASS**: pryma tonacji albo akordu, warianty z oktawą i kwintą, rytmy od całej nuty do triol
    szesnastkowych, akcenty;
  - **ARP**: arpeggiator ze wzorcami w górę, w dół, losowo i po akordzie, 1-4 oktawy, ratchet, gate.
- **Tryby akceptacji zmian:** zmiana strukturalna (tonacja, skala, styl itd.) wchodzi od następnego
  taktu, po końcu bieżącej sekwencji albo dopiero po zatwierdzeniu. Progresja nie urywa się w pół
  frazy, chyba że tego chcesz.
- **Bezpieczeństwo nut:** każde NOTE ON ma NOTE OFF. STOP, PANIC, zamknięcie okna i start aplikacji
  wysyłają All Notes Off.
- Interfejs po polsku i angielsku, przełączany w trakcie gry; motyw ciemny i jasny.
- Wątek MIDI czasu rzeczywistego niezależny od GUI.

## Instalacja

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

## Interfejs

Sterowanie myszą:

- **Pokrętła:** przeciągnij w pionie albo użyj kółka. **Podwójne kliknięcie** przywraca wartość domyślną.
- **Klawisze:** kliknięcie; dioda pokazuje wybraną opcję.
- Kółko nad rzędami STYL i KONIEC FRAZY przewija wybór.

### Ekran główny HARMONIA

![Ekran główny](docs/img/screen-harmonia-pl.png)

| Kontrolka | Znaczenie |
|---|---|
| TEMPO | 20-400 BPM (domyślnie 120), działa od następnego taktu |
| TAKTY | liczba akordów w progresji, 1-16 (domyślnie 8) |
| ZIARNO / LOSUJ ZIARNO | ziarno generatora / losowe ziarno |
| PROGRESJA | pady akordów ze stopniem rzymskim; bieżący świeci |
| SKALA | DUR, MOLL, DORYCKA, FRYGIJSKA, LIDYJSKA, MIKSOLID., LOKRYCKA |
| TAKTÓW NA AKORD | 1, 2 albo 4 |
| TONACJA | C-B |
| AKCEPTACJA ZMIAN | kiedy wchodzą zmiany: TAKT (następny takt), SEKW. (koniec sekwencji), SEKW.+OK (koniec sekwencji po ZASTOSUJ) |
| START / STOP, ZASTOSUJ, PANIC | start/stop, zatwierdzenie czekających zmian, wyciszenie nut |

Wyświetlacz pokazuje tonację, skalę, styl, tempo, bieżący akord i jego stopień, nuty PAD, BAS i ARP,
numer taktu, pozycję w progresji i stan (`GRA`, `STOP`, `OCZEKUJE`, `CZEKA NA ZASTOSUJ`).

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

MUTE, PORT/KAN, VELOCITY, GATE i TEMPO działają od razu. Wszystko inne to zmiana strukturalna, która
wchodzi według trybu AKCEPTACJA ZMIAN, i to we wszystkich częściach w tym samym takcie.

Pełny opis każdej kontrolki, trybów akceptacji i generatora: [docs/uzytkowanie.md](docs/uzytkowanie.md).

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
- Generator ma style Klasyk, Pop i Modalny, tylko z akordami ze skali; akordy pożyczone, dominanty
  wtórne i style Jazz/Blues są w planach.
- Brak priorytetu czasu rzeczywistego: pod dużym obciążeniem CPU timing może pływać o kilka milisekund.


## Dla programistów

Workspace Cargo z trzema crate'ami:

- `crates/core` (`impro-core`): czysta teoria muzyki bez czasu i wejścia-wyjścia. Skale, akordy,
  generator progresji, render nut dla Pada, Basu i Arpa. Deterministyczny, z testami jednostkowymi.
- `crates/midi`: silnik na siatce tickowej i wątek czasu rzeczywistego, jedyny właściciel portów MIDI
  (ALSA-seq przez `midir`), sterowany komendami przez kanał.
- `crates/app`: panel `eframe`/`egui`, budowa planu z ustawień, tryby akceptacji zmian, tłumaczenia
  interfejsu.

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
