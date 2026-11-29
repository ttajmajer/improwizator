# Stanowisko testowe 3x Helm (`scripts/test-rig.sh`, `scripts/demo.sh`)

[English](en/test-rig.md) | **Polski**

Cel: trzy instancje Helma, z których każda odbiera MIDI z osobnego portu Improwizatora
(`improwizator-pad:pad` kanał 1 -> `helm-pad`, `improwizator-bass:bass` kanał 2 -> `helm-bass`, `improwizator-arp:arp` kanał 3 -> `helm-arp`).
Aplikacja tworzy tylko te trzy porty (nie ma już `improwizator:out`); `scripts/demo.sh` uruchamia aplikację, czeka na wszystkie trzy
porty (`pw-link -o`), startuje trzy Helmy i łączy MIDI i audio.

Dwa backendy (`RIG_BACKEND`, domyślnie `auto`):

- **jalv** (docelowy): Helm jako wtyczka LV2 (`http://tytel.org/helm`) w `jalv.gtk3` (okno wtyczki na `DISPLAY`) albo `jalv`.
  Każda instancja to osobny klient JACK/PipeWire (`-n helm-pad` itd.) z własnym portem MIDI, więc strumienie się rozdzielają.
  **Wymaga `pipewire-jack`** (zainstalowany; patrz niżej).
- **standalone**: `helm-synth`; wszystkie instancje słuchają Midi Through (brak rozdzielenia, patrz „Ograniczenia”).
  `auto` wybiera ten backend, gdy nie ma pipewire-jack. `RIG_BACKEND=jalv` bez pipewire-jack kończy się czytelnym błędem.

## Użycie

```
scripts/test-rig.sh up        # startuje 3 instancje (helm-pad, helm-bass, helm-arp) (pidy w $XDG_RUNTIME_DIR/impro-rig lub /tmp/impro-rig)
scripts/test-rig.sh connect   # łączy porty narzędzia wg mapowania (pw-link; w standalone aconnect -> Midi Through)
scripts/test-rig.sh status    # instancje, nasze połączenia, ALSA-seq, porty PipeWire
scripts/test-rig.sh down      # rozłącza nasze połączenia, SIGTERM (potem SIGKILL) tylko własnych pidów
```

| Zmienna | Domyślnie | Znaczenie |
|---|---|---|
| `RIG_PORTS` | `improwizator-pad:pad improwizator-bass:bass improwizator-arp:arp` | źródła `klient:port` ALSA-seq; i-ta instancja <- i-te źródło |
| `RIG_NAMES` | `helm-pad helm-bass helm-arp` | nazwy klientów JACK (`jalv -n`) |
| `RIG_N` | liczba portów | liczba instancji |
| `RIG_JALV` | `auto` | `jalv.gtk3` jeśli jest i X działa, inaczej `jalv` |
| `RIG_URI` | `http://tytel.org/helm` | URI wtyczki |
| `RIG_DISPLAY` | `$DISPLAY` lub `:0` | gdzie otworzyć okna |
| `RIG_THROUGH`, `RIG_HELM` | `14:0`, `helm-synth` | tylko backend standalone |

Dwie instancje (bez Arpa): `RIG_N=2 scripts/test-rig.sh up` i `connect`. Jedna instancja Helma (np. wszystkie porty do jednego syntezatora): `RIG_N=1 scripts/test-rig.sh up` i `connect` (łączy tylko pad); resztę połączysz ręcznie `pw-link`.
Test rozdzielenia: `cargo run -p midi --example two_ports -- split` (gra na `improwizator-pad:pad` i `improwizator-bass:bass`).

## Stan jalv w tym systemie (sprawdzone, pipewire-jack zainstalowany)

