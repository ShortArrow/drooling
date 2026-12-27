# Behaviour table

Every action a user can take, against the states that change the outcome.
Each row is one cell: a state (**Given**), an action (**When**) and what
the user expects to happen (**Then**).

There are two kinds of user. Someone who flashes a board runs `drool`.
Someone who writes firmware links the `drooling` library, and their device
then answers requests from a host tool.

## How to read a row

| Column | Meaning |
|--------|---------|
| Then | What the user expects, written before looking at the code |
| Basis | Where the expectation comes from: **doc** (a document or `--help` promises it) or **exp** (no document says it; it is what a user would assume) |
| Pinned by | The test that fails if the behaviour changes, or `-` when none does |
| Today | **same**, or **differs** with what happens instead, or **not observed** |

"Today" comes from reading the code, not from running it against boards,
unless a row says otherwise. A row marked **not observed** depends on what
a device, a driver or the argument parser does, and nobody has watched it.

The tests named for the rows on choosing a board pin the decision (which
board, or which refusal), not the lines printed by the command around it
and not that the command then leaves the boards alone. C1's wording, C3's
"no board is rebooted or written" and I3's message are in that gap. H4 is
pinned for pins 0 and 25 only.

## States

These states change what an action does. Every row names the ones it needs.

| State | Values |
|-------|--------|
| Candidates attached | none, one, several |
| Mode of a board | running firmware with the reset interface, BOOTSEL, running firmware without the reset interface (not a candidate) |
| Location of a board | bus and port reported, or not reported by the operating system |
| Serial numbers | unique, shared by several boards, absent |
| The ELF file | fits the board, missing, not an ELF, nothing in flash, built for another chip |
| Access to the device | granted, refused (no udev rule, no WinUSB binding), held by another program |

`drool` keeps nothing between runs: it reads no configuration file, stores
no data and uses no network. First run, older configuration, damaged data
and no network are therefore not states of this software.

## drool: which board is acted on

All three commands choose the board the same way. `reboot` looks only at
running boards, `flash` only at boards in BOOTSEL mode, `run` at both.

| # | Given | When | Then | Basis | Pinned by | Today |
|---|-------|------|------|-------|-----------|-------|
| C1 | No candidate attached | any command, with or without options | Stops; says that nothing it can act on was found | exp | `no_candidates_is_an_error_with_or_without_a_selector` | same |
| C2 | One candidate | a command without options | Acts on that board | doc | `a_lone_candidate_is_chosen_without_a_selector` | same |
| C3 | Several candidates | a command without options | Lists them all and stops; no board is rebooted or written | doc | `several_candidates_without_a_selector_are_refused_and_listed`, `the_refusal_lists_every_candidate_on_its_own_line` | same |
| C4 | Several candidates | `--serial`, `--port` or `--bus` naming exactly one | Acts on that board only | doc | `a_selector_picks_its_board_out_of_several` | same |
| C5 | Several candidates | several options given together | Acts only on a board that matches every option | doc | `every_given_field_must_match` | same |
| C6 | One candidate | an option that does not match it | Stops and lists what is attached; the lone board is not acted on | exp | `a_selector_matching_nothing_is_refused_even_for_a_lone_candidate` | same |
| C7 | Two boards share a serial number | `--serial` with that number | Stops and lists the boards that match | exp | `a_selector_matching_several_is_refused_and_lists_only_the_matches` | same |
| C8 | Two boards on the same bus, or on the same port chain of different buses | `--bus` or `--port` alone | Stops and lists the boards that match | exp | `a_port_or_bus_selector_matching_several_lists_only_the_matches` | same |
| C9 | A board reports no serial number | `--serial` with any text | That board is never chosen by it | exp | `a_board_without_a_serial_never_matches_a_serial` | same |
| C10 | The operating system reports no bus or port for a board | `--port` or `--bus` | That board is never chosen by it; the list shows `port unknown` | doc | `a_board_at_an_unknown_location_never_matches_a_port`, `a_board_at_an_unknown_location_never_matches_a_bus`, `a_board_at_an_unknown_location_is_listed_as_such` | same |
| C11 | The operating system reports no bus or port for a board | `--serial` with its serial number | That board is chosen | exp | `a_board_at_an_unknown_location_is_still_chosen_by_serial` | same |
| C12 | A running board and a board in BOOTSEL mode | `reboot --serial` naming the BOOTSEL board, or `flash --serial` naming the running board | Stops; says the named board is attached but in the wrong mode for this command | exp | `-` | **differs**: the message reads "no attached board matches the given selection; attached:" and lists only the boards in the mode the command looks at, so the board the user named is missing from a list headed "attached". With no board at all in the mode the command looks at, C1 applies instead |
| C13 | `--bus` typed in another letter case than the list shows | any command | No board is chosen | doc | `-` | same |

