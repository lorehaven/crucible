use crucible::facts::{
    Cpu, Facts, GpuVendor, human_size, parse_cpu, parse_locales, parse_lsblk, parse_ram,
    parse_zones,
};
use std::fs;
use std::path::PathBuf;

const LSBLK: &str = r#"{"blockdevices": [
  {"name":"sda","path":"/dev/sda","size":31000000000,"type":"disk","tran":"usb","ro":false,
   "model":"Stick  ","label":"CRUCIBLE_202611","mountpoints":[null]},
  {"name":"sdb","path":"/dev/sdb","size":64000000000,"type":"disk","tran":"usb","ro":false,
   "model":"Boot","label":null,"mountpoints":[null],
   "children":[{"name":"sdb1","path":"/dev/sdb1","size":1000,"type":"part","ro":false,
                "label":null,"mountpoints":["/run/archiso/bootmnt"]}]},
  {"name":"nvme0n1","path":"/dev/nvme0n1","size":2000000000000,"type":"disk","tran":"nvme",
   "ro":false,"model":"Fast","label":null,"mountpoints":[null],
   "children":[{"name":"nvme0n1p2","path":"/dev/nvme0n1p2","size":1000,"type":"part","ro":false,
     "label":null,"mountpoints":[null],
     "children":[{"name":"cryptroot","path":"/dev/mapper/cryptroot","size":1,"type":"crypt",
                  "ro":false,"label":null,
                  "mountpoints":["/run/crucible/target","/run/crucible/target/home"]}]}]},
  {"name":"sdd","path":"/dev/sdd","size":4000000000000,"type":"disk","tran":"sata","ro":false,
   "model":null,"label":null,"mountpoints":["/mnt/backup"]},
  {"name":"sdc","path":"/dev/sdc","size":4000000000000,"type":"disk","tran":"sata","ro":false,
   "model":null,"label":null,"mountpoints":["/data"]},
  {"name":"sr0","path":"/dev/sr0","size":1000,"type":"rom","ro":false,"mountpoints":[null]},
  {"name":"zram0","path":"/dev/zram0","size":1000,"type":"disk","ro":false,"mountpoints":["[SWAP]"]}
]}"#;

#[quench_test::test]
fn the_installation_medium_and_disks_in_use_are_unusable() {
    let disks = parse_lsblk(LSBLK).unwrap();
    let state: Vec<(&str, Option<&str>)> = disks
        .iter()
        .map(|d| (d.name.as_str(), d.unusable.as_deref()))
        .collect();
    assert_eq!(
        state,
        [
            ("sda", Some("it is an installation medium")),
            ("sdb", Some("it is the medium running this installer")),
            // Mounted by the installer: left over from an earlier attempt.
            ("nvme0n1", None),
            // Someone's own mount under /mnt is not ours to remove.
            ("sdd", Some("it is in use (/mnt/backup)")),
            ("sdc", Some("it is in use (/data)")),
        ]
    );
    assert_eq!(disks[0].model, "Stick");
}

#[quench_test::test]
fn broken_lsblk_output_is_an_error() {
    assert!(parse_lsblk("nonsense").is_err());
    assert!(parse_lsblk("{}").is_err());
}

#[quench_test::test]
fn text_files_of_the_system() {
    assert_eq!(parse_cpu("vendor_id : GenuineIntel"), Cpu::Intel);
    assert_eq!(parse_cpu("vendor_id : AuthenticAMD"), Cpu::Amd);
    assert_eq!(parse_cpu(""), Cpu::Other);
    assert_eq!(parse_ram("MemTotal:  2048000 kB\nMemFree: 1 kB\n"), 2000);
    assert_eq!(
        parse_zones("# c\nPL\t+5215+02100\tEurope/Warsaw\n"),
        ["Europe/Warsaw", "UTC"]
    );
    assert!(parse_zones("").is_empty());
    assert_eq!(
        parse_locales("#x\nen_US.UTF-8 UTF-8\nen_US ISO-8859-1\naa_DJ.UTF-8 UTF-8\n"),
        ["en_US.UTF-8", "aa_DJ.UTF-8"]
    );
    assert_eq!(human_size(512), "512 B");
    assert_eq!(human_size(2_000_398_934_016), "1.8 TiB");
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("crucible-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[quench_test::test]
fn a_machine_is_read_from_its_files() {
    let root = scratch("facts");
    let put = |path: &str, contents: &[u8]| {
        let path = root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, contents).unwrap();
    };
    let guid = "8be4df61-93ca-11d2-aa0d-00e098032b8c";
    put(
        &format!("sys/firmware/efi/efivars/SetupMode-{guid}"),
        &[6, 0, 0, 0, 1],
    );
    put(
        &format!("sys/firmware/efi/efivars/SecureBoot-{guid}"),
        &[6, 0, 0, 0, 0],
    );
    put("sys/class/tpm/tpm0/tpm_version_major", b"2\n");
    put("sys/bus/pci/devices/0/class", b"0x030000\n");
    put("sys/bus/pci/devices/0/vendor", b"0x10de\n");
    put("sys/bus/pci/devices/1/class", b"0x020000\n");
    put("sys/bus/pci/devices/1/vendor", b"0x8086\n");
    put("run/archiso/bootmnt/crucible/repo/crucible.db", b"");
    put("opt/crucible/rustup/toolchains/stable/bin/rustc", b"");
    put("var/lib/iwd/home.psk", b"");
    put("usr/share/kbd/keymaps/i386/qwerty/pl.map.gz", b"");

    let facts = Facts::read(&root);
    assert!(facts.uefi && facts.setup_mode && !facts.secure_boot && facts.tpm2);
    assert_eq!(facts.gpus, [GpuVendor::Nvidia]);
    assert!(facts.bundle.repo.is_some() && facts.bundle.aur.is_none());
    assert!(facts.rust_bundle.is_some() && facts.wifi_profiles);
    assert_eq!(facts.keymaps, ["pl"]);
    fs::remove_dir_all(root).unwrap();
}
