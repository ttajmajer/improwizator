# Improwizator: instrukcja użytkowania

[English](en/uzytkowanie.md) | **Polski**

Dokument opisuje wersję z gałęzi `main` (stan na 2026-10-18). Nazwy kontrolek są takie, jak na ekranie.
Wartości domyślne i zakresy pochodzą z kodu (`crates/app/src`, `crates/midi/src`, `crates/core/src`).
Czego nie dało się sprawdzić, oznaczono jako „niesprawdzone”. Dźwięku na głośnikach nie sprawdzano.

## 1. Uruchomienie i porty MIDI

```
cargo run -p app --release
```

Aplikacja tworzy trzy wirtualne klienty ALSA-seq, po jednym porcie każdy. Porty istnieją tylko, gdy
aplikacja działa.

| Część | Klient:port | Port w oknie | Kanał domyślny |
|---|---|---|---|
| PAD | `improwizator-pad:pad` | 1 | 01 |
| BASS | `improwizator-bass:bass` | 2 | 02 |
| ARP | `improwizator-arp:arp` | 3 | 03 |
| zegar | `improwizator-sync:sync` | (4) | nie dotyczy |

- Trasę każdej części zmienia się na jej płycie: PORT 1-3 i KAN 01-16 (przyciski `-` i `+`).
  Dwie części nie mogą mieć tej samej pary port + kanał (komunikat na wyświetlaczu).
- Zmiana trasy działa od razu; na starej trasie wysyłany jest NOTE OFF i CC 123.
- Czwarty port zegara MIDI: silnik jest gotowy (`Outputs::alsa_pad_bass_arp_sync()`, komenda `SetSync`,
  domyślnie wyłączony, tylko bajty czasu rzeczywistego: Start, Clock, Stop), ale **GUI go jeszcze nie obsługuje**.
  Aplikacja tworzy tylko trzy porty, a pasek ZEGAR MIDI u dołu okna jest zarezerwowany i pusty.
  Port `improwizator-sync:sync` nie pojawi się w `aconnect -l`.
- Jeśli nie da się utworzyć wyjść, wyświetlacz pokazuje komunikat `Brak wyjścia MIDI: ...`,
  a w nagłówku jest napis `BRAK MIDI` (zamiast `MIDI OUT`); START i PANIC są wtedy nieaktywne.
- `O PROGRAMIE` w nagłówku otwiera okno z nazwą, wersją, autorem, licencją (GPL-3.0-only, licencja
  komercyjna: `COMMERCIAL.md`) i adresem repozytorium.

## 2. Łączenie z syntezatorami

### Wybór portów w aplikacji

`PORTY MIDI` w nagłówku otwiera okno „Wyjścia MIDI”: jeden wiersz na PAD, BASS i ARP, w każdym lista
z portem wirtualnym (`Wirtualny: improwizator-pad:pad` itd., domyślnie) i portami MIDI systemu
(na Linuksie porty ALSA-seq, z którymi można się połączyć, np. `Midi Through:Midi Through Port-0 14:0`).
Własne porty aplikacji nie są na liście. `Odśwież` czyta listę ponownie.

- Port systemowy: aplikacja sama się z nim łączy (klient `improwizator-pad` z portem `pad` połączonym
  z wybranym portem, widać to w `aconnect -l`). Połączenie ręczne nie jest wtedy potrzebne.
- Zmiana jest możliwa tylko po zatrzymaniu (w trakcie gry listy są nieaktywne, podpowiedź mówi dlaczego)
  i działa od następnego START. Otwierane są ponownie tylko zmienione wyjścia, więc pozostałe porty
  wirtualne i połączenia z nimi zostają.
- Port szukany jest po nazwie; gdy zmienił się tylko numer klienta (`24:0` -> `28:0`), aplikacja go znajdzie.
  Gdy wybranego portu przy START nie ma albo nie da się z nim połączyć, wyjście używa portu wirtualnego,
  a wyświetlacz i okno pokazują `Brak portu, użyto wirtualnego: ...`. Kolejny START próbuje ponownie.
- Wybór nie jest zapisywany: po uruchomieniu wszystkie wyjścia są wirtualne.
- Port zegara (`improwizator-sync:sync`) nie ma wiersza, bo GUI go jeszcze nie otwiera.

### ALSA (bez PipeWire)

Ścieżka bezpośrednia ma najlepszy timing: jitter wynosi ok. 0,1-0,3 ms bez obciążenia
(przez most PipeWire odbiorca widzi zdarzenia w cyklu grafu, czyli do długości quantum).

```
aconnect -l                                         # klienci i porty
aconnect improwizator-pad:pad  <klient>:<port>      # np. syntezator ALSA-seq lub sprzęt USB-MIDI
aconnect -d improwizator-pad:pad <klient>:<port>    # rozłączenie
aseqdump -p improwizator-pad:pad                    # podgląd nut z portu
```

Ograniczenie: `helm-synth` w trybie standalone ma tylko port Midi Through (zwykle `14:0`), który rozsyła
każde zdarzenie do wszystkich odbiorców, więc kilka instancji nie rozdzieli części (`docs/test-rig.md`).
Rozdzielenie daje dopiero host `jalv` z `pipewire-jack` (poniżej).

### PipeWire

Porty ALSA-seq widać w PipeWire jako `Midi-Bridge:improwizator-pad:pad` itd. Nazwy portów docelowych zależą od hosta
(dla `jalv` z zestawu testowego: `helm-pad:lv2_events_in`).

```
pw-link -o | grep -i improwizator                   # nasze porty (wyjściowe)
pw-link -i | grep -i -E 'midi|events'               # porty wejściowe MIDI
pw-link 'Midi-Bridge:improwizator-pad:pad' 'helm-pad:lv2_events_in'
pw-link -d 'Midi-Bridge:improwizator-pad:pad' 'helm-pad:lv2_events_in'
```

Połączenia można też zrobić graficznie w `qpwgraph` (niesprawdzone w tym projekcie).

### Demo i zestaw testowy

```
scripts/demo.sh            # aplikacja + 3 instancje Helma, MIDI i audio połączone
scripts/demo.sh 2          # liczba instancji Helma (domyślnie 3)
```

`demo.sh` wymaga aktywnych `pipewire` i `wireplumber` (sprawdza je), buduje wersję release, czeka na trzy porty,
uruchamia Helmy i je łączy: `helm-pad` <- pad, `helm-bass` <- bass, `helm-arp` <- arp. Zamknięcie okna aplikacji
albo Ctrl+C sprząta całość. Dalej kliknij START w oknie Improwizatora.

Zestaw testowy osobno (`scripts/test-rig.sh`, opis i ograniczenia w `docs/test-rig.md`):

```
RIG_BACKEND=jalv scripts/test-rig.sh up        # startuje instancje Helma (jalv)
scripts/test-rig.sh connect                    # po starcie aplikacji: port źródłowy istnieje tylko, gdy działa
scripts/test-rig.sh status
scripts/test-rig.sh down
```

