# panecpy

Mirror and control an Android phone inside a terminal pane.

panecpy talks to the phone through the [scrcpy](https://github.com/Genymobile/scrcpy)
server, decodes the H.264 stream in-process and draws it with the
[kitty graphics protocol](https://sw.kovidgoyal.net/kitty/graphics-protocol/). The
phone lives in a split next to your editor and shell instead of in a separate
window.

Clicks become taps, drags become swipes, the wheel scrolls, and typing goes to the
focused text field on the phone.

## Requirements

- A terminal that supports the kitty graphics protocol with direct transmission:
  [Rex](https://www.superlogical.com/rex), [kitty](https://sw.kovidgoyal.net/kitty/),
  [Ghostty](https://ghostty.org/) or [WezTerm](https://wezfurlong.org/wezterm/).
- `adb` (Android platform-tools) and a phone with USB debugging enabled.
- `scrcpy` installed locally. panecpy pushes the server that ships with it, so the
  versions always match. Nothing is downloaded at runtime.

On macOS:

```sh
brew install scrcpy android-platform-tools
```

## Install

```sh
cargo install --git https://github.com/danpasecinic/panecpy
```

## Usage

```sh
panecpy                 # the only connected phone
panecpy -s 56051FDC...  # pick one when several are connected
panecpy --max-size 1080 # lower resolution, less data per frame
```

| Input | Phone |
| --- | --- |
| Click, drag | Tap, swipe |
| Wheel | Scroll |
| Right-click or Esc | Back |
| Middle-click or Ctrl+E | Home |
| Ctrl+R | Recents |
| Typing, paste | Text input |
| Ctrl+Q | Quit panecpy |

Options:

```
-s, --serial <SERIAL>   adb serial of the phone
-m, --max-size <PIXELS> longest video side in pixels (default: 1920)
    --fps <N>           maximum frames per second (default: 60)
    --bit-rate <BPS>    video bit rate (default: 8000000)
    --no-partial        always redraw whole frames instead of changed areas
```

### Rex side panel

A Rex action that opens the phone in a pane on the right edge of the current tab,
and closes it again:

```lua
rex.action{
  name  = "phone_toggle",
  title = "Toggle phone side panel",
  run   = function(ctx)
    local blocks = rex.session.list_blocks{}
    for _, block in ipairs(blocks.blocks or {}) do
      if block.label == "phone" then
        rex.call("block.close", { session_id = ctx.session_id, block_id = block.block_id })
        return
      end
    end
    rex.session.new_split{
      direction = "horizontal",
      side      = "after",
      ratio     = 0.73,
      layout    = {
        block = {
          flavor  = "com.superlogical.terminal.shell",
          label   = "phone",
          options = { command = { "panecpy" } },
        },
      },
    }
  end,
}

rex.bind("cmd+shift+p", "phone_toggle")
```

## How it works

1. Pushes the local `scrcpy-server` to the phone, opens an `adb forward` tunnel and
   starts the server with video and control enabled and audio off.
2. Reads the framed H.264 stream. Session packets carry the video size and arrive
   again whenever the phone rotates.
3. Decodes each packet with OpenH264 into RGB.
4. Resamples the frame (Lanczos) to the exact pixel size of the pane, so the
   terminal draws it 1:1 instead of stretching it.
5. Compares the frame with the one on screen. Small changes are sent as a kitty
   frame edit of just the changed rectangle; larger ones replace the whole image.
   Data is zlib-compressed RGB.
6. Reads SGR mouse reports (pixel-precise where the terminal supports mode 1016)
   and keys, maps them onto the video and sends scrcpy control messages.

Closing the pane or pressing Ctrl+Q stops the server and removes the adb forward.

## Limitations

- Android only for now.
- Frame rate depends on how fast the terminal accepts image data. Full-screen
  motion such as video or fast scrolling sends whole frames, so `--max-size` is the
  main quality versus speed trade-off.
- No audio, clipboard sync or file drop.

## License

MIT
