//! Flashing a device that is already in BOOTSEL mode, over PICOBOOT.
//!
//! The `picoboot` crate is async, and `nusb`'s default features route its
//! `MaybeFuture` awaits through `tokio::task::spawn_blocking`, which panics
//! outside a Tokio runtime context. A current-thread runtime therefore drives
//! every PICOBOOT call here. The reset path in [`crate::reset`] needs none of
//! this: it uses `nusb`'s blocking `.wait()` API directly.

use std::path::Path;
use std::time::Duration;

use anyhow::{bail, Context, Result};
use picoboot::{Access, Connection, Picoboot, Target};
use tokio::runtime::{Builder, Runtime};

use crate::plan::{refuse_another_chip, write_plan, Chip, WritePlan, PAGE_SIZE};

/// Delay the device waits before rebooting, giving the reboot command time to
/// be acknowledged before the USB link drops.
const REBOOT_DELAY: Duration = Duration::from_millis(500);

/// Builds the runtime that drives the PICOBOOT calls.
///
/// `spawn_blocking` only needs the `rt` feature's blocking pool, so the
/// current-thread builder is left without the I/O and time drivers that
/// `enable_all` would add.
fn runtime() -> Result<Runtime> {
    Builder::new_current_thread()
        .build()
        .context("failed to start the Tokio runtime driving the PICOBOOT transfers")
}

/// Reads `path`, plans the writes, and applies them to the BOOTSEL device `info`.
///
/// An image built for another chip than the device is refused before anything
/// is erased, unless `any_chip` is set.
pub fn flash_elf(path: &Path, info: nusb::DeviceInfo, run_after: bool, any_chip: bool) -> Result<()> {
    let bytes =
        std::fs::read(path).with_context(|| format!("failed to read ELF file {}", path.display()))?;
    let plan = write_plan(&bytes)
        .with_context(|| format!("failed to build a flash plan for {}", path.display()))?;

    let rt = runtime()?;
    rt.block_on(apply_plan(&plan, info, run_after, any_chip))
}

/// Opens the BOOTSEL device `info` and applies `plan` to it.
async fn apply_plan(plan: &WritePlan, info: nusb::DeviceInfo, run_after: bool, any_chip: bool) -> Result<()> {
    let mut picoboot = Picoboot::new(info)
        .await
        .context("failed to open the device in BOOTSEL mode")?;

    let conn = picoboot
        .connect()
        .await
        .context("failed to connect to the PICOBOOT device")?;

    apply_over(conn, plan, run_after, any_chip).await
}

/// The PICOBOOT calls a flash session makes on a connected BOOTSEL device.
///
/// [`apply_over`] reaches the device only through these, so the order of the
/// calls can be held by tests that have no device.
trait Session {
    /// The chip family the connected device reports.
    fn target(&mut self) -> Target;
    /// Clears PICOBOOT state an interrupted earlier session may have left.
    async fn reset_interface(&mut self) -> Result<()>;
    /// Claims the flash for this session and ejects the mass-storage drive.
    async fn claim_exclusive_access(&mut self) -> Result<()>;
    /// Leaves execute-in-place mode, which RP2040 needs before flash access.
    async fn exit_xip(&mut self) -> Result<()>;
    /// Erases `len` bytes of flash at `addr`.
    async fn erase(&mut self, addr: u32, len: u32) -> Result<()>;
    /// Writes `data` to flash at `addr`.
    async fn write(&mut self, addr: u32, data: &[u8]) -> Result<()>;
    /// Reads `len` bytes of flash at `addr`.
    async fn read(&mut self, addr: u32, len: u32) -> Result<Vec<u8>>;
    /// Reboots the device into the application after `delay`.
    async fn reboot(&mut self, delay: Duration) -> Result<()>;
}

impl Session for Connection {
    fn target(&mut self) -> Target {
        Connection::target(self).clone()
    }

    async fn reset_interface(&mut self) -> Result<()> {
        Ok(Connection::reset_interface(self).await?)
    }

    async fn claim_exclusive_access(&mut self) -> Result<()> {
        Ok(self.set_exclusive_access(Access::ExclusiveAndEject).await?)
    }

    async fn exit_xip(&mut self) -> Result<()> {
        Ok(Connection::exit_xip(self).await?)
    }

