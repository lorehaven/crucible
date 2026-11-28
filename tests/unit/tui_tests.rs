use crate::support::{config, facts};
use crucible::exec::Event;
use crucible::tui::app::{App, Effect, Item, Progress, Screen};
use crucible::tui::view::{columns, draw, window, wrap};
use quench_cli::keys::{KeyCode, KeyEvent};

fn app() -> App {
    App::new(config(), facts(), false)
}

fn press(app: &mut App, code: KeyCode) -> Option<Effect> {
    app.handle(KeyEvent::from(code))
}

fn type_text(app: &mut App, text: &str) {
    for c in text.chars() {
        press(app, KeyCode::Char(c));
    }
}

/// Moves to a menu line and presses Enter.
fn open(app: &mut App, item: Item) -> Option<Effect> {
    app.cursor = app.items().iter().position(|i| *i == item).unwrap();
    press(app, KeyCode::Enter)
}

fn enter_password(app: &mut App, first: &str, second: &str) {
    type_text(app, first);
    press(app, KeyCode::Enter);
    type_text(app, second);
    press(app, KeyCode::Enter);
}

fn screen_text(app: &App) -> String {
    draw(app, 80, 25)
        .iter()
        .map(|line| line.text.clone() + "\n")
        .collect()
}

#[quench_test::test]
fn the_disk_name_must_be_typed_before_installing() {
    let mut app = app();
    open(&mut app, Item::Password);
    enter_password(&mut app, "pw", "pw");
    assert_eq!(open(&mut app, Item::Install), None);
    assert!(matches!(app.screen, Screen::Review { .. }));
    assert!(screen_text(&app).contains("will be erased"));

    type_text(&mut app, "nvme0n");
    assert_eq!(press(&mut app, KeyCode::Enter), None);
    assert!(matches!(app.screen, Screen::Review { .. }));
    type_text(&mut app, "1");
    assert_eq!(press(&mut app, KeyCode::Enter), Some(Effect::Install));
    assert!(matches!(app.screen, Screen::Running(_)));
}

#[quench_test::test]
fn install_stays_closed_while_something_is_missing() {
    let mut app = app();
    open(&mut app, Item::Install);
    assert_eq!(app.screen, Screen::Menu);
    assert_eq!(app.message.as_deref(), Some("no user password is set"));
}

#[quench_test::test]
fn passwords_are_typed_twice_and_hidden() {
    let mut app = app();
    open(&mut app, Item::Password);
    type_text(&mut app, "hunter2");
    assert!(screen_text(&app).contains("*******"));
    assert!(!screen_text(&app).contains("hunter2"));
    press(&mut app, KeyCode::Enter);
    type_text(&mut app, "hunter3");
    press(&mut app, KeyCode::Enter);
    assert!(app.password.is_none());
    enter_password(&mut app, "hunter2", "hunter2");
    assert_eq!(app.password.as_ref().unwrap().expose(), "hunter2");
    assert!(!format!("{app:?}").contains("hunter2"));
}

#[quench_test::test]
fn turning_encryption_on_asks_for_the_passphrase() {
    let mut app = app();
    assert!(!app.items().contains(&Item::Passphrase));
    open(&mut app, Item::Encrypt);
    assert!(matches!(&app.screen, Screen::Input(i) if i.item == Item::Passphrase));
    // Backing out turns it off again.
    press(&mut app, KeyCode::Esc);
    assert!(!app.config.disk.encrypt);
    open(&mut app, Item::Encrypt);
    enter_password(&mut app, "long words", "long words");
    assert!(app.config.disk.encrypt && app.passphrase.is_some());
    assert!(app.items().contains(&Item::Passphrase));
}

#[quench_test::test]
fn lists_are_narrowed_by_typing() {
    let mut app = app();
    open(&mut app, Item::Timezone);
    type_text(&mut app, "wars");
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.config.system.timezone, "Europe/Warsaw");
}

#[quench_test::test]
fn picking_a_keyboard_loads_it() {
    let mut app = app();
    open(&mut app, Item::Keymap);
    type_text(&mut app, "pl");
    assert_eq!(
        press(&mut app, KeyCode::Enter),
        Some(Effect::LoadKeymap("pl".into()))
    );
}