Wymagania: PipeWire + wireplumber, `pipewire-jack`, `jalv` (najlepiej `jalv.gtk3`) z wtyczką Helm
(`http://tytel.org/helm`), a dla backendu standalone `helm-synth`. Zmienne:

| Zmienna | Domyślnie |
|---|---|
| `RIG_BACKEND` | `auto` (`jalv`, gdy jest pipewire-jack, inaczej `standalone`) |
| `RIG_PORTS` | `improwizator-pad:pad improwizator-bass:bass improwizator-arp:arp` |
| `RIG_NAMES` | `helm-pad helm-bass helm-arp` |
| `RIG_N` | liczba portów |
| `RIG_JALV` | `auto` (`jalv.gtk3`, jeśli jest i działa X, inaczej `jalv`) |
| `RIG_URI` | `http://tytel.org/helm` |
| `RIG_DISPLAY` | `$DISPLAY` lub `:0` |
| `RIG_THROUGH`, `RIG_HELM` | `14:0`, `helm-synth` (tylko standalone) |

Ograniczenie backendu standalone: wszystkie instancje słyszą wszystko (Midi Through, Helm odbiera omni), więc
nie rozdziela części. Jedna instancja: `RIG_N=1 scripts/test-rig.sh up`.

## 3. Interfejs

![Panel](img/panel-pl.png)

Układ: pośrodku ekran główny HARMONIA, po lewej BASS nad ARP, po prawej PAD nad płytą GENERATOR.
Okno ma ok. 1530x660 jednostek i skaluje się z zachowaniem proporcji; minimum 1020x440.

### Sterowanie myszą

- **Pokrętło:** przeciągnij pionowo (w górę zwiększa) albo użyj kółka nad pokrętłem; **podwójne kliknięcie
  przywraca wartość domyślną** (podaną niżej). Podpowiedź (tooltip) pojawia się po najechaniu.
- **Klawisz:** kliknięcie. Diody: świeci wybrana opcja, przyciski włącz/wyłącz świecą, gdy aktywne.
- **STYL PROGRESJI i KONIEC FRAZY:** dodatkowo kółko nad rzędem klawiszy przewija wybór (z zawijaniem).
- Pady PROGRESJA tylko wyświetlają akordy (bieżący jest podświetlony); nie reagują na kliknięcia.
- Oczekujące zmiany migają (2 Hz), patrz sekcja 4.

### Ekran główny HARMONIA

- **Wyświetlacz:** tonacja, skala, typ akordu Pada (albo `FOLLOW`) i styl generatora, tempo, nazwa i stopień
  bieżącego akordu, numer taktu (od START), pozycja `n/N` w progresji, linie `PAD`, `BAS`, `ARP` (grane nuty i
  rytm; przy zatrzymaniu ustawienia części lub `MUTE`) oraz linia stanu: `STOP | ...`, `GRA | ...`,
  `OCZEKUJE`, `CZEKA NA ZASTOSUJ`, a przy błędzie `! komunikat`.
- **TEMPO:** 20-400 BPM, domyślnie 120. Działa od następnego taktu i nie podlega trybom akceptacji.
- **TAKTY:** 1-16, domyślnie 8. Liczba akordów progresji (jeden pad na akord). Zmiana jest strukturalna.
- **ZIARNO:** nieskończone pokrętło, 64-bitowe ziarno wyświetlane jako 16 cyfr szesnastkowych, domyślnie
  `0000000000000001`.
- **LOSUJ ZIARNO:** ustawia ziarno z zegara systemowego.
- **PROGRESJA (pady):** akordy z numerem stopnia i nazwą. Do 8 akordów w jednym rzędzie, więcej w dwóch.
- **SKALA:** DUR (domyślnie), MOLL, DORYCKA, FRYGIJSKA, LIDYJSKA, MIKSOLID., LOKRYCKA.
- **TONACJA:** C (domyślnie), C#, D, D#, E, F, F#, G, G#, A, A#, B.
- **TAKTÓW NA AKORD:** 1 (domyślnie), 2, 4. Sekwencja trwa `TAKTY x TAKTÓW NA AKORD` taktów.
- **AKCEPTACJA ZMIAN:** TAKT, SEKW., SEKW.+OK (domyślnie SEKW.+OK), sekcja 4.
- **START / STOP:** uruchamia i zatrzymuje (przycisk zmienia napis).
- **ZASTOSUJ:** aktywny tylko w trybie SEKW.+OK, gdy czekają zmiany (wtedy miga).
- **PANIC:** wycisza wszystkie brzmiące nuty (sekcja 6).
- **RĘCZNIE:** klawisz trybu ręcznego (opis niżej).
- **DALEJ >:** skok do następnego akordu (tylko tryb ręczny).

#### Tryb ręczny

Klawisz RĘCZNIE działa od razu (nie podlega trybom akceptacji i niczego nie restartuje). Gdy świeci, akord trwa, dopóki go nie zmienisz:

- Klik w pad progresji (tylko w trybie ręcznym; w AUTO nic nie robi) albo DALEJ > ustawia skok. Skok następuje na początku następnego taktu.
- Pad oczekujący miga, a wyświetlacz pokazuje `RĘCZNIE → N` (N: numer akordu, od 1). Kolejny klik przed taktem zmienia cel skoku.
- Powrót ręczny → auto: progresja gra dalej od następnego akordu po trzymanym.
- Pętla trzymanego akordu nie losuje kierunku Arpa (LOS. KIER.).
- Wtyczka: te same skoki wyzwalają triggery `trigger.next_chord` (902) i `trigger.chord_1..8` (903-910). MIDI learn można ustawić na DALEJ i na pady 1-8. Po relokacji hosta (skok kursora, pętla) progresja startuje od akordu 1.

### Płyta BASS

- **MUTE:** wycisza część od razu.
- **OKTAWA:** 0-4, domyślnie 2 (wyświetla `OKT. n`).
- **GATE:** 5%-95% co 5%, domyślnie 60%. Długość nuty w kroku, działa od razu.
- **VELOCITY:** 1-127, domyślnie 100, działa od razu.
- **PORT / KAN:** trasa MIDI, domyślnie 2 / 02.
- **TONACJA / AKORD:** podstawa basu to pryma tonacji albo pryma bieżącego akordu (domyślnie TONACJA).
- **AKCENT:** mocniejsza nuta na początku każdej ćwierćnuty (domyślnie włączony).
- **1, 1+8, 1+5, 1+5+8:** nuty basu: pryma, oktawa wyżej, kwinta (domyślnie 1).
- **Rytm:** HOLD (trzyma nutę), TAKT, 1/2, 1/4, 1/8 (domyślnie), 1/16, 1/8T, 1/16T (triole).

### Płyta ARP

