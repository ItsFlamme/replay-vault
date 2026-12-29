//! Lists the Windows audio devices (playback and recording) via Core Audio, and the open apps
//! whose sound OBS can record on its own.

use crate::config::AppSel;

use windows::Win32::Devices::FunctionDiscovery::{PKEY_Device_FriendlyName, PKEY_DeviceInterface_FriendlyName};
use windows::Win32::Media::Audio::{DEVICE_STATE, DEVICE_STATE_ACTIVE, EDataFlow, ERole, IMMDevice, IMMDeviceCollection, IMMDeviceEnumerator, IMMNotificationClient, IMMNotificationClient_Impl, MMDeviceEnumerator, eCapture, eRender};
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, STGM_READ};
use windows::core::{PCWSTR, implement};

use std::sync::{Mutex, mpsc};
use std::time::Duration;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Device {
    /// "out:<id>" or "in:<id>"; the id is what OBS's WASAPI sources call `device_id`.
    pub key: String,
    pub name: String,
    /// Its USB maker and model (`usb_model`), or empty.
    pub hw: String,
}

/// The default devices, which are there whatever is plugged in.
pub fn default_ones() -> Vec<Device> {
    vec![
        Device { key: "out:default".into(), name: "Default playback device".into(), ..Default::default() },
        Device { key: "in:default".into(), name: "Default microphone".into(), ..Default::default() },
    ]
}

/// The default devices and the connected ones. None when Windows can't say (its audio service is
/// restarting) for even one of them, which isn't the same as not connected.
pub fn list() -> Option<Vec<Device>> {
    list_all(false)
}

/// `list`, or without the devices Windows can't say anything about (`skip`).
fn list_all(skip: bool) -> Option<Vec<Device>> {
    let mut out = default_ones();
    unsafe {
        // Fails harmlessly if COM is already set up on this thread in another mode.
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
        for (flow, prefix) in [(eRender, "out"), (eCapture, "in")] {
            let devices = en.EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE).ok()?;
            for i in 0..devices.GetCount().ok()? {
                match device(&devices, i, prefix) {
                    Some(d) => out.push(d),
                    None if skip => {}
                    None => return None,
                }
            }
        }
    }
    Some(out)
}

/// The device at `i` in `devices`, None if Windows can't say which it is.
unsafe fn device(devices: &IMMDeviceCollection, i: u32, prefix: &str) -> Option<Device> {
    unsafe {
        let dev = devices.Item(i).ok()?;
        let raw = dev.GetId().ok()?;
        let id = raw.to_string();
        CoTaskMemFree(Some(raw.0 as *const _));
        let id = id.ok()?;
        let name = dev
            .OpenPropertyStore(STGM_READ)
            .and_then(|store| store.GetValue(&PKEY_Device_FriendlyName))
            .map(|v| v.to_string())
            .unwrap_or_else(|_| id.clone());
        Some(Device { key: format!("{prefix}:{id}"), name, hw: model_of(&dev) })
    }
}

/// The device's path in Windows' device tree, like
/// "{1}.TUSBAUDIO_ENUM\VID_1220&PID_8FE4&KS\7&2A331B18&0&2": there for every sound device Windows
/// remembers, connected or not.
const TREE_PATH: PROPERTYKEY = PROPERTYKEY { fmtid: windows::core::GUID::from_u128(0xb3f8fa53_0004_438e_9003_51a46e139bfc), pid: 2 };

fn model_of(dev: &IMMDevice) -> String {
    let path = unsafe { dev.OpenPropertyStore(STGM_READ).and_then(|store| store.GetValue(&TREE_PATH)) };
    path.map(|p| usb_model(&p.to_string())).unwrap_or_default()
}

/// "VID_1220&PID_8FE4" from a device's path; empty for one that's not on USB (virtual, HDMI, the
/// PC's own sound).
fn usb_model(path: &str) -> String {
    let path = path.to_ascii_uppercase();
    let id = path.find("VID_").and_then(|at| path.get(at..at + 17)).filter(|id| id[8..].starts_with("&PID_"));
    id.unwrap_or_default().to_string()
}

