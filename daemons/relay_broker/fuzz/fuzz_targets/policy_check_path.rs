// SPDX-License-Identifier: AGPL-3.0-or-later
//! `Policy::check_path` on arbitrary client-supplied paths (the first gate before the broker opens a node): no panic, and a path it
//! accepts is exactly the one given (what is checked is what is opened), is absolute under the device root with no empty, `.` or `..`
//! segment and no NUL, is not the root itself or on the deny list, and is within the wire's string limit.
#![no_main]
use libfuzzer_sys::fuzz_target;
use relay_broker::policy::Policy;
use relay_broker::wire::MAX_STRING;

fuzz_target!(|data: &[u8]| {
    let text = String::from_utf8_lossy(data);
    for policy in [Policy::linux(), Policy::macos()] {
        let Ok(clean) = policy.check_path(&text) else {
            continue;
        };
        assert_eq!(
            clean.to_str(),
            Some(&*text),
            "the accepted path is not the one given"
        );
        assert!(text.len() <= MAX_STRING && !text.contains('\0'));
        assert!(clean.starts_with(&policy.device_root) && clean != policy.device_root);
        assert!(!policy.deny_paths.contains(&clean));
        assert!(text
            .split('/')
            .skip(1)
            .all(|s| !s.is_empty() && s != "." && s != ".."));
    }
});
