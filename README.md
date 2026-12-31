<p align="center">
  <img src="docs/images/hero.webp" width="100%" alt="ClickHub. Mouse, keys, lights. One small app. A Logitech G502 HERO, a Keychron K4 and a PC, as the app draws them.">
</p>

<p align="center">
  <b>ClickHub sets up a Logitech G502 HERO without G HUB, lights and remaps a Keychron K4,<br>
  and runs the lights in your PC. For Windows, free and open source.</b>
</p>

<p align="center">
  <a href="#install"><b>Install</b></a> &nbsp;·&nbsp;
  <a href="#try-it-without-any-hardware"><b>Try the demo</b></a> &nbsp;·&nbsp;
  <a href="#supported-hardware"><b>Supported hardware</b></a> &nbsp;·&nbsp;
  <a href="#good-to-know"><b>Good to know</b></a> &nbsp;·&nbsp;
  <a href="LICENSE"><b>MIT License</b></a>
</p>

<br>

<p align="center">
  <img src="docs/images/buttons.webp" width="100%" alt="Give any button a job. The ClickHub window shows the mouse with a label on every button, such as Copy, Paste, Close tab and Mute.">
</p>

Click a button on the drawing and pick what it does: a shortcut, a media key, a macro or an app. Hold G-Shift for a second
layer. It is all **saved in the mouse**, so it works on any PC with nothing running, and ClickHub backs up the mouse's
memory before every save.

<br>

<p align="center">
  <img src="docs/images/macro.webp" width="100%" alt="Macros you can see. A macro drawn as arches along the mouse's cable: Ctrl + C, Alt + Tab, Ctrl + V.">
</p>

Every key is an arch along the mouse's cable, from the moment it goes down to the moment it comes up. **Record** what you
type, then drag an arch to change its timing. Play it once, while you hold the button, or until you press again.

<br>

<p align="center">
  <img src="docs/images/speed.webp" width="49%" alt="Fast. Or precise. Five mouse speeds, from 400 to 6400 DPI.">
  <img src="docs/images/apps.webp" width="49%" alt="Each app, its own setup. Blender, Elden Ring and VS Code, each with a mouse and keyboard profile.">
</p>

Set up to five speeds per profile, and keep **up to 20 profiles**: five on the mouse, the rest on the PC. Mouse and keyboard
switch by themselves when an app comes to the front.

<br>

<p align="center">
  <img src="docs/images/glow.webp" width="100%" alt="20 ways to shine. The keyboard lit in all colors, with the effect Sideways.">
</p>

Rain, Rings, Snake, Ripple and more, in one color or all of them. Or paint the keyboard **key by key**. The lights are kept
in the keyboard, so they last without ClickHub, without power and over Bluetooth.

<br>

<p align="center">
  <img src="docs/images/keys.webp" width="100%" alt="Any key, any job. The Home key is set to take a screenshot, picked from a list of shortcuts.">
</p>

Turn Home into a screenshot, Caps Lock into Backspace, or any key into a macro. Each keyboard profile has **its own keys and
its own light**.

<br>

<p align="center">
  <img src="docs/images/pc.webp" width="100%" alt="Your PC, part by part. A PC with its fans, graphics card and logo lit in different colors, and the temperatures of its processor and graphics card.">
</p>

Light the fans, the graphics card and its logo together or one by one, and see how warm things get. ClickHub sets the lights
again when you sign in and after sleep.

<br>

## Supported hardware

ClickHub talks to specific devices. Each part works without the others.

