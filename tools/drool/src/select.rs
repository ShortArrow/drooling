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
    /// Whether the user named no board at all.
    pub fn is_empty(&self) -> bool {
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

impl SelectError {
    /// The boards the refusal lists, in the order it lists them.
    pub fn listed(&self) -> &[Candidate] {
        match self {
            SelectError::NoCandidates => &[],
            SelectError::Unspecified(listed)
            | SelectError::NoMatch(listed)
            | SelectError::MultipleMatches(listed) => listed,
        }
    }
}

/// For each board in `listed`, in order, the flags that name it among all
/// the `attached` boards.
pub fn naming_help(listed: &[Candidate], attached: &[Candidate]) -> String {
    let mut help = String::from("the flags that name each one listed:");
    for candidate in listed {
        help.push_str("\n  ");
        match naming(candidate, attached) {
            Some(flags) => help.push_str(&flags),
            None => help.push_str("(nothing tells this one apart; unplug the others)"),
        }
    }
    help
}

/// The selector flags that name `candidate` and no other `attached` board,
/// or `None` when nothing tells it apart.
///
/// The serial is preferred, then the port chain, then port chain and bus.
/// A serial or bus that could not be typed back as shown is passed over.
pub fn naming(candidate: &Candidate, attached: &[Candidate]) -> Option<String> {
    let names_it_alone = |selector: &Selector| {
        selector.matches(candidate)
            && attached
                .iter()
                .filter(|other| selector.matches(other))
                .count()
                == 1
    };

    if let Some(serial) = candidate.serial.as_ref().filter(|serial| is_a_plain_word(serial)) {
        let by_serial = Selector {
            serial: Some(serial.clone()),
            ..Selector::default()
        };
        if names_it_alone(&by_serial) {
            return Some(format!("--serial {serial}"));
        }
    }

    let location = candidate
        .location
        .as_ref()
        .filter(|location| !location.ports.is_empty())?;
    let by_port = Selector {
        ports: Some(location.ports.clone()),
        ..Selector::default()
    };
    if names_it_alone(&by_port) {
        return Some(format!("--port {}", location.ports_dotted()));
    }

    let by_port_and_bus = Selector {
        bus: Some(location.bus.clone()),
        ..by_port
    };
    (survives_double_quotes(&location.bus) && names_it_alone(&by_port_and_bus)).then(|| {
        format!(
            "--port {} --bus \"{}\"",
            location.ports_dotted(),
            location.bus
        )
    })
}

/// Whether `text` reaches a program unchanged, and as a value rather than a
/// flag, when typed bare in a shell.
fn is_a_plain_word(text: &str) -> bool {
    !text.is_empty()
        && !text.starts_with('-')
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ':'))
}