    async fn erase(&mut self, addr: u32, len: u32) -> Result<()> {
        Ok(self.flash_erase(addr, len).await?)
    }

    async fn write(&mut self, addr: u32, data: &[u8]) -> Result<()> {
        Ok(self.flash_write(addr, data).await?)
    }

    async fn read(&mut self, addr: u32, len: u32) -> Result<Vec<u8>> {
        Ok(self.flash_read(addr, len).await?)
    }

    async fn reboot(&mut self, delay: Duration) -> Result<()> {
        Ok(Connection::reboot(self, delay).await?)
    }
}

/// Runs the whole PICOBOOT session on one connection.
///
/// Erase, write, verify and reboot share a single session, whose exclusive
/// access and post-XIP state must persist across all of them.
async fn apply_over(
    conn: &mut impl Session,
    plan: &WritePlan,
    run_after: bool,
    any_chip: bool,
) -> Result<()> {
    println!("Connected to {} in BOOTSEL mode", conn.target());

    let board = match conn.target() {
        Target::Rp2040 => Chip::Rp2040,
        Target::Rp2350 => Chip::Rp2350,
        Target::Custom { vid, pid } => bail!(
            "the BOOTSEL device {vid:04x}:{pid:04x} is neither an RP2040 nor an RP2350; \
             nothing was erased or written"
        ),
    };
    refuse_another_chip(plan.built_for, board, any_chip)?;

    // A session that ended mid-command leaves the ROM's PICOBOOT state, and
    // possibly a stalled endpoint, behind; the next command would then fail.
    // A refused reset is not fatal: the commands below report what is wrong.
    if let Err(error) = conn.reset_interface().await {
        eprintln!("warning: could not reset the PICOBOOT interface: {error}");
    }

    conn.claim_exclusive_access()
        .await
        .context("failed to claim exclusive PICOBOOT access")?;

    // Required on RP2040 before flash access; harmless on RP2350.
    conn.exit_xip()
        .await
        .context("failed to exit XIP mode before flashing")?;

    for (addr, len) in &plan.erase {
        println!("Erasing {len:#x} bytes at {addr:#010x}...");
        conn.erase(*addr, *len)
            .await
            .with_context(|| format!("failed to erase {len:#x} bytes at {addr:#010x}"))?;
    }

    let mut written = 0usize;
    for (addr, data) in &plan.write {
        conn.write(*addr, data)
            .await
            .with_context(|| format!("failed to write {} bytes at {:#010x}", data.len(), addr))?;
        written += data.len();
        println!("Wrote {} bytes at {:#010x}", data.len(), addr);
    }
    println!("Wrote {written} bytes in {} chunk(s)", plan.write.len());

    verify_first_page(conn, plan).await?;

    if run_after {
        conn.reboot(REBOOT_DELAY)
            .await
            .context("failed to reboot the device into the application")?;
        println!("Rebooting into the application");
    } else {
        println!("Leaving the device in BOOTSEL mode (--no-run)");
    }

    Ok(())
}