## drool reboot

| # | Given | When | Then | Basis | Pinned by | Today |
|---|-------|------|------|-------|-----------|-------|
| B1 | One running board | `drool reboot` | The board restarts into BOOTSEL mode | doc | `-` (hardware) | same; done by hand before a release |
| B2 | One running board | `drool reboot --app` | The board restarts its application | doc | `-` (hardware) | same |
| B3 | One board in BOOTSEL mode, no running board | `drool reboot` | Stops; says no running board was found | exp | `-` | same |
| B4 | One board in BOOTSEL mode, put there by `drool reboot` | `drool reboot --app` | The board goes back into its application | doc: the command table in `tools/drool/README.md` says "`--app` back into the application" without limiting it to a running board; `--help` does say "a running device" | `-` | **differs**: stops with "no running device exposes the drooling reset interface". Only a running board accepts `--app`; a board in BOOTSEL mode leaves it by being flashed or unplugged |
| B5 | One running board | `drool reboot` twice in a row | The second run finds nothing to reboot and says so | exp | `-` | same as B3 |
| B6 | A running board whose firmware has no reset interface | `drool reboot` | Stops; says no board with the reset interface was found | doc | `-` | same |
| B7 | A running board that refuses the request | `drool reboot` | Stops; says the request was rejected | exp | `-` | same from the code; not observed |

## drool flash

| # | Given | When | Then | Basis | Pinned by | Today |
|---|-------|------|------|-------|-----------|-------|
| F1 | One board in BOOTSEL mode, an ELF that fits | `drool flash <ELF>` | Erases the sectors the ELF touches, writes it, starts the application | doc | plan: the tests in `plan.rs`; device: `-` (hardware) | same |
| F2 | As F1 | `drool flash <ELF> --no-run` | Writes and leaves the board in BOOTSEL mode | doc | `-` | same |
| F3 | A running board, no board in BOOTSEL mode | `drool flash <ELF>` | Stops; nothing is rebooted or written | doc | `-` | same |
| F4 | A running board and a board in BOOTSEL mode | `drool flash <ELF>` without options | Writes the BOOTSEL board; the running board is left alone | doc | `-` | same |
| F5 | One board in BOOTSEL mode | `drool flash` with a file that is missing, unreadable or not an ELF | Stops before touching the board | exp | `input_that_is_not_an_elf_is_rejected` (not an ELF); order of reading and opening: `-` | same |
| F6 | One board in BOOTSEL mode | the same `drool flash <ELF>` again | Writes the same image again, same result | exp | `-` | same from the code; not observed |
| F7 | One board in BOOTSEL mode, an ELF with several ranges | a write fails part-way (`flash` or `run`) | Stops; says what was erased and that the board is still in BOOTSEL mode | exp | `-` | **differs**: every range is erased before the first write, so ranges not yet written are already empty. The message is "failed to write N bytes at ..." and says neither what was erased nor where the board is left |
| F8 | One board in BOOTSEL mode | the read-back of the first page does not match (`flash` or `run`) | Stops; says the write did not hold; does not start the application | doc | `-` | same: "verification failed: ..." and no reboot. The line "Wrote N bytes in K chunk(s)" is printed before it |

## drool run

