//! Choosing one board out of the attached candidates, without touching USB.

use std::fmt;
use std::str::FromStr;

/// Which firmware a candidate is running.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Application firmware exposing the reset interface.
    Running,
    /// The boot ROM, speaking PICOBOOT.
    Bootsel,
}

/// The physical port a board is plugged into.
///
/// It is the only identity a board keeps across a reboot into BOOTSEL: the
/// boot ROM reports its own VID, PID and serial number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Location {
    /// Host controller, in the operating system's own spelling.
    pub bus: String,
    /// Port numbers from the root hub down to the board.
    pub ports: Vec<u8>,
}

impl Location {
    /// The port chain as typed on the command line, e.g. `10.4`.
    pub fn ports_dotted(&self) -> String {
        self.ports
            .iter()
            .map(u8::to_string)
            .collect::<Vec<_>>()
            .join(".")
    }
}

/// One attached board, reduced to what selection needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub mode: Mode,
    pub vid: u16,
    pub pid: u16,
    pub serial: Option<String>,
    /// `None` when the operating system did not report where the board is.
    pub location: Option<Location>,
}

impl fmt::Display for Candidate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mode = match self.mode {
            Mode::Running => "running",
            Mode::Bootsel => "BOOTSEL",
        };
        write!(f, "{mode:<7}  {:04x}:{:04x}", self.vid, self.pid)?;
        match &self.serial {
            Some(serial) => write!(f, "  serial {serial}")?,
            None => write!(f, "  no serial")?,
        }
        match &self.location {
            Some(location) => write!(
                f,
                "  port {}  bus {}",
                location.ports_dotted(),
                location.bus
            ),
            None => write!(f, "  port unknown"),
        }
    }
}

/// A port chain as typed on the command line: port numbers joined by dots.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortChain(pub Vec<u8>);

impl FromStr for PortChain {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        text.split('.')
            .map(|port| {
                port.parse::<u8>().map_err(|_| {
                    format!("`{text}` is not a port chain: expected port numbers joined by dots, e.g. 10.4")
                })
            })
            .collect::<Result<Vec<u8>, String>>()
            .map(PortChain)
    }
}

/// What the user asked for. Every field that is set must match.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Selector {
    pub serial: Option<String>,
    pub bus: Option<String>,
    pub ports: Option<Vec<u8>>,
}

impl Selector {
    fn is_empty(&self) -> bool {
        self.serial.is_none() && self.bus.is_none() && self.ports.is_none()
    }

    fn matches(&self, candidate: &Candidate) -> bool {
        let serial_ok = self
            .serial
            .as_ref()
            .is_none_or(|wanted| candidate.serial.as_ref() == Some(wanted));
        // A board at an unknown location matches no given bus or port chain.
        let location = candidate.location.as_ref();
        let bus_ok = self
            .bus
            .as_ref()
            .is_none_or(|wanted| location.is_some_and(|location| &location.bus == wanted));
        let ports_ok = self
            .ports
            .as_ref()
            .is_none_or(|wanted| location.is_some_and(|location| &location.ports == wanted));
        serial_ok && bus_ok && ports_ok
    }
}

/// Why no single board could be chosen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SelectError {
    /// Nothing is attached.
    NoCandidates,
    /// Several boards are attached and the selector names none of them.
    Unspecified(Vec<Candidate>),
    /// The selector matches none of the attached boards.
    NoMatch(Vec<Candidate>),
    /// The selector matches more than one board.
    MultipleMatches(Vec<Candidate>),
}

impl fmt::Display for SelectError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (headline, listed) = match self {
            SelectError::NoCandidates => return write!(f, "no board is attached"),
            SelectError::Unspecified(all) => (
                "several boards are attached and none was specified; candidates:",
                all,
            ),
            SelectError::NoMatch(all) => (
                "no attached board matches the given selection; attached:",
                all,
            ),
            SelectError::MultipleMatches(matched) => {
                ("the given selection matches several boards:", matched)
            }
        };
        write!(f, "{headline}")?;
        for candidate in listed {
            write!(f, "\n  {candidate}")?;
        }
        write!(f, "\nchoose one with --serial, --port or --bus")
    }
}

impl std::error::Error for SelectError {}

