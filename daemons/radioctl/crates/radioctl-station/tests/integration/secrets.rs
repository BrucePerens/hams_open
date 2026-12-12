// SPDX-License-Identifier: AGPL-3.0-or-later
//! Secret stores: in-memory and owner-only files.

use crate::testdir;
use radioctl_station::secrets::{FileSecrets, MemorySecrets, Secret, SecretStore};

const TOKEN: &str = "s3cret-value";

// Tests [@ANCHOR: radioctl_station_ha_lock]
// Tests [@ANCHOR: radioctl_station_ha_memsecrets_new]
// Tests [@ANCHOR: radioctl_station_ha_memsecrets_set]
// Tests [@ANCHOR: radioctl_station_ha_memsecrets_secret]
// Tests [@ANCHOR: radioctl_station_homeassistant_memory_secrets]
// Tests [@ANCHOR: radioctl_station_ha_missing_secret]
// Tests [@ANCHOR: radioctl_station_ha_filesecrets_new]
// Tests [@ANCHOR: radioctl_station_ha_filesecrets_secret]
// Tests [@ANCHOR: radioctl_station_ha_secret_new]
// Tests [@ANCHOR: radioctl_station_homeassistant_file_secrets]
#[test]
fn memory_and_file_secret_stores() {
    let mem = MemorySecrets::new();
    mem.set("a", TOKEN);
    assert_eq!(mem.secret("a").unwrap().expose(), TOKEN);
    let e = mem.secret("b").unwrap_err();
    assert!(e.detail.contains('b') && !e.detail.contains(TOKEN));

    // File secrets: mode 0600 only, plain names only.
    let dir = testdir::TestDir::new("secrets");
    let store = FileSecrets::new(&*dir);
    std::fs::write(dir.join("tok"), format!("{TOKEN}\n")).unwrap();
    // The mode check is Unix only (see FileSecrets::secret); Windows has no mode bits to read.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir.join("tok"), std::fs::Permissions::from_mode(0o644)).unwrap();
        let e = store.secret("tok").unwrap_err();
        assert!(e.detail.contains("mode 0600") && !e.detail.contains(TOKEN));
        std::fs::set_permissions(dir.join("tok"), std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    assert_eq!(store.secret("tok").unwrap().expose(), TOKEN);
    for bad in ["", "../tok", "a/b", ".hidden", "no_such"] {
        assert!(store.secret(bad).is_err(), "{bad:?}");
    }
    std::fs::write(dir.join("blank"), "\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir.join("blank"), std::fs::Permissions::from_mode(0o600))
            .unwrap();
    }
    assert!(store.secret("blank").is_err());
    let _ = Secret::new("x");
}
