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

### Проект: DIY педалборд (юзер 2026-11-09, пришёл сустейнер за 400₽)

База: 13 моментных педалей-«кирпичиков» (как его, 400₽ из Китая, jack 6.35)
→ свитч, 2 провода. Приёмник: ESP32-S3 (native USB device → USB-MIDI;
классический WROOM не умеет USB-device) или BLE-MIDI.

- Вариант «фабрично»: 13 TRS-гнёзд на доске, педали втыкаются джеками —
  замена/перестановка свободная, выглядит фабрично. Гнёзда копеечные.
- Вариант «компакт» (юзер): SPDT-тумблеры/кнопки вместо педалей — плоская,
  лёгкая машина, не громоздкий орган-педалборд. SPDT (3 ноги) даже удобнее
  для матрицы: общий + два направления.
- Механика: мебельный щит + провода в жёлоб, латунная планка с нотами
  (опционально). Прошивка Arduino IDE: debounce 5-10 мс, note on/off
  (если навыков маловато — тот же Instructables делал полный педалборд
  ~$150: http://www.instructables.com/id/Build-MIDI-Bass-Pedals-for-About-150;
  длинный органный DIY: https://lfc.openit.hr/index.php/2025/07/19/diy-project-midi-organ-pedalboard).
- Бюджет ≈ 12×400₽ + S3 ~400₽ + щит/гнёзда/провода ~1500₽ ≈ 6700₽
  (Hammond XPK-100 ~80k — «красота фабричная» как альтернатива).
- В синтезаторе ничего не нужно: приходит как MIDI-клавиатура → парт с
  Bass/Root + latch (#117) + chord freeze. Пресет «Taurus» (опционально).
- Стартовый заход: ОДНА имеющаяся педаль + ESP32 → убедиться, что
  синт видит ноты; остальные 12 докупить после.

Связанное: TECHDEBT (footswitch-маппинг банком 2 консоли), память
mvave_protocol.md / smk37_pads.md (пэды как свитчи).