- `jalv.gtk3` + wtyczka LV2 Helm działają przez `pw-jack`; okna wtyczek otwierają się na `DISPLAY=:0`.
- Instancje są węzłami PipeWire `helm-pad`, `helm-bass`, `helm-arp` z portami `lv2_events_in` (MIDI) i `lv2_audio_out_1/2`.
- Porty Improwizatora widać jako `Midi-Bridge:improwizator-pad:pad (capture)` itd.; `connect` łączy je `pw-link`.
- **Port źródłowy istnieje tylko, gdy działa narzędzie** (midir tworzy go przy starcie), więc `connect` uruchamia się już po starcie aplikacji.
- Test rozdzielenia (`two_ports split`, pad 2 s, potem bass 2 s): peak instancji pad ok. 21000 (dźwięk 2,4-4,4 s), bass ok. 21300
  (dźwięk od 4,3 s po nucie pad), `helm-3` 0 (cisza). Czyli każda instancja dostaje tylko swój strumień.
- Nagrywanie per instancja: `pw-record -P '{ node.name=rec-X node.autoconnect=false }' ...`, potem
  `pw-link helm-pad:lv2_audio_out_1 rec-X:input_FL` (i `_2` -> `input_FR`). Uwaga: w zsh pisz `${n}:...`, bo `$n:l` to modyfikator.
  `pw-record --target helm-pad` nagrywa ciszę (nie łączy się z wyjściem klienta JACK).
- Bez pipewire-jack `RIG_BACKEND=jalv` kończy się błędem, a `auto` wraca do standalone.

## Wynik badania standalone (helm-synth)

1. `helm-synth --help`: tylko `--version` i `--headless`. Brak opcji portu, kanału, nazwy klienta.
2. Każda instancja ma własnego klienta ALSA-seq (np. 128, 129, 130), ale każdy ma **jeden port 0 o nazwie
   „Midi Through Port-0”** bez uprawnienia SUBS_WRITE, subskrybowany przez jądro z `14:0`. `aconnect <nasz> <helm>:0`
   i `aconnect <helm>:0 <nasz>` dają „Operacja niedozwolona”; odłączenie 14:0 też. Jedyna droga to Midi Through,
   który **rozsyła każde zdarzenie do wszystkich** subskrybentów.
3. Bez roota: `aseqnet` (most sieciowy) i `amidi` (brak urządzeń rawmidi) nie pomagają, bo cel nadal musi być
   subskrybowalny; `snd-virmidi` wymaga modułu (zabronione).
4. Rozdzielenie po kanałach MIDI: Helm jest zawsze omni. Sprawdzone doświadczalnie: nuty na kanale 1 i 2 grają
   wszystkie instancje. W `~/.helm/Helm.config` nie ma ustawienia kanału (tylko midi_learn, rozmiar okna). Odpada.
5. Host LV2: `jalv` jest już zainstalowany, ale bez serwera JACK (patrz wyżej).
6. Proxy MIDI: nie rozdzieli strumieni, bo jedyne wejście Helm to wspólny Midi Through.

**Wybór:** najprostsze działające rozwiązanie to skrypt jak powyżej: uruchamia/sprząta instancje i zestawia
połączenia; `connect` próbuje bezpośredniego `src -> helm:0` (zadziała, gdy Helm kiedyś da subskrybowalny port)
i w razie odmowy łączy port źródłowy z Midi Through.

## Ograniczenia (zmierzone)

Test: `spike` (akord C-dur, kanał 1) -> Midi Through -> 3x Helm. `aseqdump -p 14:0` widzi zdarzenia raz, a
nagranie wyjścia audio każdej instancji osobno (`pw-link` do `pw-record`) pokazało dźwięk we **wszystkich trzech**
(peak ok. 30000 w każdej). Czyli dziś: jedna instancja = jeden odbiór **nie** zachodzi, wszystkie grają to samo.
Mapowanie port -> instancja jest zapisane w skrypcie, ale fizycznie obowiązuje dopiero po zmianie hosta.
Różnicować instancje można tylko ręcznie (inny patch w każdym oknie), co i tak gra wszystkie porty naraz.

## Co by to naprawiło

Backend `jalv` z pipewire-jack (patrz wyżej); to jedyna droga bez łatania Helma.
