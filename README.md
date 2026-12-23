<p align="center"><img src="assets/icon.svg" width="128" alt="Rigim's icon: five cuneiform wedges, tall as a spectrum, in the colors of the voices"></p>

<h1 align="center">Rigim</h1>

*The voice of the storm*: a real-time 3D music visualizer. Rigim listens to whatever your
computer plays (or a microphone, or a file), analyses it (spectrum, loudness, attacks, tempo
and beat phase) and turns it into visuals on the GPU. Visualizations are folders of plain text
files anyone can write, reloaded as soon as they are saved.

[![Apsû, a drop of chrome ferrofluid raised into spikes by the music](docs/images/hero.jpg)](https://www.youtube.com/watch?v=NOonrfsHSoA)

▶ Watch the nine visualizations, recorded with Rigim itself: **[Rigim on YouTube](https://www.youtube.com/watch?v=NOonrfsHSoA)** (2 min, 4K).

The name is Akkadian: *rigim Adad*, "the voice of Adad", the storm god's thunder.

## Download

Take the archive for Windows, Linux or macOS from the [releases](https://github.com/Galaktis/rigim/releases),
extract it, play some music and run `rigim`. Keep the `visualizations` folder next to the program.
The programs are not signed: Windows and macOS may warn you the first time you run them.

## Use

```sh
rigim                                  # visualize what the computer plays
rigim --file song.mp3                  # play a file and visualize it
rigim --file song.mp3 --record out.mp4 # render a video of it (needs ffmpeg)
rigim --file song.mp3 --record out.mp4 --size 1080x1920 --title "Song – Artist" --logo logo.png  # upright, titled, with a logo
rigim --file song.mp3 --record out.mp4 --cycle music  # a video that changes visualization with the song
rigim --help                           # everything else
```

Keys: **← →** switch visualizations, **↑ ↓** more or less sensitive to the music, **I** listen
to what plays or to the microphone, **[ ]** hold the visuals back less or more (for sound
that comes late, as over Bluetooth), **G** the flash guard, **F11** full screen, **Q**
quality, **S** drawing size (for a large screen on a small GPU), **F3** performance and beat
tracking, **H** all the keys, **Esc** quit.

What the keys change is kept (in `settings.toml`, in your config folder) and found again at
the next start, the latency for each sound device; so are the window's place and size.
`--monitor 2` opens on the second screen.

Some visualizations flash on the music's hits, and fast flashing is a risk for photosensitive
viewers. **G** or `--flash-guard` turns the flash guard on: it dims flashes that come more
than a few times a second, where they happen (and takes some punch off fast kicks).

Windows (WASAPI) and Linux (PipeWire, PulseAudio) capture what plays out of the box; macOS
needs 14.6 or later (older versions: a virtual device such as BlackHole, with `--device`).

## Visualizations

Nine come with Rigim, each voice of the song (kick, snare, hats, bass line, melody) in its
own color in all of them:

| ![Apsû](docs/images/apsu.jpg)<br>**Apsû** | ![Enlil](docs/images/enlil.jpg)<br>**Enlil** | ![Gilgamesh](docs/images/gilgamesh.jpg)<br>**Gilgamesh** |
|:---:|:---:|:---:|
| ![Ishtar](docs/images/ishtar.jpg)<br>**Ishtar** | ![Lapis](docs/images/lapis.jpg)<br>**Lapis** | ![Lyre](docs/images/lyre.jpg)<br>**Lyre** |
| ![Namtar](docs/images/namtar.jpg)<br>**Namtar** | ![Spectrum](docs/images/spectrum.jpg)<br>**Spectrum** | ![Tigris](docs/images/tigris.jpg)<br>**Tigris** |

- **Apsû**: a drop of chrome ferrofluid: the spectrum raises its spikes, the kick swells it, the
  bass rolls it, and it mirrors a studio lit in the colors of the voices.
- **Enlil**: a drop of light that breathes, bursts on the kicks and pulls itself back together.
- **Gilgamesh**: the whole song carved into a glass spiral, the present at its end.
- **Ishtar**: every voice draws a thread of stars, as high as it sounds. After Lucio Arese's
  *Visual Birds*.
- **Lapis**: a crystal geode, each voice growing its own shards, cracking on its hits.
- **Lyre**: grains of light settling on the vibration figures of the melody and the bass.
- **Namtar**: the sound wave itself, bent into rings that run down a tunnel.
- **Spectrum**: the reference one: a field of solid bars, the frequencies across, the last
  seconds in depth.
- **Tigris**: the spectrum as a river of light flowing to the horizon.

To write your own, run `rigim --new <name>` and see [visualizations/README.md](visualizations/README.md).

A visualization is data, not a program: a settings file and shaders that only run on the
graphics card, where there are no files and no network.
Rigim reads nothing outside its folder, so one made by someone else can be tried like a picture.

## Build

```sh
cargo build --release
cargo test --release
```

## License

MIT, by [Galaktis](https://galaktis.eu).
