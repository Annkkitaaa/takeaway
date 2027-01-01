use crate::{DeviceEvent, DeviceSwitch, DeviceUpdate};
use std::sync::mpsc;
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Media::Audio::{
    DEVICE_STATE, EDataFlow, ERole, IMMDeviceEnumerator, IMMNotificationClient,
    IMMNotificationClient_Impl, MMDeviceEnumerator, eCapture, eConsole,
};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
};
use windows_core::{PCWSTR, implement};

/// Hears from Windows when the default microphone changes. The speaker capture follows the
/// output by itself (`audio-actual`), so outputs are left out.
#[implement(IMMNotificationClient)]
struct DefaultMicrophone {
    event_tx: mpsc::SyncSender<DeviceSwitch>,
}

impl IMMNotificationClient_Impl for DefaultMicrophone_Impl {
    fn OnDefaultDeviceChanged(
        &self,
        flow: EDataFlow,
        role: ERole,
        device_id: &PCWSTR,
    ) -> windows_core::Result<()> {
        if flow == eCapture && role == eConsole && !device_id.is_null() {
            // A full channel already holds a change, and a closed one is stopped by `stop_rx`.
            let _ = self.event_tx.try_send(DeviceSwitch::DefaultInputChanged);
        }
        Ok(())
    }

    fn OnDeviceStateChanged(&self, _: &PCWSTR, _: DEVICE_STATE) -> windows_core::Result<()> {
        Ok(())
    }

    fn OnDeviceAdded(&self, _: &PCWSTR) -> windows_core::Result<()> {
        Ok(())
    }

    fn OnDeviceRemoved(&self, _: &PCWSTR) -> windows_core::Result<()> {
        Ok(())
    }

    fn OnPropertyValueChanged(&self, _: &PCWSTR, _: &PROPERTYKEY) -> windows_core::Result<()> {
        Ok(())
    }
}

fn watch_default_microphone(
    event_tx: mpsc::SyncSender<DeviceSwitch>,
    stop_rx: &mpsc::Receiver<()>,
) -> windows_core::Result<()> {
    // SAFETY: COM is initialised on this thread first, and every COM object is dropped before
    // `CoUninitialize`.
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        let watched = (|| {
            let enumerator: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let client: IMMNotificationClient = DefaultMicrophone { event_tx }.into();
            enumerator.RegisterEndpointNotificationCallback(&client)?;
            let _ = stop_rx.recv();
            enumerator.UnregisterEndpointNotificationCallback(&client)
        })();
        CoUninitialize();
        watched
    }
}

pub(crate) fn monitor_device_change(
    event_tx: mpsc::SyncSender<DeviceSwitch>,
    stop_rx: mpsc::Receiver<()>,
) {
    if let Err(error) = watch_default_microphone(event_tx, &stop_rx) {
        tracing::warn!(%error, "default_microphone_watch_failed");
    }
}

pub(crate) fn monitor_volume_mute(
    _event_tx: mpsc::Sender<DeviceUpdate>,
    stop_rx: mpsc::Receiver<()>,
) {
    tracing::warn!("device_monitoring_unsupported_on_windows");
    let _ = stop_rx.recv();
}

pub(crate) fn monitor(_event_tx: mpsc::SyncSender<DeviceEvent>, stop_rx: mpsc::Receiver<()>) {
    tracing::warn!("device_monitoring_unsupported_on_windows");
    let _ = stop_rx.recv();
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Media::Audio::{eCommunications, eRender};
    use windows_core::w;

    #[test]
    fn only_a_new_default_microphone_is_reported() {
        let (event_tx, event_rx) = mpsc::sync_channel(3);
        let client: IMMNotificationClient = DefaultMicrophone { event_tx }.into();
        let device = w!("device");

        // Windows repeats a change for each role, and sends no device when the last one is gone.
        for (flow, role, id) in [
            (eRender, eConsole, device),
            (eCapture, eCommunications, device),
            (eCapture, eConsole, PCWSTR::null()),
        ] {
            unsafe { client.OnDefaultDeviceChanged(flow, role, id) }.unwrap();
            assert!(event_rx.try_recv().is_err());
        }

        unsafe { client.OnDefaultDeviceChanged(eCapture, eConsole, device) }.unwrap();
        assert!(matches!(
            event_rx.try_recv(),
            Ok(DeviceSwitch::DefaultInputChanged)
        ));
    }
}
