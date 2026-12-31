# Audio Switch

Audio Switch is a small Windows tray utility for mirroring system audio to additional playback devices. The interface is built with React and TypeScript, the desktop shell uses Tauri v2, and audio capture and playback use native Rust with WASAPI.

## Download

Download the Windows installer from [GitHub Releases](https://github.com/yadaklinus/audio-switch/releases/latest). The release includes an NSIS setup executable and an MSI package.

After installation, launch Audio Switch from the Start menu. It stays in the system tray; click its headphone icon to open the panel. Use the tray menu to exit.

## Use

1. Keep the Windows default playback device as the source.
2. Select one or more additional outputs in Audio Switch.
3. Choose **Start mirroring**. Stop mirroring before changing the selected outputs.

The default output continues playing the original audio. It is not listed as an additional destination because it is already playing the source.

Use the theme button in the panel header to switch between light and dark appearance. Audio Switch follows your Windows appearance the first time it opens; your selection is saved for future launches.

To route individual apps, open **Route apps** while an app is playing audio, refresh the list, then choose an output for that app. Choose **System default** to remove its saved override. Windows stores per-app output preferences; some apps only apply a change after playback is restarted or the app is reopened. This control uses a Windows internal audio-policy interface, so availability can vary between Windows builds.

## Build from source

For Windows development, install Node.js, the Rust toolchain, Microsoft C++ build tools, and the WebView2 Runtime.

```powershell
npm install
npm run tauri dev
```

Create a production build and Windows installers with:

```powershell
npm run tauri build
```

Tauri writes the Windows installers under `src-tauri/target/release/bundle/`. Run `npm run build` to build and type-check only the React frontend.

## Audio routing and limitations

When mirroring starts, Audio Switch captures the shared-mode mix from the current Windows Multimedia default output using WASAPI loopback, then sends buffered audio to the selected endpoints. It does not replace the Windows output, change Windows audio settings, or install a virtual audio driver.

- Per-app output routing is separate from mirroring. It lists apps with active audio sessions and saves Windows output preferences for the selected app process.
- Bluetooth can add noticeable delay, so devices may not stay synchronized.
- Apps using exclusive-mode audio, protected content, or a different per-app output may not be captured.
- The default output always remains active. Excluding it or making Audio Switch a virtual system output would require a separate virtual-device driver.

See [IMPLEMENTATION_PLAN.md](IMPLEMENTATION_PLAN.md) for product direction and implementation notes.
