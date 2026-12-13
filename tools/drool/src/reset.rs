//! Talking to a *running* device through the drooling reset interface.

use std::time::Duration;

use anyhow::{Context, Result};
use nusb::transfer::{ControlOut, ControlType, Recipient};
use nusb::MaybeFuture;

/// The vendor interface drooling exposes: vendor class, reset subclass and
/// protocol, matching the Pico SDK's picotool reset interface.
const RESET_CLASS: u8 = 0xFF;
const RESET_SUBCLASS: u8 = 0x00;
const RESET_PROTOCOL: u8 = 0x01;

/// Vendor request that reboots the device into BOOTSEL.
const REQUEST_BOOTSEL: u8 = 0x01;
/// Vendor request that reboots the device back into the application.
const REQUEST_APP: u8 = 0x02;

const CONTROL_TIMEOUT: Duration = Duration::from_secs(1);

/// The number of the reset interface on `info`, if it exposes one.
///
/// Any VID/PID is accepted: the interface descriptor triple is the contract,
/// not the vendor identity.
pub fn reset_interface(info: &nusb::DeviceInfo) -> Option<u8> {
    info.interfaces()
        .find(|itf| {
            itf.class() == RESET_CLASS
                && itf.subclass() == RESET_SUBCLASS
                && itf.protocol() == RESET_PROTOCOL
        })
        .map(|itf| itf.interface_number())
}

/// Which way to reboot a running device.
#[derive(Clone, Copy)]
pub enum RebootTarget {
    Bootsel,
    Application,
}

impl RebootTarget {
    fn request(self) -> u8 {
        match self {
            RebootTarget::Bootsel => REQUEST_BOOTSEL,
            RebootTarget::Application => REQUEST_APP,
        }
    }

    pub fn describe(self) -> &'static str {
        match self {
            RebootTarget::Bootsel => "BOOTSEL",
            RebootTarget::Application => "the application",
        }
    }
}

/// Sends the reset interface's reboot request.
///
/// The interface must be claimed first: on Windows nusb routes an
/// interface-recipient control transfer through the claimed interface, and
/// requires the low byte of `index` to name that same interface.
pub fn reboot(info: &nusb::DeviceInfo, interface: u8, direction: RebootTarget) -> Result<()> {
    let name = format!(
        "{:04x}:{:04x} interface {interface}",
        info.vendor_id(),
        info.product_id()
    );

    let device = info
        .open()
        .wait()
        .with_context(|| format!("failed to open USB device {name}"))?;

    let claimed = device
        .claim_interface(interface)
        .wait()
        .with_context(|| format!("failed to claim reset interface on {name}"))?;

    claimed
        .control_out(
            ControlOut {
                control_type: ControlType::Class,
                recipient: Recipient::Interface,
                request: direction.request(),
                value: 0,
                index: u16::from(interface),
                data: &[],
            },
            CONTROL_TIMEOUT,
        )
        .wait()
        .with_context(|| {
            format!(
                "reset request {:#04x} (reboot to {}) was rejected by {name}",
                direction.request(),
                direction.describe(),
            )
        })?;

    Ok(())
}