/// Whether `text` reaches a program unchanged when typed between double
/// quotes in bash, PowerShell or cmd.
fn survives_double_quotes(text: &str) -> bool {
    !text.is_empty()
        && text.chars().all(|c| {
            c.is_ascii_alphanumeric() || matches!(c, '(' | ')' | '#' | '&' | '_' | '.' | '-' | ':')
        })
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

    let matched = matching(candidates, selector);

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

/// The indices of the candidates `selector` leaves in the running: every
/// candidate for an empty selector, otherwise the ones it matches.
///
/// When [`select`] refuses with [`SelectError::Unspecified`] or
/// [`SelectError::MultipleMatches`], these are the candidates it listed, in
/// the same order — as indices, because two boards can look identical.
pub fn matching(candidates: &[Candidate], selector: &Selector) -> Vec<usize> {
    (0..candidates.len())
        .filter(|&index| selector.matches(&candidates[index]))
        .collect()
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

impl UnknownOrigin {
    /// The refusal for a line that already shows the board.
    pub const IN_BRIEF: &'static str = "its USB port is unknown, so `run` cannot tell it apart \
         after the reboot; put it in BOOTSEL mode and use `drool flash`";
}

/// The refusal `run` would give for `candidate` once it was chosen among
/// `attached` candidates, or `None` when `run` can act on it.
///
/// A board already in BOOTSEL mode is not rebooted, so it is never refused.
pub fn unfollowable(candidate: &Candidate, attached: usize) -> Option<UnknownOrigin> {
    match candidate.mode {
        Mode::Bootsel => None,
        Mode::Running => follow(candidate, attached).err(),
    }
}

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
    fn run_cannot_act_on_a_running_board_at_an_unknown_port_among_others() {
        let running = at_an_unknown_port(board(Mode::Running, Some("A"), "1", &[2]));
        assert_eq!(unfollowable(&running, 2), Some(UnknownOrigin(running.clone())));
        assert_eq!(unfollowable(&running, 1), None, "alone it is the only arrival");
    }

    #[test]
    fn run_can_act_on_a_board_it_can_follow_or_need_not_reboot() {
        let known = board(Mode::Running, Some("A"), "1", &[2]);
        assert_eq!(unfollowable(&known, 2), None);
        let in_bootsel = at_an_unknown_port(board(Mode::Bootsel, None, "1", &[2]));
        assert_eq!(unfollowable(&in_bootsel, 2), None);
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
    fn a_board_is_named_by_its_serial_when_no_other_listed_board_shares_it() {
        let boards = [
            board(Mode::Running, Some("A"), "1", &[2]),
            board(Mode::Running, Some("B"), "1", &[3]),
        ];
        assert_eq!(naming(&boards[0], &boards), Some("--serial A".to_owned()));
        assert_eq!(naming(&boards[1], &boards), Some("--serial B".to_owned()));
    }

    #[test]
    fn a_board_without_a_serial_of_its_own_is_named_by_its_port() {
        let boards = [
            board(Mode::Bootsel, None, "1", &[10, 4]),
            board(Mode::Bootsel, Some("A"), "1", &[3]),
            board(Mode::Bootsel, Some("A"), "1", &[5]),
        ];
        assert_eq!(naming(&boards[0], &boards), Some("--port 10.4".to_owned()));
        assert_eq!(naming(&boards[1], &boards), Some("--port 3".to_owned()));
    }

    #[test]
    fn boards_on_the_same_port_of_different_buses_are_named_by_port_and_bus() {
        let boards = [
            board(Mode::Bootsel, None, "one", &[2]),
            board(Mode::Bootsel, None, "two", &[2]),
        ];
        assert_eq!(
            naming(&boards[1], &boards),
            Some("--port 2 --bus \"two\"".to_owned())
        );
    }

    #[test]
    fn a_serial_that_cannot_be_typed_as_is_does_not_name_a_board() {
        let boards = [
            board(Mode::Running, Some(""), "1", &[2]),
            board(Mode::Running, Some("my board"), "1", &[3]),
            board(Mode::Running, Some("a\"b"), "1", &[4]),
        ];
        assert_eq!(naming(&boards[0], &boards), Some("--port 2".to_owned()));
        assert_eq!(naming(&boards[1], &boards), Some("--port 3".to_owned()));
        assert_eq!(naming(&boards[2], &boards), Some("--port 4".to_owned()));
    }

    #[test]
    fn a_bus_that_cannot_be_quoted_does_not_name_a_board() {
        for bus in ["o\"ne", "$one", "o`ne", "o\\ne", "%one%", "o ne", ""] {
            let boards = [
                board(Mode::Bootsel, None, bus, &[2]),
                board(Mode::Bootsel, None, "two", &[2]),
            ];
            assert_eq!(naming(&boards[0], &boards), None, "bus {bus:?}");
        }
    }

    #[test]
    fn a_bus_as_windows_spells_it_can_name_a_board() {
        let boards = [
            board(Mode::Bootsel, None, "PCIROOT(0)#PCI(0201)#USBROOT(0)", &[2]),
            board(Mode::Bootsel, None, "two", &[2]),
        ];
        assert_eq!(
            naming(&boards[0], &boards),
            Some("--port 2 --bus \"PCIROOT(0)#PCI(0201)#USBROOT(0)\"".to_owned())
        );
    }

    #[test]
    fn a_serial_that_reads_as_a_flag_does_not_name_a_board() {
        let boards = [
            board(Mode::Running, Some("-x"), "1", &[2]),
            board(Mode::Running, Some("B"), "1", &[3]),
        ];
        assert_eq!(naming(&boards[0], &boards), Some("--port 2".to_owned()));
    }

    #[test]
    fn an_empty_port_chain_does_not_name_a_board() {
        let boards = [
            board(Mode::Bootsel, None, "1", &[]),
            board(Mode::Bootsel, None, "1", &[2]),
        ];
        assert_eq!(naming(&boards[0], &boards), None);
    }

    #[test]
    fn a_name_must_tell_a_board_from_every_attached_board_not_only_the_listed() {
        let boards = [
            board(Mode::Running, Some("A"), "one", &[2]),
            board(Mode::Running, Some("A"), "one", &[3]),
            board(Mode::Running, Some("B"), "two", &[2]),
        ];
        let listed = &boards[..2];
        assert_eq!(
            naming_help(listed, &boards),
            "the flags that name each one listed:\
             \n  --port 2 --bus \"one\"\
             \n  --port 3"
        );
    }

    #[test]
    fn a_board_nothing_tells_apart_has_no_name() {
        let mut twin = board(Mode::Bootsel, None, "1", &[2]);
        twin.location = None;
        let boards = [twin.clone(), twin];
        assert_eq!(naming(&boards[0], &boards), None);
    }

    #[test]
    fn a_refusal_shows_how_to_name_each_listed_board() {
        let mut twin = board(Mode::Bootsel, None, "1", &[9]);
        twin.location = None;
        let boards = [
            board(Mode::Running, Some("A"), "1", &[2]),
            board(Mode::Bootsel, None, "1", &[10, 4]),
            twin,
        ];
        let refusal = SelectError::Unspecified(boards.to_vec());
        assert_eq!(
            naming_help(refusal.listed(), &boards),
            "the flags that name each one listed:\
             \n  --serial A\
             \n  --port 10.4\
             \n  (nothing tells this one apart; unplug the others)"
        );
    }

    #[test]
    fn every_name_shown_selects_exactly_its_board() {
        let boards = [
            board(Mode::Running, Some("A"), "one", &[2]),
            board(Mode::Bootsel, Some("A"), "one", &[3]),
            board(Mode::Bootsel, None, "one", &[4]),
            board(Mode::Bootsel, None, "two", &[4]),
        ];
        let expected = [
            by_ports(&[2]),
            by_ports(&[3]),
            Selector {
                bus: Some("one".to_owned()),
                ..by_ports(&[4])
            },
            Selector {
                bus: Some("two".to_owned()),
                ..by_ports(&[4])
            },
        ];
        let shown = [
            "--port 2",
            "--port 3",
            "--port 4 --bus \"one\"",
            "--port 4 --bus \"two\"",
        ];
        for index in 0..boards.len() {
            assert_eq!(naming(&boards[index], &boards).as_deref(), Some(shown[index]));
            assert_eq!(select(&boards, &expected[index]), Ok(index));
        }
    }

    #[test]
    fn an_empty_selector_leaves_every_candidate_in_the_running() {
        let boards = [
            board(Mode::Running, Some("A"), "1", &[2]),
            board(Mode::Bootsel, Some("B"), "1", &[3]),
        ];
        assert_eq!(matching(&boards, &Selector::default()), vec![0, 1]);
    }

    #[test]
    fn a_selector_leaves_only_its_matches_in_the_running() {
        let boards = [
            board(Mode::Running, Some("A"), "1", &[2]),
            board(Mode::Running, Some("B"), "1", &[3]),
            board(Mode::Bootsel, Some("A"), "2", &[2]),
        ];
        assert_eq!(matching(&boards, &by_serial("A")), vec![0, 2]);
        assert_eq!(matching(&boards, &by_serial("C")), Vec::<usize>::new());
    }

    #[test]
    fn boards_that_look_identical_stay_apart_as_indices() {
        let mut twin = board(Mode::Bootsel, None, "1", &[2]);
        twin.location = None;
        let boards = [twin.clone(), twin];
        assert_eq!(matching(&boards, &Selector::default()), vec![0, 1]);
    }

    #[test]
    fn the_candidates_in_the_running_are_the_ones_a_refusal_lists() {
        let boards = [
            board(Mode::Running, Some("A"), "1", &[2]),
            board(Mode::Running, Some("B"), "1", &[3]),
            board(Mode::Bootsel, Some("A"), "2", &[2]),
        ];
        let listed = |selector: &Selector| -> Vec<Candidate> {
            matching(&boards, selector)
                .into_iter()
                .map(|index| boards[index].clone())
                .collect()
        };
        assert_eq!(
            select(&boards, &Selector::default()),
            Err(SelectError::Unspecified(listed(&Selector::default())))
        );
        assert_eq!(
            select(&boards, &by_serial("A")),
            Err(SelectError::MultipleMatches(listed(&by_serial("A"))))
        );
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
