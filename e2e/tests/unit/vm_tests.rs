use crucible_e2e::vm::{Channel, Network, Spec, Stick, disk_is_sound, keys_for};
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::Duration;

fn spec() -> Spec {
    Spec {
        memory_mib: 1024,
        cpus: 2,
        firmware: "/fw/code.fd".into(),
        variables: "/run/vars.fd".into(),
        disk: "/run/a,b/disk.qcow2".into(),
        keep_disk: false,
        stick: None,
        network: Network::Offline,
        direct: None,
        shares: Vec::new(),
        no_reboot: false,
    }
}

/// The values given to `flag`.
fn values<'a>(args: &'a [String], flag: &str) -> Vec<&'a str> {
    args.windows(2)
        .filter(|pair| pair[0] == flag)
        .map(|pair| pair[1].as_str())
        .collect()
}

#[quench_test::test]
fn an_offline_machine_has_no_network_card() {
    let args = spec().args(Path::new("/s"));
    assert_eq!(values(&args, "-nic"), ["none"]);
    assert!(values(&args, "-run-with").contains(&"exit-with-parent=on"));
    // A comma in a path must not start a new option.
    assert!(
        values(&args, "-drive")
            .iter()
            .any(|d| d.ends_with("file=/run/a,,b/disk.qcow2"))
    );
    assert!(
        !args
            .iter()
            .any(|a| a == "-no-reboot" || a.contains("usb-storage"))
    );
}

#[quench_test::test]
fn a_stick_boots_first_and_is_left_unchanged() {
    let mut spec = spec();
    spec.stick = Some(Stick {
        image: "/s/stick.img".into(),
        persist: false,
    });
    spec.network = Network::Online { ssh_port: 2222 };
    spec.no_reboot = true;
    let args = spec.args(Path::new("/s"));
    assert!(
        values(&args, "-drive")
            .iter()
            .any(|d| d.contains("snapshot=on") && d.ends_with("stick.img"))
    );
    assert!(values(&args, "-device").contains(&"usb-storage,drive=stick,removable=on,bootindex=1"));
    assert!(values(&args, "-nic")[0].ends_with("hostfwd=tcp:127.0.0.1:2222-:22"));
    assert!(args.contains(&"-no-reboot".to_string()));
}

#[quench_test::test]
fn a_disk_that_is_kept_is_not_cached_unsafely() {
    let mut spec = spec();
    let drive = |spec: &Spec| {
        let args = spec.args(Path::new("/s"));
        values(&args, "-drive")
            .iter()
            .find(|d| d.contains("id=disk"))
            .map(ToString::to_string)
            .unwrap()
    };
    assert!(drive(&spec).contains("cache=unsafe"));
    spec.keep_disk = true;
    assert!(drive(&spec).contains("cache=writeback"));
}

#[quench_test::test]
fn a_damaged_disk_is_noticed() {
    let path = std::env::temp_dir().join(format!("crucible-e2e-disk-{}", std::process::id()));
    std::fs::write(&path, b"QFI\xfbnot really a disk").unwrap();
    assert!(!disk_is_sound(&path));
    std::fs::remove_file(&path).unwrap();
    crucible_e2e::vm::create_disk(&path, 1).unwrap();
    assert!(disk_is_sound(&path));
    std::fs::remove_file(&path).unwrap();
}

#[quench_test::test]
fn every_printable_character_has_a_key() {
    for c in (' '..='~').chain(['\n']) {
        assert!(keys_for(c).is_some(), "{c:?}");
    }
    assert_eq!(keys_for('A').unwrap(), ["shift", "a"]);
    assert_eq!(keys_for('}').unwrap(), ["shift", "bracket_right"]);
    assert!(keys_for('ł').is_none());
}

#[quench_test::test]
fn a_serial_line_is_waited_on() {
    let (ours, mut guest) = UnixStream::pair().unwrap();
    let log = std::env::temp_dir().join(format!("crucible-e2e-log-{}", std::process::id()));
    let mut channel = Channel::new(ours, &log).unwrap();
    channel.send("hello\n").unwrap();
    let mut heard = [0u8; 6];
    guest.read_exact(&mut heard).unwrap();
    assert_eq!(&heard, b"hello\n");

    guest.write_all(b"login: ").unwrap();
    let second = Duration::from_secs(5);
    channel.wait_for(0, "login:", second).unwrap();
    // What was said before a position does not count after it.
    let from = channel.position();
    let late = channel
        .wait_for(from, "login:", Duration::from_millis(100))
        .unwrap_err();
    assert!(format!("{late:?}").contains("timed out"), "{late:?}");

    drop(guest);
    let gone = channel.wait_for(from, "never", second).unwrap_err();
    assert!(format!("{gone:?}").contains("stopped"), "{gone:?}");
    assert_eq!(std::fs::read_to_string(&log).unwrap(), "login: ");
    std::fs::remove_file(log).unwrap();
}
