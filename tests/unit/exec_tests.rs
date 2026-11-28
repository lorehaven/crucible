use crucible::exec::{Event, Host, Machine, clean, elapsed, execute, read_lines};
use crucible::plan::{Action, Cmd, Plan, Step};
use std::io;
use std::time::Duration;

/// Remembers what it was asked to do; programs named `fail` fail.
#[derive(Default)]
struct Fake {
    done: Vec<String>,
}

impl Machine for Fake {
    fn run(&mut self, cmd: &Cmd, line: &mut dyn FnMut(String)) -> io::Result<()> {
        self.done.push(cmd.program.clone());
        line(format!("output of {}", cmd.program));
        if cmd.program == "fail" {
            Err(io::Error::other("exit status: 1"))
        } else {
            Ok(())
        }
    }

    fn write(&mut self, path: &str, _contents: &str, _mode: u32) -> io::Result<()> {
        self.done.push(format!("write {path}"));
        Ok(())
    }

    fn link(&mut self, _target: &str, path: &str) -> io::Result<()> {
        self.done.push(format!("link {path}"));
        Ok(())
    }
}

fn plan(programs: &[Cmd]) -> Plan {
    Plan {
        steps: programs
            .iter()
            .map(|cmd| Step {
                title: format!("do {}", cmd.program),
                weight: 1,
                actions: vec![Action::Run(cmd.clone())],
            })
            .collect(),
        teardown: vec![Cmd::new("cleanup", [""; 0]).optional()],
        notes: Vec::new(),
    }
}

fn cmd(program: &str) -> Cmd {
    Cmd::new(program, [""; 0])
}

#[quench_test::test]
fn a_failure_stops_the_steps_but_not_the_teardown() {
    let mut machine = Fake::default();
    let mut events = Vec::new();
    let result = execute(
        &plan(&[cmd("one"), cmd("fail"), cmd("never")]),
        &mut machine,
        &mut |event| events.push(event),
    );
    assert_eq!(machine.done, ["one", "fail", "cleanup"]);
    let error = result.unwrap_err();
    assert!(error.starts_with("do fail: fail"), "{error}");
    assert!(error.contains("output of fail"), "{error}");
    assert_eq!(events.last(), Some(&Event::Finished(Err(error))));
}

#[quench_test::test]
fn an_expected_failure_says_nothing() {
    let mut events = Vec::new();
    execute(
        &plan(&[cmd("fail").ignoring_failure()]),
        &mut Fake::default(),
        &mut |event| events.push(event),
    )
    .unwrap();
    assert!(!events.iter().any(|e| matches!(e, Event::Warning(_))));
}

#[quench_test::test]
fn an_optional_failure_is_a_warning() {
    let mut machine = Fake::default();
    let mut events = Vec::new();
    execute(
        &plan(&[cmd("fail").optional(), cmd("two")]),
        &mut machine,
        &mut |event| events.push(event),
    )
    .unwrap();
    assert_eq!(machine.done, ["fail", "two", "cleanup"]);
    assert!(events.iter().any(|e| matches!(e, Event::Warning(_))));
    let shares: Vec<(u8, u8)> = events
        .iter()
        .filter_map(|e| match e {
            Event::Step { from, to, .. } => Some((*from, *to)),
            _ => None,
        })
        .collect();
    assert_eq!(shares, [(0, 50), (50, 100)]);
}

fn lines(cmd: &Cmd) -> (io::Result<()>, Vec<String>) {
    let mut lines = Vec::new();
    let result = Host.run(cmd, &mut |line| lines.push(line));
    (result, lines)
}

#[quench_test::test]
fn programs_get_their_input_and_both_streams_are_read() {
    let script = "cat; echo to-error >&2; echo done";
    let (result, lines) = lines(&Cmd::new("sh", ["-c", script]).input("secret line\n"));
    result.unwrap();
    assert_eq!(lines, ["secret line", "to-error", "done"]);
}

#[quench_test::test]
fn programs_without_input_cannot_wait_for_it() {
    let (result, read) = lines(&Cmd::new("sh", ["-c", "cat; exit 3"]));
    assert!(result.unwrap_err().to_string().contains('3'));
    assert!(read.is_empty());
    assert!(lines(&cmd("no-such-program-here")).0.is_err());
}

#[quench_test::test]
fn durations_read_well() {
    assert_eq!(elapsed(Duration::from_millis(4_250)), "4.2 s");
    assert_eq!(elapsed(Duration::from_secs(187)), "3 min 07 s");
}

#[quench_test::test]
fn output_is_made_safe_for_the_screen() {
    assert_eq!(clean("\x1b[1;32mok\x1b[0m\tfine\x07  "), "ok fine");
    let mut seen = Vec::new();
    read_lines(&b"10%\r50%\r\nlast"[..], &mut |line| seen.push(line)).unwrap();
    assert_eq!(seen, ["10%", "50%", "last"]);
}

#[quench_test::test]
fn files_and_links_are_replaced() {
    let dir = std::env::temp_dir().join(format!("crucible-exec-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let file = dir.join("a/b/file");
    let file = file.to_str().unwrap();
    Host.write(file, "one", 0o600).unwrap();
    Host.write(file, "two", 0o600).unwrap();
    assert_eq!(std::fs::read_to_string(file).unwrap(), "two");
    let link = dir.join("link");
    let link = link.to_str().unwrap();
    Host.link("/nowhere", link).unwrap();
    Host.link(file, link).unwrap();
    assert_eq!(std::fs::read_to_string(link).unwrap(), "two");
    std::fs::remove_dir_all(dir).unwrap();
}
