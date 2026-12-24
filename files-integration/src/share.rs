//! Share sheet model: LocalSend only.
//!
//! Locked shape: one share route (LocalSend, local network), a sheet
//! that names what is being sent and to whom, and no dead buttons. If
//! LocalSend is absent the share action is hidden upstream (Quick Look
//! and Mod+K both check), so this sheet is never constructed. There is
//! no cloud fallback and no account: if no device is found, the sheet
//! says it is still looking instead of inventing a route.
//!
//! Model only: `SendPlan` carries `executed: false`; no socket opens.

use crate::quicklook::FileKind;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShareItem {
    pub path: String,
    pub bytes: u64,
    pub kind: FileKind,
}

impl ShareItem {
    pub fn name(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or(&self.path)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceKind {
    Phone,
    Laptop,
    Desktop,
    Tablet,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Device {
    pub id: String,
    pub alias: String,
    pub kind: DeviceKind,
    pub reachable: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SheetState {
    /// Sheet open, discovery running, no device picked yet.
    Discovering,
    /// At least one reachable device; Send arms once one is selected.
    Ready,
    Sending { device_id: String, sent_bytes: u64 },
    Done { device_id: String },
    Failed { device_id: String, reason: String, retryable: bool },
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShareSheet {
    pub items: Vec<ShareItem>,
    pub devices: Vec<Device>,
    pub selected: Option<String>,
    pub state: SheetState,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShareError {
    /// Nothing to send: the sheet should not open.
    NoItems,
    /// LocalSend absent: hide the share action, never show this sheet.
    LocalSendUnavailable,
    UnknownDevice(String),
    DeviceUnreachable(String),
    NotReady,
}

impl ShareSheet {
    pub fn new(items: Vec<ShareItem>, localsend_available: bool) -> Result<ShareSheet, ShareError> {
        if !localsend_available {
            return Err(ShareError::LocalSendUnavailable);
        }
        if items.is_empty() {
            return Err(ShareError::NoItems);
        }
        Ok(ShareSheet {
            items,
            devices: Vec::new(),
            selected: None,
            state: SheetState::Discovering,
        })
    }

    pub fn total_bytes(&self) -> u64 {
        self.items.iter().map(|i| i.bytes).sum()
    }

    /// "1 file · 4.2 MB" / "3 files · 1.1 GB". Plain text, no pill.
    pub fn summary(&self) -> String {
        let noun = if self.items.len() == 1 { "file" } else { "files" };
        format!("{} {noun} \u{b7} {}", self.items.len(), format_bytes(self.total_bytes()))
    }

    /// Discovery results replace the list. A selected device that
    /// vanished is deselected rather than sent to blindly.
    pub fn set_devices(&mut self, devices: Vec<Device>) {
        self.devices = devices;
        if let Some(id) = &self.selected {
            if !self.devices.iter().any(|d| &d.id == id && d.reachable) {
                self.selected = None;
            }
        }
        if matches!(self.state, SheetState::Discovering | SheetState::Ready) {
            self.state = if self.devices.iter().any(|d| d.reachable) {
                SheetState::Ready
            } else {
                SheetState::Discovering
            };
        }
    }

    pub fn select(&mut self, device_id: &str) -> Result<(), ShareError> {
        let device = self
            .devices
            .iter()
            .find(|d| d.id == device_id)
            .ok_or_else(|| ShareError::UnknownDevice(device_id.to_string()))?;
        if !device.reachable {
            return Err(ShareError::DeviceUnreachable(device_id.to_string()));
        }
        if !matches!(self.state, SheetState::Discovering | SheetState::Ready) {
            return Err(ShareError::NotReady);
        }
        self.selected = Some(device_id.to_string());
        Ok(())
    }

    pub fn can_send(&self) -> bool {
        self.state == SheetState::Ready && self.selected.is_some()
    }

    /// Arm a send. Returns the plan; the caller owns transport.
    pub fn send_plan(&mut self) -> Result<SendPlan, ShareError> {
        if !self.can_send() {
            return Err(ShareError::NotReady);
        }
        let device_id = self.selected.clone().unwrap();
        let device = self.devices.iter().find(|d| d.id == device_id).unwrap().clone();
        self.state = SheetState::Sending { device_id, sent_bytes: 0 };
        Ok(SendPlan {
            device,
            items: self.items.clone(),
            total_bytes: self.total_bytes(),
            transport: "localsend",
            network: "local-only",
            executed: false,
        })
    }

    /// Progress is monotonic and clamped to the total; reaching the
    /// total completes the send.
    pub fn progress(&mut self, sent_bytes: u64) {
        let total = self.total_bytes();
        if let SheetState::Sending { device_id, sent_bytes: current } = &mut self.state {
            *current = (*current).max(sent_bytes).min(total);
            if *current >= total {
                let device_id = device_id.clone();
                self.state = SheetState::Done { device_id };
            }
        }
    }

    pub fn fail(&mut self, reason: &str, retryable: bool) {
        if let SheetState::Sending { device_id, .. } = &self.state {
            self.state = SheetState::Failed {
                device_id: device_id.clone(),
                reason: reason.to_string(),
                retryable,
            };
        }
    }

    /// Retry re-arms the same device and items; non-retryable failures
    /// and other states refuse.
    pub fn retry(&mut self) -> Result<SendPlan, ShareError> {
        match &self.state {
            SheetState::Failed { device_id, retryable: true, .. } => {
                self.selected = Some(device_id.clone());
                self.state = SheetState::Ready;
                self.send_plan()
            }
            _ => Err(ShareError::NotReady),
        }
    }

    pub fn cancel(&mut self) {
        if !matches!(self.state, SheetState::Done { .. }) {
            self.state = SheetState::Cancelled;
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SendPlan {
    pub device: Device,
    pub items: Vec<ShareItem>,
    pub total_bytes: u64,
    pub transport: &'static str,
    /// LocalSend is LAN-only by design. No cloud route exists to fall
    /// back to, and the sheet must never imply one.
    pub network: &'static str,
    pub executed: bool,
}

pub fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1000.0 && unit < UNITS.len() - 1 {
        value /= 1000.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sheet() -> ShareSheet {
        ShareSheet::new(
            vec![ShareItem {
                path: "/home/bry/GIS/survey.geojson".into(),
                bytes: 4_200_000,
                kind: FileKind::Text,
            }],
            true,
        )
        .unwrap()
    }

    fn devices() -> Vec<Device> {
        vec![
            Device { id: "mocha".into(), alias: "mocha".into(), kind: DeviceKind::Laptop, reachable: true },
            Device { id: "phone".into(), alias: "iPhone".into(), kind: DeviceKind::Phone, reachable: false },
        ]
    }

    #[test]
    fn absent_localsend_and_empty_items_never_open_a_sheet() {
        assert_eq!(
            ShareSheet::new(vec![], true),
            Err(ShareError::NoItems)
        );
        let item = ShareItem { path: "/x/a.txt".into(), bytes: 1, kind: FileKind::Text };
        assert_eq!(
            ShareSheet::new(vec![item], false),
            Err(ShareError::LocalSendUnavailable)
        );
    }

    #[test]
    fn discovery_selection_and_send_plan() {
        let mut sheet = sheet();
        assert_eq!(sheet.state, SheetState::Discovering);
        assert!(!sheet.can_send());
        assert_eq!(sheet.summary(), "1 file \u{b7} 4.2 MB");

        sheet.set_devices(devices());
        assert_eq!(sheet.state, SheetState::Ready);
        assert_eq!(sheet.select("phone"), Err(ShareError::DeviceUnreachable("phone".into())));
        assert_eq!(sheet.select("ghost"), Err(ShareError::UnknownDevice("ghost".into())));
        sheet.select("mocha").unwrap();
        assert!(sheet.can_send());

        let plan = sheet.send_plan().unwrap();
        assert_eq!(plan.transport, "localsend");
        assert_eq!(plan.network, "local-only");
        assert_eq!(plan.total_bytes, 4_200_000);
        assert!(!plan.executed);
        assert!(matches!(sheet.state, SheetState::Sending { .. }));
    }

    #[test]
    fn vanished_selected_device_is_deselected() {
        let mut sheet = sheet();
        sheet.set_devices(devices());
        sheet.select("mocha").unwrap();
        sheet.set_devices(vec![]);
        assert_eq!(sheet.selected, None);
        assert_eq!(sheet.state, SheetState::Discovering);
        assert!(!sheet.can_send());
    }

    #[test]
    fn progress_is_monotonic_clamped_and_completes() {
        let mut sheet = sheet();
        sheet.set_devices(devices());
        sheet.select("mocha").unwrap();
        sheet.send_plan().unwrap();
        sheet.progress(2_000_000);
        sheet.progress(1_000_000); // backwards report is ignored
        assert_eq!(
            sheet.state,
            SheetState::Sending { device_id: "mocha".into(), sent_bytes: 2_000_000 }
        );
        sheet.progress(u64::MAX);
        assert_eq!(sheet.state, SheetState::Done { device_id: "mocha".into() });
        sheet.cancel(); // done stays done
        assert_eq!(sheet.state, SheetState::Done { device_id: "mocha".into() });
    }

    #[test]
    fn retryable_failure_rearms_same_device() {
        let mut sheet = sheet();
        sheet.set_devices(devices());
        sheet.select("mocha").unwrap();
        sheet.send_plan().unwrap();
        sheet.fail("connection dropped", true);
        let plan = sheet.retry().unwrap();
        assert_eq!(plan.device.id, "mocha");
        sheet.fail("device declined", false);
        assert_eq!(sheet.retry(), Err(ShareError::NotReady));
    }

    #[test]
    fn byte_formatting_is_decimal_and_plain() {
        assert_eq!(format_bytes(0), "0 B");
        assert_eq!(format_bytes(999), "999 B");
        assert_eq!(format_bytes(1_500), "1.5 KB");
        assert_eq!(format_bytes(1_100_000_000), "1.1 GB");
    }
}