/// Reads back the first page of the first write and compares it.
///
/// A spot check, not a full verify: it catches a device that acknowledged the
/// writes without committing them, at the cost of one extra transfer.
async fn verify_first_page(conn: &mut impl Session, plan: &WritePlan) -> Result<()> {
    let Some((addr, data)) = plan.write.first() else {
        return Ok(());
    };
    let len = data.len().min(PAGE_SIZE as usize);

    let read_back = conn
        .read(*addr, len as u32)
        .await
        .with_context(|| format!("failed to read back {len} bytes at {addr:#010x}"))?;

    if read_back != data[..len] {
        bail!(
            "verification failed: the {len} bytes read back from {addr:#010x} \
             differ from what was written"
        );
    }
    println!("Verified {len} bytes at {addr:#010x}");
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;

    /// Regression test for a panic that only ever showed up on hardware.
    ///
    /// `nusb`'s default features route its `MaybeFuture` awaits through
    /// `tokio::task::spawn_blocking`, which panics with "there is no reactor
    /// running" unless a Tokio runtime context is active. Driving a real
    /// PICOBOOT call through [`runtime`] proves the builder used by the flash
    /// path supplies that context.
    ///
    /// No device is needed: enumeration reaches `spawn_blocking` whether or
    /// not anything is plugged in, and an empty list is a success.
    #[test]
    fn picoboot_calls_resolve_under_the_flash_runtime() {
        let rt = runtime().expect("the flash runtime builds");

        let devices = rt
            .block_on(Picoboot::list_devices(None))
            .expect("enumeration succeeds even with no device attached");

        println!("enumerated {} PICOBOOT device(s)", devices.len());
    }

    use crate::plan::{BuiltFor, ANY_CHIP_FLAG};

    /// A BOOTSEL device that records the calls made on it and keeps what is
    /// written, so a read returns it.
    struct Recorded {
        target: Target,
        calls: Vec<String>,
        flash: Vec<(u32, Vec<u8>)>,
        /// The call that fails, by the first word it is recorded with.
        failing: Option<&'static str>,
        /// Whether a read returns other bytes than were written.
        forgets_writes: bool,
    }

    impl Recorded {
        fn reporting(target: Target) -> Self {
            Recorded {
                target,
                calls: Vec::new(),
                flash: Vec::new(),
                failing: None,
                forgets_writes: false,
            }
        }

        fn failing_at(mut self, call: &'static str) -> Self {
            self.failing = Some(call);
            self
        }

        /// Records `call` and fails it if it is the one set to fail.
        fn record(&mut self, call: String) -> Result<()> {
            let fails = self.failing.is_some_and(|failing| call.starts_with(failing));
            self.calls.push(call);
            if fails {
                bail!("the device refused");
            }
            Ok(())
        }
    }

    impl Session for Recorded {
        fn target(&mut self) -> Target {
            self.target.clone()
        }

        async fn reset_interface(&mut self) -> Result<()> {
            self.record("reset interface".to_owned())
        }

        async fn claim_exclusive_access(&mut self) -> Result<()> {
            self.record("claim exclusive access".to_owned())
        }

        async fn exit_xip(&mut self) -> Result<()> {
            self.record("exit xip".to_owned())
        }

        async fn erase(&mut self, addr: u32, len: u32) -> Result<()> {
            self.record(format!("erase {addr:#x}+{len:#x}"))
        }

        async fn write(&mut self, addr: u32, data: &[u8]) -> Result<()> {
            self.record(format!("write {addr:#x}+{:#x}", data.len()))?;
            self.flash.push((addr, data.to_vec()));
            Ok(())
        }

        async fn read(&mut self, addr: u32, len: u32) -> Result<Vec<u8>> {
            self.record(format!("read {addr:#x}+{len:#x}"))?;
            if self.forgets_writes {
                return Ok(vec![crate::plan::ERASED_BYTE; len as usize]);
            }
            let (_, data) = self
                .flash
                .iter()
                .find(|(written_at, _)| *written_at == addr)
                .expect("only what was written is read back");
            Ok(data[..len as usize].to_vec())
        }

        async fn reboot(&mut self, _delay: Duration) -> Result<()> {
            self.record("reboot".to_owned())
        }
    }

    fn one_page_built_for(built_for: BuiltFor) -> WritePlan {
        WritePlan {
            built_for,
            erase: vec![(0x1000_0000, 0x1000)],
            write: vec![(0x1000_0000, vec![0xa5; PAGE_SIZE as usize])],
        }
    }

    fn applied(
        device: &mut Recorded,
        plan: &WritePlan,
        run_after: bool,
        any_chip: bool,
    ) -> Result<()> {
        runtime()
            .expect("the flash runtime builds")
            .block_on(apply_over(device, plan, run_after, any_chip))
    }

    #[test]
    fn given_an_elf_for_the_other_chip_when_flashed_then_no_call_reaches_the_device() {
        let mut board = Recorded::reporting(Target::Rp2040);
        let plan = one_page_built_for(BuiltFor::Chip(Chip::Rp2350));

        let error = applied(&mut board, &plan, true, false).expect_err("the image is refused");

        assert_eq!(board.calls, [] as [&str; 0]);
        let message = error.to_string();
        assert!(message.contains("RP2350") && message.contains("RP2040"), "{message}");
        assert!(message.contains(ANY_CHIP_FLAG), "{message}");
    }

    #[test]
    fn given_an_elf_for_the_other_chip_and_any_chip_when_flashed_then_it_is_written() {
        let mut board = Recorded::reporting(Target::Rp2040);
        let plan = one_page_built_for(BuiltFor::Chip(Chip::Rp2350));

        applied(&mut board, &plan, true, true).expect("the flag lifts the refusal");

        assert!(board.calls.iter().any(|call| call.starts_with("erase")), "{:?}", board.calls);
        assert!(board.calls.iter().any(|call| call.starts_with("write")), "{:?}", board.calls);
    }

    #[test]
    fn given_a_device_that_is_neither_chip_when_flashed_then_no_call_reaches_it() {
        let mut board = Recorded::reporting(Target::Custom {
            vid: 0x1234,
            pid: 0x5678,
        });
        let plan = one_page_built_for(BuiltFor::Unknown);

        let error = applied(&mut board, &plan, true, true).expect_err("the device is refused");

        assert_eq!(board.calls, [] as [&str; 0]);
        assert!(error.to_string().contains("1234:5678"), "{error}");
    }

    #[test]
    fn given_an_elf_for_this_chip_when_flashed_then_the_session_runs_in_order() {
        let mut board = Recorded::reporting(Target::Rp2350);
        let plan = one_page_built_for(BuiltFor::Chip(Chip::Rp2350));

        applied(&mut board, &plan, true, false).expect("the image is written");

        assert_eq!(
            board.calls,
            [
                "reset interface",
                "claim exclusive access",
                "exit xip",
                "erase 0x10000000+0x1000",
                "write 0x10000000+0x100",
                "read 0x10000000+0x100",
                "reboot",
            ]
        );
    }

    #[test]
    fn given_no_run_when_flashed_then_the_device_is_not_rebooted() {
        let mut board = Recorded::reporting(Target::Rp2040);
        let plan = one_page_built_for(BuiltFor::Chip(Chip::Rp2040));

        applied(&mut board, &plan, false, false).expect("the image is written");

        assert_eq!(board.calls.last().map(String::as_str), Some("read 0x10000000+0x100"));
    }

    #[test]
    fn given_a_device_that_reads_back_other_bytes_when_flashed_then_it_fails_and_is_not_rebooted() {
        let mut board = Recorded::reporting(Target::Rp2040);
        board.forgets_writes = true;
        let plan = one_page_built_for(BuiltFor::Chip(Chip::Rp2040));

        let error = applied(&mut board, &plan, true, false).expect_err("the write did not hold");

        assert!(error.to_string().contains("verification failed"), "{error}");
        assert_eq!(board.calls.last().map(String::as_str), Some("read 0x10000000+0x100"));
    }

    #[test]
    fn given_a_device_that_refuses_the_interface_reset_when_flashed_then_the_session_goes_on() {
        let mut board = Recorded::reporting(Target::Rp2040).failing_at("reset");
        let plan = one_page_built_for(BuiltFor::Chip(Chip::Rp2040));

        applied(&mut board, &plan, true, false).expect("a refused reset is not fatal");

        assert_eq!(board.calls.last().map(String::as_str), Some("reboot"));
    }

    #[test]
    fn given_a_call_the_device_refuses_when_flashed_then_the_session_ends_there() {
        for (failing, context) in [
            ("claim", "exclusive PICOBOOT access"),
            ("exit", "exit XIP"),
            ("erase", "failed to erase 0x1000 bytes at 0x10000000"),
            ("write", "failed to write 256 bytes at 0x10000000"),
            ("read", "failed to read back 256 bytes at 0x10000000"),
            ("reboot", "failed to reboot"),
        ] {
            let mut board = Recorded::reporting(Target::Rp2040).failing_at(failing);
            let plan = one_page_built_for(BuiltFor::Chip(Chip::Rp2040));

            let error = applied(&mut board, &plan, true, false).expect_err(failing);

            assert!(error.to_string().contains(context), "{failing}: {error}");
            let last = board.calls.last().expect("the failing call is recorded");
            assert!(last.starts_with(failing), "{failing}: {:?}", board.calls);
        }
    }

    #[test]
    fn given_a_plan_with_nothing_to_write_when_flashed_then_nothing_is_read_back() {
        let mut board = Recorded::reporting(Target::Rp2040);
        let plan = WritePlan {
            built_for: BuiltFor::Chip(Chip::Rp2040),
            erase: Vec::new(),
            write: Vec::new(),
        };

        applied(&mut board, &plan, false, false).expect("there is nothing to do");

        assert_eq!(board.calls, ["reset interface", "claim exclusive access", "exit xip"]);
    }
}