/// The USB maker and model of the device `key` (as in `Device::key`), connected or not; empty if
/// Windows doesn't know. Nothing is opened or changed.
pub fn usb_model_of(key: &str) -> String {
    let Some((_, id)) = key.split_once(':').filter(|(_, id)| *id != "default") else { return String::new() };
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let en = CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL);
        en.and_then(|en| en.GetDevice(&windows::core::HSTRING::from(id))).map(|dev| model_of(&dev)).unwrap_or_default()
    }
}

/// A mixer brings up its channels one by one over a few seconds: they're looked at once nothing
/// has changed for this long.
const SETTLE: Duration = Duration::from_secs(2);

/// How long after Windows couldn't say it's asked again.
const AGAIN: Duration = Duration::from_secs(3);

/// After this many tries in a row, a device Windows still can't say anything about is left out, or
/// it would hold up all the others.
const TRIES: u32 = 4;

/// The devices as last listed by `watch`, and whether Windows' default ones changed, until the app
/// takes them.
static CHANGED: Mutex<Option<(Vec<Device>, bool)>> = Mutex::new(None);

/// The devices as they are now, if `watch` found them or Windows' default ones changed since the
/// last call, and whether the default ones did.
pub fn changed() -> Option<(Vec<Device>, bool)> {
    CHANGED.lock().unwrap().take()
}

/// Told by Windows, on threads of its own, that a device came, went, was turned on or off, got its
/// name or became the default one. Only passes that on: Windows waits for these calls, and asking it anything in one can lock up.
#[implement(IMMNotificationClient)]
struct Listener {
    tx: mpsc::Sender<()>,
}

impl IMMNotificationClient_Impl for Listener_Impl {
    fn OnDeviceStateChanged(&self, _id: &PCWSTR, _state: DEVICE_STATE) -> windows::core::Result<()> {
        let _ = self.tx.send(());
        Ok(())
    }

    fn OnDeviceAdded(&self, _id: &PCWSTR) -> windows::core::Result<()> {
        let _ = self.tx.send(());
        Ok(())
    }

    fn OnDeviceRemoved(&self, _id: &PCWSTR) -> windows::core::Result<()> {
        let _ = self.tx.send(());
        Ok(())
    }

    fn OnDefaultDeviceChanged(&self, _flow: EDataFlow, _role: ERole, _id: &PCWSTR) -> windows::core::Result<()> {
        let _ = self.tx.send(());
        Ok(())
    }

    fn OnPropertyValueChanged(&self, _id: &PCWSTR, key: &PROPERTYKEY) -> windows::core::Result<()> {
        // A name can come after the device.
        if [PKEY_Device_FriendlyName, PKEY_DeviceInterface_FriendlyName].contains(key) {
            let _ = self.tx.send(());
        }
        Ok(())
    }
}

/// From now on, keeps a changed device list for `changed` and calls `tell`, on a thread of its own
/// that sleeps until Windows says something changed. The thread stays, and the listener with it,
/// until the app closes, so it's never unregistered. Its first look comes right away, for what
/// changed while the app was starting.
pub fn watch(tell: impl Fn() + Send + 'static) {
    std::thread::spawn(move || {
        let (tx, rx) = mpsc::channel();
        let listener: IMMNotificationClient = Listener { tx: tx.clone() }.into();
        let register = || unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL).and_then(|en| en.RegisterEndpointNotificationCallback(&listener).map(|()| en))
        };
        let mut said = false;
        // Kept: the listener goes with it.
        let _enumerator = loop {
            match register() {
                Ok(en) => break en,
                Err(e) if !said => crate::log::write(&format!("Can't notice sound devices coming and going yet: {e}")),
                Err(_) => {}
            }
            said = true;
            std::thread::sleep(AGAIN);
        };
        let _ = tx.send(());
        looks(&rx, SETTLE, AGAIN, |skip| list_all(skip).map(|devices| (devices, defaults())), |now, moved| {
            let mut changed = CHANGED.lock().unwrap();
            // One not taken yet still counts.
            let moved = moved || changed.as_ref().is_some_and(|c| c.1);
            *changed = Some((now, moved));
            drop(changed);
            tell();
        });
    });
}

