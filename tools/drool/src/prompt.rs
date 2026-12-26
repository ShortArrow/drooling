//! Asking the user which of several boards to act on.

use std::io::{self, BufRead, Write};

use crate::select::Candidate;

/// Whether to ask which board to act on, or to refuse when several fit.
///
/// A question is only asked when it can be seen and answered — stderr and
/// stdin are both terminals — and `--no-prompt` was not given. A pipe, a file
/// or CI on either side means nobody is there to answer.
pub fn may_ask(no_prompt: bool, stdin_is_terminal: bool, stderr_is_terminal: bool) -> bool {
    !no_prompt && stdin_is_terminal && stderr_is_terminal
}

/// Lists `candidates` with numbers on `output` and reads one number from
/// `input`, returning the index of the candidate it names.
///
/// Anything but a number on the list — an empty line, end of input, text, a
/// number out of range — chooses nothing: there is no default and no retry,
/// so a stray keystroke cannot name a board. Input that cannot be read is an
/// error.
pub fn ask(
    candidates: &[Candidate],
    input: &mut impl BufRead,
    output: &mut impl Write,
) -> io::Result<Option<usize>> {
    for (number, candidate) in (1..).zip(candidates) {
        writeln!(output, "  {number}) {candidate}")?;
    }
    write!(
        output,
        "Board to act on [1-{}], or Enter to cancel: ",
        candidates.len()
    )?;
    output.flush()?;

    let mut line = String::new();
    input.read_line(&mut line)?;

    let typed = line.trim();
    let written_as_listed = !typed.starts_with('0') && typed.bytes().all(|b| b.is_ascii_digit());

    Ok(written_as_listed
        .then_some(typed)
        .and_then(|typed| typed.parse::<usize>().ok())
        .filter(|number| (1..=candidates.len()).contains(number))
        .map(|number| number - 1))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::select::{Location, Mode};

    fn board(serial: &str, port: u8) -> Candidate {
        Candidate {
            mode: Mode::Bootsel,
            vid: 0x2e8a,
            pid: 0x0003,
            serial: Some(serial.to_owned()),
            location: Some(Location {
                bus: "1".to_owned(),
                ports: vec![port],
            }),
        }
    }

    fn answer(candidates: &[Candidate], typed: &str) -> (Option<usize>, String) {
        let mut shown = Vec::new();
        let chosen = ask(candidates, &mut typed.as_bytes(), &mut shown).expect("in-memory I/O");
        (chosen, String::from_utf8(shown).expect("the prompt is UTF-8"))
    }

    #[test]
    fn a_question_is_asked_only_at_a_terminal_and_never_under_no_prompt() {
        assert!(may_ask(false, true, true));
        assert!(!may_ask(false, false, true), "stdin is a pipe");
        assert!(!may_ask(false, true, false), "stderr is a pipe");
        assert!(!may_ask(false, false, false));
        assert!(!may_ask(true, true, true), "--no-prompt wins at a terminal");
    }

    #[test]
    fn a_number_on_the_list_names_that_board() {
        let boards = [board("A", 2), board("B", 3)];
        assert_eq!(answer(&boards, "1\n").0, Some(0));
        assert_eq!(answer(&boards, "2\n").0, Some(1));
    }

    #[test]
    fn surrounding_whitespace_is_ignored() {
        let boards = [board("A", 2), board("B", 3)];
        assert_eq!(answer(&boards, "  2 \r\n").0, Some(1));
        assert_eq!(answer(&boards, "2").0, Some(1), "input ends without a newline");
    }

    #[test]
    fn an_empty_line_chooses_nothing() {
        let boards = [board("A", 2), board("B", 3)];
        assert_eq!(answer(&boards, "\n").0, None);
        assert_eq!(answer(&boards, "   \n").0, None);
    }

    #[test]
    fn end_of_input_chooses_nothing() {
        let boards = [board("A", 2), board("B", 3)];
        assert_eq!(answer(&boards, "").0, None);
    }

    #[test]
    fn a_number_off_the_list_chooses_nothing() {
        let boards = [board("A", 2), board("B", 3)];
        assert_eq!(answer(&boards, "0\n").0, None);
        assert_eq!(answer(&boards, "3\n").0, None);
        assert_eq!(answer(&boards, "-1\n").0, None);
        assert_eq!(answer(&boards, "99999999999999999999999\n").0, None);
    }

    #[test]
    fn a_number_not_written_as_listed_chooses_nothing() {
        let boards = [board("A", 2), board("B", 3)];
        assert_eq!(answer(&boards, "+1\n").0, None);
        assert_eq!(answer(&boards, "01\n").0, None);
        assert_eq!(answer(&boards, "１\n").0, None);
        assert_eq!(answer(&boards, "1.0\n").0, None);
    }

    #[test]
    fn text_that_is_not_a_number_chooses_nothing() {
        let boards = [board("A", 2), board("B", 3)];
        assert_eq!(answer(&boards, "A\n").0, None);
        assert_eq!(answer(&boards, "1 2\n").0, None);
        assert_eq!(answer(&boards, "y\n").0, None);
    }

    #[test]
    fn every_board_is_shown_under_its_number_before_the_question() {
        let boards = [board("A", 2), board("B", 3)];
        let (_, shown) = answer(&boards, "1\n");
        assert_eq!(
            shown,
            format!(
                "  1) {}\n  2) {}\nBoard to act on [1-2], or Enter to cancel: ",
                boards[0], boards[1]
            )
        );
    }
}