| Device | Needs |
| :--- | :--- |
| **Logitech G502 HERO** | USB `046D:C08B` |
| **Keychron K4** | Its cable and the original firmware, USB `05AC:024F` |
| **Fan lights** | A Gigabyte board with the USB light controller `048D:5702`; tested on a B660M GAMING DDR4 |
| **Graphics card lights** | ASRock RX 9070 XT Steel Legend |
| **Processor temperature** | Administrator rights once, and the [PawnIO](https://pawnio.eu) driver; tested on an Intel i5-13600K |

> [!WARNING]
> ClickHub writes to the memory of your devices. It checks what it writes and backs up the mouse
> first, but you use it at your own risk. It is not made or endorsed by Logitech, Keychron, Gigabyte or ASRock.

## Install

There is no ready-made download yet, so you build it yourself. It takes four steps.

### 1. Get the tools

You need 64-bit Windows, [Git](https://git-scm.com), [Rust](https://rustup.rs) and Microsoft's C++
build tools. In PowerShell:

```powershell
winget install Git.Git
winget install Rustlang.Rustup
winget install Microsoft.VisualStudio.2022.BuildTools --override "--wait --passive --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"
```

Then open a **new** PowerShell window, so that it finds them.

### 2. Build

```powershell
git clone https://github.com/rikzafm/ClickHub.git
cd ClickHub
cargo build --release
```

The first build takes a while. It also downloads the Rust version named in `rust-toolchain.toml`,
for this project only. The finished program is `target\release\clickhub.exe`.

### 3. Put it in place

The program is a single file. This copies it to your own programs folder and adds it to the Start menu:

```powershell
$app = "$env:LOCALAPPDATA\Programs\ClickHub"
New-Item -ItemType Directory -Force $app | Out-Null
Copy-Item target\release\clickhub.exe $app

$link = (New-Object -ComObject WScript.Shell).CreateShortcut("$env:APPDATA\Microsoft\Windows\Start Menu\Programs\ClickHub.lnk")
$link.TargetPath = "$app\clickhub.exe"
$link.Save()
```

### 4. Start it

Open **ClickHub** from the Start menu, press <kbd>Ctrl</kbd> + <kbd>,</kbd> for the settings, and turn on
**Start when I sign in** if you want it. Do this after step 3, because Windows remembers where the program was.

If G HUB is running, choose **Take over** at the bottom left, or see [G HUB](#good-to-know) below.

<details>
<summary><b>Update</b></summary>

<br>

Right-click the tray icon and quit ClickHub first, because Windows does not replace a program that is running. Then, in
the `ClickHub` folder:

```powershell
git pull
cargo build --release
Copy-Item target\release\clickhub.exe "$env:LOCALAPPDATA\Programs\ClickHub"
```

</details>

<details>
<summary><b>Uninstall</b></summary>

<br>

1. Turn off **Start when I sign in**, then quit ClickHub from its tray icon.
2. Remove the program and its shortcut:

   ```powershell
   Remove-Item -Recurse "$env:LOCALAPPDATA\Programs\ClickHub"
   Remove-Item "$env:APPDATA\Microsoft\Windows\Start Menu\Programs\ClickHub.lnk"
   ```

3. Your macros, profiles and backups are in `%APPDATA%\ClickHub`. Delete that folder if you no longer want them.
4. If you set up the processor's temperature, also delete `Program Files\ClickHub` and the task **ClickHub helper** in
   Windows' Task Scheduler, and uninstall PawnIO.

</details>

<details>
<summary><b>The build fails</b></summary>

<br>

| What you see | What to do |
| :--- | :--- |
| `linker 'link.exe' not found` | Install the C++ build tools from step 1, then open a new PowerShell window |
| `rc.exe` or the Windows SDK is missing | Add a Windows SDK in the Visual Studio Installer |
| `Access is denied` for `clickhub.exe` | Quit ClickHub from its tray icon, then build again |

</details>

## Try it without any hardware

The demo is the whole app with a pretend mouse, keyboard and PC. Nothing you do in it reaches a real device.

```powershell
cargo run --example demo
```

## Good to know

<details>
<summary><b>Tray, apps and profiles</b></summary>

<br>

- **Tray**: closing the window leaves an icon in the tray, a separate process that uses a few megabytes. Right-click
  it to quit, or turn it off in the settings.
- **Apps with their own profile** need the tray, and for the mouse not G HUB. Keys switch at once. The
  keyboard's light follows when the app stays in front for two seconds, because each new light is written to the
  keyboard's memory, which does not last forever.
- **More than five profiles**: the + next to the profiles adds one, up to 20. Filled dots are on the mouse, rings wait
  on the PC. Using one that waits writes it to the mouse in place of the one used longest ago. The mouse's own buttons
  only reach the five that are on it.
- **On-screen notices** need the tray, and for the mouse not G HUB. A game in exclusive fullscreen covers them;
  borderless does not.

</details>

<details>
<summary><b>G HUB and Gigabyte Control Center</b></summary>

<br>

- **G HUB** can override the profiles on the mouse. ClickHub says so at the bottom left and offers to take over. To
  stop it for good, turn on On-Board Memory Mode for the mouse in G HUB, or do not run G HUB.
- **Gigabyte Control Center** plays its own colors on the fans while it runs, and it starts when you sign in. "Take
  over" closes it until then. It is not uninstalled or changed. If it comes back, ClickHub hands it the fans.

</details>

<details>
<summary><b>Macros</b></summary>

<br>

- Macros are kept on the PC. Only those assigned to a button are written to the mouse, where each can be up to 254 bytes
  (about 80 steps).
- Recording takes keys from anywhere and clicks inside ClickHub's window. Press Stop to finish; switching to another
  program stops it too.
- A macro can do what the mouse can: press keys and buttons, scroll and wait. Text is typed as on a US keyboard, and
  apps are opened through Windows' Run box.

</details>

<details>
<summary><b>Keyboard</b></summary>

<br>

- **Lights** are kept in the keyboard, so they last without ClickHub, without power and over Bluetooth. Changing them
  needs the cable. With a color per key six keys stay dark: Delete, Home, End, Page Up, the number pad's Enter and the
  light key.
- **Changed keys** work in Windows and only while ClickHub is in the tray. Windows does not say which keyboard a key is
  on, so a change is for all of them. Programs that run as administrator see the plain keys. Fn and the light key cannot
  be changed.
- **The light key and Fn + arrows** change the lights without telling the PC, so ClickHub cannot follow them. Any other
  key can go to the next effect, color or profile instead.
- **Do not set this keyboard's lights with OpenRGB.** It writes over a part of the memory where this one keeps something
  else.

</details>

<details>
<summary><b>PC lights and temperatures</b></summary>

<br>

- **Lights** play in the hardware itself, so they need nothing running until the PC restarts. The tray icon sets them
  again when you sign in and after sleep. Nothing is written to the permanent memory of either light controller.
- **A rainbow on the fans** is the exception. ClickHub sends it, about 30 pictures a second, from the window or the tray
  icon. When both are gone the fans show one color after another.
- **The processor's temperature** needs an administrator and a driver, PawnIO. "Show it" asks once, installs both, and
  copies ClickHub to `Program Files\ClickHub`. From there a helper reads the temperature while the PC page is open and
  ends by itself half a minute later. The window itself never runs as administrator.
- **Fan speed** is left to the motherboard.

</details>

<details>
<summary><b>Where your files are</b></summary>

<br>

Everything is in `%APPDATA%\ClickHub`. Set `CLICKHUB_DATA` to a folder to keep it there instead.

| File | What is in it |
| :--- | :--- |
| `backups\` | The mouse's memory from before every save. Click the profile's name to restore one |
| `macros.json` | Your macros |
| `profiles.json` | Mouse profiles that wait on the PC |
| `before-last-swap.json` | The mouse's memory from before the last swap of profiles |
| `keyboard-profiles.json` | Keyboard profiles, with their lights and changed keys |
| `pc.json` | The PC's lights |

</details>

**Keyboard use**: <kbd>Tab</kbd> moves, <kbd>Enter</kbd> or <kbd>Space</kbd> presses, the arrow keys nudge speeds, hues
and macro keys, and <kbd>Delete</kbd> removes a speed or a macro key.

## The code

ClickHub is written in Rust, with its window in [GPUI](https://gpui.rs).

```mermaid
flowchart LR
    window["Window<br>src/ui, state.rs"]
    tray["Tray icon<br>tray.rs, switcher.rs"]
    mouse["G502 HERO<br>hidpp.rs, onboard.rs"]
    keyboard["Keychron K4<br>keyboard.rs"]
    lights["PC lights<br>pc/fans.rs, pc/card.rs"]
    helper["Temperature helper<br>pc/helper.rs"]
    keys["Changed keys<br>remap.rs"]

    window --> mouse & keyboard & lights
    window --> helper
    tray --> mouse & keyboard & lights
    tray --> keys
```

<details>
<summary><b>All files</b></summary>

<br>

| File | What it does |
| :--- | :--- |
| `src/hidpp.rs` | HID++ 2.0 messages over USB |
| `src/onboard.rs` | Layout of the on-board memory; reading, editing and verified writing |
| `src/macros.rs`, `src/keys.rs` | Macro byte code and key names |
| `src/score.rs` | A macro as arches on a timeline, and back again without losing anything |
| `src/fuzzy.rs` | Search matching |
| `src/keyboard.rs`, `src/board.rs` | The keyboard's lights over USB, and what its pages show and change |
| `src/remap.rs` | Keys that do something else in Windows, while the tray icon is there |
| `src/worker.rs` | Background thread that owns the mouse |
| `src/capture.rs` | Keyboard and mouse hooks used only while recording |
| `src/apps.rs` | Finds installed apps that a macro can open |
| `src/icons.rs` | Reads the icons of other programs |
| `src/store.rs` | Macros, settings and backups on the PC |
| `src/shelf.rs` | The profiles that wait on the PC, and swapping them with those on the mouse |
| `src/tray.rs`, `src/switcher.rs` | The tray icon, and switching profiles with the app in front |
| `src/pc/` | The PC's lights and temperatures |
| `src/notice.rs` | The speed or profile that appears on the screen when it changes |
| `src/desktop.rs` | Windows matters: open programs, starting at sign-in, one copy at a time |
| `src/state.rs` | Everything the window shows and changes, without the window |
| `src/ui/` | The window, including the drawings of the mouse, the keyboard and the PC |

</details>

### Tests and tools

`cargo test` runs everything against a pretend mouse, keyboard and PC, including the window.

| Command | What it does |
| :--- | :--- |
| `cargo run --example demo` | The app with pretend devices |
| `cargo run --example shots -- <folder>` | Draws the app's screens into a folder. Add `readme` for those used on this page |
| `cargo run --example dump` | Saves the real mouse's memory; read-only |
| `cargo run --example write_check` | Tests writing to the real mouse, on a blank, unused sector |
| `cargo run --example keyboard_check` | Reads the real keyboard's memory. `-- save <folder>` and `-- restore <folder>` copy it and put it back |
| `cargo run --example pc_check` | Reads the real PC's temperatures |

`keyboard_check` and `pc_check` also take an effect, such as `-- solid 00c8ff`, and then set the real lights.

## Thanks to

- [libratbag](https://github.com/libratbag/libratbag), whose work the mouse's memory format follows
- [OpenRGB](https://openrgb.org), [LibreHardwareMonitor](https://github.com/LibreHardwareMonitor/LibreHardwareMonitor)
  and [it87](https://github.com/frankcrawford/it87), for how the light controllers and the fan chip are spoken to; none
  of their code is used

## License

ClickHub is under the [MIT License](LICENSE). Two files that come with it have their own:

- The typeface [Gabarito](https://github.com/naipefoundry/gabarito): [SIL Open Font License](assets/fonts/Gabarito-OFL.txt)
- `assets/pawnio/IntelMSR.bin`, a signed module from [PawnIO.Modules](https://github.com/namazso/PawnIO.Modules) 0.2.12:
  [LGPL 2.1](assets/pawnio/COPYING)