/// Hands `found` what `list` gives whenever word comes on `rx` and none more for `settle`, the same
/// as before or not (the app may have looked itself in between), with whether the default devices
/// changed. A list that failed is tried again after `again`, from the `TRIES`th failure on without
/// the devices it fails for (`list(true)`). Until `rx` closes.
fn looks(rx: &mpsc::Receiver<()>, settle: Duration, again: Duration, mut list: impl FnMut(bool) -> Option<(Vec<Device>, Defaults)>, mut found: impl FnMut(Vec<Device>, bool)) {
    let (mut last, mut failed, mut said): (Option<Defaults>, u32, bool) = (None, 0, false);
    loop {
        let word = if failed > 0 { rx.recv_timeout(again) } else { rx.recv().map_err(|_| mpsc::RecvTimeoutError::Disconnected) };
        if word == Err(mpsc::RecvTimeoutError::Disconnected) {
            return;
        }
        while rx.recv_timeout(settle).is_ok() {}
        let now = list(failed >= TRIES);
        failed = if now.is_none() { failed + 1 } else { 0 };
        if failed == TRIES && !said {
            said = true;
            crate::log::write("Windows can't list the sound devices. Trying again without any it can't say anything about.");
        }
        if let Some((devices, defaults)) = now {
            let moved = last.as_ref().is_some_and(|l| *l != defaults);
            last = Some(defaults);
            found(devices, moved);
        }
    }
}

/// The specific devices Windows uses as the default ones right now (their ids, as in `Device::key`
/// after the "out:" or "in:"), which "out:default" and "in:default" record.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Defaults {
    pub out: Option<String>,
    /// Only when the same mic is Windows' default for both normal use and calls, so whichever of
    /// the two OBS follows, it's this one.
    pub mic: Option<String>,
}

/// Asks Windows for its default devices. Nothing is opened or changed.
pub fn defaults() -> Defaults {
    use windows::Win32::Media::Audio::{eCommunications, eConsole};
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let Ok(en) = CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL) else {
            return Defaults::default();
        };
        let id = |flow: EDataFlow, role: ERole| -> Option<String> {
            let raw = en.GetDefaultAudioEndpoint(flow, role).ok()?.GetId().ok()?;
            let id = raw.to_string().ok();
            CoTaskMemFree(Some(raw.0 as *const _));
            id
        };
        let mic = id(eCapture, eConsole).filter(|m| id(eCapture, eCommunications).as_ref() == Some(m));
        Defaults { out: id(eRender, eConsole), mic }
    }
}

