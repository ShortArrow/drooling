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
    follow, matching, naming, naming_help, select, unfollowable, Candidate, Follow, Mode,
    PortChain, SelectError, Selector, UnknownOrigin,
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

impl Target {
    /// The boards the selector flags leave in the running.
    fn selector(self) -> Selector {
        Selector {
            serial: self.serial,
            bus: self.bus,
            ports: self.port.map(|PortChain(ports)| ports),
        }
    }
}

impl From<Target> for Wanted {
    fn from(target: Target) -> Self {
        Wanted {
            may_ask: prompt::may_ask(
                target.no_prompt,
                std::io::stdin().is_terminal(),
                std::io::stderr().is_terminal(),
            ),
            selector: target.selector(),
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
///
/// When several boards fit, the user is asked which one if they may be;
/// otherwise several boards are refused. A board `refused` gives a reason
/// for is shown in the question but cannot be answered with.
fn choose(
    mut boards: Vec<Board>,
    wanted: &Wanted,
    refused: impl Fn(&Candidate) -> Option<String>,
    none_attached: &str,
) -> Result<Board> {
    let candidates: Vec<Candidate> = boards.iter().map(|board| board.candidate.clone()).collect();
    match select(&candidates, &wanted.selector) {
        Ok(index) => Ok(boards.swap_remove(index)),
        Err(SelectError::NoCandidates) => bail!("{none_attached}"),
        Err(SelectError::Unspecified(_) | SelectError::MultipleMatches(_)) if wanted.may_ask => {
            let index = ask_which(&candidates, &wanted.selector, refused)?;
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
fn ask_which(
    candidates: &[Candidate],
    selector: &Selector,
    refused: impl Fn(&Candidate) -> Option<String>,
) -> Result<usize> {
    let in_the_running = matching(candidates, selector);

    if selector.is_empty() {
        eprintln!("Several boards are attached:");
    } else {
        eprintln!("The given selection matches several boards:");
    }
    let answer = prompt::ask_among(
        candidates,
        &in_the_running,
        &refused,
        &mut std::io::stdin().lock(),
        &mut std::io::stderr(),
    )
    .context("failed to ask which board to act on")?;
    let Some(chosen) = answer else {
        if in_the_running.iter().all(|&index| refused(&candidates[index]).is_some()) {
            bail!("none of these boards can be chosen");
        }
        bail!("no board was chosen; name one with --serial, --port or --bus");
    };

    eprintln!("Acting on {}", candidates[chosen]);
    if let Some(flags) = naming(&candidates[chosen], candidates) {
        eprintln!("To skip this question next time, pass: {flags}");
    }
    Ok(chosen)
}

fn cmd_reboot(app: bool, wanted: &Wanted) -> Result<()> {
    let direction = if app {
        RebootTarget::Application
    } else {
        RebootTarget::Bootsel
    };

    let mut running = device::attached()?;
    running.retain(|board| board.candidate.mode == Mode::Running);
    let board = choose(running, wanted, |_| None, NO_RESET_INTERFACE)?;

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

fn cmd_flash(elf: &Path, run_after: bool, any_chip: bool, wanted: &Wanted) -> Result<()> {
    let board = choose(
        device::attached_in_bootsel()?,
        wanted,
        |_| None,
        "no RP2040/RP2350 device found in BOOTSEL mode",
    )?;
    let plan = flash::plan_elf(elf, any_chip)?;
    flash::flash_plan(&plan, board.info, run_after, any_chip)
}

fn cmd_run(elf: &Path, any_chip: bool, wanted: &Wanted) -> Result<()> {
    run_elf(
        elf,
        any_chip,
        || {
            let boards = device::attached()?;
            let attached = boards.len();
            let board = choose(
                boards,
                wanted,
                |candidate| {
                    unfollowable(candidate, attached).map(|_| UnknownOrigin::IN_BRIEF.to_owned())
                },
                "found neither a running device with the drooling reset interface \
                 (vendor class 0xFF, subclass 0x00, protocol 0x01) nor a device in BOOTSEL mode",
            )?;
            into_bootsel(board, attached)
        },
        |plan, bootsel| flash::flash_plan(plan, bootsel.info, true, any_chip),
    )
}

/// The steps of `run`, in order: read and plan `elf`, bring a board into
/// BOOTSEL mode with `into_bootsel`, and `write` the plan to it.
///
/// The ELF comes first, so that a file that cannot be flashed leaves every
/// board as it was: none is listed, asked about or rebooted.
fn run_elf<B>(
    elf: &Path,
    any_chip: bool,
    into_bootsel: impl FnOnce() -> Result<B>,
    write: impl FnOnce(&plan::WritePlan, B) -> Result<()>,
) -> Result<()> {
    let plan = flash::plan_elf(elf, any_chip)?;
    let bootsel = into_bootsel()?;
    write(&plan, bootsel)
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
    use std::cell::RefCell;
    use select::Location;

    fn board(serial: Option<&str>, bus: &str, ports: &[u8]) -> Candidate {
        Candidate {
            mode: Mode::Running,
            vid: 0x2e8a,
            pid: 0x000a,
            serial: serial.map(str::to_owned),
            location: Some(Location {
                bus: bus.to_owned(),
                ports: ports.to_vec(),
            }),
        }
    }

    /// Splits a command line the way a shell does for the flags `naming`
    /// shows: on spaces, with double quotes around a value removed.
    fn as_a_shell_splits(flags: &str) -> Vec<String> {
        let mut words = vec![String::new()];
        let mut quoted = false;
        for c in flags.chars() {
            match c {
                '"' => quoted = !quoted,
                ' ' if !quoted => words.push(String::new()),
                c => words.last_mut().expect("never empty").push(c),
            }
        }
        words
    }

    #[test]
    fn the_flags_shown_for_a_board_select_that_board_when_typed_back() {
        let boards = [
            board(Some("E66"), "1", &[2]),
            board(Some("SAME"), "1", &[10, 4]),
            board(Some("SAME"), "2", &[7]),
            board(None, "USBROOT(0)", &[3]),
            board(None, "USBROOT(1)", &[3]),
        ];
        let shown: Vec<String> = boards
            .iter()
            .map(|board| naming(board, &boards).expect("each of these can be named"))
            .collect();
        assert_eq!(
            shown,
            [
                "--serial E66",
                "--port 10.4",
                "--port 7",
                "--port 3 --bus \"USBROOT(0)\"",
                "--port 3 --bus \"USBROOT(1)\"",
            ]
        );

        for (index, flags) in shown.iter().enumerate() {
            let mut typed = vec!["drool".to_owned(), "reboot".to_owned()];
            typed.extend(as_a_shell_splits(flags));
            let Command::Reboot { target, .. } = Cli::try_parse_from(typed)
                .unwrap_or_else(|error| panic!("{flags}: {error}"))
                .command
            else {
                panic!("{flags}: not parsed as reboot");
            };
            assert_eq!(select(&boards, &target.selector()), Ok(index), "{flags}");
        }
    }

    /// An ELF file on disk for the length of a test.
    struct ElfOnDisk(PathBuf);

    impl ElfOnDisk {
        fn holding(name: &str, bytes: &[u8]) -> Self {
            let path = std::env::temp_dir().join(format!("drool-{}-{name}.elf", std::process::id()));
            std::fs::write(&path, bytes).expect("the temporary ELF is written");
            ElfOnDisk(path)
        }
    }

    impl Drop for ElfOnDisk {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    /// Runs `run_elf` on `elf` with stand-ins for the board, and returns its
    /// outcome with the steps that reached the board, in order.
    fn steps_of_running(
        elf: &Path,
        any_chip: bool,
        into_bootsel: Result<()>,
    ) -> (Result<()>, Vec<&'static str>) {
        let steps = RefCell::new(Vec::new());
        let outcome = run_elf(
            elf,
            any_chip,
            || {
                steps.borrow_mut().push("into bootsel");
                into_bootsel
            },
            |_plan, ()| {
                steps.borrow_mut().push("write");
                Ok(())
            },
        );
        (outcome, steps.into_inner())
    }

    const NO_STEPS: [&str; 0] = [];

    #[test]
    fn given_a_path_with_no_file_when_run_then_no_board_is_reached() {
        let missing = std::env::temp_dir().join("drool-no-such-file.elf");

        let (outcome, steps) = steps_of_running(&missing, false, Ok(()));

        let error = outcome.expect_err("there is no file to read");
        assert!(error.to_string().contains("drool-no-such-file.elf"), "{error}");
        assert_eq!(steps, NO_STEPS);
    }

    #[test]
    fn given_a_file_that_is_not_an_elf_when_run_then_no_board_is_reached() {
        let elf = ElfOnDisk::holding("not-an-elf", b"not an ELF");

        let (outcome, steps) = steps_of_running(&elf.0, false, Ok(()));

        outcome.expect_err("the file cannot be planned");
        assert_eq!(steps, NO_STEPS);
    }

    fn riscv_elf_no_chip_would_start() -> Vec<u8> {
        plan::tests::for_machine(
            plan::tests::elf_with_segments(&[(plan::FLASH_START, &[0x13; 64])]),
            plan::tests::EM_RISCV,
        )
    }

    #[test]
    fn given_an_elf_neither_chip_would_start_when_run_then_no_board_is_reached() {
        let elf = ElfOnDisk::holding("riscv-refused", &riscv_elf_no_chip_would_start());

        let (outcome, steps) = steps_of_running(&elf.0, false, Ok(()));

        let error = outcome.expect_err("neither chip would start the image");
        assert!(error.to_string().contains(plan::ANY_CHIP_FLAG), "{error}");
        assert_eq!(steps, NO_STEPS);
    }

    #[test]
    fn given_an_elf_neither_chip_would_start_and_any_chip_when_run_then_it_is_written() {
        let elf = ElfOnDisk::holding("riscv-any-chip", &riscv_elf_no_chip_would_start());

        let (outcome, steps) = steps_of_running(&elf.0, true, Ok(()));

        outcome.expect("the flag lifts the refusal");
        assert_eq!(steps, ["into bootsel", "write"]);
    }

    #[test]
    fn given_an_elf_that_can_be_flashed_when_run_then_the_board_is_rebooted_and_then_written() {
        let elf = ElfOnDisk::holding(
            "flashable",
            &plan::tests::elf_with_segments(&[(plan::FLASH_START, &[0xa5; 64])]),
        );

        let (outcome, steps) = steps_of_running(&elf.0, false, Ok(()));

        outcome.expect("every step succeeds");
        assert_eq!(steps, ["into bootsel", "write"]);
    }

    #[test]
    fn given_a_board_that_cannot_be_brought_into_bootsel_when_run_then_nothing_is_written() {
        let elf = ElfOnDisk::holding(
            "no-bootsel",
            &plan::tests::elf_with_segments(&[(plan::FLASH_START, &[0xa5; 64])]),
        );

        let (outcome, steps) =
            steps_of_running(&elf.0, false, Err(anyhow::anyhow!("no BOOTSEL device appeared")));

        let error = outcome.expect_err("the reboot failed");
        assert!(error.to_string().contains("no BOOTSEL device appeared"), "{error}");
        assert_eq!(steps, ["into bootsel"]);
    }

    fn any_chip_of(args: &[&str]) -> bool {
        match Cli::try_parse_from(args).expect("the command line parses").command {
            Command::Flash { any_chip, .. } | Command::Run { any_chip, .. } => any_chip,
            Command::Reboot { .. } => panic!("reboot writes nothing"),
        }
    }

    #[test]
    fn given_no_flag_when_flashing_or_running_then_any_chip_is_not_asked_for() {
        assert!(!any_chip_of(&["drool", "flash", "firmware.elf"]));
        assert!(!any_chip_of(&["drool", "run", "firmware.elf"]));
    }

    #[test]
    fn given_the_flag_the_refusal_names_when_flashing_or_running_then_any_chip_is_asked_for() {
        assert!(any_chip_of(&["drool", "flash", plan::ANY_CHIP_FLAG, "firmware.elf"]));
        assert!(any_chip_of(&["drool", "run", "firmware.elf", plan::ANY_CHIP_FLAG]));
    }

    #[test]
    fn given_the_flag_when_rebooting_then_it_is_not_an_option() {
        assert!(Cli::try_parse_from(["drool", "reboot", plan::ANY_CHIP_FLAG]).is_err());
    }
}
