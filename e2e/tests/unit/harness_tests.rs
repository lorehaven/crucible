use crucible::facts::Facts;
use crucible_e2e::host::{latest_iso, mirror};
use crucible_e2e::report::{Report, summary};
use crucible_e2e::scenarios::desktop::{selected, value};
use crucible_e2e::scenarios::installed::unsigned;
use crucible_e2e::scenarios::{self, USER};
use crucible_e2e::shell::{parse_marked, plain};
use crucible_e2e::ssh::quote;
use crucible_e2e::stick::{config, search_parameter, stages};

#[quench_test::test]
fn the_first_mirror_is_used() {
    let list = "# a list\n#Server = https://off/$repo/os/$arch\nServer = https://one/arch/$repo/os/$arch\nServer = https://two/$repo/os/$arch\n";
    assert_eq!(mirror(list), "https://one/arch");
    assert_eq!(mirror(""), "https://geo.mirror.pkgbuild.com");
}

#[quench_test::test]
fn the_dated_iso_is_picked_from_the_checksums() {
    let sums = "aa  archlinux-bootstrap-2026.11.01-x86_64.tar.zst\n\
                bb  archlinux-x86_64.iso\n\
                cc  archlinux-2026.11.01-x86_64.iso\n";
    assert_eq!(
        latest_iso(sums),
        Some(("archlinux-2026.11.01-x86_64.iso".into(), "cc".into()))
    );
    assert_eq!(latest_iso("nothing"), None);
}

#[quench_test::test]
fn the_boot_entry_names_the_iso() {
    let entry = "title Arch\noptions  archisobasedir=arch archisosearchuuid=2026-11-01 \n";
    assert_eq!(
        search_parameter(entry).as_deref(),
        Some("archisosearchuuid=2026-11-01")
    );
    assert_eq!(search_parameter("title Arch"), None);
}

#[quench_test::test]
fn build_stages_are_the_headlines() {
    let log = "noise\n\x1b[1;36m==> Preparing\x1b[0m\n==> Building image from preset\n\x1b[1;36m==> Done: x.iso\x1b[0m\n";
    assert_eq!(stages(log), ["Preparing", "Done: x.iso"]);
}

#[quench_test::test]
fn the_stick_configuration_is_valid_once_a_user_chose_the_rest() {
    let mut config = config("ssh-ed25519 AAAA test");
    config.disk.device = Some("/dev/vda".into());
    config.user.name = USER.into();
    let facts = Facts {
        uefi: true,
        disks: vec![crucible::facts::DiskInfo {
            path: "/dev/vda".into(),
            name: "vda".into(),
            size: 40 << 30,
            model: String::new(),
            transport: "virtio".into(),
            unusable: None,
        }],
        ..Facts::default()
    };
    assert_eq!(config.problems(&facts), Vec::<String>::new());
}

#[quench_test::test]
fn terminal_noise_is_removed() {
    assert_eq!(
        plain("\x1b]3008;start=x\x1b\\\x1b[?2004lhello\r\n\x1b]0;t\x07world"),
        "hello\nworld"
    );
}

#[quench_test::test]
fn command_output_ends_at_its_marker() {
    let text = "line one\r\n\r\n<<e2e3:7>>\r\n";
    let output = parse_marked(text, "e2e3").unwrap();
    assert_eq!((output.status, output.text.as_str()), (7, "line one"));
    // Another command's marker, an unfinished one, and the typed command itself do not count.
    assert!(parse_marked(text, "e2e4").is_none());
    assert!(parse_marked("<<e2e3:", "e2e3").is_none());
    assert!(parse_marked("printf '<<%s:%d>>' e2e3 $?", "e2e3").is_none());
}

#[quench_test::test]
fn words_are_quoted_for_the_shell() {
    let word = "it's $HOME";
    let output = std::process::Command::new("sh")
        .args(["-c", &format!("printf %s {}", quote(word))])
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&output.stdout), word);
}

#[quench_test::test]
fn the_installer_screen_is_read() {
    let screen = " Crucible\n  Keyboard        us\n> Secure Boot     off (firmware in Setup Mode)  \n  User            tester\n  Password        (not set)\n";
    assert_eq!(
        selected(screen),
        Some("Secure Boot     off (firmware in Setup Mode)")
    );
    assert_eq!(value(screen, "User"), Some("tester"));
    assert_eq!(value(screen, "Password"), Some("(not set)"));
    assert_eq!(value(screen, "Secure"), None);
    assert_eq!(selected("nothing"), None);
}

#[quench_test::test]
fn unsigned_files_on_the_efi_partition_are_found() {
    let verify = "✓ /boot/EFI/Linux/arch-linux.efi is signed\n\
                  ✗ /boot/vmlinuz-linux is not signed\n";
    assert_eq!(unsigned(verify), Some(Vec::new()));
    let bad = "✗ /boot/EFI/BOOT/BOOTX64.EFI is not signed";
    assert_eq!(unsigned(bad), Some(vec![bad]));
    // Nothing checked proves nothing.
    assert_eq!(unsigned("sbctl: command not found"), None);
}

#[quench_test::test]
fn scenarios_are_picked_by_name() {
    assert_eq!(scenarios::pick(&[]).unwrap().len(), scenarios::ALL.len());
    assert_eq!(
        scenarios::pick(&["online".into()]).unwrap()[0].name,
        "online"
    );
    assert!(scenarios::pick(&["onlin".into()]).is_err());
}

#[quench_test::test]
fn a_report_without_checks_is_not_a_success() {
    let mut empty = Report::silent("empty");
    empty.finish();
    assert!(!empty.succeeded());

    let mut mixed = Report::silent("mixed");
    assert!(mixed.check("one", true, ""));
    assert!(!mixed.equals("two", "a", "b"));
    mixed.note("took long".into());
    mixed.finish();
    assert!(!mixed.succeeded());
    let table = summary(&[empty, mixed]);
    assert!(table.contains("mixed         FAIL    1/2"), "{table}");
    assert!(table.contains("note    mixed: took long"));
    assert!(table.contains("FAIL    mixed: two: expected 'b', found 'a'"));
}