/// Open apps whose sound can be recorded on its own: visible top-level windows with a title,
/// one per program, sorted by exe name. The exe name comes from Windows' list of running
/// programs (a snapshot), so no app or game process is ever opened.
pub fn open_apps() -> Vec<AppSel> {
    use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM};
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GW_OWNER, GWL_EXSTYLE, GetClassNameW, GetWindow, GetWindowLongW, GetWindowTextW,
        GetWindowThreadProcessId, IsWindowVisible, WS_EX_TOOLWINDOW,
    };
    use windows::core::BOOL;

    unsafe extern "system" fn add(hwnd: HWND, list: LPARAM) -> BOOL {
        unsafe { (*(list.0 as *mut Vec<HWND>)).push(hwnd) };
        BOOL(1)
    }
    let mut windows: Vec<HWND> = Vec::new();
    let mut exes = std::collections::HashMap::new();
    unsafe {
        let _ = EnumWindows(Some(add), LPARAM(&mut windows as *mut _ as isize));
        if let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) {
            let mut e = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
            let mut ok = Process32FirstW(snap, &mut e).is_ok();
            while ok {
                exes.insert(e.th32ProcessID, text(&e.szExeFile));
                ok = Process32NextW(snap, &mut e).is_ok();
            }
            let _ = CloseHandle(snap);
        }
    }
    let mut out: Vec<AppSel> = Vec::new();
    for hwnd in windows {
        let mut pid = 0;
        let (mut title, mut class) = ([0u16; 256], [0u16; 256]);
        let shown = unsafe {
            IsWindowVisible(hwnd).as_bool()
                && GetWindow(hwnd, GW_OWNER).is_err()
                && GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 == 0
                // Hidden by Windows itself (background Store apps, other virtual desktops).
                && !cloaked(hwnd)
        };
        if !shown {
            continue;
        }
        let (n, c) = unsafe { (GetWindowTextW(hwnd, &mut title), GetClassNameW(hwnd, &mut class)) };
        unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        let title = String::from_utf16_lossy(&title[..n.max(0) as usize]);
        let class = String::from_utf16_lossy(&class[..c.max(0) as usize]);
        let Some(exe) = exes.get(&pid).cloned() else { continue };
        if title.trim().is_empty() || pid == std::process::id() || class == "Progman" {
            continue;
        }
        if !out.iter().any(|a| a.exe.eq_ignore_ascii_case(&exe)) {
            out.push(AppSel { title, class, exe });
        }
    }
    out.sort_by_key(|a| a.exe.to_lowercase());
    out
}

fn cloaked(hwnd: windows::Win32::Foundation::HWND) -> bool {
    use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
    let mut v = 0u32;
    unsafe { DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, (&mut v as *mut u32).cast(), 4) }.is_ok() && v != 0
}

fn text(w: &[u16]) -> String {
    String::from_utf16_lossy(&w[..w.iter().position(|&c| c == 0).unwrap_or(w.len())])
}

/// Voice chat for its own track: Discord, matched by its exe (window title and class are only
/// what OBS falls back on).
pub fn chat_app() -> AppSel {
    AppSel { title: "Discord".into(), class: "Chrome_WidgetWin_1".into(), exe: "Discord.exe".into() }
}