#[quench_test::test]
fn a_blocked_disk_cannot_be_picked() {
    let mut app = app();
    app.config.disk.device = None;
    app.facts.disks[0].unusable = Some("it is in use (/)".into());
    open(&mut app, Item::Disk);
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.config.disk.device, None);
    assert!(app.message.as_ref().unwrap().contains("in use"));
}

#[quench_test::test]
fn text_is_edited_in_place() {
    let mut app = app();
    open(&mut app, Item::Hostname);
    for _ in 0..4 {
        press(&mut app, KeyCode::Backspace);
    }
    type_text(&mut app, "lorien");
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.config.system.hostname, "lorien");
    open(&mut app, Item::Extra);
    type_text(&mut app, "htop  ripgrep");
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.config.packages.extra, ["htop", "ripgrep"]);
}

#[quench_test::test]
fn the_end_of_an_installation() {
    let mut app = app();
    app.screen = Screen::Running(Progress::default());
    app.on_event(Event::Step {
        index: 0,
        total: 2,
        title: "Install the packages".into(),
        from: 10,
        to: 70,
    });
    app.on_event(Event::Output("(5/10) installing linux".into()));
    let Screen::Running(progress) = &app.screen else {
        panic!("not running");
    };
    assert_eq!(progress.percent, 40);
    // Keys cannot leave a running installation.
    assert_eq!(press(&mut app, KeyCode::Char('q')), None);
    assert_eq!(press(&mut app, KeyCode::Esc), None);
    assert!(matches!(app.screen, Screen::Running(_)));

    app.on_event(Event::Finished(Ok(())));
    assert!(screen_text(&app).contains("Installed"));
    assert_eq!(press(&mut app, KeyCode::Char('r')), Some(Effect::Reboot));
}

#[quench_test::test]
fn a_failed_installation_leads_back_to_the_settings() {
    let mut app = app();
    app.screen = Screen::Running(Progress::default());
    app.on_event(Event::Finished(Err("Partition the disk: wipefs".into())));
    assert!(screen_text(&app).contains("failed"));
    assert_eq!(press(&mut app, KeyCode::Char('r')), None);
    press(&mut app, KeyCode::Esc);
    assert_eq!(app.screen, Screen::Menu);
}

#[quench_test::test]
fn every_screen_fits_a_small_console() {
    let mut app = app();
    app.config.disk.encrypt = true;
    app.config.packages.profile = crucible::config::Profile::Desktop;
    app.facts.tpm2 = true;
    for height in [10, 25] {
        app.cursor = app.items().len() - 1;
        let lines = draw(&app, 80, height);
        assert_eq!(lines.len(), usize::from(height));
        // The selected line scrolls into view.
        assert!(lines.iter().any(|line| line.text.contains("[ Install ]")));

        app.screen = Screen::Review {
            typed: String::new(),
        };
        let lines = draw(&app, 80, height);
        assert!(lines.iter().any(|line| line.text.contains("to confirm")));
        app.screen = Screen::Menu;
    }
}

#[quench_test::test]
fn the_review_shows_every_setting_on_a_small_console() {
    let mut app = app();
    app.config.disk.encrypt = true;
    app.config.packages.profile = crucible::config::Profile::Desktop;
    app.facts.tpm2 = true;
    app.screen = Screen::Review {
        typed: String::new(),
    };
    let text = screen_text(&app);
    for item in app.items() {
        if !matches!(item, Item::Install | Item::Disk) {
            assert!(text.contains(item.label()), "{}:\n{text}", item.label());
        }
    }
}

#[quench_test::test]
fn layout_helpers() {
    let entries: Vec<String> = ["a", "b", "c"].map(String::from).to_vec();
    assert_eq!(columns(&entries, 8, 3), entries);
    assert_eq!(columns(&entries, 8, 2), ["a   b", "c"]);
    assert_eq!(window(3, 2, 10), 0..3);
    assert_eq!(window(20, 0, 5), 0..5);
    assert_eq!(window(20, 19, 5), 15..20);
    assert_eq!(wrap(" one two", 20), [" one two"]);
    assert_eq!(wrap("one two three", 7), ["one two", "three"]);
    assert_eq!(wrap("abcdefghij", 4), ["abcd", "efgh", "ij"]);
}
