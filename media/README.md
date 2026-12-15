# Pictures and the launch video

Everything here is drawn by Hull itself and put together without a screen recorder, so no real desktop, window or
notification is ever in it. The names, networks and messages are samples.

1. `hull --shots <folder> film <script>` (`src/ui/film.rs`) plays a script such as `launch.film`, one action a line, on a
   clock that moves exactly one frame at a time, and saves what each of Hull's windows looks like.
2. `compose.html` puts those windows over a desktop, with the camera and the words from `launch.js`.
3. `encode/` writes the MP4 with Windows' own encoder, and works out the music.

You need Python with Pillow, a Chromium browser and Rust:

```powershell
cargo build --release
cargo build --release --manifest-path media/encode/Cargo.toml
python media/film.py shoot launch
python media/film.py video launch media/hull-launch.mp4
python media/film.py loop launch docs/launch.webp
python media/film.py shoot shots
python media/film.py still shots 98 148 178   # into media/out/stills
```

The app windows in `apps/` are pictures from the repositories of Still, Reel and Leaf.
