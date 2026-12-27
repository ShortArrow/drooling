//! `drool` — button-free flasher for firmware built on the `drooling` reset
//! interface.
//!
//! A running device is rebooted into BOOTSEL over its vendor reset interface,
//! then flashed over PICOBOOT, so the BOOTSEL button is only ever needed for
//! the very first flash.

mod device;
mod flash;
mod plan;
mod prompt;
mod reset;
mod select;

use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{bail, Context, Result};
use clap::{Args, Parser, Subcommand};

use device::Board;
use reset::RebootTarget;
use select::{
    follow, matching, naming, naming_help, select, Candidate, Follow, Mode, PortChain,
    SelectError, Selector,
};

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
    /// Never ask which board to act on: refuse when several fit, as is done
    /// anyway when drool is not run from a terminal.
    #[arg(long)]
    no_prompt: bool,
}

/// The board the user asked for, and whether they may be asked to narrow it
/// down.
struct Wanted {
    selector: Selector,
    may_ask: bool,
}

impl From<Target> for Wanted {
    fn from(target: Target) -> Self {
        Wanted {
            selector: Selector {
                serial: target.serial,
                bus: target.bus,
                ports: target.port.map(|PortChain(ports)| ports),
            },
            may_ask: prompt::may_ask(
                target.no_prompt,
                std::io::stdin().is_terminal(),
                std::io::stderr().is_terminal(),
            ),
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
        #[command(flatten)]
        target: Target,
    },
    /// Reboot into BOOTSEL if needed, flash the ELF, then run it.
    ///
    /// This is the verb intended for a cargo runner, which appends the ELF path.
    Run {
        /// The ELF to flash.
        elf: PathBuf,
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
            target,
        } => cmd_flash(&elf, !no_run, &target.into()),
        Command::Run { elf, target } => cmd_run(&elf, &target.into()),
    }
}

/// Picks the one board `selector` designates; `none_attached` is the error
/// when `boards` is empty.
///
/// When several boards fit, the user is asked which one if they may be;
/// otherwise several boards are refused.
fn choose(mut boards: Vec<Board>, wanted: &Wanted, none_attached: &str) -> Result<Board> {
    let candidates: Vec<Candidate> = boards.iter().map(|board| board.candidate.clone()).collect();
    match select(&candidates, &wanted.selector) {
        Ok(index) => Ok(boards.swap_remove(index)),
        Err(SelectError::NoCandidates) => bail!("{none_attached}"),
        Err(SelectError::Unspecified(_) | SelectError::MultipleMatches(_)) if wanted.may_ask => {
            let index = ask_which(&candidates, &wanted.selector)?;
            Ok(boards.swap_remove(index))
        }
        Err(refusal) => bail!(
            "{refusal}\n{}",
            naming_help(refusal.listed(), &candidates)
        ),
    }
}

/// Asks which of the boards `selector` leaves in the running to act on, and
/// returns its index into `candidates`.
fn ask_which(candidates: &[Candidate], selector: &Selector) -> Result<usize> {
    let in_the_running = matching(candidates, selector);
    let listed: Vec<Candidate> = in_the_running
        .iter()
        .map(|&index| candidates[index].clone())
        .collect();

    if selector.is_empty() {
        eprintln!("Several boards are attached:");
    } else {
        eprintln!("The given selection matches several boards:");
    }
    let answer = prompt::ask(&listed, &mut std::io::stdin().lock(), &mut std::io::stderr())
        .context("failed to ask which board to act on")?;
    let Some(chosen) = answer else {
        bail!("no board was chosen; name one with --serial, --port or --bus");
    };

    eprintln!("Acting on {}", listed[chosen]);
    if let Some(flags) = naming(&listed[chosen], candidates) {
        eprintln!("To skip this question next time, pass: {flags}");
    }
    Ok(in_the_running[chosen])
}

fn cmd_reboot(app: bool, wanted: &Wanted) -> Result<()> {
    let direction = if app {
        RebootTarget::Application
    } else {
        RebootTarget::Bootsel
    };

    let mut running = device::attached()?;
    running.retain(|board| board.candidate.mode == Mode::Running);
    let board = choose(running, wanted, NO_RESET_INTERFACE)?;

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

fn cmd_flash(elf: &Path, run_after: bool, wanted: &Wanted) -> Result<()> {
    let board = choose(
        device::attached_in_bootsel()?,
        wanted,
        "no RP2040/RP2350 device found in BOOTSEL mode",
    )?;
    flash::flash_elf(elf, board.info, run_after)
}

fn cmd_run(elf: &Path, wanted: &Wanted) -> Result<()> {
    let boards = device::attached()?;
    let attached = boards.len();
    let board = choose(
        boards,
        wanted,
        "found neither a running device with the drooling reset interface \
         (vendor class 0xFF, subclass 0x00, protocol 0x01) nor a device in BOOTSEL mode",
    )?;

    let bootsel = into_bootsel(board, attached)?;
    flash::flash_elf(elf, bootsel.info, true)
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
