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
/// See [`ask_among`], which this is with every candidate in the running and
/// none refused.
#[cfg(test)]
pub fn ask(
    candidates: &[Candidate],
    input: &mut impl BufRead,
    output: &mut impl Write,
) -> io::Result<Option<usize>> {
    let all: Vec<usize> = (0..candidates.len()).collect();
    ask_among(candidates, &all, |_| None, input, output)
}

/// Lists the `candidates` that are `in_the_running` on `output` and reads
/// one number from `input`, returning the index into `candidates` of the
/// board it names.
///
/// A board `refused` gives a reason for is listed with that reason and
/// without a number, so it cannot be named. When every board is refused,
/// nothing is asked.
///
/// Anything but a number on the list — an empty line, end of input, text, a
/// number out of range — chooses nothing: there is no default and no retry,
/// so a stray keystroke cannot name a board. Input that cannot be read is an
/// error.
pub fn ask_among(
    candidates: &[Candidate],
    in_the_running: &[usize],
    refused: impl Fn(&Candidate) -> Option<String>,
    input: &mut impl BufRead,
    output: &mut impl Write,
) -> io::Result<Option<usize>> {
    let mut numbered = Vec::new();
    for &index in in_the_running {
        let candidate = &candidates[index];
        match refused(candidate) {
            Some(reason) => writeln!(output, "  -) {candidate} (cannot be chosen: {reason})")?,
            None => {
                numbered.push(index);
                writeln!(output, "  {}) {candidate}", numbered.len())?;
            }
        }
    }
    if numbered.is_empty() {
        return Ok(None);
    }
    write!(
        output,
        "Board to act on [1-{}], or Enter to cancel: ",
        numbered.len()
    )?;
    output.flush()?;

    let mut line = String::new();
    input.read_line(&mut line)?;

    let typed = line.trim();
    let written_as_listed = !typed.starts_with('0') && typed.bytes().all(|b| b.is_ascii_digit());

    Ok(written_as_listed
        .then_some(typed)
        .and_then(|typed| typed.parse::<usize>().ok())
        .and_then(|number| number.checked_sub(1))
        .and_then(|position| numbered.get(position).copied()))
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

    fn lost(serial: &str) -> Candidate {
        Candidate {
            mode: Mode::Running,
            location: None,
            ..board(serial, 0)
        }
    }

    fn answer_among(
        candidates: &[Candidate],
        in_the_running: &[usize],
        refused: impl Fn(&Candidate) -> Option<String>,
        typed: &str,
    ) -> (Option<usize>, String) {
        let mut shown = Vec::new();
        let chosen = ask_among(candidates, in_the_running, refused, &mut typed.as_bytes(), &mut shown)
            .expect("in-memory I/O");
        (chosen, String::from_utf8(shown).expect("the prompt is UTF-8"))
    }

    #[test]
    fn a_number_names_a_board_among_those_in_the_running_not_among_all() {
        let boards = [board("A", 2), board("B", 3), board("C", 4), board("D", 5)];
        let none_refused = |_: &Candidate| None;
        assert_eq!(answer_among(&boards, &[1, 3], none_refused, "1\n").0, Some(1));
        assert_eq!(answer_among(&boards, &[1, 3], none_refused, "2\n").0, Some(3));
        assert_eq!(answer_among(&boards, &[1, 3], none_refused, "3\n").0, None);
    }

    #[test]
    fn a_refused_board_is_listed_with_the_reason_and_has_no_number() {
        let boards = [board("A", 2), lost("B"), board("C", 4)];
        let refused = |candidate: &Candidate| candidate.location.is_none().then(|| "why not".to_owned());
        let (_, shown) = answer_among(&boards, &[0, 1, 2], refused, "\n");
        assert_eq!(
            shown,
            format!(
                "  1) {}\n  -) {} (cannot be chosen: why not)\n  2) {}\n\
                 Board to act on [1-2], or Enter to cancel: ",
                boards[0], boards[1], boards[2]
            )
        );
    }

    #[test]
    fn numbers_skip_a_refused_board() {
        let boards = [board("A", 2), lost("B"), board("C", 4)];
        let refused = |candidate: &Candidate| candidate.location.is_none().then(|| "why not".to_owned());
        assert_eq!(answer_among(&boards, &[0, 1, 2], refused, "1\n").0, Some(0));
        assert_eq!(answer_among(&boards, &[0, 1, 2], refused, "2\n").0, Some(2));
        assert_eq!(answer_among(&boards, &[0, 1, 2], refused, "3\n").0, None);
    }

    #[test]
    fn nothing_is_asked_when_every_board_is_refused() {
        let boards = [lost("A"), lost("B")];
        let refused = |_: &Candidate| Some("why not".to_owned());
        let (chosen, shown) = answer_among(&boards, &[0, 1], refused, "1\n");
        assert_eq!(chosen, None);
        assert_eq!(
            shown,
            format!(
                "  -) {} (cannot be chosen: why not)\n  -) {} (cannot be chosen: why not)\n",
                boards[0], boards[1]
            )
        );
    }
}