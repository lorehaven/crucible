use crate::support::{config, facts};
use crucible::config::{Config, Gpu, Profile, Shell, Source, is_hostname, is_username};

#[quench_test::test]
fn an_empty_file_is_the_default_configuration() {
    assert_eq!(Config::parse("").unwrap(), Config::default());
}

#[quench_test::test]
fn a_configuration_survives_being_written_and_read() {
    let mut config = config();
    config.disk.encrypt = true;
    config.boot.secure_boot = true;
    config.boot.kernel_params = vec!["quiet".into()];
    config.user.shell = Shell::Fish;
    config.packages.profile = Profile::Desktop;
    config.packages.gpu = Gpu::Nvidia;
    config.packages.source = Source::Online;
    config.packages.extra = vec!["htop".into()];
    let text = config.to_toml().unwrap();
    assert_eq!(Config::parse(&text).unwrap(), config);
}

#[quench_test::test]
fn unknown_keys_are_refused_rather_than_ignored() {
    // A typo such as `encrpyt` must not silently install an unencrypted system.
    assert!(Config::parse("[disk]\nencrpyt = true\n").is_err());
    assert!(Config::parse("[dsik]\n").is_err());
}

#[quench_test::test]
fn the_example_configurations_parse() {
    for name in ["desktop.toml", "server.toml"] {
        let path = format!("{}/examples/{name}", env!("CARGO_MANIFEST_DIR"));
        let config = Config::load(path.as_ref()).unwrap();
        assert!(config.disk.device.is_some(), "{name}");
    }
}

#[quench_test::test]
fn a_good_configuration_has_no_problems() {
    assert_eq!(config().problems(&facts()), Vec::<String>::new());
}

fn problem(change: impl FnOnce(&mut Config)) -> String {
    let mut config = config();
    change(&mut config);
    config.problems(&facts()).join("; ")
}

#[quench_test::test]
fn disks_that_must_not_be_erased_are_refused() {
    assert!(problem(|c| c.disk.device = None).contains("no disk"));
    assert!(problem(|c| c.disk.device = Some("/dev/sdz".into())).contains("not a disk"));
    assert!(problem(|c| c.disk.device = Some("/dev/sda".into())).contains("smaller"));

    let mut facts = facts();
    facts.disks[0].unusable = Some("it is in use (/home)".into());
    assert!(config().problems(&facts).join("").contains("in use"));
}

#[quench_test::test]
fn values_that_reach_files_and_commands_are_checked() {
    assert!(problem(|c| c.system.hostname = "a b".into()).contains("hostname"));
    assert!(problem(|c| c.system.timezone = "../../etc/passwd".into()).contains("time zone"));
    assert!(problem(|c| c.system.timezone = "Mars/Olympus".into()).contains("time zone"));
    assert!(problem(|c| c.system.locale = "en_US".into()).contains("UTF-8"));
    assert!(problem(|c| c.system.keymap = "us\nevil".into()).contains("keymap"));
    assert!(problem(|c| c.user.name = "root".into()).contains("user name"));
    assert!(problem(|c| c.user.name = String::new()).contains("no user name"));
    assert!(problem(|c| c.packages.extra = vec!["--root=/".into()]).contains("package name"));
    assert!(problem(|c| c.boot.kernel_params = vec!["a\nb".into()]).contains("kernel parameter"));
    assert!(problem(|c| c.user.password_hash = Some("plain".into())).contains("crypt hash"));
    assert!(problem(|c| c.user.password_hash = Some("$6$a:b".into())).contains("crypt hash"));
    assert!(problem(|c| c.user.authorized_keys = vec!["a\nb".into()]).contains("single line"));
}

#[quench_test::test]
fn options_need_what_they_depend_on() {
    assert!(problem(|c| c.disk.tpm2 = true).contains("needs disk encryption"));
    let mut bare = facts();
    bare.bundle.repo = None;
    bare.uefi = false;
    let mut wanted = config();
    wanted.packages.source = Source::Offline;
    let problems = wanted.problems(&bare).join("; ");
    assert!(problems.contains("bundle"), "{problems}");
    assert!(problems.contains("UEFI"), "{problems}");
}

#[quench_test::test]
fn names() {
    assert!(is_hostname("host-1"));
    assert!(!is_hostname("-host"));
    assert!(!is_hostname(&"a".repeat(64)));
    assert!(is_username("_svc-1"));
    assert!(!is_username("1ada"));
    assert!(!is_username("Ada"));
}
