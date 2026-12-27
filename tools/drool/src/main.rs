//! `drool` — button-free flasher for firmware built on the `drooling` reset
//! interface.
//!
//! A running device is rebooted into BOOTSEL over its vendor reset interface,
//! then flashed over PICOBOOT, so the BOOTSEL button is only ever needed for
//! the very first flash.

mod device;
mod flash;
mod plan;
mod reset;
mod select;

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{bail, Context, Result};
use clap::{Args, Parser, Subcommand};

use device::Board;
use reset::RebootTarget;
use select::{follow, select, Candidate, Follow, Mode, PortChain, SelectError, Selector};

/// How long `run` waits for the ROM to re-enumerate as PICOBOOT.
const BOOTSEL_TIMEOUT: Duration = Duration::from_secs(10);
const BOOTSEL_POLL_INTERVAL: Duration = Duration::from_millis(500);

#[derive(Parser)]
#[command(
    name = "drool",
    about = "Button-free flasher for RP2040/RP2350: reboots running firmware via the Pico reset interface and flashes ELFs over PICOBOOT"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

/// Which board to act on, when more than one is attached.
#[derive(Args)]
struct Target {
    /// Act on the board with this USB serial number.
    #[arg(long, value_name = "SERIAL")]
    serial: Option<String>,
    /// Act on the board at this USB port chain, e.g. 10.4.
    #[arg(long, value_name = "PORTS")]
    port: Option<PortChain>,
    /// Act on the board on this USB bus, spelled as drool lists it.
    #[arg(long, value_name = "BUS")]
    bus: Option<String>,
}

impl From<Target> for Selector {
    fn from(target: Target) -> Self {
        Selector {
            serial: target.serial,
            bus: target.bus,
            ports: target.port.map(|PortChain(ports)| ports),
        }
    }
}

#[derive(Subcommand)]
enum Command {
    /// Reboot a running device into BOOTSEL (or back into the application).
    Reboot {
        /// Reboot into the application instead of BOOTSEL.
        #[arg(long)]
        app: bool,
        #[command(flatten)]
        target: Target,
    },
    /// Flash an ELF to a device that is already in BOOTSEL mode.
    Flash {
        /// The ELF to flash.
        elf: PathBuf,
        /// Leave the device in BOOTSEL mode instead of running the firmware.
        #[arg(long)]
        no_run: bool,
        /// Write the ELF even if it looks built for another chip than the board.
        #[arg(long)]
        any_chip: bool,
        #[command(flatten)]
        target: Target,
    },
    /// Reboot into BOOTSEL if needed, flash the ELF, then run it.
    ///
    /// This is the verb intended for a cargo runner, which appends the ELF path.
    Run {
        /// The ELF to flash.
        elf: PathBuf,
        /// Write the ELF even if it looks built for another chip than the board.
        #[arg(long)]
        any_chip: bool,
        #[command(flatten)]
        target: Target,
    },
}

const NO_RESET_INTERFACE: &str = "no running device exposes the drooling reset interface \
     (vendor class 0xFF, subclass 0x00, protocol 0x01)";

fn main() -> Result<()> {
    match Cli::parse().command {
        Command::Reboot { app, target } => cmd_reboot(app, &target.into()),
        Command::Flash {
            elf,
            no_run,
            any_chip,
            target,
        } => cmd_flash(&elf, !no_run, any_chip, &target.into()),
        Command::Run {
            elf,
            any_chip,
            target,
        } => cmd_run(&elf, any_chip, &target.into()),
    }
}

/// Picks the one board `selector` designates; `none_attached` is the error
/// when `boards` is empty.
fn choose(mut boards: Vec<Board>, selector: &Selector, none_attached: &str) -> Result<Board> {
    let candidates: Vec<Candidate> = boards.iter().map(|board| board.candidate.clone()).collect();
    match select(&candidates, selector) {
        Ok(index) => Ok(boards.swap_remove(index)),
        Err(SelectError::NoCandidates) => bail!("{none_attached}"),
        Err(refusal) => Err(refusal.into()),
    }
}

