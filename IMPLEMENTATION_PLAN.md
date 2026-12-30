# Audio Switch — implementation plan

## Goal and product shape

Turn the current Bluetooth Switch starter into a small Windows system-tray utility for choosing where computer audio plays. It should feel like a widget: normally just a tray icon, with a compact panel on demand, not a full-time window or a source of interruptions.

The useful distinction is:

- **Switch one output:** route audio to one selected Windows playback device. This is the simpler first milestone.
- **Play system audio on several outputs:** capture the Windows default render stream with WASAPI loopback, then fan it out to selected additional devices. This avoids installing a virtual audio driver, but the default device remains the source and keeps playing.
- **Play this utility's own audio on several outputs:** a separate, easier capability, but it does not meet the system-wide goal by itself.

Use Windows playback endpoints as the device model. That covers Bluetooth headsets, built-in speakers, 3.5 mm outputs, USB audio, and HDMI when Windows and the hardware expose them. Do not treat this as Bluetooth-device management.

## Recommended architecture

1. **Tauri v2 tray shell:** Keep React for the compact panel and Rust for the Windows-specific work. Start hidden, add a native tray icon and a short menu (Open, audio routing status, Exit), and show a small panel when the icon is clicked. Closing the panel hides it; Exit is explicit. Keep launch-at-login off by default and make it an opt-in setting.
2. **Rust audio service:** Run endpoint monitoring and audio work on dedicated Rust threads. Send typed state changes to React through Tauri events/commands. Keep UI state separate from device handles so disconnects and device changes cannot leave stale controls.
3. **Endpoint discovery:** Use Windows Core Audio APIs to enumerate active render endpoints, their stable IDs, friendly names, default status, and connection/state changes. Identify devices by endpoint ID, not display name. Show a useful type label only when Windows provides one.
4. **System audio mirror:** Capture the current Windows default render endpoint with WASAPI loopback and fan the captured stream out to selected additional render endpoints. The default endpoint continues playing as usual, so it is always included. This does not replace the Windows output or silence it.
5. **Audio engine:** Use shared-mode WASAPI for the initial prototype. Maintain per-device buffers and convert sample rate/channel layouts where needed. Devices have independent clocks, so implement drift correction and recover cleanly from underruns, sleep/resume, format changes, and hot-unplug. Select the Rust audio library/API only after the feasibility spike proves it supports the required loopback and multi-endpoint behavior.
6. **Safe mirroring lifecycle:** Starting and stopping mirroring must be explicit. The utility does not change Windows defaults. Stop and reopen the loopback stream if the default endpoint changes; if that cannot be done, stop with an actionable error instead of continuing to mirror stale audio.

## Delivery phases

### Phase 0 — hardware and API feasibility spike

- Confirm the target Windows versions and build a small Rust-only prototype that lists playback endpoints and observes device add/remove/default-change notifications.
- Test writing the same generated audio to two real output endpoints at once.
- Test whether the laptop's built-in speakers remain available when a wired headset is inserted; this depends on the laptop and audio driver.
- Prototype shared-mode WASAPI loopback capture from the current default endpoint and fan-out to two other active endpoints. Check shared/exclusive-mode behavior, sample formats, latency, sleep/resume, default-device changes, and device removal.
- Measure Bluetooth delay against a wired or built-in output. Decide and document what “together” can realistically mean; do not promise perfect synchronization.
- Confirm what happens when the default output changes or an application uses exclusive mode. A virtual endpoint is not part of this first implementation; reconsider it only if the product must replace the Windows output or allow the user to exclude the current default device.

**Gate:** Continue with multi-output mirroring only if the prototype captures ordinary shared-mode system audio and writes to multiple real endpoints without runaway buffering on representative hardware. Otherwise ship device discovery and single-output controls first.

### Phase 1 — unobtrusive tray widget

- Replace the large welcome screen with a tray-first experience: native icon, hidden-on-launch window, compact panel, and explicit Exit.
- Add a native menu fallback so Open and Exit remain available if the panel fails.
- Panel content: current routing mode, a short list of playback devices, clear selected/connected states, and a single obvious Enable/Disable control.
- Hide the panel on Escape or outside click; reopening it must not reset device selections.
- Avoid unsolicited popups, sounds, flashing, or recurring notifications. Use quiet inline status for routine changes; reserve a notification for an actionable failure.
- Make auto-start optional and off by default. Keep the tray icon's state understandable to keyboard and screen-reader users.

### Phase 2 — reliable device selection

- Connect the device list to the Rust endpoint service.
- Keep the Windows default endpoint as the always-playing source. Let the user choose one or more additional active endpoints to mirror to.
- Reflect device disconnection and default-device changes promptly. Never present a stale endpoint as active.
- Do not change the Windows default. Show which endpoint is the source and prevent it from being selected again as a mirror target.

### Phase 3 — system-wide multi-output mirroring

- Implement default-endpoint loopback capture and the multi-device fan-out established in Phase 0.
- Let users select two or more available outputs and start/stop mirroring; clearly distinguish “Windows audio” from audio produced only by this utility.
- Keep each endpoint's stream independent, with bounded buffers, format conversion, drift handling, and per-device error reporting.
- On a device disconnect, remove it from playback without crashing or stopping the other outputs. Show the user which target needs attention.
- Handle exclusive-mode applications and protected audio as known compatibility limits unless testing demonstrates reliable support.

### Phase 4 — packaging, recovery, and release checks

- Package the tray utility with the supported Tauri Windows installer. Keep the first release driver-free.
- Verify normal operation after install, upgrade, app exit, crash/restart, Windows sleep/resume, and driver/device changes.
- Add a help/about panel with troubleshooting and current mirroring status.

## Acceptance criteria

- The utility stays out of the way: after launch it does not open a large window, and the user can reach its controls from one tray-icon click.
- No setting changes merely because the utility starts. Starting or stopping mirroring is explicit and its current state is visible.
- The device list updates on connect/disconnect and never reports a missing device as active.
- In the supported mirroring mode, ordinary shared-mode audio from the Windows default endpoint continues playing there and is also audible on every selected additional output. Stopping mirroring leaves Windows routing unchanged.
- Bluetooth and wired/built-in playback are tested on actual hardware. Report measured synchronization limits instead of guaranteeing zero delay.
- Failure to start the audio service or access an endpoint produces an actionable UI state and logs suitable for local troubleshooting.
- The utility can be exited from its tray menu, and after exit it leaves no audio stream running.

## Risks and boundaries

- A headphone jack and built-in speaker may be one driver-managed endpoint; the laptop can mute speakers when the jack is used. Software cannot override every hardware/driver policy.
- Bluetooth devices commonly add more latency than wired speakers, and their clocks are independent. Fan-out can be best-effort synchronized, not guaranteed phase-aligned.
- This loopback design can mirror the current default endpoint, but it does not replace or silence it. Routing audio exclusively through the utility, or selecting destinations without the default endpoint, requires a different design and likely a virtual audio device.
- Some applications use exclusive audio paths or protected content that may not be available to a loopback fan-out engine.
- A tray utility is still an installed background desktop application internally; “widget” describes the interaction model, not a different Windows execution model.

## Naming

Use **Audio Switch** as the working product name, since the intended device list includes wired and built-in outputs as well as Bluetooth. Confirm the final name before changing installer identifiers or creating a public release.
