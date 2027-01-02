# PixelPlayer for PC

A lightweight Windows desktop music player with PixelPlayer's Material 3 Expressive design. Built in Rust with `eframe`/`egui`, `rodio`/`symphonia` and `lofty`: low memory and CPU use, lossless-quality playback of FLAC, MP3, WAV, OGG and M4A/AAC.

Repository: **https://github.com/skywin-netizen/PixelPlayer-pc** — a fork of the Android app [PixelPlayerHQ/PixelPlayer](https://github.com/PixelPlayerHQ/PixelPlayer), with the Android sources replaced by this PC port.

## Download

Grab `pixelplayer-pc.exe` (~8 MB, single file, no installer) from [Releases](https://github.com/skywin-netizen/PixelPlayer-pc/releases). All releases stay in beta until 1.0. On first launch click **Choose music folder** and select your music folder; settings and cache live in `%APPDATA%\PixelPlayerPC`. Optional CLI argument: `pixelplayer-pc.exe "D:\Music"`.

## Features

- **Chosen folder only:** scans subfolders of the selected folder (up to 16 levels), skipping system and dot-folders.
- **Live folder watch:** files added, changed or removed in the music folder show up in the library within a second — no restart or rescan, and playback keeps going.
- **Tags and covers:** title, artist, album, track, year and duration from tags; covers from tags or `cover.jpg` / `folder.jpg` / `front.*`, cached in `%APPDATA%\PixelPlayerPC\covers`.
- **Artist nickname database:** 3,800+ artists and 9,300+ names and spelling variants — global charts, rock / punk / metal / shoegaze, electronic / house / trance / DnB / phonk / hyperpop, Latin, Afrobeats and Amapiano, Indian and South Asian, K-pop / J-pop / city pop, Russian / Ukrainian and European scenes, plus niche and underground acts (Lumi Athena, Pastel Ghost, Mareux…). Matching folds case, punctuation, spacing, diacritics, leet digits and Cyrillic lookalikes, so `p4stel gh0st`, `PastelGhost - Topic` and `Pastel Ghost` all normalize to `Pastel Ghost` in tags and filenames.
- **Artist from filename:** when the artist tag is missing, five filename patterns are recognised: `Artist - Title`, `Artist – Title` / `Artist — Title`, `Artist | Title`, `[Artist] Title` / `(Artist) Title`, and numbered `01. Artist - Title` / `01 - Artist - Title`; otherwise a known artist prefix glued to the title (`T-Pain Buy U a Drank`, `pastel ghost iris`) is split off using the nickname database.
- **Automatic tag correction:** during scanning and whenever a file appears or changes in the watched folder, the player uses the nickname database to determine which part is the artist and which is the song title and writes the result straight into the file tag. Upload junk is removed first — `(Official Video)`, `(Lyrics)`, `[HD]`, `(Audio)`, `- Topic`, language/translation tags and similar noise — then: canonical artist / album-artist names; `Artist - Title` split out of a title or artist field; an artist name repeated in the title removed when it matches the tag artist (any alias); when the title names a different known artist, the title's artist wins and the wrong tag artist is replaced (unless the filename itself backs the tag), e.g. tag `TV Girl` + title `Pastel Ghost - iris` → artist `Pastel Ghost`, title `iris`; swapped artist/title fields confirmed by the filename; and track numbers from numbered files. Only fields backed by the database are rewritten; album, year and cover stay untouched, and files by artists unknown to the database are left as they are.
- **Metadata editor:** song menu → **Edit metadata** changes title, artist, album, album artist, track and year and writes them straight into the file tag (ID3v2, Vorbis comments, MP4 ilst, RIFF INFO); library, albums, artists, palette and the playing track refresh immediately.
- **Equalizer:** 10-band graphic EQ (31 Hz – 16 kHz) with 13 built-in presets and your own saved presets, ±12 dB bands and preamp, applied live to the playing track; open it from the EQ pill in Now Playing or from Settings. **Save preset** stores the current preamp and ten bands under a name; user presets appear as chips under **My presets** and can be applied or deleted.
- **Speed and volume capsule:** one tonal capsule under the Now Playing controls holds both sliders — playback speed on the left (0.6×–1.4× in 0.1 steps, pitch follows like a sped-up record) and volume on the right (0–100). A filled readout bubble sits centred over the thumb while dragging and fades out over half a second after release.
- **Single instance with handoff:** launching a newer `pixelplayer-pc.exe` closes the running copy and resumes the same track at the same position, with the queue, shuffle, repeat, speed, volume and EQ settings intact.
- **Dynamic palette:** the whole UI adapts to the current cover's dominant hue (brand violet when idle).
- **Screens:** Home (Your Mix, stats, Play/Shuffle, animated cover collage), Library (Songs / Albums / Artists, sorting, favorites), Search, Now Playing (wavy seek bar, shuffle, repeat, speed + volume capsule, EQ), Lyrics (tags or `.lrc`, synced/static), mini-player, settings.
- **Formats:** MP3, FLAC, WAV, OGG/OGA (Vorbis), M4A/AAC, decoded without re-encoding. The container is detected from content, so an M4A/AAC file renamed to `.mp3` still scans and plays.
- **Multichannel audio:** 5.1 and 7.1 tracks are sent to the matching speaker layout when the output device exposes one (WASAPI); on stereo devices surround is folded down to stereo instead of losing the centre and rear channels.
- **SoundCloud & Spotify:** sign in from the welcome screen or Settings → Accounts (in-app sign-in window; cookies stay on your PC). Library → Cloud lists the account's playlists and liked tracks; SoundCloud tracks stream from the stream cache (DRM-protected Widevine-encrypted tracks are licensed and decrypted into the same cache automatically), Spotify playback is handed to the active Spotify device (Premium). Search also queries the connected provider and returns the same tracks as its own search. When a provider is connected and no local folder is chosen, Home offers Play / Shuffle instead of Choose folder.

## Hotkeys

| Key | Action |
|---|---|
| `Space` | Play / pause |
| `←` / `→` | Seek 5 seconds |
| `↑` / `↓` | Volume ±5% |
| `Ctrl + F` | Search |
| `Esc` | Back / close menu, editor, equalizer or settings |

## Build

Requires Rust (tested on 1.101), Windows 11, MSVC.

```
cargo build --release
```

Output: `target\release\pixelplayer-pc.exe` (~8 MB). `build.rs` embeds the Material You dark icon (generated by `tools/build_icon.py` from `tools/orig_icon.png`) and `VERSIONINFO` via `rc.exe` from the Windows SDK; without the SDK the exe builds with the default icon. Settings can be reset by deleting `%APPDATA%\PixelPlayerPC`.

## Layout

| Path | Purpose |
|---|---|
| `src/main.rs`, `src/app.rs`, `src/handoff.rs` | Entry point, window/icon, app state, queue, scanning, hotkeys, single-instance session handoff |
| `src/theme.rs`, `src/palette.rs`, `src/widgets.rs`, `src/icons.rs` | Material color roles and fonts, cover palette, widgets, vector icons |
| `src/audio.rs`, `src/eq.rs`, `src/library.rs`, `src/covers.rs`, `src/lyrics.rs`, `src/model.rs` | Audio engine, 10-band biquad EQ, folder scanner/tags and tag writing, cover loader, LRC parser, data models |
| `src/artists_db.rs`, `assets/artists_1..7.txt` | Artist alias database (3,822 artists, 9,397 names and aliases) and matcher; plain-text data |
| `src/ui/*` | Top bar, Home, Search, Library, Now Playing, Lyrics, mini-player, overlays (settings, equalizer, metadata editor) |
| `build.rs`, `assets/` | Windows icon/VERSIONINFO resource; `pixelplayer.png`, `pixelplayer.ico`, `volume_ref.png` (speaker glyph), artist data |
| `tools/build_icon.py`, `tools/orig_icon.png` | Icon generator (Pillow) and source glyph |

## License

GPL-3.0-or-later (`LICENSE`), inherited from PixelPlayer. Design and original icon: [PixelPlayerHQ/PixelPlayer](https://github.com/PixelPlayerHQ/PixelPlayer).

---

# PixelPlayer для ПК

Лёгкий настольный аудиоплеер для Windows в дизайне Material 3 Expressive от PixelPlayer. Написан на Rust (`eframe`/`egui`, `rodio`/`symphonia`, `lofty`): низкое потребление памяти и CPU, воспроизведение FLAC, MP3, WAV, OGG и M4A/AAC без потери качества.

Репозиторий: **https://github.com/skywin-netizen/PixelPlayer-pc** — форк Android-приложения [PixelPlayerHQ/PixelPlayer](https://github.com/PixelPlayerHQ/PixelPlayer), в котором Android-исходники заменены на этот ПК-порт.

## Скачать

Возьмите `pixelplayer-pc.exe` (~8 МБ, один файл, установщик не нужен) в [релизах](https://github.com/skywin-netizen/PixelPlayer-pc/releases). Все релизы остаются бетками до версии 1.0. При первом запуске нажмите **Choose music folder** и укажите папку с музыкой; настройки и кэш — в `%APPDATA%\PixelPlayerPC`. Аргумент командной строки: `pixelplayer-pc.exe "D:\Music"`.

## Возможности

- **Только выбранная папка:** сканируются вложенные папки выбранной (до 16 уровней), системные и скрытые папки с точкой пропускаются.
- **Автообновление:** добавленные, изменённые и удалённые файлы в папке музыки появляются в библиотеке в течение секунды — без перезапуска и пересканирования, воспроизведение не прерывается.
- **Теги и обложки:** название, исполнитель, альбом, номер трека, год и длительность из тегов; обложки из тегов или `cover.jpg` / `folder.jpg` / `front.*`, кэш в `%APPDATA%\PixelPlayerPC\covers`.
- **База ников исполнителей:** 3 800+ артистов и 9 300+ имён и вариантов написания — мировые чарты, рок / панк / метал / шугейз, электроника / хаус / транс / DnB / фонк / гиперпоп, латиноамериканская музыка, афробит и ампиано, индийская и южноазиатская, K-pop / J-pop / сити-поп, русская / украинская и европейская сцены, а также нишевые и андеграундные артисты (Lumi Athena, Pastel Ghost, Mareux…). Сравнение игнорирует регистр, пунктуацию, пробелы, диакритику, leet-цифры и кириллические двойники, поэтому `p4stel gh0st`, `PastelGhost - Topic` и `Pastel Ghost` приводятся к `Pastel Ghost` в тегах и именах файлов.
- **Исполнитель из имени файла:** если тег исполнителя пуст, распознаются пять шаблонов: `Artist - Title`, `Artist – Title` / `Artist — Title`, `Artist | Title`, `[Artist] Title` / `(Artist) Title` и нумерованные `01. Artist - Title` / `01 - Artist - Title`; иначе известный ник, слитый с названием (`T-Pain Buy U a Drank`, `pastel ghost iris`), отделяется по базе ников.
- **Автоисправление тегов:** при сканировании и при появлении или изменении файла в отслеживаемой папке плеер по базе ников определяет, где исполнитель, а где название, и записывает результат прямо в тег файла. Сначала убирается мусор загрузок — `(Official Video)`, `(Lyrics)`, `[HD]`, `(Audio)`, `- Topic`, языковые метки и прочее, — затем: канонические имена исполнителя и исполнителя альбома; разбор `Artist - Title` из названия или поля исполнителя; удаление ника из названия, если он совпадает с исполнителем в теге (в любом написании); если в названии указан другой известный артист, побеждает он и неверный исполнитель в теге заменяется (если только само имя файла не подтверждает тег), например тег `TV Girl` + название `Pastel Ghost - iris` → исполнитель `Pastel Ghost`, название `iris`; перепутанные поля исполнитель/название (если имя файла подтверждает); номер трека из нумерованных файлов. Перезаписываются только поля, подтверждённые базой; альбом, год и обложка остаются как были, а файлы артистов, которых нет в базе, не трогаются.
- **Редактор метаданных:** меню песни → **Edit metadata** меняет название, исполнителя, альбом, исполнителя альбома, номер трека и год и записывает их прямо в тег файла (ID3v2, Vorbis comments, MP4 ilst, RIFF INFO); библиотека, альбомы, исполнители, палитра и играющий трек обновляются сразу.
- **Эквалайзер:** 10-полосный графический эквалайзер (31 Гц – 16 кГц): 13 встроенных пресетов и свои сохранённые, полосы ±12 дБ и предусиление, применяется к играющему треку на лету; открывается кнопкой-пилюлей EQ в Now Playing или из Settings. **Save preset** сохраняет текущие предусиление и десять полос под именем; свои пресеты показываются чипами в разделе **My presets**, применяются и удаляются.
- **Капсула скорости и громкости:** одна тональная капсула под управлением в Now Playing вмещает оба ползунка — скорость слева (0,6×–1,4× с шагом 0,1, тон меняется вместе со скоростью, как у ускоренной пластинки) и громкость справа (0–100). Залитый пузырёк со значением стоит ровно над бегунком, пока его тянут, и плавно растворяется за полсекунды после отпускания.
- **Один экземпляр с передачей сессии:** запуск нового `pixelplayer-pc.exe` закрывает работающую копию и продолжает тот же трек с той же позиции — очередь, shuffle, repeat, скорость, громкость и настройки эквалайзера сохраняются.
- **Динамическая палитра:** интерфейс перестраивается под доминирующий оттенок текущей обложки (без трека — фирменный фиолетовый).
- **Экраны:** Home (Your Mix, статистика, Play/Shuffle, коллаж обложек), Library (песни / альбомы / исполнители, сортировка, избранное), Search, Now Playing (волнистый прогресс, shuffle, repeat, капсула скорости и громкости, EQ), Lyrics (теги или `.lrc`, синхронизация/статичный текст), мини-плеер, настройки.
- **Форматы:** MP3, FLAC, WAV, OGG/OGA (Vorbis), M4A/AAC без перекодирования. Контейнер определяется по содержимому, поэтому M4A/AAC-файл с расширением `.mp3` всё равно сканируется и играет.
- **Многоканальный звук:** треки 5.1 и 7.1 выводятся на соответствующую раскладку колонок, если устройство вывода её поддерживает (WASAPI); на стереоустройствах объёмный звук сводится в стерео, а не теряет центральный и тыловые каналы.
- **SoundCloud и Spotify:** вход с экрана приветствия или в Settings → Accounts (окно входа внутри приложения; cookies остаются на вашем ПК). Library → Cloud показывает плейлисты и лайкнутые треки аккаунта; треки SoundCloud идут через кэш потока (DRM-защищённые треки с Widevine-шифрованием лицензируются и расшифровываются в тот же кэш автоматически), воспроизведение Spotify передаётся на активное устройство Spotify (Premium). Поиск тоже запрашивает подключённого провайдера и возвращает те же треки, что и его собственный поиск. Если провайдер подключён, а локальная папка не выбрана, Home показывает Play / Shuffle вместо Choose folder.

## Горячие клавиши

| Клавиша | Действие |
|---|---|
| `Пробел` | Плей / пауза |
| `←` / `→` | Перемотка на 5 секунд |
| `↑` / `↓` | Громкость ±5% |
| `Ctrl + F` | Поиск |
| `Esc` | Назад / закрыть меню, редактор, эквалайзер или настройки |

## Сборка

Нужны Rust (проверено на 1.101), Windows 11, MSVC.

```
cargo build --release
```

Результат: `target\release\pixelplayer-pc.exe` (~8 МБ). `build.rs` встраивает тёмную Material You-иконку (генерируется `tools/build_icon.py` из `tools/orig_icon.png`) и `VERSIONINFO` через `rc.exe` из Windows SDK; без SDK exe соберётся со стандартной иконкой. Сброс настроек — удалить `%APPDATA%\PixelPlayerPC`.

## Структура

| Путь | Назначение |
|---|---|
| `src/main.rs`, `src/app.rs`, `src/handoff.rs` | Точка входа, окно/иконка, состояние, очередь, сканирование, горячие клавиши, передача сессии между экземплярами |
| `src/theme.rs`, `src/palette.rs`, `src/widgets.rs`, `src/icons.rs` | Роли цветов и шрифты Material, палитра обложки, виджеты, векторные иконки |
| `src/audio.rs`, `src/eq.rs`, `src/library.rs`, `src/covers.rs`, `src/lyrics.rs`, `src/model.rs` | Аудиодвижок, 10-полосный biquad-эквалайзер, обход папки/теги и запись тегов, загрузка обложек, LRC, модели данных |
| `src/artists_db.rs`, `assets/artists_1..7.txt` | База ников исполнителей (3 822 артиста, 9 397 имён и алиасов) и сопоставление; данные в текстовых файлах |
| `src/ui/*` | Верхняя панель, Home, Search, Library, Now Playing, Lyrics, мини-плеер, оверлеи (настройки, эквалайзер, редактор метаданных) |
| `build.rs`, `assets/` | Ресурс иконки/VERSIONINFO; `pixelplayer.png`, `pixelplayer.ico`, `volume_ref.png` (глиф динамика), база ников |
| `tools/build_icon.py`, `tools/orig_icon.png` | Генератор иконки (Pillow) и исходный глиф |

## Лицензия

GPL-3.0-or-later (`LICENSE`), унаследовано от PixelPlayer. Дизайн и оригинальная иконка: [PixelPlayerHQ/PixelPlayer](https://github.com/PixelPlayerHQ/PixelPlayer).