/// Picks the one candidate `selector` designates, as an index into `candidates`.
///
/// With an empty selector a lone candidate is chosen; several are never
/// narrowed down to "the first".
pub fn select(candidates: &[Candidate], selector: &Selector) -> Result<usize, SelectError> {
    if candidates.is_empty() {
        return Err(SelectError::NoCandidates);
    }

    let matched: Vec<usize> = (0..candidates.len())
        .filter(|&index| selector.matches(&candidates[index]))
        .collect();

    match matched[..] {
        [] => Err(SelectError::NoMatch(candidates.to_vec())),
        [only] => Ok(only),
        _ if selector.is_empty() => Err(SelectError::Unspecified(candidates.to_vec())),
        _ => Err(SelectError::MultipleMatches(
            matched
                .iter()
                .map(|&index| candidates[index].clone())
                .collect(),
        )),
    }
}

/// Finds the board that was rebooted from `origin` among the BOOTSEL boards.
///
/// Returns `None` until a BOOTSEL board shows up at `origin`; BOOTSEL boards
/// elsewhere are other boards and are never accepted in its place.
pub fn find_at(origin: &Location, bootsel: &[Candidate]) -> Option<usize> {
    bootsel
        .iter()
        .position(|candidate| candidate.location.as_ref() == Some(origin))
}

/// A running board that could not be recognised once it reappears in BOOTSEL
/// mode: nothing says where it is plugged in, and it is not the only candidate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnknownOrigin(pub Candidate);

impl fmt::Display for UnknownOrigin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "the operating system did not report which USB port {} is on, so it \
             cannot be told apart from other boards after the reboot; put it in \
             BOOTSEL mode and use `drool flash`",
            self.0
        )
    }
}

impl std::error::Error for UnknownOrigin {}

/// How `run` recognises the board it rebooted once it is in BOOTSEL mode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Follow {
    /// It is the BOOTSEL board that appears at this location.
    At(Location),
    /// It is the only BOOTSEL board that appears: no other candidate was
    /// attached when it was rebooted.
    OnlyArrival,
}

/// Decides how to recognise `running` after its reboot, given how many
/// candidates were `attached` in all when it was chosen.
///
/// A board at an unknown location cannot be followed. Alone, it is taken
/// to be whatever single BOOTSEL board appears next; among others it is
/// refused.
pub fn follow(running: &Candidate, attached: usize) -> Result<Follow, UnknownOrigin> {
    match &running.location {
        Some(origin) => Ok(Follow::At(origin.clone())),
        None if attached == 1 => Ok(Follow::OnlyArrival),
        None => Err(UnknownOrigin(running.clone())),
    }
}

/// Several BOOTSEL boards appeared where exactly one was expected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeveralArrivals(pub Vec<Candidate>);

impl fmt::Display for SeveralArrivals {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "several boards are in BOOTSEL mode after the reboot, and the operating \
             system did not report which USB port the rebooted one is on; nothing \
             was written:"
        )?;
        for candidate in &self.0 {
            write!(f, "\n  {candidate}")?;
        }
        write!(
            f,
            "\nunplug the others and run again, or choose one with `drool flash --serial`"
        )
    }
}

impl std::error::Error for SeveralArrivals {}

