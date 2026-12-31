use serde::Serialize;
use std::collections::BTreeMap;
use std::ffi::c_void;
use std::path::Path;
use wasapi::{DeviceEnumerator, Direction, SessionState};
use windows::{
    core::{HSTRING, PWSTR},
    Win32::{
        Foundation::CloseHandle,
        System::Threading::{
            OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_FORMAT,
            PROCESS_QUERY_LIMITED_INFORMATION,
        },
    },
};
use windows_core::{init_mta, Result as CoreResult, GUID, HRESULT};

const AUDIO_POLICY_CLASS: &str = "Windows.Media.Internal.AudioPolicyConfig";
const MMDEVAPI_PREFIX: &str = r"\\?\SWD#MMDEVAPI#";
const RENDER_INTERFACE: &str = "#{e6327cad-dcec-4949-ae8a-991e976a79d2}";
const DOWNLEVEL_INTERFACE: GUID = GUID::from_u128(0x2a59116d_6c4f_45e0_a74f_707e3fef9258);
const CURRENT_INTERFACE: GUID = GUID::from_u128(0xab3d4648_e242_459f_b02f_541c70306324);
const RENDER_FLOW: i32 = 0;
const MULTIMEDIA_ROLE: i32 = 1;
const CONSOLE_ROLE: i32 = 0;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioApp {
    pub process_id: u32,
    pub name: String,
    pub executable: String,
    pub active_sessions: u32,
    pub routed_device_id: Option<String>,
}

type SetPersistedEndpoint =
    unsafe extern "system" fn(*mut c_void, u32, i32, i32, *mut c_void) -> HRESULT;
type GetPersistedEndpoint =
    unsafe extern "system" fn(*mut c_void, u32, i32, i32, *mut *mut c_void) -> HRESULT;
type Release = unsafe extern "system" fn(*mut c_void) -> u32;

#[repr(C)]
struct PolicyFactoryVTable {
    query_interface: *const c_void,
    add_ref: *const c_void,
    release: Release,
    reserved: [*const c_void; 22],
    set_persisted_default_audio_endpoint: SetPersistedEndpoint,
    get_persisted_default_audio_endpoint: GetPersistedEndpoint,
    clear_all_persisted_application_default_endpoints: *const c_void,
}

struct PolicyFactory {
    factory: *mut c_void,
    module: *mut c_void,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn LoadLibraryW(name: *const u16) -> *mut c_void;
    fn GetProcAddress(
        module: *mut c_void,
        name: *const u8,
    ) -> Option<unsafe extern "system" fn() -> isize>;
    fn FreeLibrary(module: *mut c_void) -> i32;
}

impl PolicyFactory {
    fn create() -> Result<Self, String> {
        init_mta()
            .map_err(|error| format!("Could not initialize Windows audio routing: {error}"))?;
        let module_name: Vec<u16> = "combase.dll\0".encode_utf16().collect();
        let module = unsafe { LoadLibraryW(module_name.as_ptr()) };
        if module.is_null() {
            return Err("Could not load Windows audio routing.".into());
        }
        let Some(activation_factory) =
            (unsafe { GetProcAddress(module, b"RoGetActivationFactory\0".as_ptr()) })
        else {
            let _ = unsafe { FreeLibrary(module) };
            return Err("Windows audio routing is unavailable on this system.".into());
        };
        let activation_factory: unsafe extern "system" fn(
            *mut c_void,
            *const GUID,
            *mut *mut c_void,
        ) -> HRESULT = unsafe { std::mem::transmute(activation_factory) };
        let class = HSTRING::from(AUDIO_POLICY_CLASS);
        let class_handle: *mut c_void = unsafe { std::mem::transmute_copy(&class) };
        unsafe {
            for interface_id in [CURRENT_INTERFACE, DOWNLEVEL_INTERFACE] {
                let mut factory = std::ptr::null_mut();
                let result = activation_factory(class_handle, &interface_id, &mut factory);
                if result.is_ok() && !factory.is_null() {
                    return Ok(Self { factory, module });
                }
            }
        }
        let _ = unsafe { FreeLibrary(module) };
        Err("Per-app output routing is unavailable on this Windows build.".into())
    }

