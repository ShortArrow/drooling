//! Enumerating the boards drool can act on.

use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use nusb::MaybeFuture;
use picoboot::Target;

use crate::reset;
use crate::select::{find_at, only_arrival, Candidate, Location, Mode};

/// An attached board together with the information needed to open it.
pub struct Board {
    pub candidate: Candidate,
    pub info: nusb::DeviceInfo,
    /// The reset interface number, on a board running application firmware.
    pub reset_interface: Option<u8>,
}

/// Lists every running board with the reset interface and every board in
/// BOOTSEL mode.
pub fn attached() -> Result<Vec<Board>> {
    let devices = nusb::list_devices()
        .wait()
        .context("failed to enumerate USB devices")?;

    Ok(devices
        .filter_map(|info| {
            let reset_interface = reset::reset_interface(&info);
            let mode = match reset_interface {
                Some(_) => Mode::Running,
                None if is_boot_rom(&info) => Mode::Bootsel,
                None => return None,
            };
            Some(Board {
                candidate: Candidate {
                    mode,
                    vid: info.vendor_id(),
                    pid: info.product_id(),
                    serial: info.serial_number().map(str::to_owned),
                    location: location(&info),
                },
                info,
                reset_interface,
            })
        })
        .collect())
}

/// Lists the boards in BOOTSEL mode.
pub fn attached_in_bootsel() -> Result<Vec<Board>> {
    let mut boards = attached()?;
    boards.retain(|board| board.candidate.mode == Mode::Bootsel);
    Ok(boards)
}

fn is_boot_rom(info: &nusb::DeviceInfo) -> bool {
    [Target::Rp2040, Target::Rp2350]
        .iter()
        .any(|target| info.vendor_id() == target.vid() && info.product_id() == target.pid())
}

/// Where the board is plugged in, or `None` when the operating system did not
/// say: nusb reports an empty bus and port chain in that case, and two unknown
/// locations must not compare equal.
fn location(info: &nusb::DeviceInfo) -> Option<Location> {
    if info.bus_id().is_empty() || info.port_chain().is_empty() {
        return None;
    }
    Some(Location {
        bus: info.bus_id().to_owned(),
        ports: info.port_chain().to_vec(),
    })
}

/// Waits for the board rebooted from `origin` to enumerate in BOOTSEL mode,
/// polling every `interval`.
pub fn wait_for_bootsel_at(
    origin: &Location,
    timeout: Duration,
    interval: Duration,
) -> Result<Board> {
    let deadline = Instant::now() + timeout;
    loop {
        let mut boards = attached_in_bootsel()?;
        let candidates: Vec<Candidate> =
            boards.iter().map(|board| board.candidate.clone()).collect();
        if let Some(index) = find_at(origin, &candidates) {
            return Ok(boards.swap_remove(index));
        }
        if Instant::now() >= deadline {
            bail!(
                "no BOOTSEL device appeared on port {} within {:.0?} of the BOOTSEL reboot request",
                origin.ports_dotted(),
                timeout
            );
        }
        std::thread::sleep(interval);
    }
}

/// Waits for a board to enumerate in BOOTSEL mode when no other candidate was
/// attached before the reboot, polling every `interval`.
///
/// Several BOOTSEL boards are refused: nothing says which one was rebooted.
pub fn wait_for_only_bootsel(timeout: Duration, interval: Duration) -> Result<Board> {
    let deadline = Instant::now() + timeout;
    loop {
        let mut boards = attached_in_bootsel()?;
        let candidates: Vec<Candidate> =
            boards.iter().map(|board| board.candidate.clone()).collect();
        if let Some(index) = only_arrival(&candidates)? {
            return Ok(boards.swap_remove(index));
        }
        if Instant::now() >= deadline {
            bail!(
                "no BOOTSEL device appeared within {:.0?} of the BOOTSEL reboot request",
                timeout
            );
        }
        std::thread::sleep(interval);
    }
}
