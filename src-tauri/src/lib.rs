mod audio;
mod routing;

use audio::{AudioDevice, AudioManager, MirrorStatus};
use std::time::Duration;
use tauri::{
    image::Image,
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Emitter, Manager, State, WindowEvent,
};

const TRAY_ICON_SIZE: u32 = 32;
const TRAY_ICON_ID: &str = "audio-switch-tray";

#[tauri::command]
fn list_audio_devices() -> Result<Vec<AudioDevice>, String> {
    audio::list_devices()
}

#[tauri::command]
fn get_mirror_status(audio: State<'_, AudioManager>) -> Result<MirrorStatus, String> {
    audio.status()
}

#[tauri::command]
fn start_mirroring(target_ids: Vec<String>, audio: State<'_, AudioManager>) -> Result<(), String> {
    audio.start(target_ids)
}

#[tauri::command]
fn stop_mirroring(audio: State<'_, AudioManager>) -> Result<(), String> {
    audio.stop()
}

#[tauri::command]
fn list_active_audio_apps() -> Result<Vec<routing::AudioApp>, String> {
    routing::list_active_apps()
}

#[tauri::command]
fn route_audio_app(process_id: u32, device_id: Option<String>) -> Result<(), String> {
    routing::set_app_output(process_id, device_id)
}

#[tauri::command]
fn hide_panel(app: AppHandle) -> Result<(), String> {
    app.get_webview_window("main")
        .ok_or_else(|| "The Audio Switch panel is not available.".to_string())?
        .hide()
        .map_err(|error| format!("Could not hide the Audio Switch panel: {error}"))
}

fn show_panel(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        if let Err(error) = window.show() {
            eprintln!("Could not show the Audio Switch panel: {error}");
            return;
        }
        if let Err(error) = window.set_focus() {
            eprintln!("Could not focus the Audio Switch panel: {error}");
        }
        if let Err(error) = window.emit("panel-open-requested", ()) {
            eprintln!("Could not animate the Audio Switch panel opening: {error}");
        }
    }
}

fn toggle_panel(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        match window.is_visible() {
            Ok(true) => {
                if let Err(error) = window.emit("panel-close-requested", ()) {
                    eprintln!("Could not animate the Audio Switch panel closing: {error}");
                    if let Err(hide_error) = window.hide() {
                        eprintln!("Could not hide the Audio Switch panel: {hide_error}");
                    }
                }
            }
            Ok(false) => show_panel(app),
            Err(error) => eprintln!("Could not read the Audio Switch panel state: {error}"),
        }
    }
}

fn tray_icon_image(beat: bool) -> Image<'static> {
    Image::new_owned(tray_icon_rgba(beat), TRAY_ICON_SIZE, TRAY_ICON_SIZE)
}

fn tray_icon_rgba(beat: bool) -> Vec<u8> {
    let mut rgba = vec![0; (TRAY_ICON_SIZE * TRAY_ICON_SIZE * 4) as usize];
    let color = [196, 225, 148, 255];
    let lift = if beat { 0.0 } else { -0.7 };

    for step in 0..24 {
        let start = std::f32::consts::PI - step as f32 * std::f32::consts::PI / 24.0;
        let end = std::f32::consts::PI - (step + 1) as f32 * std::f32::consts::PI / 24.0;
        draw_tray_line(
            &mut rgba,
            (16.0 + 9.0 * start.cos(), 17.0 - 10.5 * start.sin() + lift),
            (16.0 + 9.0 * end.cos(), 17.0 - 10.5 * end.sin() + lift),
            3.2,
            color,
        );
    }

    draw_tray_line(
        &mut rgba,
        (7.0, 16.0 + lift),
        (7.0, 24.0 + lift),
        4.2,
        color,
    );
    draw_tray_line(
        &mut rgba,
        (25.0, 16.0 + lift),
        (25.0, 24.0 + lift),
        4.2,
        color,
    );
    if beat {
        draw_tray_line(&mut rgba, (4.0, 11.0), (2.5, 13.0), 2.0, color);
        draw_tray_line(&mut rgba, (2.5, 18.0), (4.0, 20.0), 2.0, color);
        draw_tray_line(&mut rgba, (28.0, 11.0), (29.5, 13.0), 2.0, color);
        draw_tray_line(&mut rgba, (29.5, 18.0), (28.0, 20.0), 2.0, color);
    } else {
        draw_tray_line(&mut rgba, (14.0, 5.0), (18.0, 5.0), 1.8, color);
    }

    rgba
}