    fn set_role(&self, process_id: u32, role: i32, device: *mut c_void) -> CoreResult<()> {
        let vtable = unsafe { &*(*(self.factory as *mut *const PolicyFactoryVTable)) };
        let result = unsafe {
            (vtable.set_persisted_default_audio_endpoint)(
                self.factory,
                process_id,
                RENDER_FLOW,
                role,
                device,
            )
        };
        result.ok()
    }

    fn get_role(&self, process_id: u32, role: i32) -> CoreResult<Option<String>> {
        let vtable = unsafe { &*(*(self.factory as *mut *const PolicyFactoryVTable)) };
        let mut raw_device = std::ptr::null_mut();
        let result = unsafe {
            (vtable.get_persisted_default_audio_endpoint)(
                self.factory,
                process_id,
                RENDER_FLOW,
                role,
                &mut raw_device,
            )
        };
        result.ok()?;
        if raw_device.is_null() {
            return Ok(None);
        }
        let value: HSTRING = unsafe { std::mem::transmute(raw_device) };
        Ok(unpack_device_id(&value.to_string_lossy()))
    }
}

impl Drop for PolicyFactory {
    fn drop(&mut self) {
        let vtable = unsafe { &*(*(self.factory as *mut *const PolicyFactoryVTable)) };
        unsafe {
            (vtable.release)(self.factory);
            let _ = FreeLibrary(self.module);
        }
    }
}

pub fn list_active_apps() -> Result<Vec<AudioApp>, String> {
    init_mta().map_err(|error| format!("Could not initialize Windows audio services: {error}"))?;
    let policy = PolicyFactory::create()?;
    let enumerator = DeviceEnumerator::new()
        .map_err(|error| format!("Could not enumerate audio outputs: {error}"))?;
    let endpoints = enumerator
        .get_device_collection(Direction::Render)
        .map_err(|error| format!("Could not list audio outputs: {error}"))?;
    let mut apps = BTreeMap::<u32, AudioApp>::new();

    for endpoint in &endpoints {
        let endpoint =
            endpoint.map_err(|error| format!("Could not read an audio output: {error}"))?;
        let sessions = endpoint
            .get_iaudiosessionmanager()
            .and_then(|manager| manager.get_audiosessionenumerator())
            .map_err(|error| format!("Could not read active audio apps: {error}"))?;
        for index in 0..sessions
            .get_count()
            .map_err(|error| format!("Could not count active audio apps: {error}"))?
        {
            let session = sessions
                .get_session(index)
                .map_err(|error| format!("Could not read an audio app session: {error}"))?;
            if session.get_state().ok() != Some(SessionState::Active) {
                continue;
            }
            let process_id = match session.get_process_id() {
                Ok(process_id) if process_id != 0 => process_id,
                _ => continue,
            };
            if let Some(app) = apps.get_mut(&process_id) {
                app.active_sessions += 1;
                continue;
            }

            let (name, executable) = process_identity(process_id)
                .unwrap_or_else(|| (format!("Audio app {process_id}"), String::new()));
            let routed_device_id = policy
                .get_role(process_id, MULTIMEDIA_ROLE)
                .map_err(|error| format!("Could not read the saved output for {name}: {error}"))?;
            apps.insert(
                process_id,
                AudioApp {
                    process_id,
                    name,
                    executable,
                    active_sessions: 1,
                    routed_device_id,
                },
            );
        }
    }
    Ok(apps.into_values().collect())
}

