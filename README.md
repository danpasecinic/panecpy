# panecpy

Mirror and control an Android phone inside a terminal pane.

![panecpy running next to a shell in Rex](docs/screenshot.png)

panecpy runs the [scrcpy](https://github.com/Genymobile/scrcpy) server on the phone,
decodes the video in-process and draws it with the
[kitty graphics protocol](https://sw.kovidgoyal.net/kitty/graphics-protocol/). Clicks
become taps, drags become swipes, and typing goes to the phone.

## Requirements

- A terminal with kitty graphics: [Rex](https://www.superlogical.com/rex),
  [kitty](https://sw.kovidgoyal.net/kitty/), [Ghostty](https://ghostty.org/) or
  [WezTerm](https://wezfurlong.org/wezterm/)
- `adb` and `scrcpy` installed locally (`brew install scrcpy android-platform-tools`)
- A phone with USB debugging enabled

## Install

```sh
cargo install --git https://github.com/danpasecinic/panecpy
```

## Usage

```sh
panecpy                  # the only connected phone
panecpy -s R5CT1234ABC   # pick a phone by serial
panecpy --max-size 1080  # less data per frame
```

Right-click or Esc is Back, Ctrl+E is Home, Ctrl+R is Recents, Ctrl+Q quits.
`panecpy --help` lists all options.

## License

MIT
