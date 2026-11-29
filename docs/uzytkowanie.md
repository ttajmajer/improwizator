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

## 2. Łączenie z syntezatorami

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
Okno ma ok. 1530x616 jednostek i skaluje się z zachowaniem proporcji; minimum 1020x416.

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
- Generator: tylko style Klasyk, Pop, Modalny i akordy ze skali. Akordy pożyczone, dominanty wtórne oraz style Jazz, Blues,
  Ambient/Film nie są zaimplementowane; suwak pożyczonych jest zarezerwowany i ma wartość 0.
  Akord co pół taktu też nie.
- PANIC nie zatrzymuje odtwarzania (decyzja autora).
- Arp nie ma HOLD ani kontrolki pozycji; Pad nie ma kontrolki GATE.

## 9. Komendy dewelopera

```
cargo build --release -p app
cargo test --workspace
cargo clippy --workspace --all-targets
cargo fmt --all --check
cargo run -p midi --example two_ports -- split          # test rozdzielenia dwóch portów
cargo test -p midi --release -- --ignored sync_jitter --nocapture   # pomiar jittera zegara (długi, ~1 min)
```
