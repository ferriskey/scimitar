#![no_main]

use libfuzzer_sys::fuzz_target;
use scimitar_filter::{AttrPath, PatchPath};

fuzz_target!(|raw: &str| {
    if let Ok(path) = raw.parse::<AttrPath>() {
        assert_eq!(path.to_string().parse::<AttrPath>().as_ref(), Ok(&path));
    }
    if let Ok(path) = raw.parse::<PatchPath>() {
        let printed = path.to_string();
        if let Ok(reparsed) = printed.parse::<PatchPath>() {
            assert_eq!(reparsed, path);
        }
    }
});