pub fn set_app_output(process_id: u32, device_id: Option<String>) -> Result<(), String> {
    if process_id == 0 {
        return Err("The audio app process is no longer available.".into());
    }
    init_mta().map_err(|error| format!("Could not initialize Windows audio services: {error}"))?;
    let enumerator = DeviceEnumerator::new()
        .map_err(|error| format!("Could not access Windows audio: {error}"))?;
    if let Some(id) = device_id.as_deref() {
        let endpoints = enumerator
            .get_device_collection(Direction::Render)
            .map_err(|error| format!("Could not list audio outputs: {error}"))?;
        let found = endpoints
            .into_iter()
            .filter_map(Result::ok)
            .filter_map(|device| device.get_id().ok())
            .any(|available_id| available_id == id);
        if !found {
            return Err("That output is no longer available. Refresh the device list.".into());
        }
    }

    let policy = PolicyFactory::create()?;
    let packed = device_id
        .as_deref()
        .map(|id| HSTRING::from(pack_device_id(id)));
    let raw_device = packed
        .as_ref()
        .map_or(std::ptr::null_mut(), |value| unsafe {
            std::mem::transmute_copy::<HSTRING, *mut c_void>(value)
        });
    for role in [MULTIMEDIA_ROLE, CONSOLE_ROLE] {
        policy
            .set_role(process_id, role, raw_device)
            .map_err(|error| format!("Windows could not save this app's output: {error}"))?;
    }

    for role in [MULTIMEDIA_ROLE, CONSOLE_ROLE] {
        let actual = policy
            .get_role(process_id, role)
            .map_err(|error| format!("Could not verify the app's new output: {error}"))?;
        if actual != device_id {
            return Err(
                "Windows did not confirm the selected output for this app. Try restarting the app."
                    .into(),
            );
        }
    }
    Ok(())
}

fn process_identity(process_id: u32) -> Option<(String, String)> {
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, process_id).ok()? };
    let mut buffer = vec![0u16; 32_768];
    let mut length = buffer.len() as u32;
    let result = unsafe {
        QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_FORMAT(0),
            PWSTR(buffer.as_mut_ptr()),
            &mut length,
        )
    };
    let _ = unsafe { CloseHandle(handle) };
    result.ok()?;
    let executable = String::from_utf16(&buffer[..length as usize]).ok()?;
    let name = Path::new(&executable)
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or("Audio app")
        .to_string();
    Some((name, executable))
}

fn pack_device_id(id: &str) -> String {
    format!("{MMDEVAPI_PREFIX}{id}{RENDER_INTERFACE}")
}

fn unpack_device_id(path: &str) -> Option<String> {
    let id = path
        .strip_prefix(MMDEVAPI_PREFIX)
        .unwrap_or(path)
        .strip_suffix(RENDER_INTERFACE)
        .unwrap_or(path.strip_prefix(MMDEVAPI_PREFIX).unwrap_or(path));
    (!id.trim().is_empty()).then(|| id.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    const ENDPOINT_ID: &str = "{0.0.0.00000000}.{6f1c2b7e-8d4a-4c59-9e3b-5a7d21c0f1a3}";

    #[test]
    fn endpoint_ids_round_trip_through_windows_app_route_path() {
        let packed = pack_device_id(ENDPOINT_ID);
        assert_eq!(
            packed,
            format!("{MMDEVAPI_PREFIX}{ENDPOINT_ID}{RENDER_INTERFACE}")
        );
        assert_eq!(unpack_device_id(&packed).as_deref(), Some(ENDPOINT_ID));
    }

    #[test]
    fn policy_interface_methods_follow_the_current_windows_vtable_slots() {
        let size = std::mem::size_of::<usize>();
        let set_offset =
            std::mem::offset_of!(PolicyFactoryVTable, set_persisted_default_audio_endpoint);
        assert_eq!(set_offset / size, 25);
    }

    #[test]
    fn policy_interface_ids_cover_current_and_downlevel_windows() {
        assert_ne!(CURRENT_INTERFACE, DOWNLEVEL_INTERFACE);
    }
}