/// The "window" setting of OBS's application audio capture: "title:class:exe", with '#' and ':'
/// escaped the way OBS does.
pub fn obs_window(app: &AppSel) -> String {
    let enc = |s: &str| s.replace('#', "#22").replace(':', "#3A");
    format!("{}:{}:{}", enc(&app.title), enc(&app.class), enc(&app.exe))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn obs_window_escapes_like_obs() {
        let a = AppSel { title: "#general | Server: Discord".into(), class: "Chrome_WidgetWin_1".into(), exe: "Discord.exe".into() };
        assert_eq!(obs_window(&a), "#22general | Server#3A Discord:Chrome_WidgetWin_1:Discord.exe");
    }

    /// Windows' default devices, when it has them, are among the devices listed. Read only.
    #[test]
    fn defaults_are_listed_devices() {
        let (d, all) = (defaults(), list().unwrap());
        for (kind, id) in [("out", &d.out), ("in", &d.mic)] {
            if let Some(id) = id {
                assert!(all.iter().any(|dev| dev.key == format!("{kind}:{id}")), "{kind}:{id}");
            }
        }
    }

    /// Every sound device Windows remembers, connected or not, can be asked for its model by its key.
    /// Read only.
    #[test]
    fn models_are_known_without_the_device() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).unwrap();
            let all = en.EnumAudioEndpoints(eCapture, DEVICE_STATE(0xf)).unwrap();
            for dev in (0..all.GetCount().unwrap()).map(|i| all.Item(i).unwrap()) {
                assert!(!dev.OpenPropertyStore(STGM_READ).and_then(|s| s.GetValue(&TREE_PATH)).unwrap().to_string().is_empty());
                assert_eq!(usb_model_of(&format!("in:{}", dev.GetId().unwrap().to_string().unwrap())), model_of(&dev));
            }
        }
    }

    /// A change of only the default device wakes `watch`'s thread, like any other change.
    #[test]
    fn a_new_default_device_is_noticed() {
        let (tx, rx) = mpsc::channel();
        let listener: IMMNotificationClient = Listener { tx }.into();
        unsafe { listener.OnDefaultDeviceChanged(eRender, windows::Win32::Media::Audio::eConsole, windows::core::w!("made up")) }.unwrap();
        assert!(rx.try_recv().is_ok());
    }

    /// So does a name that comes late, and no other property.
    #[test]
    fn a_late_name_is_noticed() {
        let (tx, rx) = mpsc::channel();
        let listener: IMMNotificationClient = Listener { tx }.into();
        unsafe { listener.OnPropertyValueChanged(windows::core::w!("made up"), TREE_PATH) }.unwrap();
        assert!(rx.try_recv().is_err());
        unsafe { listener.OnPropertyValueChanged(windows::core::w!("made up"), PKEY_Device_FriendlyName) }.unwrap();
        assert!(rx.try_recv().is_ok());
    }

    /// Every word from Windows is passed on, also when the list is as it was, and a list that failed
    /// is tried again without another word.
    #[test]
    fn looks_again() {
        let (tx, rx) = mpsc::channel();
        let (told, lists) = mpsc::channel();
        std::thread::spawn(move || {
            let (ms, mut tries) = (Duration::from_millis(5), 0);
            let list = |skip: bool| {
                assert!(!skip, "one failure leaves nothing out");
                tries += 1;
                (tries != 2).then(|| (default_ones(), Defaults { out: (tries > 3).then(|| "new".into()), mic: None }))
            };
            looks(&rx, ms, ms, list, |now, moved| told.send((now.len(), moved)).unwrap());
        });
        let next = || lists.recv_timeout(Duration::from_secs(10)).unwrap();
        tx.send(()).unwrap();
        assert_eq!(next(), (2, false));
        // Fails, and is tried again: the same devices.
        tx.send(()).unwrap();
        assert_eq!(next(), (2, false));
        tx.send(()).unwrap();
        assert_eq!(next(), (2, true), "another default device");
    }

    /// A list that keeps failing for one device is given without it.
    #[test]
    fn a_device_that_keeps_failing_is_left_out() {
        let (tx, rx) = mpsc::channel();
        let (told, lists) = mpsc::channel();
        std::thread::spawn(move || {
            let (ms, mut tries) = (Duration::from_millis(5), 0);
            let list = |skip: bool| {
                tries += 1;
                skip.then(|| (default_ones(), Defaults { out: Some(tries.to_string()), mic: None }))
            };
            looks(&rx, ms, ms, list, |now, _| told.send(now.len()).unwrap());
        });
        tx.send(()).unwrap();
        assert_eq!(lists.recv_timeout(Duration::from_secs(10)).unwrap(), 2);
    }

    #[test]
    fn usb_models() {
        assert_eq!(usb_model(r"{1}.TUSBAUDIO_ENUM\VID_1220&PID_8FE4&KS\7&2A331B18&0&2"), "VID_1220&PID_8FE4");
        assert_eq!(usb_model(r"{1}.USB\vid_0fd9&pid_00ae&MI_02\9&916DEF&0&0002"), "VID_0FD9&PID_00AE");
        for none in [r"{1}.ROOT\MEDIA\0000", r"{1}.HDAUDIO\FUNC_01&VEN_10DE&DEV_00AB\5&18741804&0&0001", r"USB\VID_12", ""] {
            assert_eq!(usb_model(none), "");
        }
        assert_eq!(usb_model_of("in:made up") + &usb_model_of("out:default"), "");
    }

    /// Lists without error, one entry per program, never this test process.
    #[test]
    fn open_apps_lists_programs_once() {
        let apps = open_apps();
        let mut exes: Vec<String> = apps.iter().map(|a| a.exe.to_lowercase()).collect();
        exes.dedup();
        assert_eq!(exes.len(), apps.len());
        assert!(apps.iter().all(|a| !a.title.trim().is_empty() && !a.exe.is_empty()));
    }
}