/// Finds the board rebooted under [`Follow::OnlyArrival`] among the BOOTSEL
/// boards.
///
/// Returns `None` until a BOOTSEL board shows up, and refuses as soon as
/// more than one is there.
pub fn only_arrival(bootsel: &[Candidate]) -> Result<Option<usize>, SeveralArrivals> {
    match bootsel {
        [] => Ok(None),
        [_] => Ok(Some(0)),
        several => Err(SeveralArrivals(several.to_vec())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at_an_unknown_port(candidate: Candidate) -> Candidate {
        Candidate {
            location: None,
            ..candidate
        }
    }

    #[test]
    fn a_running_board_at_a_known_port_is_followed_to_that_port() {
        let running = board(Mode::Running, Some("A"), "1", &[10, 4]);
        let origin = running.location.clone().unwrap();
        assert_eq!(follow(&running, 1), Ok(Follow::At(origin.clone())));
        assert_eq!(follow(&running, 3), Ok(Follow::At(origin)));
    }

    #[test]
    fn a_lone_running_board_at_an_unknown_port_is_the_only_arrival() {
        let running = at_an_unknown_port(board(Mode::Running, Some("A"), "1", &[2]));
        assert_eq!(follow(&running, 1), Ok(Follow::OnlyArrival));
    }

    #[test]
    fn a_running_board_at_an_unknown_port_among_others_is_refused() {
        let running = at_an_unknown_port(board(Mode::Running, Some("A"), "1", &[2]));
        assert_eq!(follow(&running, 2), Err(UnknownOrigin(running.clone())));
    }

    #[test]
    fn the_only_arrival_is_awaited_while_no_bootsel_board_is_there() {
        assert_eq!(only_arrival(&[]), Ok(None));
    }

    #[test]
    fn the_only_arrival_is_the_single_bootsel_board_even_at_an_unknown_port() {
        let arrived = at_an_unknown_port(board(Mode::Bootsel, None, "1", &[2]));
        assert_eq!(only_arrival(&[arrived]), Ok(Some(0)));
    }

    #[test]
    fn two_bootsel_boards_are_never_taken_for_the_only_arrival() {
        let arrived = [
            at_an_unknown_port(board(Mode::Bootsel, None, "1", &[2])),
            board(Mode::Bootsel, Some("B"), "1", &[3]),
        ];
        assert_eq!(
            only_arrival(&arrived),
            Err(SeveralArrivals(arrived.to_vec()))
        );
    }

    #[test]
    fn the_refusal_of_several_arrivals_lists_them_and_says_nothing_was_written() {
        let arrived = vec![
            board(Mode::Bootsel, Some("A"), "1", &[2]),
            board(Mode::Bootsel, Some("B"), "1", &[3]),
        ];
        let message = SeveralArrivals(arrived.clone()).to_string();
        let lines: Vec<&str> = message.lines().collect();
        assert!(lines[0].ends_with("nothing was written:"), "{message}");
        assert_eq!(lines[1], format!("  {}", arrived[0]));
        assert_eq!(lines[2], format!("  {}", arrived[1]));
        assert_eq!(
            lines[3],
            "unplug the others and run again, or choose one with `drool flash --serial`"
        );
    }

    #[test]
    fn the_refusal_at_an_unknown_port_says_how_to_flash_anyway() {
        let running = Candidate {
            location: None,
            ..board(Mode::Running, Some("A"), "1", &[2])
        };
        let message = UnknownOrigin(running).to_string();
        assert!(
            message.contains("did not report which USB port"),
            "{message}"
        );
        assert!(
            message.ends_with("put it in BOOTSEL mode and use `drool flash`"),
            "{message}"
        );
    }

    fn board(mode: Mode, serial: Option<&str>, bus: &str, ports: &[u8]) -> Candidate {
        Candidate {
            mode,
            vid: 0x2e8a,
            pid: 0x000a,
            serial: serial.map(str::to_owned),
            location: Some(Location {
                bus: bus.to_owned(),
                ports: ports.to_vec(),
            }),
        }
    }

    fn by_serial(serial: &str) -> Selector {
        Selector {
            serial: Some(serial.to_owned()),
            ..Selector::default()
        }
    }

    fn by_ports(ports: &[u8]) -> Selector {
        Selector {
            ports: Some(ports.to_vec()),
            ..Selector::default()
        }
    }

    #[test]
    fn no_candidates_is_an_error_with_or_without_a_selector() {
        assert_eq!(
            select(&[], &Selector::default()),
            Err(SelectError::NoCandidates)
        );
        assert_eq!(select(&[], &by_serial("A")), Err(SelectError::NoCandidates));
    }

    #[test]
    fn a_lone_candidate_is_chosen_without_a_selector() {
        let boards = [board(Mode::Running, Some("A"), "1", &[2])];
        assert_eq!(select(&boards, &Selector::default()), Ok(0));
    }

    #[test]
    fn several_candidates_without_a_selector_are_refused_and_listed() {
        let boards = [
            board(Mode::Running, Some("A"), "1", &[2]),
            board(Mode::Bootsel, Some("B"), "1", &[3]),
        ];
        assert_eq!(
            select(&boards, &Selector::default()),
            Err(SelectError::Unspecified(boards.to_vec()))
        );
    }

    #[test]
    fn a_selector_matching_nothing_is_refused_even_for_a_lone_candidate() {
        let boards = [board(Mode::Running, Some("A"), "1", &[2])];
        assert_eq!(
            select(&boards, &by_serial("Z")),
            Err(SelectError::NoMatch(boards.to_vec()))
        );
    }

    #[test]
    fn a_selector_picks_its_board_out_of_several() {
        let boards = [
            board(Mode::Running, Some("A"), "1", &[2]),
            board(Mode::Running, Some("B"), "1", &[3]),
        ];
        assert_eq!(select(&boards, &by_serial("B")), Ok(1));
        assert_eq!(select(&boards, &by_ports(&[2])), Ok(0));
    }

    #[test]
    fn a_selector_matching_several_is_refused_and_lists_only_the_matches() {
        let boards = [
            board(Mode::Running, Some("A"), "1", &[2]),
            board(Mode::Running, Some("A"), "1", &[3]),
            board(Mode::Running, Some("B"), "1", &[4]),
        ];
        assert_eq!(
            select(&boards, &by_serial("A")),
            Err(SelectError::MultipleMatches(boards[..2].to_vec()))
        );
    }

    #[test]
    fn a_port_or_bus_selector_matching_several_lists_only_the_matches() {
        let boards = [
            board(Mode::Running, Some("A"), "1", &[2]),
            board(Mode::Running, Some("B"), "2", &[2]),
            board(Mode::Running, Some("C"), "2", &[3]),
        ];
        assert_eq!(
            select(&boards, &by_ports(&[2])),
            Err(SelectError::MultipleMatches(boards[..2].to_vec()))
        );
        let by_bus = Selector {
            bus: Some("2".to_owned()),
            ..Selector::default()
        };
        assert_eq!(
            select(&boards, &by_bus),
            Err(SelectError::MultipleMatches(boards[1..].to_vec()))
        );
    }

    #[test]
    fn every_given_field_must_match() {
        let boards = [
            board(Mode::Running, Some("A"), "1", &[2]),
            board(Mode::Running, Some("A"), "2", &[2]),
        ];
        let selector = Selector {
            serial: Some("A".to_owned()),
            bus: Some("2".to_owned()),
            ports: Some(vec![2]),
        };
        assert_eq!(select(&boards, &selector), Ok(1));
    }

    #[test]
    fn a_board_without_a_serial_never_matches_a_serial() {
        let boards = [board(Mode::Running, None, "1", &[2])];
        assert_eq!(
            select(&boards, &by_serial("")),
            Err(SelectError::NoMatch(boards.to_vec()))
        );
    }

    #[test]
    fn a_board_at_an_unknown_location_is_still_chosen_by_serial() {
        let mut lost = board(Mode::Running, Some("A"), "1", &[2]);
        lost.location = None;
        let boards = [lost, board(Mode::Running, Some("B"), "1", &[3])];
        assert_eq!(select(&boards, &by_serial("A")), Ok(0));
    }

    #[test]
    fn a_board_at_an_unknown_location_never_matches_a_port() {
        let mut lost = board(Mode::Running, Some("A"), "1", &[2]);
        lost.location = None;
        let boards = [lost];
        assert_eq!(
            select(&boards, &by_ports(&[2])),
            Err(SelectError::NoMatch(boards.to_vec()))
        );
    }

    #[test]
    fn a_board_at_an_unknown_location_never_matches_a_bus() {
        let mut lost = board(Mode::Running, Some("A"), "1", &[2]);
        lost.location = None;
        let boards = [lost];
        let by_bus = Selector {
            bus: Some("1".to_owned()),
            ..Selector::default()
        };
        assert_eq!(
            select(&boards, &by_bus),
            Err(SelectError::NoMatch(boards.to_vec()))
        );
    }

    #[test]
    fn a_board_at_an_unknown_location_is_listed_as_such() {
        let mut lost = board(Mode::Running, Some("A"), "1", &[2]);
        lost.location = None;
        assert_eq!(
            lost.to_string(),
            "running  2e8a:000a  serial A  port unknown"
        );
    }

    #[test]
    fn each_refusal_says_why_no_board_was_chosen() {
        let boards = [
            board(Mode::Running, Some("A"), "1", &[2]),
            board(Mode::Running, Some("A"), "1", &[3]),
            board(Mode::Running, Some("B"), "1", &[4]),
        ];

        assert_eq!(
            select(&[], &Selector::default()).unwrap_err().to_string(),
            "no board is attached"
        );

        let no_match = select(&boards, &by_serial("Z")).unwrap_err().to_string();
        let lines: Vec<&str> = no_match.lines().collect();
        assert_eq!(
            lines[0],
            "no attached board matches the given selection; attached:"
        );
        assert_eq!(lines.len(), 5, "all three boards are listed");

        let several = select(&boards, &by_serial("A")).unwrap_err().to_string();
        let lines: Vec<&str> = several.lines().collect();
        assert_eq!(lines[0], "the given selection matches several boards:");
        assert_eq!(lines.len(), 4, "only the two matching boards are listed");
        assert_eq!(lines[3], "choose one with --serial, --port or --bus");
    }

    #[test]
    fn the_refusal_lists_every_candidate_on_its_own_line() {
        let boards = [
            board(Mode::Running, Some("A"), "1", &[10, 4]),
            board(Mode::Bootsel, None, "1", &[3]),
        ];
        let message = select(&boards, &Selector::default())
            .unwrap_err()
            .to_string();
        let lines: Vec<&str> = message.lines().collect();
        assert_eq!(lines.len(), 4);
        assert_eq!(lines[1], "  running  2e8a:000a  serial A  port 10.4  bus 1");
        assert_eq!(lines[2], "  BOOTSEL  2e8a:000a  no serial  port 3  bus 1");
        assert_eq!(lines[3], "choose one with --serial, --port or --bus");
    }

    #[test]
    fn an_unspecified_choice_says_that_none_was_specified() {
        let boards = [
            board(Mode::Running, Some("A"), "1", &[2]),
            board(Mode::Running, Some("B"), "1", &[3]),
        ];
        let message = select(&boards, &Selector::default())
            .unwrap_err()
            .to_string();
        assert_eq!(
            message.lines().next(),
            Some("several boards are attached and none was specified; candidates:")
        );
    }

    #[test]
    fn a_port_chain_is_dot_separated_port_numbers() {
        assert_eq!("10.4".parse(), Ok(PortChain(vec![10, 4])));
        assert_eq!("3".parse(), Ok(PortChain(vec![3])));
    }

    #[test]
    fn a_port_number_fills_a_whole_byte() {
        assert_eq!("0.255".parse(), Ok(PortChain(vec![0, 255])));
    }

    #[test]
    fn a_malformed_port_chain_is_rejected() {
        for text in ["", ".", "1.", ".1", "1..2", "a", "1.b", "256", "-1", "1 2"] {
            assert!(text.parse::<PortChain>().is_err(), "{text:?} was accepted");
        }
    }

    fn at(bus: &str, ports: &[u8]) -> Location {
        Location {
            bus: bus.to_owned(),
            ports: ports.to_vec(),
        }
    }

    #[test]
    fn the_rebooted_board_is_not_found_before_it_enumerates() {
        assert_eq!(find_at(&at("1", &[2]), &[]), None);
    }

    #[test]
    fn the_rebooted_board_is_found_at_the_port_it_left() {
        let bootsel = [
            board(Mode::Bootsel, Some("X"), "1", &[3]),
            board(Mode::Bootsel, Some("Y"), "1", &[2]),
        ];
        assert_eq!(find_at(&at("1", &[2]), &bootsel), Some(1));
    }

    #[test]
    fn a_bootsel_board_on_another_port_is_not_taken_for_the_rebooted_one() {
        let bootsel = [board(Mode::Bootsel, Some("X"), "1", &[3])];
        assert_eq!(find_at(&at("1", &[2]), &bootsel), None);
    }

    #[test]
    fn the_same_port_chain_on_another_bus_is_another_board() {
        let bootsel = [board(Mode::Bootsel, Some("X"), "2", &[2])];
        assert_eq!(find_at(&at("1", &[2]), &bootsel), None);
    }

    #[test]
    fn a_bootsel_board_at_an_unknown_location_is_never_accepted() {
        let mut lost = board(Mode::Bootsel, Some("X"), "1", &[2]);
        lost.location = None;
        assert_eq!(find_at(&at("1", &[2]), &[lost]), None);
    }
}
