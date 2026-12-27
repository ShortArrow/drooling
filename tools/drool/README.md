# drool

Button-free flasher for RP2040 and RP2350: reboots running firmware into
BOOTSEL over the Pico reset interface, writes the ELF over PICOBOOT, and
restarts the application. One command, no picotool, no batch files —
including RP2040 on Windows, where picotool insists on two steps.

```sh
cargo install drool
```

The usual setup is as a cargo runner, so `cargo run` flashes the board:

```toml
# .cargo/config.toml of your firmware project
runner = "drool run"
```

| Command | Effect |
|---------|--------|
| `drool run <ELF> [--any-chip]` | Reboot the running device into BOOTSEL if needed, flash, restart |
| `drool flash <ELF> [--no-run] [--any-chip]` | Flash a device already in BOOTSEL |
| `drool reboot [--app]` | Reset only: into BOOTSEL, or with `--app` back into the application |

`drool` refuses an ELF built for the other chip before erasing anything.
An image whose first 4096 bytes hold an image definition block for an
executable is for the chip that block names, and an Arm image with no
block there is taken to be for RP2040; `drool` compares that with the
chip the BOOTSEL device reports. An image whose block says anything else,
a data image for instance, is written without the comparison.

`drool` can get this wrong and refuse an image that is right for the
board:

- the block is not within 4096 bytes of the lowest flash address the ELF
  loads, because a small segment sits well below the image proper;
- the words of the block are not all covered by the ELF's segments;
- the image is built to run on both chips, and so carries an RP2350 block
  while the board is an RP2040.

`drool flash --any-chip` and `drool run --any-chip` write the ELF without
the comparison; the refusal names the option. The option also lifts the refusal of a RISC-V image with no block, which neither chip would start. It does not lift the refusal of an ELF for a machine that is neither Arm nor RISC-V.

## More than one board

With several candidate boards attached, `drool` does not pick one. From
a terminal it lists them with numbers and asks which one to act on; from
a pipe or CI, or with `--no-prompt`, it lists them and stops, showing
the options that name each board. Name the board with `--serial <SERIAL>`,
`--port <PORTS>` (the hub port chain, e.g. `10.4`) or `--bus <BUS>`, on
any of the three commands:

```toml
runner = "drool run --port 10.4"
```

A board's serial number in BOOTSEL differs from the one its firmware
reports, so `run` follows the board it rebooted by bus and port and
flashes only the BOOTSEL device that appears there. When the operating
system does not report the bus or the port, a lone board is flashed as
the single BOOTSEL device that appears next, and nothing is written when
several appear; `docs/FLASHING.md` in the repository says what that
leaves open.

## What the firmware needs

The reboot step finds the device by the Pico SDK reset interface (class
`FF/00/01`, any VID/PID). Pico SDK firmware built with USB stdio has it;
Rust firmware gets it from the
[drooling](https://crates.io/crates/drooling) crate. A device already in
BOOTSEL mode needs nothing — `drool flash` talks straight to the boot ROM.

On Windows the reset interface must be bound to WinUSB; firmware with
Microsoft OS 2.0 descriptors (the SDK's and drooling's both carry them)
gets that binding automatically. On Linux, udev rules are needed for the
reset interface and the BOOTSEL device, or run as root.

The wire protocol and the flashing flow are documented in the
[repository](https://github.com/ShortArrow/drooling): `docs/PROTOCOL.md`
and `docs/FLASHING.md`.

## License

Licensed under either of Apache License 2.0 or MIT, at your option.