fn cmd_reboot(app: bool, selector: &Selector) -> Result<()> {
    let direction = if app {
        RebootTarget::Application
    } else {
        RebootTarget::Bootsel
    };

    let mut running = device::attached()?;
    running.retain(|board| board.candidate.mode == Mode::Running);
    let board = choose(running, selector, NO_RESET_INTERFACE)?;

    reboot_running(&board, direction)
}

/// Sends the reboot request to a board running application firmware.
fn reboot_running(board: &Board, direction: RebootTarget) -> Result<()> {
    let interface = board
        .reset_interface
        .context("the selected board is in BOOTSEL mode and has no reset interface")?;
    println!("Found reset interface on {}", board.candidate);
    reset::reboot(&board.info, interface, direction)?;
    println!("Rebooting into {}", direction.describe());
    Ok(())
}

fn cmd_flash(elf: &Path, run_after: bool, any_chip: bool, selector: &Selector) -> Result<()> {
    let board = choose(
        device::attached_in_bootsel()?,
        selector,
        "no RP2040/RP2350 device found in BOOTSEL mode",
    )?;
    flash::flash_elf(elf, board.info, run_after, any_chip)
}

fn cmd_run(elf: &Path, any_chip: bool, selector: &Selector) -> Result<()> {
    let boards = device::attached()?;
    let attached = boards.len();
    let board = choose(
        boards,
        selector,
        "found neither a running device with the drooling reset interface \
         (vendor class 0xFF, subclass 0x00, protocol 0x01) nor a device in BOOTSEL mode",
    )?;

    let bootsel = into_bootsel(board, attached)?;
    flash::flash_elf(elf, bootsel.info, true, any_chip)
}

/// Brings `board` into BOOTSEL mode, rebooting it if it runs an application,
/// and returns it as it enumerates there. `attached` is how many candidates
/// were attached in all when `board` was chosen.
fn into_bootsel(board: Board, attached: usize) -> Result<Board> {
    match board.candidate.mode {
        Mode::Bootsel => {
            println!("Device is already in BOOTSEL mode");
            Ok(board)
        }
        Mode::Running => {
            let how = follow(&board.candidate, attached)?;
            reboot_running(&board, RebootTarget::Bootsel)?;
            println!("Waiting for the ROM to enumerate...");
            match how {
                Follow::At(origin) => {
                    device::wait_for_bootsel_at(&origin, BOOTSEL_TIMEOUT, BOOTSEL_POLL_INTERVAL)
                }
                Follow::OnlyArrival => {
                    device::wait_for_only_bootsel(BOOTSEL_TIMEOUT, BOOTSEL_POLL_INTERVAL)
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn any_chip_of(args: &[&str]) -> bool {
        match Cli::try_parse_from(args).expect("the command line parses").command {
            Command::Flash { any_chip, .. } | Command::Run { any_chip, .. } => any_chip,
            Command::Reboot { .. } => panic!("reboot writes nothing"),
        }
    }

    #[test]
    fn given_no_flag_when_flashing_or_running_then_another_chips_elf_is_refused() {
        assert!(!any_chip_of(&["drool", "flash", "firmware.elf"]));
        assert!(!any_chip_of(&["drool", "run", "firmware.elf"]));
    }

    #[test]
    fn given_the_flag_the_refusal_names_when_flashing_or_running_then_the_elf_is_written_anyway() {
        assert!(any_chip_of(&["drool", "flash", plan::ANY_CHIP_FLAG, "firmware.elf"]));
        assert!(any_chip_of(&["drool", "run", "firmware.elf", plan::ANY_CHIP_FLAG]));
    }

    #[test]
    fn given_the_flag_when_rebooting_then_it_is_not_an_option() {
        assert!(Cli::try_parse_from(["drool", "reboot", plan::ANY_CHIP_FLAG]).is_err());
    }
}