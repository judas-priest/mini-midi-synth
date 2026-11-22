# IDEAS / бэклог идей (не обязательно делать)

## Футовые входы: меню назначений (идея 2026-11-09, пришёл сустейнер + MIDI-футсвич на 4 кнопки)

5 ножевых входов: сустейн-педаль + 4 кнопки. У каждой — выбор функции из меню
+ режим momentary/toggle. Сустейн тоже переключаемый (не только CC64).

### Предлагаемый дефолтный расклад
- **Сустейн-педаль**: CC64 (дефолт) / переключаемая роль: chord freeze,
  note hold, delay freeze.
- **Кнопка 1**: Лупер REC/стоп (канон Ableton/Looper footswitch).
- **Кнопка 2**: Arp hold/latch (Prophet/Moog-канон) или Tap tempo.
- **Кнопка 3**: Пресет/Performance ± (канон MainStage «next patch»).
- **Кнопка 4**: Octave ± / DSP-макро toggle (FX ногой).

### Полный банк идей (индустрия + ниша, Tavily-сводка 2026-11-09)

Стандартные CC: sustain CC64; half-pedal (градация CC64 — нужна
expression-педаль TRS); sostenuto CC66 (тянет только ноты, зажатые в момент
нажатия); soft CC67; hold 2 CC69 (гаснут по release-огибающей); legato
footswitch CC65/68 (портаменто-триггер для баса); expression CC11.

Performance-модификаторы: arp hold/latch + auto-latch (Prophet-6); note
hold/freeze; chord freeze / chord memory (sostenuto-стиль под chord-mode
бас); modifier key («педаль как шифт» — педаль + нота/пэд = вторая функция:
octave shift / split toggle / scene select — никем из мейнстрима не занято);
momentary vs toggle; двухфазный tap=toggle / long-press=momentary
(Morningstar-стиль).

Транспорт/UI: looper record/overdub/stop; tap tempo (Yamaha MODX OS2.5);
patch/scene advance; FX on/off, articulation switch; octave up/down/reset
(Yamaha assign-таблица); sequencer play/stop; page turner (M-Vave
используют и так).

Креатив/ниша: delay/reverb freeze (feedback→1.0, жанр EHX Freeze/Eventide
Infinite); buffer/memory pedal (EHX Superego-стиль — слой поверх замороженного);
pedal noise / damper noise (Pianoteq — «живой» щелчок педали); re-pedaling
(педаль перезахватывает ноты, отпущенные до pedal-down); per-split sustain
routing (у нас уже есть per-part sustain_enabled); hold + drone layering
(Gamechanger Audio Plus); «confirm/commit» в GUI ногой.

Приоритет (по распространённости): 1) CC64 + sostenuto (chord freeze под
chord-mode bass); 2) arp hold + note hold (механика = deferred note-off,
уже есть в looper-sustain #107); 3) лупер REC, tap tempo, пресет ±;
4) delay freeze (~5 строк); 5) pedal-as-shift (уникально).

Связанное: TECHDEBT (footswitch-маппинг банком 2 консоли), память
mvave_protocol.md / smk37_pads.md (пэды как свитчи).