| # | Given | When | Then | Basis | Pinned by | Today |
|---|-------|------|------|-------|-----------|-------|
| R1 | One running board, location reported | `drool run <ELF>` | Reboots it, writes the board that appears at the same bus and port, starts the application | doc | `a_running_board_at_a_known_port_is_followed_to_that_port`, `the_rebooted_board_is_found_at_the_port_it_left` | same; done on hardware |
| R2 | One board already in BOOTSEL mode | `drool run <ELF>` | Writes it without a reboot, starts the application | doc | `-` | same |
| R3 | A running board was rebooted; another board appears in BOOTSEL mode on a different port first | waiting | The other board is not written | doc | `a_bootsel_board_on_another_port_is_not_taken_for_the_rebooted_one`, `the_same_port_chain_on_another_bus_is_another_board`, `a_bootsel_board_at_an_unknown_location_is_never_accepted` | same |
| R4 | A running board was rebooted and never appears in BOOTSEL mode | waiting | Stops after a bounded wait; says no BOOTSEL board appeared; nothing is written | exp | `the_rebooted_board_is_not_found_before_it_enumerates` (the search); the 10 s bound: `-` | same for what is written. The message, "no BOOTSEL device appeared on port ... within 10s ...", does not say that the application was stopped by the request or what to do next |
| R5 | One running board, location not reported, no other candidate | `drool run <ELF>` | Reboots it and writes the one BOOTSEL board that appears | doc | `a_lone_running_board_at_an_unknown_port_is_the_only_arrival`, `the_only_arrival_is_the_single_bootsel_board_even_at_an_unknown_port` | same; not observed on hardware |
| R6 | As R5, and several boards are in BOOTSEL mode after the reboot | waiting | Stops; says nothing was written; lists them | doc | `two_bootsel_boards_are_never_taken_for_the_only_arrival`, `the_refusal_of_several_arrivals_lists_them_and_says_nothing_was_written` | same |
| R7 | As R5, and a different board enters BOOTSEL mode before the rebooted one | waiting | The different board is written in its place | doc: FLASHING.md says so and tells the user to leave other boards alone | `-` | same; a documented hazard, not a defect |
| R8 | A running board, location not reported, other candidates attached | `drool run <ELF>` with options naming it | Stops before rebooting; says to use the button and `drool flash` | doc | `a_running_board_at_an_unknown_port_among_others_is_refused`, `the_refusal_at_an_unknown_port_says_how_to_flash_anyway` | same |
| R9 | One running board | `drool run` with a file that is missing, unreadable, not an ELF, or with nothing in flash | Stops before touching the board; the application keeps running | exp | `-` | **differs**: the board is rebooted into BOOTSEL mode first, then the file is read and refused. The application stays stopped until the board is flashed or unplugged. `drool flash` reads the file first (F5) |
| R10 | One running board | the same `drool run <ELF>` again after it finished | Reboots and writes again, same result | exp | `-` | same; done on hardware |

## The ELF file

| # | Given | When | Then | Basis | Pinned by | Today |
|---|-------|------|------|-------|-----------|-------|
| E1 | An ELF with segments in flash and in RAM | `flash` or `run` | Only the flash segments are written | exp | `ram_segment_is_dropped`, `segment_below_the_flash_window_is_dropped`, `segment_that_is_not_pt_load_is_dropped`, `segment_with_no_file_content_is_dropped` | same |
| E2 | An ELF whose segments do not start on a page boundary | `flash` or `run` | Bytes in a written page that the ELF does not cover read as erased flash | exp | `misaligned_segment_is_padded_back_to_its_page`, `sub_page_segment_fills_the_rest_of_the_page_with_erased_bytes`, `adjacent_segments_share_a_page` | same |
| E3 | An ELF that touches part of a sector | `flash` or `run` | The whole 4096-byte sector is erased; sectors the ELF does not touch are left alone | doc | `page_aligned_segment_offset_into_a_sector_erases_the_whole_sector`, `sectors_with_a_gap_between_them_stay_separate_erase_ranges`, `pages_with_a_gap_between_them_stay_separate_chunks` | same |
| E4 | An ELF in which two segments claim the same address | `flash` or `run` | Refused; nothing is erased | exp | `overlapping_segments_are_rejected` | same for `flash`; under `run` the board is already in BOOTSEL mode (R9) |
| E5 | An ELF with no segment in flash | `flash` or `run` | Refused; says there is nothing to flash | exp | `an_elf_with_nothing_in_flash_is_rejected` | same for `flash`; under `run` see R9 |
| E6 | A 64-bit ELF, or a file that is not an ELF | `flash` or `run` | Refused; says it is not a 32-bit ELF | exp | `input_that_is_not_an_elf_is_rejected` | same for `flash`; under `run` see R9 |
| E7 | A 32-bit ELF built for the other chip, or for a machine that is not the board's | `flash` or `run` | Refused before erasing; the board keeps its firmware | exp | `-` | **differs**: nothing compares the ELF with the board `drool` connected to. For any 32-bit ELF with a segment in the flash window the sectors are erased and the image is written, and `drool` prints "Rebooting into the application". RP2040 and Arm RP2350 images share one ELF machine type, so that field alone would not tell them apart. What the board does with the wrong image is not observed |
| E8 | An ELF with a segment past the end of the board's flash chip | `flash` or `run` | Refused before erasing | exp | `-` | **differs** from the code: only a segment's first address is checked, against `0x2000_0000`, so everything from a segment that starts below it is planned. All ranges are erased, in ascending order, before the first write, so earlier sectors are erased before the device can refuse a later one. What the device does with such an address is not observed |
| E9 | Any ELF, written without an error from the device | `flash` or `run` | Prints how much it read back and compared | doc: PROTOCOL.md calls it a spot check of the first 256-byte page | `-` | same: "Verified 256 bytes at ..."; the rest of the image is not compared |