- **MUTE, VELOCITY (1-127, domyślnie 90), GATE (5%-95%, domyślnie 50%), PORT / KAN (domyślnie 3 / 03).**
- **OKTAWY:** zakres 1-4, domyślnie 2.
- **RATCHET:** powtórzenia nuty w kroku, x1-x4, domyślnie x1; tylko gdy krok dzieli się równo.
- **Wzorce:** UP (domyślnie), DOWN, UP-DN, RANDOM, AKORD (kolejność jak w akordzie), 1-3-2-4 (stały wzór).
- **Długość kroku:** 1/8, 1/16 (domyślnie), 1/8T, 1/16T. Arp nie ma trybu HOLD.
- **AKCENT:** jak w basie (domyślnie włączony).
- **CIĄGŁY:** świeci: cykl biegnie przez zmiany akordów; zgaszony (domyślnie): cykl startuje od początku z każdym akordem.
- **LOS. KIER. (RND DIR):** świeci: kierunek jest losowany przy każdej zmianie akordu spośród UP, DOWN, UP-DN, 1-3-2-4, nigdy ten sam dwa razy z rzędu.
  Pierwszy akord po START gra wzór wybrany na płycie; pętla trzymanego akordu (np. HOLD, tryb ręczny) nie losuje ponownie. Domyślnie zgaszony.
- Arp gra akordy progresji; dolna granica okna to stałe C4 (60), bez kontrolki.

### Płyta PAD

- **MUTE, VELOCITY (1-127, domyślnie 85), PORT / KAN (domyślnie 1 / 01).** Pad ma stałą bramkę 90% (brak pokrętła GATE).
- **GŁOSY:** 1-8, domyślnie 4.
- **POZYCJA:** najniższa nuta okna akordu, C2-C5 (MIDI 36-72), domyślnie G3 (55).
- **Typ akordu:** TRIADA, SEPT., SUS2, SUS4, SEKSTA, NONA. Wygaszone przy włączonym FOLLOW (typy wybiera wtedy
  generator), z wyjątkiem stylu Klasyk, który typ bierze z tych klawiszy. Bez FOLLOW domyślny typ to SEPT.
- **Rozstaw:** CLOSE (domyślnie), OPEN, WIDE.
- **GŁADKO:** voice leading (najmniejszy ruch głosów między akordami), domyślnie włączony.
- **INW AUTO:** kolejne kliknięcia przełączają `INW AUTO` (z pozycji), `INW 0`, `INW 1`, `INW 2`, `INW 3`.
- **Rytm:** HOLD (trzyma akord), TAKT (domyślnie), 1/2, 1/4, 1/8.

### Płyta GENERATOR