fn draw_tray_line(rgba: &mut [u8], from: (f32, f32), to: (f32, f32), width: f32, color: [u8; 4]) {
    let size = TRAY_ICON_SIZE as i32;
    let min_x = (from.0.min(to.0) - width).floor().max(0.0) as i32;
    let max_x = (from.0.max(to.0) + width).ceil().min((size - 1) as f32) as i32;
    let min_y = (from.1.min(to.1) - width).floor().max(0.0) as i32;
    let max_y = (from.1.max(to.1) + width).ceil().min((size - 1) as f32) as i32;
    let delta = (to.0 - from.0, to.1 - from.1);
    let length_squared = delta.0 * delta.0 + delta.1 * delta.1;

    for y in min_y..=max_y {
        for x in min_x..=max_x {
            let point = (x as f32 + 0.5, y as f32 + 0.5);
            let projection = if length_squared == 0.0 {
                0.0
            } else {
                (((point.0 - from.0) * delta.0 + (point.1 - from.1) * delta.1) / length_squared)
                    .clamp(0.0, 1.0)
            };
            let nearest = (from.0 + projection * delta.0, from.1 + projection * delta.1);
            let distance = ((point.0 - nearest.0).powi(2) + (point.1 - nearest.1).powi(2)).sqrt();
            let alpha = ((width * 0.5 + 0.5 - distance).clamp(0.0, 1.0) * color[3] as f32) as u8;
            let index = ((y * size + x) * 4) as usize;
            if alpha > rgba[index + 3] {
                rgba[index..index + 3].copy_from_slice(&color[..3]);
                rgba[index + 3] = alpha;
            }
        }
    }
}

fn animate_tray_icon(app: &AppHandle) -> std::io::Result<()> {
    let app = app.clone();
    std::thread::Builder::new()
        .name("audio-switch-tray-animation".into())
        .spawn(move || {
            let mut beat = false;
            loop {
                std::thread::sleep(Duration::from_millis(480));
                beat = !beat;
                let Some(tray) = app.tray_by_id(TRAY_ICON_ID) else {
                    break;
                };
                if let Err(error) = tray.set_icon(Some(tray_icon_image(beat))) {
                    eprintln!("Could not animate the Audio Switch tray icon: {error}");
                    break;
                }
            }
        })
        .map(|_| ())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .manage(AudioManager::default())
        .setup(|app| {
            let open_item =
                MenuItem::with_id(app, "open", "Open Audio Switch", true, None::<&str>)?;
            let exit_item = MenuItem::with_id(app, "exit", "Exit", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&open_item, &exit_item])?;
            TrayIconBuilder::with_id(TRAY_ICON_ID)
                .icon(tray_icon_image(false))
                .menu(&menu)
                .tooltip("Audio Switch")
                .on_menu_event(|app, event| match event.id().as_ref() {
                    "open" => show_panel(app),
                    "exit" => {
                        if let Err(error) = app.state::<AudioManager>().stop() {
                            eprintln!("Could not cleanly stop audio mirroring: {error}");
                        }
                        app.exit(0);
                    }
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        toggle_panel(tray.app_handle());
                    }
                })
                .build(app)?;
            animate_tray_icon(app.handle())?;
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                if let Err(error) = window.emit("panel-close-requested", ()) {
                    eprintln!("Could not animate the Audio Switch panel closing: {error}");
                    if let Err(hide_error) = window.hide() {
                        eprintln!("Could not hide the Audio Switch panel: {hide_error}");
                    }
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            list_audio_devices,
            get_mirror_status,
            start_mirroring,
            stop_mirroring,
            list_active_audio_apps,
            route_audio_app,
            hide_panel
        ])
        .run(tauri::generate_context!())
        .expect("error while running Audio Switch");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tray_frames_are_visible_and_animated() {
        let resting = tray_icon_rgba(false);
        let beating = tray_icon_rgba(true);

        assert_eq!(
            resting.len(),
            (TRAY_ICON_SIZE * TRAY_ICON_SIZE * 4) as usize
        );
        assert!(resting.chunks_exact(4).any(|pixel| pixel[3] > 0));
        assert_ne!(resting, beating);
    }
}