## Command line input

What the argument parser does with input it cannot use. These rows are read
from the argument definitions; none was run.

| # | Given | When | Then | Basis | Pinned by | Today |
|---|-------|------|------|-------|-----------|-------|
| I1 | Anything | `drool` with no command | Prints usage and fails; touches no board | exp | `-` | not observed |
| I2 | Anything | `drool run` or `drool flash` without an ELF path | Says the path is missing; touches no board | exp | `-` | not observed |
| I3 | Anything | `--port` with text that is not numbers joined by dots, a number above 255, or nothing | Says what a port chain looks like; touches no board | exp | `a_malformed_port_chain_is_rejected`, `a_port_number_fills_a_whole_byte`, `a_port_chain_is_dot_separated_port_numbers` | same |
| I4 | Anything | the same option given twice | Refused; touches no board | exp | `-` | not observed |
| I5 | Anything | `drool --version` | Prints the version | exp | `-` | **differs** from the code: the command defines no version, so the parser treats `--version` as an unknown argument. Not run |
| I6 | Anything | `drool --help`, `drool <command> --help` | Prints the commands and options; touches no board | exp | `-` | not observed |
| I7 | Anything | `--app` on `flash` or `run`, `--no-run` on `run` or `reboot` | Refused as an unknown option; touches no board | exp | `-` | not observed |

## Interruptions and access

Nobody has watched any of these. The **Then** column is what a user would
assume; no document promises it.

| # | Given | When | Then | Basis | Pinned by | Today |
|---|-------|------|------|-------|-----------|-------|
| X1 | `run` has rebooted the board and is waiting | Ctrl-C | The board stays in BOOTSEL mode; the next `drool flash` or `drool run` works | exp | `-` | not observed |
| X2 | A write is in progress | Ctrl-C, or the cable is pulled | The board has a partial image and stays usable in BOOTSEL mode; the next `drool flash` works | exp | `-` | not observed; the code resets the PICOBOOT interface at the start of every session for this case |
| X3 | The board is unplugged between being listed and being opened | any command | Stops; says the device could not be opened | exp | `-` | not observed |
| X4 | Linux without udev rules, not root | any command | Stops; says access was refused and what to set up | doc: the documents say udev rules are needed | `-` | not observed; the code reports "failed to open USB device" with the system's reason and does not mention udev |
| X5 | Windows, reset interface not bound to WinUSB | `reboot` or `run` | Stops; says the reset interface cannot be reached | exp | `-` | not observed |
| X6 | Another program holds the reset interface or the BOOTSEL device | any command | Stops; says the interface could not be claimed; writes nothing | exp | `-` | not observed |
| X7 | Two `drool run` commands at once for the same board | both running | One of them fails without damaging the image | exp | `-` | not observed |
| X8 | Doing nothing after `drool reboot` or `flash --no-run` | time passes | The board stays in BOOTSEL mode until flashed or unplugged | exp | `-` | not observed |

## The drooling library: building firmware

| # | Given | When | Then | Basis | Pinned by | Today |
|---|-------|------|------|-------|-----------|-------|
| L1 | A firmware project | depends on `drooling` with feature `rp2040` or `rp2350` | Builds for that chip | doc | CI builds both demos | same |
| L2 | A firmware project | enables both chip features | The build fails and names the two features | doc | `-` | same: `compile_error!` in `src/lib.rs` |
| L3 | A firmware project, embedded target | enables neither chip feature | The build fails and says to choose a chip | doc | `-` | same: `compile_error!` in `src/lib.rs` |
| L4 | Firmware following the README | leaves out one of the four marked builder settings | Windows does not enumerate the device or does not bind WinUSB | doc | `-` (hardware) | same as documented; the library cannot check the builder |
| L5 | Firmware that polls the USB device rarely | a host sends a reset request | The request may time out | doc: DESIGN.md says to poll continuously | `-` | not observed |