- **PAD FOLLOW:** świeci (domyślnie): typy akordów Pada wybiera generator; zgaszony: wszystkie akordy mają typ z płyty PAD.
- **STYL PROGRESJI:** KLASYK, POP (domyślnie), MODALNY.
- **ZŁOŻONOŚĆ:** 0-10, domyślnie 3.
- **NAPIĘCIE:** 0-10, domyślnie 5.
- **FRAZA:** 2-8 taktów, domyślnie 4.
- **KONIEC FRAZY:** PĘTLA (domyślnie), AUTENTYCZNA (V-I), PLAGALNA (IV-I), PÓŁKADENCJA (na V).
- **GĘSTOŚĆ:** 0-10, domyślnie 5; czwarte pokrętło płyty (opis w rozdziale 5).
- **DEKORACJE HARMONII:** rząd pięciu przełączników z diodą: DOM.WT, POŻYCZ., TRYTON, PEDAŁ, PRZEWR. (opis w rozdziale 5, „Dekoracje harmonii").

Mute, trasa i velocity działają od razu, tak samo GATE (Bass, Arp). Wszystko inne jest zmianą strukturalną.

## 4. Tryby akceptacji zmian

„Sekwencja” to jedno przejście progresji od pierwszego akordu. Przełącznik AKCEPTACJA ZMIAN decyduje, kiedy
zmiana strukturalna (patrz niżej) wchodzi do gry.

| Tryb | Wyświetlacz | Zachowanie |
|---|---|---|
| TAKT | `OD TAKTU` | zmiana idzie od razu, wchodzi od początku następnego taktu; bieżący akord dogrywa się |
| SEKW. | `OD SEKWENCJI` | zmiana idzie od razu, nowa progresja startuje, gdy bieżąca skończy pętlę |
| SEKW.+OK (domyślny) | `OD SEKWENCJI+OK` | zmiany czekają; ZASTOSUJ miga; po kliknięciu jak SEKW. |

Przykład: progresja 8 akordów, 1 takt na akord, grasz takt 4 i zmieniasz tonację.

- **TAKT:** takty 1-4 grają starą progresję; od taktu 5 gra akord 5 nowej progresji (nowa tonacja), potem 6, 7, 8 i pętla
  od akordu 1. Oś taktów się nie przesuwa. Przy TAKTÓW NA AKORD > 1 wejście też następuje na początku następnego taktu,
  czyli może być w środku akordu (wg opisu w `engine.rs`; nie sprawdzano na słuch).
- **SEKW.:** takty 5-8 grają jeszcze stary akord 5-8; od taktu 9 nowa progresja startuje od akordu 1.
- **SEKW.+OK:** do kliknięcia ZASTOSUJ nic nie jest wysyłane (diody zmienionych kontrolek migają, status
  `CZEKA NA ZASTOSUJ`). Kliknięcie w takcie 6 daje start nowej progresji w takcie 9; kliknięcie po rozpoczęciu taktu 9
  czeka do następnej granicy sekwencji (takt 17).

Szczegóły:

- Kolejka w silniku ma jedno miejsce: ostatnia zmiana wygrywa. START i STOP ją czyszczą.
- Przełączenie trybu przy niewysłanych zmianach wysyła je zgodnie z nowym trybem (TAKT i SEKW. od razu, SEKW.+OK czeka).
- Przy zatrzymaniu nic się nie wysyła; START gra bieżące ustawienia.
- Po nowej długości progresji (np. 3 zamiast 4) faza liczy się od startu nowej sekwencji.
- **Natychmiast:** MUTE, PORT i KAN, VELOCITY, GATE (Bass, Arp) oraz TEMPO (od następnego taktu).
- **Strukturalne (czekają według trybu):** TONACJA, SKALA, TAKTY, ZIARNO, TAKTÓW NA AKORD, wszystkie ustawienia GENERATORA
  (w tym PAD FOLLOW), na płytach PAD, BASS i ARP wszystko poza wymienionymi wyżej (typ akordu, GŁOSY, POZYCJA, rozstaw,
  GŁADKO, inwersja, rytm, OKTAWA, nuty basu, TONACJA/AKORD, AKCENT, OKTAWY, RATCHET, wzorzec, krok, CIĄGŁY).
  Wszystkie części zmieniają się w tym samym takcie.
- **Miganie:** czekający wybór miga, a dotychczas grana opcja zostaje zapalona. Pokrętło w oczekiwaniu przełącza obraz
  między nową a grającą wartością. Wyświetlacz pokazuje `OCZEKUJE` (zmiana jest w silniku) albo `CZEKA NA ZASTOSUJ`.

### Zmiana tonacji: SKOK i MOST

Przełącznik **ZMIANA: SKOK / MOST** przy klawiszach TONACJA (domyślnie SKOK; parametr 118, klucz MIDI learn `key_change`).

- **SKOK:** stare zachowanie, nowa progresja wchodzi od razu według trybu akceptacji (sekcja 4).
- **MOST:** zmiana tonacji lub skali gra najpierw 2-taktowy most (akord na takt) dobrany do odległości między tonacjami,
  potem nowa progresja. Pierwszy akord nowej progresji jest wtedy zawsze I (tylko w pierwszym przebiegu; dalej progresja
  gra normalnie). Bas w moście gra pierwiastki akordów mostu także w trybie TONACJA.

Przykłady z C (nazwy akordów jak na padach):

| Cel | Most | Reguła |
|---|---|---|
| C → Cm | Fm – G7 | ta sama pryma, zmiana skali |
| C → Am | Dm – E7 | równoległa/względna, kadencja nowej tonacji |
| C → G | Am – D7 | sąsiad na kole kwintowym |
| C → F | Dm – C7 | sąsiad na kole kwintowym |
| C → Db | G#7sus4 – G#7 | półton wyżej |
| C → D | Em7 – A7 | sekunda wielka |
| C → E | C/E – B7 | tercja wielka |
| C → F# | G#m7 – C#7 | trytonus |
| skale modalne | akord charakterystyczny skali | np. C → C dorycka: F – Bb |

Zawsze kończy się kadencją nowej tonacji (V7 dla DUR i MOLL, dla trybów modalnych akord charakterystyczny: bVII, bII albo II).

**Moment wejścia:**

| Tryb | Zachowanie |
|---|---|
| TAKT | most od następnego taktu |
| SEKW. | most zamiast 2 ostatnich taktów sekwencji (gdy za późno: po sekwencji) |
| SEKW.+OK | po zatwierdzeniu ZASTOSUJ, jak w SEKW. |
| RĘCZNIE | most od następnego taktu; w czasie mostu pady i DALEJ są ignorowane, po moście trzymany jest akord I |

Druga zmiana tonacji w czasie mostu tworzy łańcuch (kolejny most do nowego celu). Natychmiastowe zmiany, STOP i START przerywają most.

**Wyświetlacz i pady:** czekający most pokazuje `MOST → G`, grający `MOST C→G 1/2`. Pady w moście są przygaszone, pad 1 miga
z etykietą I, a w lądowaniu świeci. **Diody TONACJA** podpowiadają pokrewne tonacje: bliskie na kole kwintowym świecą jaśniej
(do 3 kwint), tonacja równoległa/względna na zielono.

**Wtyczki:** most gra także w VST3, CLAP i LV2 (z transportem hosta; po relokacji transportu bez mostu).

## 5. Generator progresji

Generator jest czysty i deterministyczny: **to samo ziarno i te same ustawienia (tonacja, skala, TAKTY, styl, suwaki,
KONIEC FRAZY) dają tę samą progresję.** Zapamiętaj ziarno z wyświetlacza, żeby do niej wrócić.

Jak działa (`crates/core/src/gen`): progresję dzieli na frazy długości FRAZA (kształt A A' B A''), ustala kadencje
wg KONIEC FRAZY, układa akordy po funkcjach tonika/subdominanta/dominanta z rosnącą krzywą napięcia, bierze akordy
ze słownika danej skali i na końcu je ozdabia wg ZŁOŻONOŚCI i naprawia reguły (np. dwa takie same akordy obok siebie).

- **KLASYK:** stary generator; te same ziarna dają te same progresje co dawniej. Ignoruje ZŁOŻONOŚĆ, NAPIĘCIE, FRAZĘ
  i KONIEC FRAZY; typ akordu bierze z klawiszy płyty PAD.
- **POP:** przepływ T-S-D, dominanta rozwiązuje się, frazy kończą się na dominancie.
- **MODALNY:** akordy charakterystyczne dla trybu, wampy, prawie bez dominant (dobry do DORYCKA, FRYGIJSKA, LIDYJSKA...).
- **ZŁOŻONOŚĆ:** prawdopodobieństwo, że akord będzie rozszerzony (septyma, nona, seksta, sus), wynosi ZŁOŻONOŚĆ x 10 %.
  Przy 3 większość akordów to proste trójdźwięki (ok. 30% rozszerzonych), przy 8 ok. 80% to septymy, none, seksty i sus.
  Przy wyłączonym PAD FOLLOW typ narzuca płyta PAD i ten suwak nie zmienia typów.
- **NAPIĘCIE:** amplituda krzywej napięcia, udział dominant i akordów sus. Niskie: spokojniej, wysokie: więcej napięcia.
- **FRAZA:** długość frazy w taktach (8 akordów to A A', 16 to A A' B A'' przy frazie 4).
- **KONIEC FRAZY:** PĘTLA zostawia ostatni akord otwarty, żeby prowadził do pierwszego (silnik gra w pętli);
  AUTENTYCZNA kończy V-I, PLAGALNA IV-I, PÓŁKADENCJA na V.

Zmienne środowiskowe aplikacji (pełna lista: `rg IMPRO_ crates`; w kodzie aplikacji tylko poniższe trzy):

```
IMPRO_STYLE=classic|pop|modal cargo run -p app --release   # styl startowy (też klasyk, modalny; wielkość liter bez znaczenia)
IMPRO_THEME=light|dark cargo run -p app --release          # motyw okna; domyślnie motyw systemu
IMPRO_LANG=en|pl cargo run -p app --release                # język interfejsu
```

`IMPRO_STYLE` ustawia tylko styl początkowy (domyślnie POP, nieznana wartość daje POP); potem zmienia się go klawiszami STYL.
`IMPRO_LANG=en|pl` wybiera język interfejsu (domyślnie z ustawień systemu: `pl*` daje polski, w przeciwnym razie angielski; przełącznik EN | PL
w nagłówku panelu zmienia go w trakcie działania).
Pozostałe `IMPRO_RT_PRIO` i `IMPRO_SYNC_BARS` czytają wyłącznie testy i pomiary jittera (`crates/midi/src/scheduler.rs`,
`crates/midi/tests/sync_jitter.rs`), aplikacja ich nie używa.

### Dekoracje harmonii

Rząd DEKORACJE HARMONII w płycie GENERATOR ma pięć przełączników z diodą, a GĘSTOŚĆ jest czwartym pokrętłem płyty (pasa pełnej szerokości już nie ma). Dekoracje zamieniają
niektóre akordy gotowej progresji na akordy spoza skali, odwrócenia i pedały. Nigdy nie dodają ani nie usuwają akordów
i nie ruszają pierwszego akordu. Wszystko wyłączone (albo GĘSTOŚĆ 0) daje progresję identyczną jak bez dekoracji.
Przykłady w C-dur dla progresji C Am F G:

- **DOM.WT (SEC.DOM):** dominanta wtórna przed akordem durowym lub molowym, który nie jest toniką: V7/x zamiast poprzedniego akordu
  (przed Am gra E7, przed Dm gra A7). Przy ZŁOŻONOŚCI od 3 bywa całe ii-V/x (np. Em7 A7 przed Dm). Etykieta „V7/ii · A7".
- **POŻYCZ. (BORROW):** akord z równoległej tonacji (dur pożycza z molu, moll z duru), o tej samej funkcji: w C-dur IV jako iv (Fm),
  ii jako iiø7, V przed tonią jako bVII (Bb, „backdoor"), vi jako bVI (Ab), iii jako bIII (Eb). W molu: v jako V7, iv jako IV.
  Dochodzą tercja pikardyjska (zakończenie molowej tonacji na akordzie durowym) i ciąg bVI-bVII-I (Ab Bb C).
- **TRYTON (TRITONE):** dominanta rozwiązująca się o kwintę w dół zamienia się w dominantę o tryton dalej: G7 przed C staje się Db7.
  Etykieta „SubV · Db7". Może też zastąpić dominantę wtórną.
- **PEDAŁ (PEDAL):** 2-4 kolejne akordy nad wspólnym basem: tonika na początku (C, F/C, C) albo dominanta przed kadencją.
  Etykieta np. „V/ped · G/C". Żaden z akordów pedału nie ma dźwięku o półton nad basem.
- **PRZEWR. (SLASH):** trzecia, kwinta lub septyma akordu w basie, tak by bas szedł stopniem (1-2 półtony) do basu następnego akordu:
  C/E przed F, A7/C# przed Dm. Etykieta „I/3 · C/E". Nie dotyczy akordów sus ani akordów pedału.
- **GĘSTOŚĆ:** 0-10, domyślnie 5 (0 = bez dekoracji). Pułap zamian harmonicznych (DOM.WT, POŻYCZ., TRYTON) to `ceil(TAKTY x GĘSTOŚĆ / 20)`:
  przy 8 akordach GĘSTOŚĆ 5 pozwala na 2 zamiany, 10 na 4. PRZEWR. i PEDAŁ zmieniają tylko bas i nie liczą się do pułapu.
  Styl progresji zmienia szanse (MODALNY rzadziej dodaje dominanty i SubV, a częściej pożycza akordy).
- **Etykiety padów:** pad zmienionego akordu pokazuje funkcję i akord, np. „V7/ii · A7", „SubV · Db7", „I/3 · C/E", „V/ped · G/C".
- **Tryb akceptacji:** zmiana przełącznika lub GĘSTOŚCI jest zmianą strukturalną: czeka według trybu akceptacji jak zmiana STYLU (rozdział 4),
  a kontrolka miga do czasu zastosowania. Ziarno i ustawienia nadal wyznaczają progresję jednoznacznie.
- **Ograniczenie basu:** PRZEWR. i PEDAŁ słychać tylko, gdy płyta BASS gra prymę akordu (BAS: AKORD, w parametrach `Bass Root` = Chord).
  W trybie TONACJA bas gra prymę tonacji i ich nie wykonuje (etykieta pada i tak pokazuje basowy dźwięk).
- **MIDI learn i wtyczki:** przełączniki i GĘSTOŚĆ mają klucze `deco.secdom`, `deco.borrow`, `deco.tritone`, `deco.slash`, `deco.pedal`, `deco.amount`
  i parametry hosta 111-116. Domyślnie wszystko wyłączone; stary projekt lub stan wtyczki bez tych pól ładuje się bez dekoracji.

## 6. Bezpieczeństwo nut

Każde NOTE ON ma NOTE OFF; mimo to możliwe są wiszące nuty u odbiorcy, więc są zabezpieczenia:

- **PANIC:** NOTE OFF brzmiących nut i CC 123 (All Notes Off) na używanych kanałach. Odtwarzanie idzie dalej
  (następny akord zagra normalnie): to decyzja autora z 2026-10-17.
- **STOP:** NOTE OFF i CC 123, zatrzymanie odtwarzania.
- **Zamknięcie okna:** wątek MIDI jest zamykany, a aktywne nuty wyciszane (NOTE OFF i CC 123).
- **Start aplikacji:** CC 123 na każdym porcie i kanale tras.
- **`kill -9`:** zabity proces nie zdąży wysłać NOTE OFF, więc odbiornik zostaje z wiszącymi nutami
  (potwierdzone testem). Uruchom aplikację ponownie (CC 123 przy starcie) albo kliknij PANIC.
- Port zegara nie dostaje CC 123 ani nut; PANIC nie rusza zegara.

## 7. Rozwiązywanie problemów

- **Brak portu w `aconnect -l`:** sprawdź, czy aplikacja działa i czy w nagłówku jest `MIDI OUT` (nie `BRAK MIDI`);
  sprawdź `ls /dev/snd/seq` (moduł sekwencera ALSA).
- **Port jest w `aconnect -l`, ale nie w `pw-link -o`:** most ALSA-seq do PipeWire nie działa; sprawdź
  `systemctl --user status wireplumber pipewire`. Przy nieaktywnym wireplumberze most nie pokazywał portów.
- **Brak dźwięku:** czy port jest połączony (`aconnect -l` lub `pw-link -l`), czy audio syntezatora jest podłączone
  do głośników, czy w oknie Helma wczytano patch (niesprawdzone, czy pusty Helm milczy), głośność systemu,
  diody MUTE, VELOCITY, kanał (Helm odbiera omni). W standalone `helm-synth` bez JACK nie ma portów audio.
- **Wszystkie instancje grają to samo:** backend standalone przez Midi Through nie rozdziela części; użyj `jalv` (sekcja 2).
- **Jitter, nuty „rozjeżdżają się”:** przez most PipeWire opóźnienie rośnie z quantum (1024 przy 48 kHz to ok. 21 ms).
  Zmniejsz quantum albo połącz bezpośrednio przez ALSA (`aconnect`):

```
pw-metadata -n settings 0 clock.force-quantum 256   # test
pw-metadata -n settings 0 clock.force-quantum 0     # powrót do domyślnego
```

- **Okno się nie otwiera / `DISPLAY`:** aplikacja wymaga serwera X11 lub Wayland; skrypty ustawiają `DISPLAY=:0`,
  jeśli jest pusty (`RIG_DISPLAY` dla okien jalv).
- **i3 i inne okna kafelkowe:** menedżer narzuca rozmiar, a panel skaluje się z zachowaniem proporcji
  (z pasami na brzegach). Przy małych oknach kontrolki są małe; ustaw okno jako pływające
  (np. reguła dla tytułu `Improwizator`; konfiguracja i3 niesprawdzona).
- **Komunikat „Dwie części nie mogą mieć tego samego portu i kanału”:** zmień PORT lub KAN jednej z części.
- **Komunikat „Silnik odrzucił polecenie”:** silnik odmówił zmiany trasy lub części; sprawdź PORT/KAN.
- **Komunikat „Pad/Bas/Arp wychodzi poza zakres MIDI”:** zmień POZYCJĘ, OKTAWĘ lub OKTAWY.

## 8. Znane ograniczenia

- Smooth voice leading (GŁADKO) nie łączy się po zmianie progresji: każda wymiana startuje od POZYCJI Pada
  (parametr kontynuacji nie jest jeszcze użyty). Ponadto Smooth Pada nie jest równy ogólnemu `voice_lead`,
  a zachłanny dobór nie zawsze daje najmniejszy ruch (ok. 5% ziaren przy liczbie głosów innej niż rozmiar akordu).
- Znany wyścig UI po wymianie: przy kolejnej wymianie wysłanej, zanim UI odebrało stan, wyświetlana
  konfiguracja może krótko wyprzedzić grę (do następnego stanu).
- Jitter bez priorytetu czasu rzeczywistego: wątek pod obciążeniem CPU gubi terminy (rząd 6 ms, maks. 8-14 ms; dla zegara MIDI maks. 4-10 ms w pomiarze pod obciążeniem). Możliwe rozwiązania (rtkit, kolejka
  czasowa ALSA) są w planach. Przez most PipeWire dochodzi quantum.
- Zegar MIDI: silnik gotowy i zmierzony, brak obsługi w GUI (brak portu `improwizator-sync:sync`, pusty pasek ZEGAR MIDI).
- Generator: style Klasyk, Pop, Modalny; akordy spoza skali dają tylko DEKORACJE HARMONII (rozdział 5). Style Jazz, Blues,
  Ambient/Film nie są zaimplementowane. Akord co pół taktu też nie.
- PRZEWR. i PEDAŁ działają tylko przy basie w trybie AKORD (w trybie TONACJA bas ich nie gra).
- PANIC nie zatrzymuje odtwarzania (decyzja autora).
- Arp nie ma HOLD ani kontrolki pozycji; Pad nie ma kontrolki GATE.

## 9. Wtyczki (VST3, CLAP, LV2)

Wtyczki uruchamiają ten sam generator i te same trzy części co aplikacja, wewnątrz DAW lub hosta wtyczek.
Wysyłają **wyłącznie MIDI (bez dźwięku)** i podążają za transportem hosta. VST3 i CLAP otwierają jako
edytor ten sam panel co aplikacja (bez START/STOP, PANIC i MIDI PORTS; TEMPO pokazuje tempo hosta);
każda zmiana na panelu jest zmianą parametru hosta (zapisuje się jako automatyka). LV2 nie ma własnego
GUI: użyj ogólnego panelu parametrów hosta. Gotowe paczki: Linux x86_64 (VST3, CLAP, LV2), Windows x86_64
i macOS 11+ (VST3, CLAP); zob. stronę wydań.

### Formaty i instalacja

| Format | Pakiet | Uwagi |
|---|---|---|
| VST3 | `Improwizator.vst3` | jeden build z CLAP |
| CLAP | `Improwizator.clap` | ten sam plik `.so`, co w pakiecie VST3 |
| LV2 | `improwizator.lv2` | URI `urn:improwizator:plugin`; pliki Turtle są generowane z tabeli parametrów |

`scripts/plugin-install.sh` buduje (release) i instaluje dla bieżącego użytkownika, bez `sudo`:

- LV2 do `${LV2_DIR:-~/.lv2}/improwizator.lv2`;
- VST3 do `${VST3_DIR:-~/.vst3}/Improwizator.vst3`;
- CLAP do `${CLAP_DIR:-~/.clap}/Improwizator.clap`.

Ponowne uruchomienie podmienia pakiety. Same pakiety bez instalacji: `scripts/bundle-vst3.sh`
(`Improwizator.vst3` i `Improwizator.clap` w `target/bundled`). `crates/lv2/bundle.sh [--release] [KATALOG]` buduje tylko pakiet LV2 (domyślnie `target/lv2`);
sprawdzisz go przez `LV2_PATH="<KATALOG>" jalv -n urn:improwizator:plugin`. Odinstalowanie: usuń
`~/.lv2/improwizator.lv2`, `~/.vst3/Improwizator.vst3` i `~/.clap/Improwizator.clap`.

**Instrument bez audio.** Wtyczka nie ma portów audio. Host, który nie ładuje instrumentu bez wyjścia audio,
wymaga wariantu VST3 z cichym wyjściem stereo: `scripts/bundle-vst3.sh stereo-out` (argument to cecha Cargo
`stereo-out`), a potem ręcznie skopiuj `target/bundled/Improwizator.vst3` do `~/.vst3/`.

### Routing

1. Utwórz ścieżkę MIDI (albo ścieżkę instrumentu, jeśli host tego wymaga) i załaduj Improwizatora.
2. Skieruj wyjście MIDI tej ścieżki do ścieżek instrumentów lub syntezatorów. Każda część ma własny kanał:
   domyślnie Pad 1, Bass 2, Arp 3 (`Pad Channel`, `Bass Channel`, `Arp Channel`). Wtyczka ma jedno wyjście MIDI;
   port wyjściowy części nie jest wybieralny, tylko kanał.
3. Uruchom odtwarzanie w hoście.

### Zachowanie wobec transportu

| Zdarzenie hosta | Wtyczka |
|---|---|
| play | startuje na najbliższej granicy taktu hosta (od razu, gdy jest dokładnie na niej); pozycja w progresji podąża za numerem taktu hosta, więc zostaje w fazie z taktami hosta |
| stop | NOTE OFF dla każdej brzmiącej nuty i All Notes Off (CC 123) na używanych kanałach, potem cisza |
| pętla, skok kursora | wszystko jest wyciszane, a progresja startuje od nowa na najbliższym takcie nowej pozycji |
| zmiana tempa | pobierane z hosta; działa od następnego taktu. `Tempo (when host has none)` to tylko zapas, gdy host nie podaje tempa |
| brak informacji o transporcie | wtyczka nie gra |

Takt to zawsze cztery ćwierćnuty: w 3/4, 6/8 i innych metrach wtyczka też używa taktów po cztery ćwierćnuty.
Pozycje sprzed początku utworu czekają na jego początek.

### Stosowanie zmian

Mute, velocity, gate, kanał i tempo zapasowe działają od razu. Reszta to zmiany strukturalne i podlega
`Apply Changes`, tak jak w aplikacji (rozdział 4):

- `From bar`: zmiana wchodzi od następnego taktu;
- `From sequence`: nowa progresja startuje, gdy bieżąca skończy pętlę;
- `From sequence + Apply` (domyślnie): zmiany czekają, aż wyzwolisz `Apply` (w hoście: ustaw parametr z 0 na 1
  albo naciśnij jego przycisk). Gdy host jest zatrzymany, zmiany stosują się od razu, więc odtwarzanie startuje
  z nimi.

Wyzwalacze działają na zboczu narastającym (wartość przekracza 0,5); trzymanie wysokiej wartości ich nie powtarza.
`Randomize Seed` losuje nowe ziarno i generuje progresję od nowa. Ziarno nie jest parametrem hosta; zapisuje się
w stanie wtyczki w projekcie hosta razem ze wszystkimi parametrami, więc zapisany projekt po otwarciu gra tę samą
progresję.

### Parametry

Wszystkie 62 parametrów, wszystkie automatyzowalne. Nazwy host pokazuje tak, jak w tabeli (po angielsku). ID
nie zmienia się między wersjami (jest zapisane w projektach hosta); nowe parametry tylko się dopisuje.
„Promil kroku” oznacza, że 1000 to nuta długa jak krok.

**Harmonia (1xx)**

| ID | Parametr | Wartości | Domyślnie |
|---|---|---|---|
| 100 | Key | C, C#, D, D#, E, F, F#, G, G#, A, A#, B | C |
| 101 | Scale | Major, Minor, Dorian, Phrygian, Lydian, Mixolydian, Locrian | Major |
| 102 | Chords in Progression | 1 to 16 | 8 |
| 103 | Bars per Chord | 1 bar, 2 bars, 4 bars | 1 bar |
| 104 | Tempo (when host has none) | 20 to 400 BPM | 120 BPM |
| 105 | Progression Style | Classic, Pop, Modal | Pop |
| 106 | Complexity | 0 to 10 | 3 |
| 107 | Tension | 0 to 10 | 5 |
| 108 | Phrase Length (bars) | 2 to 8 | 4 |
| 109 | Phrase Ending | Loop, Authentic, Plagal, Half | Loop |
| 110 | Apply Changes | From bar, From sequence, From sequence + Apply | From sequence + Apply |
| 111 | Secondary Dominants | Off, On | Off |
| 112 | Borrowed Chords | Off, On | Off |
| 113 | Tritone Substitution | Off, On | Off |
| 114 | Slash Bass | Off, On | Off |
| 115 | Pedal Bass | Off, On | Off |
| 116 | Decoration Density | 0 to 10 | 5 |
| 117 | Manual Chords | Off, On | Off |
| 118 | Key Change | Jump, Bridge | Jump |

**Pad (2xx)**

| ID | Parametr | Wartości | Domyślnie |
|---|---|---|---|
| 200 | Pad Mute | Off, On | Off |
| 201 | Pad Velocity | 1 to 127 | 85 |
| 202 | Pad Channel | 1 to 16 | 1 |
| 203 | Pad Rhythm | Hold, 1 bar, 1/2, 1/4, 1/8 | 1 bar |
| 204 | Pad Voices | 1 to 8 | 4 |
| 205 | Pad Position | MIDI note 36 to 72 | 55 |
| 206 | Pad Spread | Close, Open, Wide | Close |
| 207 | Pad Smooth | Off, On | On |
| 208 | Pad Inversion | Auto, Root, 1st, 2nd, 3rd | Auto |
| 209 | Pad Chord Type | Triad, Seventh, Sus2, Sus4, Sixth, Ninth | Seventh |
| 210 | Pad Follow Generator | Off, On | On |

**Bass (3xx)**

| ID | Parametr | Wartości | Domyślnie |
|---|---|---|---|
| 300 | Bass Mute | Off, On | Off |
| 301 | Bass Velocity | 1 to 127 | 100 |
| 302 | Bass Gate (per mille of a step) | 50 to 950 | 600 |
| 303 | Bass Channel | 1 to 16 | 2 |
| 304 | Bass Octave | 0 to 4 | 2 |
| 305 | Bass Rhythm | Hold, 1 bar, 1/2, 1/4, 1/8, 1/16, 1/8T, 1/16T | 1/8 |
| 306 | Bass Accent | Off, On | On |
| 307 | Bass Root | Key, Chord | Key |
| 308 | Bass Notes | 1, 1+8, 1+5, 1+5+8 | 1 |

**Arp (4xx)**

| ID | Parametr | Wartości | Domyślnie |
|---|---|---|---|
| 400 | Arp Mute | Off, On | Off |
| 401 | Arp Velocity | 1 to 127 | 90 |
| 402 | Arp Gate (per mille of a step) | 50 to 950 | 500 |
| 403 | Arp Channel | 1 to 16 | 3 |
| 404 | Arp Octaves | 1 to 4 | 2 |
| 405 | Arp Rate | 1/8, 1/16, 1/8T, 1/16T | 1/16 |
| 406 | Arp Pattern | Up, Down, Up-Down, Random, As chord, 1-3-2-4 | Up |
| 407 | Arp Position | MIDI note 36 to 96 | 60 |
| 408 | Arp Accent | Off, On | On |
| 409 | Arp Continuous | Off, On | Off |
| 410 | Arp Ratchet | 1 to 4 | 1 |
| 411 | Arp Random Direction | Off, On | Off |

**Wyzwalacze (9xx)**

| ID | Parametr | Wartości | Domyślnie |
|---|---|---|---|
| 900 | Randomize Seed | trigger | - |
| 901 | Apply | trigger | - |
| 902 | Next Chord (`trigger.next_chord`) | trigger | - |
| 903-910 | Jump to Chord 1..8 (`trigger.chord_1..8`) | trigger | - |

Uwagi:

- `Pad Position`, `Arp Position`: położenie części na klawiaturze jako numer nuty MIDI (60 = środkowe C).
- `Pad Follow Generator` oraz typ akordu, głosy, rozstaw, smooth, inwersja i rytm działają jak na płycie PAD
  (rozdział 3); parametry BASS i ARP odpowiadają ich płytom.
- `Bass Root`: `Key` gra prymę tonacji, `Chord` prymę bieżącego akordu.
- `Arp Continuous`: po włączeniu wzorzec nie startuje od nowa przy każdym akordzie.

### Sprawdź w swoim hoście

Dotąd przetestowano: **Ardour 9.8 (VST3)**: wyjście MIDI na kanałach 1, 2 i 3, zgodnie z taktami; po stopie
Ardour sam wysyła All Notes Off. **Niesprawdzone:** Reaper, Bitwig, Carla; w Qtractorze wtyczka się ładuje, ale
w krótkim teście nie zaobserwowano MIDI. Lista kontrolna dla Twojego hosta:

1. Wtyczka pojawia się po przeskanowaniu i ładuje bez błędów; ogólny panel pokazuje 62 parametrów.
2. Odtwarzanie: z wyjścia MIDI płyną nuty (użyj monitora MIDI lub syntezatora) na kanałach 1, 2 i 3.
3. Pierwszy akord startuje dokładnie na takcie hosta, także gdy zaczynasz od środka taktu.
4. Stop: nuty milkną od razu i nic nie wisi.
5. Pętla lub przesunięcie kursora: progresja startuje od nowa na takcie, bez wiszących nut.
6. Zmień tempo hosta: części za nim podążają.
7. `Apply Changes` = `From sequence + Apply`: zmieniony `Key` czeka na wyzwolenie `Apply`.
8. Zapisz i otwórz projekt ponownie: ustawienia i ta sama progresja wracają.

### Ograniczenia

- Wersje dla Windows i macOS: sprawdzone walidatorem VST3 Steinberga, jeszcze nie w DAW;
  brak własnego GUI; brak audio.
- Zweryfikowany jest tylko wynik Ardour podany wyżej; zob. lista kontrolna.
- Zakładane takty 4/4; tempo i pozycja pochodzą z hosta tylko w zakresie, w jakim je podaje.
- Ta sama podwójna licencja co aplikacja (GPL-3.0-only albo licencja komercyjna, zob. `COMMERCIAL.md`).

VST jest zastrzeżonym znakiem towarowym firmy Steinberg Media Technologies GmbH.
(VST is a registered trademark of Steinberg Media Technologies GmbH.)

## 10. MIDI learn

MIDI learn pozwala sterować panelem z kontrolera MIDI (klawiatury z pokrętłami, padów). Działa w aplikacji i we wtyczkach VST3/CLAP;
w LV2 działają mapy wczytane ze stanu (bez uczenia).

### Uczenie

1. Kliknij kontrolkę **prawym przyciskiem**. Menu: `MIDI LEARN`, `CLEAR MAPPING` (gdy jest mapowanie), `CANCEL` (gdy kontrolka jest uzbrojona).
2. Kontrolka pulsuje na bursztynowo, a na ekranie panelu widać `LEARN: ...`. Ruszaj pokrętłem albo naciśnij klawisz kontrolera:
   pierwszy komunikat staje się źródłem. Naraz uzbrojona jest tylko jedna kontrolka.
3. Mapowanie oznacza kropka (LED) przy kontrolce; podpowiedź pokazuje źródło, np. `MIDI: CC 74, kanał 1`.
   Ruch pokrętła na kontrolerze przesuwa pierścień w panelu.

Anulowanie: `CANCEL`, `Esc`, ponowne `MIDI LEARN` na tej samej kontrolce albo uzbrojenie innej.

| Kontrolka | Przyjmuje |
|---|---|
| Pokrętła, wybory (skala, tonacja, typ akordu itd.), liczby | **tylko CC** (wartość 0-127 skaluje się do zakresu parametru; wybór: `floor(cc * n / 128)`) |
| Przełączniki (Bool, np. MUTE, SMOOTH) | CC (>= 64 = włączony) albo **Note On** (przełącza) |
| Przyciski i wyzwalacze (APPLY, RANDOM SEED; w aplikacji START/STOP, PANIC) | Note On albo CC (odpala przy przejściu przez 64 w górę) |

Note Off, pitch bend, Program Change, aftertouch i zegar MIDI są ignorowane. Próba nauczenia pokrętła nutą kończy się komunikatem
(wymagany CC).

Reguły mapowań:
- **Jedno źródło = jeden cel.** Nauczenie źródła zajętego przez inną kontrolkę **przenosi** mapowanie (z komunikatem);
  nauczenie kontrolki, która już ma źródło, podmienia to źródło.
- **Kanał:** mapowanie pamięta kanał, na którym je nauczono. Globalny przełącznik `OMNI` (domyślnie wyłączony) przyjmuje dowolny kanał.
- **Brak soft takeover:** wartość skacze do położenia pokrętła kontrolera przy pierwszym ruchu.

### Aplikacja

- Wejście MIDI to domyślnie wirtualny port ALSA-seq `improwizator-in`. Podłącz do niego kontroler:
  `aconnect -l` (lista), `aconnect <kontroler>:0 improwizator-in:0` albo `pw-link` w PipeWire.
- Link `MIDI IN` w nagłówku otwiera okno: wybór portu (wirtualny albo wskazany port wejściowy; gdy port zniknie, aplikacja wraca do wirtualnego),
  przełącznik `OMNI` i `CLEAR ALL` (usuwa wszystkie mapowania). Wskaźnik `MIDI IN` miga przy każdym komunikacie.
- W aplikacji można dodatkowo mapować START/STOP i PANIC (akcje) oraz pokrętło TEMPO.
- Mapy, `OMNI` i wybór portu zapisują się od razu do pliku `$XDG_CONFIG_HOME/improwizator/midi-learn.conf`
  (bez `XDG_CONFIG_HOME`: `~/.config/improwizator/midi-learn.conf`), niezależnie od sesji; po restarcie wracają.
  Format tekstowy (`impro-learn v1`), jedna linia na mapowanie: `map=cc:1:74=pad.velocity` (rodzaj, kanał 1-16 lub `*`, numer, klucz parametru).
- **Tryby akceptacji:** zmiana z MIDI przechodzi tą samą drogą co zmiana myszą (rozdział 4). W TAKT i SEKW. zmiany strukturalne
  czekają na granicę taktu lub sekwencji; w SEKW.+OK czekają na `ZASTOSUJ`. Velocity, gate, mute i trasa działają od razu.
- Zmienna `IMPRO_DEBUG_MIDI=1` wypisuje na stderr efekt każdego komunikatu z wejścia (diagnostyka).

### Wtyczki VST3 i CLAP

- Uczenie z edytora wtyczki, tak jak w aplikacji. Mapy są częścią stanu projektu (pole `midi-learn`); stare projekty bez tego pola mają pustą mapę.
- Wtyczka wystawia hostowi **2080 ukrytych parametrów MIDI CC** (mechanizm `IMidiMapping`); są potrzebne, żeby host przekazywał CC. Nie ma ich
  na liście parametrów do automatyki i można je ignorować.
- Pokrętło TEMPO mapuje parametr `tempo_fallback` („Tempo (when host has none)”): działa tylko wtedy, gdy host nie podaje tempa. START/STOP i PANIC są tylko w aplikacji.
- **Zmiany z MIDI nie są zgłaszane hostowi.** Wtyczka gra nową wartością, ale suwak w ogólnym panelu hosta pokazuje starą, a automatyka
  w trybie Read może ją nadpisać. Zapis stanu jest poprawny.
- **Zmiana mapy nie oznacza projektu jako zmienionego** (host o niej nie wie): po nauczeniu zapisz projekt ręcznie.
- Ograniczenie: ten sam numer CC lub nuty na dwóch kanałach: działa tylko jedno mapowanie.

### Wtyczka LV2

Port `midi_in` (wejście atomowe MIDI) przyjmuje CC i Note On. LV2 nie ma edytora, więc nie ma uczenia: mapy wczytują się ze stanu
(właściwość `urn:improwizator:learn`). Mapa z VST3 nie przenosi się automatycznie.

## 11. Komendy dewelopera

```
cargo build --release -p app
cargo test --workspace
cargo clippy --workspace --all-targets
cargo fmt --all --check
cargo run -p midi --example two_ports -- split          # test rozdzielenia dwóch portów
cargo test -p midi --release -- --ignored sync_jitter --nocapture   # pomiar jittera zegara (długi, ~1 min)
```