## The drooling library: requests from a host

| # | Given | When | Then | Basis | Pinned by | Today |
|---|-------|------|------|-------|-----------|-------|
| H1 | Running firmware | Windows enumerates the device | WinUSB is bound to the reset interface without a driver install | doc | descriptor contents: the six tests in `src/ms_os_20.rs`; the answer to the fetch: `-` | same; done on hardware |
| H2 | Running firmware | BOOTSEL request (`bRequest` `0x01`), `wValue` 0 | The device enters BOOTSEL mode with both ROM interfaces | doc | `no_gpio_no_disable_mask` | same; done on hardware |
| H3 | Running firmware | BOOTSEL request with a disable mask in bits 0-6 | The mask reaches the ROM unchanged; bit 7 belongs to no field | doc | `disable_interface_mask_passes_through`, `disable_interface_mask_is_seven_bits_wide` | same |
| H4 | Running RP2040 firmware | BOOTSEL request with bit 8 set and a pin from 0 to 29 | That pin is the activity LED in BOOTSEL mode | doc | `gpio_pin_25_becomes_activity_mask`, `gpio_pin_0_becomes_activity_mask_bit_0`, `gpio_pin_and_disable_mask_are_parsed_independently` | same |
| H5 | Running firmware | BOOTSEL request with bit 8 clear and a pin number in bits 9-14 | No activity pin | doc | `gpio_bit_unset_ignores_pin_field` | same |
| H6 | Running RP2040 firmware | BOOTSEL request with bit 8 set and a pin from 32 to 63 | No pin is driven, or the request is refused; no other pin is driven in its place | exp; PROTOCOL.md gives the field six bits and says "the pin number becomes a `1 << pin` mask", which has no value for 32 and above | `-` | **differs**: `1u32 << pin` is computed with the six-bit pin. In firmware built with overflow checks (Cargo's default for a dev build) it panics inside the USB poll; built without them (the default for a release build) the shift wraps, so pin 32 drives GPIO 0 and pin 57 drives GPIO 25. Pins 30 and 31, which an RP2040 does not have, reach the ROM as mask bits; what the ROM does with them is not observed |
| H7 | Running RP2350 firmware | BOOTSEL request with an activity pin | Accepted; the pin is ignored | doc | `-` | same for pins 0 to 31. **differs** for pins 32 to 63 in firmware built with overflow checks: the mask is computed before it is discarded, so the firmware panics as in H6 |
| H8 | Running RP2350 firmware | BOOTSEL request with disable mask bits 0 and 1 | Bit 0 disables mass storage, bit 1 disables PICOBOOT | doc | `-` | same |
| H9 | Running firmware | application request (`bRequest` `0x02`) | The device restarts its application | doc | `-` (hardware) | same |
| H10 | Running firmware | a class request to the reset interface with any other `bRequest` | Refused; the firmware keeps running | exp | `-` | same from the code |
| H11 | Running firmware | a request whose `wIndex` names another interface | Left for that interface; the reset interface does nothing | exp | `-` | same from the code |

## Rows that differ

| Row | What the user meets | Loses data, or is told something untrue |
|-----|---------------------|------------------------------------------|
| R9 | A mistyped ELF path under `drool run` stops the running application | The application stops; flash contents are untouched |
| E7 | An ELF for the wrong chip is written over working firmware | The working firmware is erased, and "Rebooting into the application" is printed for an image the board cannot run |
| E8 | For an ELF reaching past the flash chip, sectors are erased before anything refuses it | Earlier sectors are erased; not observed on a device |
| H6, H7 | An out-of-range activity pin drives a different GPIO (RP2040), or halts the firmware (both chips) | A pin the request did not name is driven |
| F7 | A write that fails part-way leaves erased ranges the message does not mention | Flash contents are lost without being told |
| C12 | A board named with the wrong command is missing from a list headed "attached" | The message is incomplete |
| B4 | `reboot --app` cannot bring a board back from BOOTSEL mode | The command table suggests it can |
| I5 | `drool --version` is not understood | Nothing lost |
